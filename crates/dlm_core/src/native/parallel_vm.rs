enum ParallelOutput {
    Discard,
    Collect(Arc<Mutex<Vec<Option<Wire>>>>),
    Stream(std::sync::mpsc::SyncSender<(usize, Vec<Wire>)>),
}

struct Parallel {
    program: Arc<SharedProgram>,
    name: String,
    captures: Vec<Wire>,
    types: Vec<Ty>,
    first: usize,
    end: usize,
    grain: usize,
    next: std::sync::atomic::AtomicUsize,
    output: ParallelOutput,
    cancel: Arc<Cancellation>,
}

impl Parallel {
    fn range(&self) -> Option<std::ops::Range<usize>> {
        let mut first = self.next.load(Ordering::Relaxed);
        while first < self.end {
            let end = first + self.grain.min(self.end - first);
            match self
                .next
                .compare_exchange_weak(first, end, Ordering::Relaxed, Ordering::Relaxed)
            {
                Ok(_) => return Some(first..end),
                Err(actual) => first = actual,
            }
        }
        None
    }

    fn run(&self, vm: &mut Vm<'_>) -> Result<Wire, String> {
        self.run_into(vm, None)
    }

    fn run_into(&self, vm: &mut Vm<'_>, direct: Option<&[super::vm::Cell]>) -> Result<Wire, String> {
        let captures = self
            .captures
            .iter()
            .map(|value| value.duplicate().value())
            .collect::<Vec<_>>();
        while !cancelled(vm.cancellation.as_deref()) {
            let Some(range) = self.range() else {
                break;
            };
            let mut start = range.start - self.first;
            let mut results = Vec::new();
            for index in range {
                if cancelled(vm.cancellation.as_deref()) {
                    break;
                }
                let mut args = Vec::with_capacity(captures.len() + 1);
                args.push(Value::U(index as u64));
                args.extend(
                    captures
                        .iter()
                        .zip(&self.types)
                        .map(|(value, ty)| vm.copy_value(value, ty)),
                );
                let result = vm.call(&self.name, args)?;
                if let Some(out) = direct {
                    *out[index - self.first].borrow_mut() = result;
                } else if !matches!(self.output, ParallelOutput::Discard) {
                    results.push(Wire::take(result)?);
                    if let ParallelOutput::Stream(tx) = &self.output {
                        if results.len() == 128 {
                            tx.send((start, std::mem::take(&mut results)))
                                .map_err(|_| "parallel result receiver closed")?;
                            start += 128;
                        }
                    }
                }
            }
            match &self.output {
                ParallelOutput::Collect(output) => {
                    let mut output = output.lock().unwrap();
                    for (slot, value) in output[start..].iter_mut().zip(results) {
                        *slot = Some(value);
                    }
                }
                ParallelOutput::Stream(tx) if !results.is_empty() => tx.send((start, results))
                    .map_err(|_| "parallel result receiver closed")?,
                _ => {}
            }
        }
        Ok(Wire::Unit)
    }
}

pub(super) fn parallel(
    vm: &mut Vm<'_>,
    executor: &Executor,
    name: &str,
    bounds: [usize; 3],
    values: Vec<Value>,
    map: bool,
    destination: Option<Value>,
) -> Result<Value, String> {
    let [first, end, grain] = bounds;
    if grain == 0 {
        return Err("parallel grain must be positive".into());
    }
    let len = end.saturating_sub(first);
    let into = if let Some(Value::Ref(cell)) = destination {
        let Value::Seq(data) = cell.borrow().clone() else {
            return Err("parallel_map_into expects a buffer".into());
        };
        if len > data.borrow().len() {
            return Err("parallel_map_into destination too short".into());
        }
        Some(data)
    } else {
        None
    };
    if len == 0 {
        return Ok(if map {
            Wire::Seq(Vec::new()).value()
        } else {
            Value::Unit
        });
    }
    if cancelled(vm.cancellation.as_deref()) {
        return Err("parallel operation cancelled".into());
    }
    if (map || into.is_some()) && len as u64 > vm.limit {
        return Err("parallel map exceeds interpreter work budget".into());
    }
    let count = (1 + (len - 1) / grain).min(executor.pool.workers);
    let collected = if map {
        let mut values = Vec::new();
        values
            .try_reserve_exact(len)
            .map_err(|_| "parallel result allocation failed")?;
        values.resize_with(len, || None);
        Some(Arc::new(Mutex::new(values)))
    } else {
        None
    };
    // VM cells are local to their owner. A bounded channel transports only
    // short result runs. A deterministic or reentrant caller has to drive
    // the pool itself and cannot block waiting for its own producer.
    let local = executor.pool.deterministic || CURRENT_POOL.with(|current| {
        current.borrow().as_ref().is_some_and(|pool| Weak::ptr_eq(pool, &Arc::downgrade(&executor.pool)))
    });
    let mut receiver = None;
    let output = if let Some(rows) = &collected {
        ParallelOutput::Collect(rows.clone())
    } else if into.is_some() && !local {
        let (tx, rx) = std::sync::mpsc::sync_channel(count);
        receiver = Some(rx);
        ParallelOutput::Stream(tx)
    } else {
        ParallelOutput::Discard
    };
    let f = vm.plan.function(vm.mir, name)
        .ok_or("unknown parallel callback")?;
    let captures = values
        .into_iter()
        .map(Wire::take)
        .collect::<Result<_, _>>()?;
    let group = Arc::new(Parallel {
        program: vm.share(),
        name: name.into(),
        captures,
        types: f.params.iter().skip(1).map(|(_, t)| t.clone()).collect(),
        first,
        end,
        grain,
        next: std::sync::atomic::AtomicUsize::new(first),
        output,
        cancel: Arc::new(Cancellation::new(vm.cancellation.clone())),
    });
    let output = vm.task_output.get_or_insert_with(Default::default).clone();
    if let Some(data) = into.as_ref().filter(|_| local) {
        let mut worker = Vm::from_shared(&group.program).with_step_limit(vm.limit);
        worker.deterministic = executor.pool.deterministic;
        worker.task_pool = Some(executor.pool.clone());
        worker.task_output = Some(output.clone());
        worker.cancellation = Some(group.cancel.clone());
        let result = group.run_into(&mut worker, Some(&data.borrow()));
        output.lock().unwrap().extend(worker.output);
        vm.flush_tasks();
        result.map_err(|_| "parallel callback failed")?;
        if group.cancel.requested() {
            return Err("parallel operation cancelled".into());
        }
        return Ok(Value::Unit);
    }
    let lanes = executor
        .pool
        .submit_range(group, count, vm.limit, output)?;
    let mut received = 0;
    if let (Some(data), Some(receiver)) = (&into, receiver) {
        let rows = data.borrow();
        for (start, batch) in receiver {
            received += batch.len();
            for (cell, value) in rows[start..].iter().zip(batch) {
                *cell.borrow_mut() = value.value();
            }
        }
    }
    let mut status = 2;
    for lane in lanes {
        status = status.max(lane.wait(u32::MAX));
    }
    vm.flush_tasks();
    match status {
        4 => return Err("parallel callback failed".into()),
        3 => return Err("parallel operation cancelled".into()),
        _ => {}
    }
    if cancelled(vm.cancellation.as_deref()) {
        return Err("parallel operation cancelled".into());
    }
    if into.is_some() && received != len {
        return Err("incomplete parallel result".into());
    }
    let Some(output) = collected else {
        return Ok(Value::Unit);
    };
    let values = std::mem::take(&mut *output.lock().unwrap())
        .into_iter()
        .collect::<Option<Vec<_>>>()
        .ok_or("incomplete parallel result")?;
    Ok(Wire::Seq(values).value())
}

impl Pool {
    fn submit_range(
        self: &Arc<Self>,
        group: Arc<Parallel>,
        count: usize,
        limit: u64,
        output: Arc<Mutex<Vec<String>>>,
    ) -> Result<Vec<Arc<Task>>, String> {
        let mut queue = self.queue.lock().unwrap();
        let available = self
            .capacity
            .saturating_sub(queue.jobs.len() + queue.polling);
        if queue.closing || available == 0 {
            return Err("executor queue full or closed".into());
        }
        let count = count.min(available);
        let mut lanes = Vec::with_capacity(count);
        queue.tasks.retain(|t| t.strong_count() > 0);
        for _ in 0..count {
            let state = Arc::new(TaskState::new(Some(group.cancel.clone())));
            queue.tasks.push(Arc::downgrade(&state));
            queue.jobs.push_back(Job {
                state: state.clone(),
                work: Work::Parallel(group.clone()),
                limit,
                polls: 0,
                output: output.clone(),
                ready_at: Some(Instant::now()),
                wake: None,
            });
            lanes.push(Arc::new(Task {
                state,
                pool: Arc::downgrade(self),
            }));
        }
        self.wake.notify_all();
        Ok(lanes)
    }
}
