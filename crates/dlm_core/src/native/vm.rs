//! Independent reference execution for the checked native core. Foreign ABI
//! addresses are deliberately not synthesized by the interpreter.
use super::*;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

#[cfg_attr(unix, link(name = "m"))]
unsafe extern "C" {
    fn ldexp(value: f64, exponent: i32) -> f64;
    fn ldexpf(value: f32, exponent: i32) -> f32;
}

pub(super) type Cell = Rc<RefCell<Value>>;
pub struct WindowObject {
    table: Rc<RefCell<crate::window::WindowTable>>,
    id: u128,
}
impl std::fmt::Debug for WindowObject {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("Window").field(&self.id).finish()
    }
}
impl Drop for WindowObject {
    fn drop(&mut self) {
        let _ = self.table.borrow_mut().close(self.id);
    }
}

pub struct ResourceObject {
    value: RefCell<Option<Cell>>,
    ty: Ty,
    finalizer: String,
    program: Arc<SharedProgram>,
    errors: Rc<RefCell<Vec<String>>>,
}
impl std::fmt::Debug for ResourceObject {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Resource")
            .field("finalizer", &self.finalizer)
            .field("active", &self.value.borrow().is_some())
            .finish()
    }
}
impl Drop for ResourceObject {
    fn drop(&mut self) {
        if let Some(payload) = self.value.get_mut().take() {
            let mut vm = Vm::from_shared(&self.program).with_step_limit(1_000_000);
            if let Err(error) = vm.call(&self.finalizer, vec![Value::Ref(payload.clone())]) {
                self.errors.borrow_mut().push(error);
            }
            dispose_cell(&payload, &self.ty, &self.program.mir);
        }
    }
}
pub(super) fn dispose_cell(p: &Cell, t: &Ty, m: &Mir) {
    if !check::owned(t, &m.unit.records) {
        return;
    }
    let value = p.replace(Value::Null);
    match (value, t) {
        (Value::Record(fields), Ty::Record(name)) => {
            let r = m.unit.records.iter().find(|r| r.name == *name).unwrap();
            for (n, t) in r.fields.iter().rev() {
                if let Some(p) = fields.get(n) {
                    dispose_cell(p, t, m);
                }
            }
        }
        (Value::Seq(values), Ty::Buffer(t) | Ty::Array(t, _)) => {
            for p in values.borrow().iter() {
                dispose_cell(p, t, m);
            }
        }
        (Value::Ref(p), Ty::Boxed(t)) | (Value::Bound(p, _), Ty::ThreadBound(t)) => {
            dispose_cell(&p, t, m)
        }
        _ => {}
    }
}
#[derive(Clone, Debug)]
pub enum Value {
    U(u64),
    I(i64),
    F(f64),
    F32(u32),
    Bool(bool),
    Unit,
    Text(String),
    Seq(Rc<RefCell<Vec<Cell>>>),
    Record(BTreeMap<String, Cell>),
    Ref(Cell),
    Slice(Rc<RefCell<Vec<Cell>>>, usize, usize),
    Null,
    Function(String),
    Window(Rc<WindowObject>),
    Bound(Cell, std::thread::ThreadId),
    Resource(Rc<ResourceObject>),
    Atomic(super::atomic_vm::AtomicValue),
    Executor(std::sync::Arc<super::concurrent::Executor>),
    Task(std::sync::Arc<super::concurrent::Task>),
    Future(std::sync::Arc<super::async_vm::Future>),
    Shared(std::sync::Arc<super::concurrent::Shared>),
    Endpoint(std::sync::Arc<super::concurrent::Endpoint>),
}
fn cell(v: Value) -> Cell {
    Rc::new(RefCell::new(v))
}
impl Value {
    pub fn unsigned(&self) -> Result<u64, String> {
        match self {
            Self::U(n) => Ok(*n),
            Self::I(n) if *n >= 0 => Ok(*n as u64),
            _ => Err("expected unsigned scalar".into()),
        }
    }
    fn bool(&self) -> Result<bool, String> {
        if let Self::Bool(b) = self {
            Ok(*b)
        } else {
            Err("expected Bool".into())
        }
    }
    fn storage_len(&self) -> Result<Value, String> {
        let length = |v: &Value| match v {
            Value::Seq(data) => Ok(data.borrow().len()),
            Value::Slice(_, _, count) => Ok(*count),
            Value::Text(text) => Ok(text.len()),
            _ => Err("not dense storage".to_owned()),
        };
        let n = match self {
            Value::Ref(c) => length(&c.borrow())?,
            v => length(v)?,
        };
        Ok(Value::U(n as u64))
    }
    fn number(&self) -> Result<f64, String> {
        match self {
            Self::U(n) => Ok(*n as f64),
            Self::I(n) => Ok(*n as f64),
            Self::F(n) => Ok(*n),
            Self::F32(n) => Ok(f32::from_bits(*n) as f64),
            _ => Err("expected numeric value".into()),
        }
    }
    fn text(&self) -> String {
        match self {
            Self::U(n) => n.to_string(),
            Self::I(n) => n.to_string(),
            Self::F(n) => float_text(*n),
            Self::F32(n) => Value::F(f32::from_bits(*n) as f64).text(),
            Self::Bool(b) => b.to_string(),
            Self::Text(s) => s.clone(),
            _ => "unit".into(),
        }
    }
}
pub(crate) struct SharedProgram {
    pub(crate) mir: Mir,
    pub(super) plan: Arc<ExecutionPlan>,
}
impl SharedProgram {
    pub(crate) fn checked(program: &Program) -> Result<Arc<Self>, Diagnostic> {
        let (mir, plan) = check::check_prepared(collect(program))
            .map_err(|d| d.into_iter().next().unwrap())?;
        Ok(Arc::new(Self { mir, plan: Arc::new(plan) }))
    }
}

pub struct Vm<'a> {
    pub(super) mir: &'a Mir,
    pub(super) plan: Arc<ExecutionPlan>,
    shared: Option<Arc<SharedProgram>>,
    pub(super) ordinary: Option<Box<crate::runtime::Runtime>>,
    pub(super) failure: Option<Arc<Diagnostic>>,
    cleanup_errors: Rc<RefCell<Vec<String>>>,
    pub output: Vec<String>,
    pub(super) steps: u64,
    pub(super) limit: u64,
    depth: usize,
    windows: Rc<RefCell<crate::window::WindowTable>>,
    pub(super) task_output: Option<std::sync::Arc<std::sync::Mutex<Vec<String>>>>,
    pub(super) deterministic: bool,
    pub(super) task_pool: Option<std::sync::Arc<super::concurrent::Pool>>,
    pub(super) cancellation: Option<std::sync::Arc<super::concurrent::Cancellation>>,
}
impl<'a> Vm<'a> {
    pub fn new(mir: &'a Mir) -> Self {
        Self::with_plan(mir, Arc::new(ExecutionPlan::new(mir)), None)
    }

    pub(crate) fn from_shared(program: &'a Arc<SharedProgram>) -> Self {
        Self::with_plan(&program.mir, program.plan.clone(), Some(program.clone()))
    }

    pub(super) fn share(&mut self) -> Arc<SharedProgram> {
        self.shared.get_or_insert_with(|| Arc::new(SharedProgram {
            mir: self.mir.clone(),
            plan: self.plan.clone(),
        })).clone()
    }

    fn with_plan(mir: &'a Mir, plan: Arc<ExecutionPlan>, shared: Option<Arc<SharedProgram>>) -> Self {
        Self {
            mir,
            plan,
            shared,
            ordinary: None,
            failure: None,
            cleanup_errors: Rc::new(RefCell::new(Vec::new())),
            output: vec![],
            steps: 0,
            limit: 100_000_000,
            depth: 0,
            cancellation: None,
            task_pool: None,
            deterministic: false,
            task_output: Default::default(),
            windows: Rc::new(RefCell::new(Default::default())),
        }
    }
    pub fn with_deterministic_scheduler(mut self) -> Self {self.deterministic=true;self}
    pub fn with_step_limit(mut self, n: u64) -> Self {
        self.limit = n;
        self
    }
    pub(super) fn flush_tasks(&mut self) {
        if self.cancellation.is_none() {if let Some(output)=&self.task_output {self.output.extend(std::mem::take(&mut *output.lock().unwrap()));}}
    }
    pub(super) fn step(&mut self) -> Result<(), String> {
        self.flush_tasks();
        if let Some(error) = self.cleanup_errors.borrow_mut().pop() {
            return Err(error);
        }
        self.steps += 1;
        if self.steps > self.limit {
            Err("interpreter work budget exceeded".into())
        } else {
            Ok(())
        }
    }
    pub fn zero(&self, t: &Ty) -> Value {
        match t {
            Ty::Scalar(Scalar::F32) => Value::F32(0),
            Ty::Scalar(s) if s.float() => Value::F(0.0),
            Ty::Scalar(s) if s.signed() => Value::I(0),
            Ty::Scalar(_) => Value::U(0),
            Ty::Bool => Value::Bool(false),
            Ty::Unit => Value::Unit,
            Ty::Str => Value::Text(String::new()),
            Ty::Array(t, n) => Value::Seq(Rc::new(RefCell::new(
                (0..*n).map(|_| cell(self.zero(t))).collect(),
            ))),
            Ty::Buffer(_) => Value::Seq(Rc::new(RefCell::new(vec![]))),
            Ty::Split(t) => Value::Record(
                [
                    ("left".into(), cell(self.zero(&Ty::Slice(t.clone(), true)))),
                    ("right".into(), cell(self.zero(&Ty::Slice(t.clone(), true)))),
                ]
                .into_iter()
                .collect(),
            ),
            Ty::Slice(..) | Ty::ForeignBuffer(_) => {
                Value::Slice(Rc::new(RefCell::new(vec![])), 0, 0)
            }
            Ty::Record(n) => Value::Record(
                self.plan.record(self.mir, n)
                    .unwrap()
                    .fields
                    .iter()
                    .map(|(n, t)| (n.clone(), cell(self.zero(t))))
                    .collect(),
            ),
            Ty::Simd16(_, n) => simd_seq(vec![Value::U(0); *n]),
            Ty::Mask(n) => simd_seq(vec![Value::Bool(false); *n]),
            Ty::Simd(s, n) => Value::Seq(Rc::new(RefCell::new(
                (0..*n).map(|_| cell(self.zero(&Ty::Scalar(*s)))).collect(),
            ))),
            Ty::Atomic(t) => Value::Atomic(super::atomic_vm::AtomicValue::new(&self.zero(t)).expect("checked atomic type")),
            Ty::ThreadBound(t) => Value::Bound(cell(self.zero(t)), std::thread::current().id()),
            _ => Value::Null,
        }
    }
    pub fn call(&mut self, name: &str, args: Vec<Value>) -> Result<Value, String> {
        let id = self.plan.symbols.function_id(name)
            .ok_or_else(|| format!("unknown native function {name}"))?;
        self.call_function(id, args)
    }
    fn call_function(&mut self, id: usize, args: Vec<Value>) -> Result<Value, String> {
        self.step()?;
        if self.depth >= 1024 {
            return Err("native interpreter call depth exceeded".into());
        }
        let f = &self.mir.unit.functions[id];
        let name = &f.name;
        if f.params.len() != args.len() {
            return Err("native argument arity mismatch".into());
        }
        self.plan.verify().map_err(|d| d.message)?;
        if f.async_ {
            return Ok(Value::Future(super::async_vm::Future::function(self.share(), id, args)?));
        }
        if f.ordinary.is_some() {
            return super::bridge::call(self, f, args);
        }
        let graph = self.plan.graph_by_id(id).cloned().ok_or_else(|| {
            format!("foreign function {name} requires a native host; use dlm build")
        })?;
        let mut env = async_vm::Locals::arguments(&graph, args);
        self.depth += 1;
        let mut pc = 0;
        let result = async_vm::execute(self, &graph, &mut pc, &mut env, None)
            .and_then(|v| v.ok_or_else(|| "unexpected native suspension".to_string()));
        env.clean(&graph, self.mir);
        self.depth -= 1;
        self.flush_tasks();
        if result.is_ok() {
            if let Some(error) = self.cleanup_errors.borrow_mut().pop() {
                return Err(error);
            }
        }
        if let Err(cause) = &result {
            self.failure.get_or_insert_with(|| {
                let line = graph.nodes.get(pc).map_or(f.line, |node| node.line(f));
                let prefix = if self.cancellation.is_some() { "task failed " } else { "" };
                let message = format!("{prefix}[sync {} {} L{line}] {cause}", f.name, f.source.id);
                Arc::new(Diagnostic::error(DiagnosticKind::RuntimeError, Some(line), message)
                    .in_source(&f.source))
            });
        }
        result
    }
    pub(crate) fn run_diagnostic(&mut self) -> Result<(), Diagnostic> {
        self.run().map_err(|message| {
            self.failure.take().map(|d| (*d).clone()).unwrap_or_else(|| error(1, message))
        })
    }
    pub fn run(&mut self) -> Result<(), String> {
        self.failure = None;
        if self.plan.function(self.mir, "main").is_some() {
            let value=self.call("main", vec![])?;
            let value=if let Value::Future(future)=value {super::concurrent::block_on(self,future)?} else {value};
            if let Value::I(code)=value {
                if code!=0 { return Err(format!("native main returned exit code {code}")); }
            }
        }
        Ok(())
    }
    pub(super) fn copy_value(&self, v: &Value, t: &Ty) -> Value {
        match (v, t) {
            (Value::Record(fields), Ty::Record(n)) => {
                let r = self.plan.record(self.mir, n).unwrap();
                Value::Record(
                    r.fields
                        .iter()
                        .map(|(n, t)| (n.clone(), cell(self.copy_value(&fields[n].borrow(), t))))
                        .collect(),
                )
            }
            (Value::Seq(values), Ty::Array(t, _)) => Value::Seq(Rc::new(RefCell::new(
                values
                    .borrow()
                    .iter()
                    .map(|v| cell(self.copy_value(&v.borrow(), t)))
                    .collect(),
            ))),
            (Value::Seq(values), Ty::Simd(s, _)) => Value::Seq(Rc::new(RefCell::new(
                values
                    .borrow()
                    .iter()
                    .map(|v| cell(self.copy_value(&v.borrow(), &Ty::Scalar(*s))))
                    .collect(),
            ))),
            _ => v.clone(),
        }
    }
    pub(super) fn place(&mut self, e: &Expr, env: &mut async_vm::Locals<'_>) -> Result<Cell, String> {
        match &e.op {
            Op::Name(n) => env
                .local(n)
                .cloned()
                .ok_or_else(|| format!("unknown native local {n}")),
            Op::Field(a, n) => {
                fn field(v: &Value, name: &str) -> Result<Cell, String> {
                    let Value::Record(r) = v else {
                        return Err("field of non-record".into());
                    };
                    r.get(name).cloned().ok_or_else(|| "unknown field".into())
                }
                let project = |v: &Value| match v {
                    Value::Ref(c) => field(&c.borrow(), n),
                    _ => field(v, n),
                };
                if place_exists(a) {
                    project(&self.place(a, env)?.borrow())
                } else {
                    project(&self.expr(a, env)?)
                }
            }
            Op::Index(a, i) | Op::IndexProven(a, i) => {
                let v = if place_exists(a) {
                    self.place(a, env)?.borrow().clone()
                } else {
                    self.expr(a, env)?
                };
                let n = self.expr(i, env)?.unsigned()? as usize;
                let (data, start, len) = self.storage(v)?;
                if n >= len {
                    return Err("index out of bounds".into());
                }
                let c = data.borrow()[start + n].clone();
                Ok(c)
            }
            Op::Unary(op, a) if op == "*" => match self.expr(a, env)? {
                Value::Ref(c) => Ok(c),
                _ => Err("null or foreign pointer in interpreter".into()),
            },
            _ => Err("not a native place".into()),
        }
    }
    fn storage(&self, mut v: Value) -> Result<(Rc<RefCell<Vec<Cell>>>, usize, usize), String> {
        if let Value::Ref(c) = v {
            v = c.borrow().clone();
        }
        match v {
            Value::Seq(v) => {
                let n = v.borrow().len();
                Ok((v, 0, n))
            }
            Value::Slice(v, s, n) => Ok((v, s, n)),
            Value::Text(s) => {
                let v = Rc::new(RefCell::new(
                    s.bytes()
                        .map(|b| cell(Value::U(b as u64)))
                        .collect::<Vec<_>>(),
                ));
                let n = v.borrow().len();
                Ok((v, 0, n))
            }
            _ => Err("not dense storage".into()),
        }
    }
    pub(super) fn expr(&mut self, e: &Expr, env: &mut async_vm::Locals<'_>) -> Result<Value, String> {
        self.step()?;
        match &e.op {
            Op::Await(_) => unreachable!("await is lowered to a suspension graph"),
            Op::Number(n) => {
                let s = e.ty().scalar().unwrap();
                if s.float() {
                    let x = float_literal(n, s).ok_or("invalid floating literal")?;
                    Ok(if s == Scalar::F32 {
                        Value::F32((x as f32).to_bits())
                    } else {
                        Value::F(x)
                    })
                } else {
                    let n = integer_literal(n).ok_or("invalid machine literal")? as u64;
                    Ok(if s.signed() {
                        Value::I(n as i64)
                    } else {
                        Value::U(n)
                    })
                }
            }
            Op::Bool(b) => Ok(Value::Bool(*b)),
            Op::Text(s) => Ok(Value::Text(s.clone())),
            Op::Name(n) => {
                if let Some(order) = super::atomic_vm::AtomicValue::ordering_literal(n) {
                    return Ok(Value::U(order));
                }
                Ok(self.copy_value(&env.local(n).ok_or("unknown local")?.borrow(), e.ty()))
            }
            Op::Borrow(a, _) => Ok(Value::Ref(self.place(a, env)?)),
            Op::Move(a) => {
                if !check::affine(a.ty(), &self.mir.unit.records) {
                    return self.expr(a, env);
                }
                let c = self.place(a, env)?;
                // A moved local cannot be read before reassignment. Only a
                // projection must leave a replacement in its enclosing object.
                let replacement = if matches!(a.op, Op::Name(_)) {
                    Value::Null
                } else {
                    self.zero(a.ty())
                };
                Ok(c.replace(replacement))
            }
            Op::Field(..) | Op::Index(..) | Op::IndexProven(..) => {
                let p = self.place(e, env)?;
                let value = self.copy_value(&p.borrow(), e.ty());
                Ok(value)
            }
            Op::Unary(op, a) => {
                if op == "*" {
                    let p = self.place(e, env)?;
                    let value = self.copy_value(&p.borrow(), e.ty());
                    return Ok(value);
                }
                let v = self.expr(a, env)?;
                match op.as_str() {
                    "!" => Ok(Value::Bool(!v.bool()?)),
                    "-" => {
                        if let Value::F(x) = v {
                            return Ok(Value::F(-x));
                        }
                        if let Value::F32(x) = v {
                            return Ok(Value::F32(x ^ 0x80000000));
                        }
                        let s = e.ty().scalar().unwrap();
                        if let Op::Number(n) = &a.op {
                            if integer_literal(n) == Some(1u128 << (s.bits() - 1)) {
                                return Ok(Value::I(if s.bits() == 64 {
                                    i64::MIN
                                } else {
                                    -(1i64 << (s.bits() - 1))
                                }));
                            }
                        }
                        let Value::I(x) = v else {
                            return Err("invalid negation".into());
                        };
                        checked_int(-(x as i128), s, "checked")
                    }
                    "~" => {
                        let s = e.ty().scalar().unwrap();
                        Ok(from_bits(!bits(&v)?, s))
                    }
                    _ => Err("unknown unary operation".into()),
                }
            }
            Op::Binary(op, a, b) => {
                let av = self.expr(a, env)?;
                if op == "&&" && !av.bool()? {
                    return Ok(Value::Bool(false));
                }
                if op == "||" && av.bool()? {
                    return Ok(Value::Bool(true));
                }
                let bv = self.expr(b, env)?;
                binary(op, av, bv, a.ty().scalar(), "checked")
            }
            Op::Simd(op, types, args) => {
                let values = args.iter().map(|a| self.expr(a, env)).collect::<Result<Vec<_>, _>>()?;
                self.simd(*op, types, args, values, e.ty())
            }
            Op::Call(n, types, args) => {
                let target = self.plan.symbols.resolve(n, args);
                if target == Target::Intrinsic && n == "len" && place_exists(&args[0]) {
                    // Inspect the place once without copying a fixed array or
                    // materializing a cell for each byte of a UTF-8 string.
                    self.step()?;
                    return self.place(&args[0], env)?.borrow().storage_len();
                }
                if target == Target::Trusted {
                    let target = self.expr(&args[1], env)?;
                    let Value::Function(name) = target else {
                        return Err("foreign callback address requires a native host".into());
                    };
                    let mut values = Vec::new();
                    for a in &args[2..] {
                        values.push(self.expr(a, env)?);
                    }
                    return self.call(&name, values);
                }
                if target == Target::Lock {
                    let Value::Ref(handle)=self.expr(&args[0],env)? else {unreachable!()};let Value::Shared(shared)=handle.borrow().clone() else{unreachable!()};
                    let Op::Name(name)=&args[1].op else{unreachable!()};let mut values=Vec::new();for arg in &args[2..]{values.push(self.expr(arg,env)?);}
                    return shared.call(self,name,values,n!="rw_read");
                }
                if target == Target::Parallel {
                    let Value::Ref(pool) = self.expr(&args[0], env)? else { unreachable!() };
                    let Value::Executor(pool) = pool.borrow().clone() else { return Err("closed executor".into()) };
                    let mut bounds = [0; 3];
                    let scatter = n == "parallel_scatter_into";
                    let offsets = if scatter || n == "parallel_for_dag" {
                        Some(self.expr(&args[1], env)?)
                    } else {
                        None
                    };
                    let edges = if n == "parallel_for_dag" { Some(self.expr(&args[2], env)?) } else { None };
                    let skip = usize::from(offsets.is_some()) + usize::from(edges.is_some());
                    for (dst, arg) in bounds.iter_mut().zip(&args[1..4]).skip(skip) {
                        *dst = usize::try_from(self.expr(arg, env)?.unsigned()?)
                            .map_err(|_| "parallel range exceeds host address width")?;
                    }
                    let Op::Name(name) = &args[4].op else { unreachable!() };
                    let into = n == "parallel_map_into" || scatter;
                    let destination = if into { Some(self.expr(&args[5], env)?) } else { None };
                    let mut captures = Vec::new();
                    for arg in &args[5 + usize::from(into)..] { captures.push(self.expr(arg, env)?); }
                    use super::concurrent::{parallel, parallel_dag, ParallelLayout};
                    let layout = match (offsets, edges) {
                        (Some(rows), Some(edges)) => return parallel_dag(self, &pool, name, [rows, edges], bounds[2], captures),
                        (Some(rows), None) => ParallelLayout::Scatter(rows),
                        _ => ParallelLayout::Linear,
                    };
                    return parallel(self, &pool, name, bounds, captures, n == "parallel_map", destination, layout);
                }
                if target == Target::Blocking {
                    let Op::Name(name)=&args[0].op else{unreachable!()};let mut values=Vec::new();for arg in &args[1..]{values.push(super::concurrent::Wire::take(self.expr(arg,env)?)?);}
                    let pool=self.task_pool.as_ref().ok_or("blocking task requires an async scope")?.clone();
                    return Ok(Value::Task(pool.spawn_blocking(self.share(),name.clone(),values,self.limit,self.task_output.get_or_insert_with(Default::default).clone())?));
                }
                if matches!(target, Target::Spawn | Target::SpawnFuture) {
                    let Value::Ref(pool)=self.expr(&args[0],env)? else {unreachable!()};
                    let Value::Executor(pool)=pool.borrow().clone() else {return Err("closed executor".into())};
                    if target == Target::SpawnFuture {
                        let Value::Future(future)=self.expr(&args[1],env)? else {unreachable!()};
                        return Ok(Value::Task(pool.pool.spawn_future(future,self.limit,self.task_output.get_or_insert_with(Default::default).clone())));
                    }
                    let Op::Name(name)=&args[1].op else {unreachable!()};
                    let mut values=Vec::new();
                    for arg in &args[2..] { values.push(super::concurrent::Wire::take(self.expr(arg,env)?)?); }
                    return Ok(Value::Task(pool.spawn(self.share(),name.clone(),values,self.limit,self.task_output.get_or_insert_with(Default::default).clone())));
                }
                if target == Target::FnPtr {
                    let Op::Name(n) = &args[0].op else {
                        unreachable!()
                    };
                    return Ok(Value::Function(n.clone()));
                }
                let mut values = Vec::new();
                for a in args {
                    values.push(self.expr(a, env)?);
                }
                match target {
                    Target::Function(id) => self.call_function(id, values),
                    Target::Record(id) => Ok(Value::Record(
                        self.mir.unit.records[id].fields.iter().zip(values)
                            .map(|((n, _), v)| (n.clone(), cell(v))).collect(),
                    )),
                    _ => self.intrinsic(n, types, values, e.ty(), args),
                }
            }
            Op::Invoke(f, args) => {
                let Value::Function(n) = self.expr(f, env)? else {
                    return Err("invalid function pointer".into());
                };
                let mut values = vec![];
                for a in args {
                    values.push(self.expr(a, env)?);
                }
                self.call(&n, values)
            }
        }
    }
    fn intrinsic(
        &mut self,
        n: &str,
        types: &[Ty],
        v: Vec<Value>,
        ret: &Ty,
        args: &[Expr],
    ) -> Result<Value, String> {
        if n == "cast_exact" {
            return cast_exact(&v[0], args[0].ty().scalar().unwrap(), ret.scalar().unwrap());
        }
        if n == "cast" || Scalar::parse(n).is_some() {
            return cast(&v[0], ret.scalar().unwrap());
        }
        if let Some(result)=super::concurrent::intrinsic(self,n,&v,ret) { return result; }
        let layout = |t: &Ty| {
            if let Ty::Record(name) = t {
                let record = &self.mir.layouts[name];
                return Ok((record.size, record.align));
            }
            check::layout_ty(t, &self.mir.unit.records, &mut BTreeMap::new(), &mut BTreeSet::new())
        };
        match n {
            "db_native_pool" | "db_native_pool_clone" | "db_native_pool_handle" => Err("SQL provider requires native execution; use dlm build".into()),
            "size_of" | "align_of" => {
                let (size, align) = layout(&types[0])?;
                Ok(Value::U(if n == "size_of" { size } else { align } as u64))
            }
            "abi_fingerprint" => Ok(Value::Text(self.mir.layout_contract(&types[0])?.fingerprint.to_string())),
            "abi_version" => {
                let Ty::Record(name) = &types[0] else {
                    unreachable!()
                };
                Ok(Value::U(self.mir.layouts[name].version as u64))
            }
            "resource" => {
                let Ty::Resource(ty, finalizer) = ret else {
                    unreachable!()
                };
                Ok(Value::Resource(Rc::new(ResourceObject {
                    value: RefCell::new(Some(cell(v.into_iter().next().unwrap()))),
                    ty: (**ty).clone(),
                    finalizer: finalizer.clone(),
                    program: self.share(),
                    errors: self.cleanup_errors.clone(),
                })))
            }
            "resource_get" | "resource_get_mut" => {
                let Value::Ref(p) = &v[0] else { unreachable!() };
                let guard = p.borrow();
                let Value::Resource(r) = &*guard else {
                    unreachable!()
                };
                let payload = r.value.borrow().as_ref().ok_or("closed resource")?.clone();
                Ok(Value::Ref(payload))
            }
            "resource_close" => {
                drop(v);
                Ok(Value::Unit)
            }
            "resource_into_inner" => {
                let Value::Resource(r) = v.into_iter().next().unwrap() else {
                    unreachable!()
                };
                let p = r.value.borrow_mut().take().ok_or("closed resource")?;
                let value = p.replace(Value::Null);
                Ok(value)
            }
            "thread_bind" => Ok(Value::Bound(
                cell(v[0].clone()),
                std::thread::current().id(),
            )),
            "thread_get" | "thread_get_mut" => {
                let Value::Ref(c) = &v[0] else { unreachable!() };
                let Value::Bound(c, owner) = c.borrow().clone() else {
                    unreachable!()
                };
                if owner != std::thread::current().id() {
                    return Err("resource belongs to another thread".into());
                }
                Ok(Value::Ref(c))
            }
            "window_open" | "window_child" | "window_attach" => {
                let title = |i: usize| {
                    if let Value::Text(s) = &v[i] {
                        s.as_str()
                    } else {
                        ""
                    }
                };
                let id = match n {
                    "window_open" => self.windows.borrow_mut().open(
                        title(0),
                        v[1].unsigned()? as u128,
                        v[2].unsigned()? as u128,
                    ),
                    "window_child" => self.windows.borrow_mut().child(
                        v[0].unsigned()? as u128,
                        title(1),
                        v[2].unsigned()? as u128,
                        v[3].unsigned()? as u128,
                    ),
                    _ => self.windows.borrow_mut().attach(
                        v[0].unsigned()? as u128,
                        v[1].unsigned()? as u128,
                        v[2].unsigned()? as u128,
                    ),
                }?;
                Ok(Value::Window(Rc::new(WindowObject {
                    table: self.windows.clone(),
                    id,
                })))
            }
            "window_surface" => Err("window_surface requires compiled native execution".into()),
            "window_resize" | "window_focus" | "window_dpi" | "window_poll" | "window_gpu"
            | "window_scene" | "window_pixels" | "window_input" | "window_handle" | "window_read" | "window_key_events" => {
                let Value::Ref(c) = &v[0] else { unreachable!() };
                let Value::Window(w) = c.borrow().clone() else {
                    unreachable!()
                };
                let id = w.id;
                match n {
                    "window_resize" => {
                        self.windows.borrow_mut().resize(
                            id,
                            v[1].unsigned()? as u128,
                            v[2].unsigned()? as u128,
                        )?;
                        Ok(Value::Unit)
                    }
                    "window_focus" => {
                        self.windows.borrow_mut().focus(id)?;
                        Ok(Value::Unit)
                    }
                    "window_key_events" => {
                        self.windows.borrow_mut().key_events(id)?;
                        Ok(Value::Unit)
                    }
                    "window_input" => {
                        self.windows.borrow_mut().input(
                            id,
                            [
                                v[1].unsigned()? as u128,
                                v[2].unsigned()? as u128,
                                v[3].unsigned()? as u128,
                                v[4].unsigned()? as u128,
                            ],
                        )?;
                        Ok(Value::Unit)
                    }
                    "window_handle" => {
                        Ok(Value::U(self.windows.borrow_mut().native_handle(id)? as u64))
                    }
                    "window_read" => {
                        let image = self.windows.borrow_mut().read(id)?;
                        Ok(Value::Seq(Rc::new(RefCell::new(
                            image
                                .into_iter()
                                .map(|n| cell(Value::U(n as u64)))
                                .collect(),
                        ))))
                    }
                    "window_dpi" => Ok(Value::F(self.windows.borrow_mut().dpi(id)?)),
                    "window_poll" => {
                        let e = self
                            .windows
                            .borrow_mut()
                            .poll(id, v[1].unsigned()? as u128)?;
                        Ok(Value::Seq(Rc::new(RefCell::new(
                            e.iter().map(|n| cell(Value::U(*n as u64))).collect(),
                        ))))
                    }
                    "window_gpu" => {
                        self.windows.borrow_mut().gpu(id)?;
                        Ok(Value::Unit)
                    }
                    "window_pixels" => {
                        let (data, start, len) = self.storage(v[1].clone())?;
                        let (w,h) = (v[2].unsigned()? as usize, v[3].unsigned()? as usize);
                        if w==0 || h==0 || w>16384 || h>16384 || w.checked_mul(h)!=Some(len)
                            || self.windows.borrow_mut().is_gpu(id)? {
                            return Err("invalid software window pixel buffer".into());
                        }
                        let mut pixels=Vec::with_capacity(len+2);
                        pixels.extend([w as u128,h as u128]);
                        for item in &data.borrow()[start..start+len] {
                            pixels.push((u128::from(item.borrow().unsigned()? & 0x00ff_ffff)<<8)|255);
                        }
                        self.windows.borrow_mut().present(id,&pixels)?;
                        Ok(Value::Unit)
                    }
                    _ => {
                        let (data, start, len) = self.storage(v[1].clone())?;
                        let scene = data.borrow()[start..start + len]
                            .iter()
                            .map(|c| c.borrow().unsigned().map(u128::from))
                            .collect::<Result<Vec<_>, _>>()?;
                        let (w, h, num, den) = (
                            v[2].unsigned()? as u128,
                            v[3].unsigned()? as u128,
                            v[4].unsigned()? as u128,
                            v[5].unsigned()? as u128,
                        );
                        let fonts = crate::font::FontTable::default();
                        if self.windows.borrow_mut().is_gpu(id)? {
                            let items = crate::vector::gpu_items(&scene, w, h, num, den, &fonts)
                                .ok_or("invalid scene")?;
                            self.windows.borrow_mut().present_gpu(id, items, w, h)?;
                        } else {
                            let img = crate::vector::render(&scene, w, h, num, den)
                                .ok_or("invalid scene")?;
                            self.windows.borrow_mut().present(id, &img)?;
                        }
                        Ok(Value::Unit)
                    }
                }
            }
            "array" => Ok(Value::Seq(Rc::new(RefCell::new(
                v.into_iter().map(cell).collect(),
            )))),
            "push" => {
                let mut values = v.into_iter();
                let Value::Ref(c) = values.next().unwrap() else { unreachable!() };
                let Value::Seq(data) = c.borrow().clone() else {
                    unreachable!()
                };
                data.borrow_mut().push(cell(values.next().unwrap()));
                Ok(Value::Unit)
            }
            "buffer" | "buffer_aligned" => {
                let Ty::Buffer(t) = ret else { unreachable!() };
                if n == "buffer_aligned" {
                    let a = v[1].unsigned()?;
                    let (_, alignment) = layout(t)?;
                    if !a.is_power_of_two() || a < alignment as u64 || a > 1048576 {
                        return Err("invalid buffer alignment".into());
                    }
                }
                let len = v[0].unsigned()? as usize;
                if len > 16_777_216 {
                    return Err("interpreter allocation budget exceeded".into());
                }
                Ok(Value::Seq(Rc::new(RefCell::new(
                    (0..len).map(|_| cell(self.zero(t))).collect(),
                ))))
            }
            "box" => Ok(Value::Ref(cell(v[0].clone()))),
            "zero" | "union_zero" => Ok(self.zero(ret)),
            "len" => v[0].storage_len(),
            "resize" | "buffer_reserve" => {
                let Value::Ref(c) = &v[0] else { unreachable!() };
                let Value::Seq(seq) = c.borrow().clone() else {
                    unreachable!()
                };
                let len = v[1].unsigned()? as usize;
                let Ty::Ref(t, _) = args[0].ty() else {
                    unreachable!()
                };
                let Ty::Buffer(t) = &**t else { unreachable!() };
                let mut values = seq.borrow_mut();
                if n == "buffer_reserve" {
                    if len > values.capacity() {
                        if len > 16_777_216 {
                            return Err("interpreter allocation budget exceeded".into());
                        }
                        let additional = len - values.len();
                        values.try_reserve_exact(additional).map_err(|_| "buffer allocation failed")?;
                    }
                    return Ok(Value::Unit);
                }
                if len > values.len() {
                    if !check::zeroable(t, &self.mir.unit.records) {
                        return Err("element type requires explicit initialization".into());
                    }
                    if len > 16_777_216 {
                        return Err("interpreter allocation budget exceeded".into());
                    }
                    values.resize_with(len, || cell(self.zero(t)));
                } else if len < values.len() {
                    if check::owned(t, &self.mir.unit.records) {
                        for item in &values[len..] {
                            dispose_cell(item, t, self.mir);
                        }
                    }
                    values.truncate(len);
                }
                Ok(Value::Unit)
            }
            "split_at_mut" => {
                let (data, start, len) = self.storage(v[0].clone())?;
                let mid = v[1].unsigned()? as usize;
                if mid > len {
                    return Err("range out of bounds".into());
                }
                Ok(Value::Record(
                    [
                        ("left".into(), cell(Value::Slice(data.clone(), start, mid))),
                        (
                            "right".into(),
                            cell(Value::Slice(data, start + mid, len - mid)),
                        ),
                    ]
                    .into_iter()
                    .collect(),
                ))
            }
            "slice" | "mut_slice" => {
                let (data, start, len) = self.storage(v[0].clone())?;
                let off = v[1].unsigned()? as usize;
                let n = v[2].unsigned()? as usize;
                if off > len || n > len - off {
                    return Err("range out of bounds".into());
                }
                Ok(Value::Slice(data, start + off, n))
            }
            "borrowed_ptr" | "as_raw" | "data" | "nonnull" | "into_raw" | "from_raw" | "handle"
            | "handle_ptr" => {
                if matches!(v[0], Value::Null) && ["nonnull", "from_raw"].contains(&n) {
                    return Err("null pointer".into());
                }
                Ok(v[0].clone())
            }
            "null" => Ok(Value::Null),
            "address" | "ptr_offset" | "foreign" => {
                Err("foreign addresses require a native host; use dlm build".into())
            }
            "atomic" => Ok(Value::Atomic(super::atomic_vm::AtomicValue::new(&v[0])?)),
            "atomic_load" | "atomic_store" | "atomic_exchange" | "atomic_compare_exchange" | "atomic_is_lock_free" => {
                let Value::Ref(cell) = &v[0] else { unreachable!() };
                let Value::Atomic(atomic) = cell.borrow().clone() else { unreachable!() };
                atomic.call(n, &v[1..])
            }
            "dsp_sum_f64" | "dsp_dot_f64" | "dsp_fir_symmetric_f64" | "dsp_sum_f32" | "dsp_dot_f32" | "dsp_fir_symmetric_f32" => {
                let sum = n.starts_with("dsp_sum_");
                let fir = n.starts_with("dsp_fir_");
                let count = v[if sum { 2 } else { 4 }].unsigned()? as usize;
                let (a, ast, al) = self.storage(v[0].clone())?;
                let ao = v[1].unsigned()? as usize;
                let an = if fir { count.checked_add(1).ok_or("range out of bounds")? } else { count };
                if ao > al || an > al - ao { return Err("range out of bounds".into()); }
                let (b, bst, bo) = if sum {
                    (a.clone(), ast, ao)
                } else {
                    let (b, bst, bl) = self.storage(v[2].clone())?;
                    let bo = v[3].unsigned()? as usize;
                    let bn = if fir { count.checked_mul(2).and_then(|x| x.checked_add(1)).ok_or("range out of bounds")? } else { count };
                    if bo > bl || bn > bl - bo { return Err("range out of bounds".into()); }
                    (b, bst, bo)
                };
                let av = a.borrow();
                let bv = b.borrow();
                if n.ends_with("f32") {
                    let mut lanes = [0.0f32; 4];
                    for i in 0..count {
                        self.step()?;
                        let mut x = av[ast + ao + i].borrow().number()? as f32;
                        if fir {
                            x *= bv[bst + bo + i].borrow().number()? as f32 + bv[bst + bo + 2 * count - i].borrow().number()? as f32;
                        } else if !sum {
                            x *= bv[bst + bo + i].borrow().number()? as f32;
                        }
                        lanes[i & 3] += x;
                    }
                    let mut result = ((lanes[0] + lanes[1]) + lanes[2]) + lanes[3];
                    if fir {
                        let center = av[ast + ao + count].borrow().number()? as f32 * bv[bst + bo + count].borrow().number()? as f32;
                        result = if count == 0 { center } else { result + center };
                    }
                    return Ok(Value::F32(result.to_bits()));
                }
                let mut lanes = [0.0f64; 4];
                for i in 0..count {
                    self.step()?;
                    let mut x = av[ast + ao + i].borrow().number()?;
                    if fir {
                        x *= bv[bst + bo + i].borrow().number()? + bv[bst + bo + 2 * count - i].borrow().number()?;
                    } else if !sum {
                        x *= bv[bst + bo + i].borrow().number()?;
                    }
                    lanes[i & 3] += x;
                }
                let mut result = ((lanes[0] + lanes[1]) + lanes[2]) + lanes[3];
                if fir {
                    let center = av[ast + ao + count].borrow().number()? * bv[bst + bo + count].borrow().number()?;
                    result = if count == 0 { center } else { result + center };
                }
                Ok(Value::F(result))
            }
            "dsp_polyphase_block_f32" | "dsp_polyphase_block_f64" | "dsp_biquad_bank_f32" | "dsp_biquad_bank_f64" => {
                let single = n.ends_with("f32");
                let poly = n.starts_with("dsp_polyphase");
                let flush = v.last().unwrap().bool()?;
                let minimum = if single { f32::MIN_POSITIVE as f64 } else { f64::MIN_POSITIVE };
                let round = |x: f64| {
                    let x = if single { (x as f32) as f64 } else { x };
                    if flush && x.abs() < minimum { 0.0f64.copysign(x) } else { x }
                };
                let value = |x: f64| if single { Value::F32((x as f32).to_bits()) } else { Value::F(x) };
                let number = |x: &Cell| -> Result<f64,String> { Ok(round(x.borrow().number()?)) };
                let checked_mul = |a:usize,b:usize| a.checked_mul(b).ok_or("allocation size overflow");
                let range = |off:usize,count:usize,len:usize| -> Result<(),String> {
                    if off > len || count > len-off { Err("range out of bounds".into()) } else { Ok(()) }
                };
                let disjoint = |a:&Rc<RefCell<Vec<Cell>>>,ao:usize,an:usize,b:&Rc<RefCell<Vec<Cell>>>,bo:usize,bn:usize| -> Result<(),String> {
                    if an!=0 && bn!=0 && Rc::ptr_eq(a,b) && (if ao<=bo { bo-ao<an } else { ao-bo<bn }) {
                        Err("DSP buffers overlap".into())
                    } else { Ok(()) }
                };
                let index = |i:usize| -> Result<usize,String> { usize::try_from(v[i].unsigned()?).map_err(|_| "range out of bounds".into()) };
                let (a,ao,al)=self.storage(v[0].clone())?;
                let (b,bo,bl)=self.storage(v[1].clone())?;
                let (c,co,cl)=self.storage(v[2].clone())?;
                if poly {
                    let (off,phases,taps,pos,step,count)=(index(3)?,index(4)?,index(5)?,index(6)?,index(7)?,index(8)?);
                    if phases==0 || taps==0 || step==0 { return Err("invalid DSP resampling geometry".into()); }
                    range(0,checked_mul(phases,taps)?,bl)?;
                    range(off,count,cl)?;
                    let next=pos.checked_add(count.checked_mul(step).ok_or("DSP position overflow")?).ok_or("DSP position overflow")?;
                    if count==0 { return Ok(Value::U(pos as u64)); }
                    range((next-step)/phases,taps,al)?;
                    disjoint(&c,co+off,count,&a,ao,al)?;
                    disjoint(&c,co+off,count,&b,bo,bl)?;
                    let (a,b,c)=(a.borrow(),b.borrow(),c.borrow());
                    let mut p=pos;
                    for i in 0..count {
                        self.step()?;
                        let first=ao+p/phases;
                        let weights=bo+(p%phases)*taps;
                        let mut lanes=[0.0f64;4];
                        for j in 0..taps {
                            self.step()?;
                            let product=round(number(&b[weights+j])?*number(&a[first+j])?);
                            lanes[j&3]=round(lanes[j&3]+product);
                        }
                        let sum=round(round(round(lanes[0]+lanes[1])+lanes[2])+lanes[3]);
                        *c[co+off+i].borrow_mut()=value(sum);
                        p+=step;
                    }
                    Ok(Value::U(next as u64))
                } else {
                    let (frames,channels,sections)=(index(3)?,index(4)?,index(5)?);
                    if channels==0 { return Err("invalid DSP channel count".into()); }
                    if frames==0 || sections==0 { return Ok(Value::Unit); }
                    let samples=checked_mul(frames,channels)?;
                    let stride=checked_mul(2,channels)?;
                    let states=checked_mul(sections,stride)?;
                    let coeffs=checked_mul(sections,5)?;
                    range(0,samples,al)?;range(0,states,bl)?;range(0,coeffs,cl)?;
                    disjoint(&a,ao,samples,&b,bo,states)?;
                    disjoint(&a,ao,samples,&c,co,coeffs)?;
                    disjoint(&b,bo,states,&c,co,coeffs)?;
                    let (a,b,c)=(a.borrow(),b.borrow(),c.borrow());
                    for s in 0..sections {
                        let j=co+s*5;
                        let (b0,b1,b2,a1,a2)=(number(&c[j])?,number(&c[j+1])?,number(&c[j+2])?,number(&c[j+3])?,number(&c[j+4])?);
                        for ch in 0..channels {
                            let p=bo+s*stride+ch;
                            let (mut z1,mut z2)=(number(&b[p])?,number(&b[p+channels])?);
                            for f in 0..frames {
                                self.step()?;
                                let k=ao+f*channels+ch;
                                let x=number(&a[k])?;
                                let y=round(round(b0*x)+z1);
                                z1=round(round(round(b1*x)-round(a1*y))+z2);
                                z2=round(round(b2*x)-round(a2*y));
                                *a[k].borrow_mut()=value(y);
                            }
                            *b[p].borrow_mut()=value(z1);
                            *b[p+channels].borrow_mut()=value(z2);
                        }
                    }
                    Ok(Value::Unit)
                }
            }
            "dsp_fir_phase_f64" => {
                let (a, ast, al) = self.storage(v[0].clone())?;
                let (b, bst, bl) = self.storage(v[2].clone())?;
                let ao = usize::try_from(v[1].unsigned()?).map_err(|_| "range out of bounds")?;
                let bo = usize::try_from(v[3].unsigned()?).map_err(|_| "range out of bounds")?;
                let length = usize::try_from(v[4].unsigned()?).map_err(|_| "range out of bounds")?;
                let half = length / 2;
                if ao > al || half + length % 2 > al - ao || bo > bl || length > bl - bo {
                    return Err("range out of bounds".into());
                }
                let (a,b) = (a.borrow(),b.borrow());
                let mut lanes = [0.0f64;4];
                for i in 0..half {
                    self.step()?;
                    lanes[i&3] += a[ast+ao+i].borrow().number()? *
                        (b[bst+bo+length-1-i].borrow().number()? + b[bst+bo+i].borrow().number()?);
                }
                let sum = ((lanes[0]+lanes[1])+lanes[2])+lanes[3];
                if length % 2 != 0 {
                    let center = a[ast+ao+half].borrow().number()? * b[bst+bo+half].borrow().number()?;
                    Ok(Value::F(if half == 0 {center} else {sum+center}))
                } else { Ok(Value::F(sum)) }
            }
            "dsp_fma" => {
                let (a, b, c) = (v[0].number()?, v[1].number()?, v[2].number()?);
                if *ret == Ty::Scalar(Scalar::F32) {
                    Ok(Value::F32((a as f32).mul_add(b as f32, c as f32).to_bits()))
                } else {
                    Ok(Value::F(a.mul_add(b, c)))
                }
            }
            "simd_fma" => {
                let Ty::Simd(s, lanes) = ret else { unreachable!() };
                let (a, ao, _) = self.storage(v[0].clone())?;
                let (b, bo, _) = self.storage(v[1].clone())?;
                let (c, co, _) = self.storage(v[2].clone())?;
                let (a,b,c) = (a.borrow(),b.borrow(),c.borrow());
                let mut out = Vec::with_capacity(*lanes);
                for i in 0..*lanes {
                    let x = a[ao+i].borrow().number()?;
                    let y = b[bo+i].borrow().number()?;
                    let z = c[co+i].borrow().number()?;
                    out.push(cell(if *s == Scalar::F32 { Value::F32((x as f32).mul_add(y as f32,z as f32).to_bits()) } else { Value::F(x.mul_add(y,z)) }));
                }
                Ok(Value::Seq(Rc::new(RefCell::new(out))))
            }
            "simd_lut_linear" => {
                let Ty::Simd(s, lanes) = ret else { unreachable!() };
                let (t, start, len) = self.storage(v[0].clone())?;
                let (p, po, _) = self.storage(v[1].clone())?;
                if len == 0 || len > i32::MAX as usize {
                    return Err("invalid SIMD LUT size".into());
                }
                let (t,p) = (t.borrow(),p.borrow());
                let mut coordinates = Vec::with_capacity(*lanes);
                for i in 0..*lanes {
                    let x = p[po+i].borrow().number()?;
                    if !x.is_finite() || x < 0.0 || x > (len-1) as f64 {
                        return Err("LUT coordinate out of bounds".into());
                    }
                    let j = x as usize;
                    coordinates.push((j,x-j as f64));
                }
                let mut out = Vec::with_capacity(*lanes);
                for (j,f) in coordinates {
                    let x = t[start+j].borrow().clone();
                    if f == 0.0 {
                        out.push(cell(x));
                    } else {
                        let y = t[start+j+1].borrow().number()?;
                        let x = x.number()?;
                        out.push(cell(if *s == Scalar::F32 {
                            let (x,y,f) = (x as f32,y as f32,f as f32);
                            Value::F32((x+f*(y-x)).to_bits())
                        } else { Value::F(x+f*(y-x)) }));
                    }
                }
                Ok(Value::Seq(Rc::new(RefCell::new(out))))
            }
            "simd_splat" => {
                let Ty::Simd(_, n) = ret else { unreachable!() };
                Ok(Value::Seq(Rc::new(RefCell::new(
                    (0..*n).map(|_| cell(v[0].clone())).collect(),
                ))))
            }
            "simd_load" | "simd_load_aligned" => {
                let (data, start, len) = self.storage(v[0].clone())?;
                let off = v[1].unsigned()? as usize;
                let (_, n) = ret.simd_storage().unwrap();
                if off > len || n > len - off {
                    return Err("range out of bounds".into());
                }
                {
                    let copied = data.borrow()[start + off..start + off + n]
                        .iter()
                        .map(|v| cell(v.borrow().clone()))
                        .collect();
                    Ok(Value::Seq(Rc::new(RefCell::new(copied))))
                }
            }
            "simd_store" | "simd_store_aligned" => {
                let (data, start, len) = self.storage(v[0].clone())?;
                let off = v[1].unsigned()? as usize;
                let (src, _, n) = self.storage(v[2].clone())?;
                if off > len || n > len - off {
                    return Err("range out of bounds".into());
                }
                for i in 0..n {
                    *data.borrow()[start + off + i].borrow_mut() = src.borrow()[i].borrow().clone();
                }
                Ok(Value::Unit)
            }
            "read_le" | "read_be" | "write_le" | "write_be" => {
                let (data, start, len) = self.storage(v[0].clone())?;
                let off = v[1].unsigned()? as usize;
                let t = if n.starts_with("write") {
                    &types[0]
                } else {
                    ret
                };
                let s = t.scalar().unwrap();
                let size = s.bits() as usize / 8;
                if off > len || size > len - off {
                    return Err("range out of bounds".into());
                }
                let big = n.ends_with("be");
                if n.starts_with("write") {
                    let b = bits(&v[2])?;
                    for i in 0..size {
                        *data.borrow()[start + off + i].borrow_mut() =
                            Value::U((b >> (8 * if big { size - 1 - i } else { i })) & 255);
                    }
                    Ok(Value::Unit)
                } else {
                    let mut b = 0;
                    for i in 0..size {
                        b |= data.borrow()[start + off + i].borrow().unsigned()?
                            << (8 * if big { size - 1 - i } else { i });
                    }
                    Ok(if s.float() {
                        if s == Scalar::F32 {
                            Value::F32(b as u32)
                        } else {
                            Value::F(f64::from_bits(b))
                        }
                    } else {
                        from_bits(b, s)
                    })
                }
            }
            "bits" => Ok(Value::U(if args[0].ty() == &Ty::Scalar(Scalar::F32) {
                if let Value::F32(b) = v[0] {
                    b as u64
                } else {
                    unreachable!()
                }
            } else {
                v[0].number()?.to_bits()
            })),
            "from_bits" => Ok(if ret == &Ty::Scalar(Scalar::F32) {
                Value::F32(v[0].unsigned()? as u32)
            } else {
                Value::F(f64::from_bits(v[0].unsigned()?))
            }),
            "nan" => Ok(if ret == &Ty::Scalar(Scalar::F32) {
                Value::F32(f32::NAN.to_bits())
            } else {
                Value::F(f64::NAN)
            }),
            "infinity" => Ok(if ret == &Ty::Scalar(Scalar::F32) {
                Value::F32(f32::INFINITY.to_bits())
            } else {
                Value::F(f64::INFINITY)
            }),
            "log2" | "atan2" | "fmod" | "ldexp" => {
                // Use the operand precision, including a single rounding for subnormals.
                let exponent = || match &v[1] {
                    Value::I(exponent) => *exponent as i32,
                    _ => unreachable!("checked I32 exponent"),
                };
                match v[0] {
                    Value::F32(bits) => {
                        let x = f32::from_bits(bits);
                        let result = match n {
                            "log2" => x.log2(),
                            "atan2" => x.atan2(v[1].number()? as f32),
                            "fmod" => x % (v[1].number()? as f32),
                            // The platform libm scales and rounds even at the exponent limits.
                            _ => unsafe { ldexpf(x, exponent()) },
                        };
                        Ok(Value::F32(result.to_bits()))
                    }
                    Value::F(x) => Ok(Value::F(match n {
                        "log2" => x.log2(),
                        "atan2" => x.atan2(v[1].number()?),
                        "fmod" => x % v[1].number()?,
                        _ => unsafe { ldexp(x, exponent()) },
                    })),
                    _ => unreachable!("checked floating operand"),
                }
            }
            "sqrt" | "sin" | "cos" | "exp" | "log" | "abs" | "floor" | "ceil" | "trunc"
            | "is_nan" | "is_finite" | "sign_bit" => {
                let x = v[0].number()?;
                if n == "is_nan" {
                    return Ok(Value::Bool(x.is_nan()));
                }
                if n == "is_finite" {
                    return Ok(Value::Bool(x.is_finite()));
                }
                if n == "sign_bit" {
                    return Ok(Value::Bool(x.is_sign_negative()));
                }
                let y = match n {
                    "sqrt" => x.sqrt(),
                    "sin" => x.sin(),
                    "cos" => x.cos(),
                    "exp" => x.exp(),
                    "log" => x.ln(),
                    "abs" => x.abs(),
                    "floor" => x.floor(),
                    "ceil" => x.ceil(),
                    _ => x.trunc(),
                };
                Ok(if ret == &Ty::Scalar(Scalar::F32) {
                    Value::F32((y as f32).to_bits())
                } else {
                    Value::F(y)
                })
            }
            "assert" => {
                if !v[0].bool()? {
                    return Err("assertion failed".into());
                }
                Ok(Value::Unit)
            }
            "print" => {
                self.output.push(v[0].text());
                Ok(Value::Unit)
            }
            "utf8_bytes" => {
                let Value::Text(s) = &v[0] else {
                    unreachable!()
                };
                let n = s.len();
                Ok(Value::Slice(
                    Rc::new(RefCell::new(
                        s.bytes().map(|b| cell(Value::U(b as u64))).collect(),
                    )),
                    0,
                    n,
                ))
            }
            "parse_decimal_f32" | "parse_decimal_f64" => {
                let single = n=="parse_decimal_f32";
                let invalid=if single {Value::F32(f32::NAN.to_bits())} else {Value::F(f64::NAN)};
                let (data, start, len) = self.storage(v[0].clone())?;
                if len == 0 || len > 16 * 1024 * 1024 {
                    return Ok(invalid);
                }
                let mut bytes = Vec::with_capacity(len);
                for c in &data.borrow()[start..start + len] {
                    let b = c.borrow().unsigned()? as u8;
                    if !matches!(b, b'0'..=b'9' | b'+' | b'-' | b'.' | b'e' | b'E') {
                        return Ok(invalid);
                    }
                    bytes.push(b);
                }
                let text=std::str::from_utf8(&bytes).map_err(|e|e.to_string())?;
                Ok(if single {
                    text.parse::<f32>().map(|v|Value::F32(v.to_bits())).unwrap_or(invalid)
                } else { text.parse::<f64>().map(Value::F).unwrap_or(invalid) })
            }
            n if n.starts_with("wrapping_") || n.starts_with("saturating_") => binary(
                match n.split('_').nth(1).unwrap() {
                    "add" => "+",
                    "sub" => "-",
                    _ => "*",
                },
                v[0].clone(),
                v[1].clone(),
                ret.scalar(),
                if n.starts_with("wrapping_") {
                    "wrapping"
                } else {
                    "saturating"
                },
            ),
            _ => Err(format!("unknown native interpreter operation {n}")),
        }
    }
}
fn bits(v: &Value) -> Result<u64, String> {
    match v {
        Value::U(n) => Ok(*n),
        Value::I(n) => Ok(*n as u64),
        Value::F(n) => Ok(n.to_bits()),
        Value::F32(n) => Ok(*n as u64),
        _ => Err("not a machine scalar".into()),
    }
}
fn from_bits(n: u64, s: Scalar) -> Value {
    let bits = s.bits();
    let n = if bits < 64 {
        n & ((1u64 << bits) - 1)
    } else {
        n
    };
    if s.signed() {
        Value::I(if bits < 64 {
            ((n << (64 - bits)) as i64) >> (64 - bits)
        } else {
            n as i64
        })
    } else {
        Value::U(n)
    }
}
fn checked_int(n: i128, s: Scalar, mode: &str) -> Result<Value, String> {
    let bits = s.bits();
    let min = if s.signed() {
        -(1i128 << (bits - 1))
    } else {
        0
    };
    let max = (1i128 << (bits - u32::from(s.signed()))) - 1;
    let n = if mode == "saturating" {
        n.clamp(min, max)
    } else if mode == "wrapping" {
        n
    } else {
        if n < min || n > max {
            return Err("integer overflow".into());
        }
        n
    };
    Ok(from_bits(n as u64, s))
}
fn cast(v: &Value, s: Scalar) -> Result<Value, String> {
    if s.float() {
        if s == Scalar::F32 {
            return Ok(Value::F32(match v {
                Value::F32(b) => *b,
                Value::U(n) => (*n as f32).to_bits(),
                Value::I(n) => (*n as f32).to_bits(),
                Value::F(n) => (*n as f32).to_bits(),
                _ => return Err("numeric conversion requires a scalar".into()),
            }));
        }
        let n = v.number()?;
        return Ok(Value::F(n));
    }
    match v {
        Value::F32(n) => return cast(&Value::F(f32::from_bits(*n) as f64), s),
        Value::F(n) => {
            let bits = s.bits();
            let min = if s.signed() {
                -(2f64).powi((bits - 1) as i32)
            } else {
                0.0
            };
            let lim = (2f64).powi((bits - u32::from(s.signed())) as i32);
            if !n.is_finite() || n.trunc() != *n || *n < min || *n >= lim {
                return Err("numeric conversion out of range".into());
            }
            Ok(if s.signed() {
                Value::I(*n as i64)
            } else {
                Value::U(*n as u64)
            })
        }
        Value::U(n) => checked_int(*n as i128, s, "checked")
            .map_err(|_| "numeric conversion out of range".into()),
        Value::I(n) => checked_int(*n as i128, s, "checked")
            .map_err(|_| "numeric conversion out of range".into()),
        _ => Err("numeric conversion requires a scalar".into()),
    }
}
fn cast_exact(v: &Value, source: Scalar, target: Scalar) -> Result<Value, String> {
    let result = cast(v, target)?;
    if source == target || (!source.float() && !target.float()) { return Ok(result); }
    let loss = || "numeric conversion loses precision".to_string();
    let back = cast(&result, source).map_err(|_| loss())?;
    let exact = match (v, back) {
        (Value::F(a), Value::F(b)) => a.to_bits() == b.to_bits(),
        (Value::F32(a), Value::F32(b)) => *a == b,
        (Value::U(a), Value::U(b)) => *a == b,
        (Value::I(a), Value::I(b)) => *a == b,
        _ => false,
    };
    if exact { Ok(result) } else { Err(loss()) }
}
fn binary(op: &str, a: Value, b: Value, s: Option<Scalar>, mode: &str) -> Result<Value, String> {
    if let (Value::Bool(a), Value::Bool(b)) = (&a, &b) {
        return Ok(Value::Bool(match op {
            "&&" => *a && *b,
            "||" => *a || *b,
            "==" => a == b,
            "!=" => a != b,
            "<" => a < b,
            ">" => a > b,
            "<=" => a <= b,
            ">=" => a >= b,
            _ => return Err("invalid Bool comparison".into()),
        }));
    }
    if matches!(op, "==" | "!=" | "<" | ">" | "<=" | ">=") {
        let cmp = match (&a, &b) {
            (Value::U(a), Value::U(b)) => a.partial_cmp(b),
            (Value::I(a), Value::I(b)) => a.partial_cmp(b),
            (Value::F(a), Value::F(b)) => a.partial_cmp(b),
            (Value::F32(a), Value::F32(b)) => f32::from_bits(*a).partial_cmp(&f32::from_bits(*b)),
            (Value::Null, Value::Null) => Some(std::cmp::Ordering::Equal),
            _ => return Err("incompatible comparison".into()),
        };
        let eq = cmp == Some(std::cmp::Ordering::Equal);
        return Ok(Value::Bool(match op {
            "==" => eq,
            "!=" => !eq,
            "<" => cmp == Some(std::cmp::Ordering::Less),
            ">" => cmp == Some(std::cmp::Ordering::Greater),
            "<=" => cmp.is_some_and(|c| c != std::cmp::Ordering::Greater),
            _ => cmp.is_some_and(|c| c != std::cmp::Ordering::Less),
        }));
    }
    let s = s.ok_or("arithmetic requires a scalar")?;
    if s.float() {
        let (a, b) = (a.number()?, b.number()?);
        let r = if s == Scalar::F32 {
            let (a, b) = (a as f32, b as f32);
            (match op {
                "+" => a + b,
                "-" => a - b,
                "*" => a * b,
                "/" => a / b,
                _ => return Err("invalid float operator".into()),
            }) as f64
        } else {
            match op {
                "+" => a + b,
                "-" => a - b,
                "*" => a * b,
                "/" => a / b,
                _ => return Err("invalid float operator".into()),
            }
        };
        return Ok(if s == Scalar::F32 {
            Value::F32((r as f32).to_bits())
        } else {
            Value::F(r)
        });
    }
    let int = |v: &Value| match v {
        Value::I(n) => *n as i128,
        Value::U(n) => *n as i128,
        _ => unreachable!(),
    };
    let (x, y) = (int(&a), int(&b));
    if matches!(op, "&" | "|" | "^" | "<<" | ">>") {
        let (a, b) = (bits(&a)?, bits(&b)?);
        if (op == "<<" || op == ">>") && (y < 0 || y >= s.bits() as i128) {
            return Err("shift count out of range".into());
        }
        let n = match op {
            "&" => a & b,
            "|" => a | b,
            "^" => a ^ b,
            "<<" => a << b,
            ">>" => {
                if s.signed() {
                    (x as i64 >> b) as u64
                } else {
                    a >> b
                }
            }
            _ => unreachable!(),
        };
        return Ok(from_bits(n, s));
    }
    if (op == "/" || op == "%") && y == 0 {
        return Err("division by zero".into());
    }
    if (op == "/" || op == "%") && s.signed() && x == -(1i128 << (s.bits() - 1)) && y == -1 {
        return Err("integer overflow".into());
    }
    if op == "*" && !s.signed() {
        let wide = (x as u128) * (y as u128);
        let max = (1u128 << s.bits()) - 1;
        return if mode == "checked" && wide > max {
            Err("integer overflow".into())
        } else {
            Ok(from_bits(
                if mode == "saturating" {
                    wide.min(max) as u64
                } else {
                    wide as u64
                },
                s,
            ))
        };
    }
    checked_int(
        match op {
            "+" => x + y,
            "-" => x - y,
            "*" => x * y,
            "/" => x / y,
            "%" => x % y,
            _ => return Err("unknown arithmetic operation".into()),
        },
        s,
        mode,
    )
}

fn place_exists(e: &Expr) -> bool {
    matches!(
        e.op,
        Op::Name(_) | Op::Field(..) | Op::Index(..) | Op::IndexProven(..)
    ) || matches!(&e.op,Op::Unary(n,_)if n=="*")
}

fn float_text(x: f64) -> String {
    if x.is_nan() {
        return "nan".into();
    }
    if x.is_infinite() {
        return if x.is_sign_negative() { "-inf" } else { "inf" }.into();
    }
    if x == 0.0 {
        return if x.is_sign_negative() { "-0" } else { "0" }.into();
    }
    let sign = if x.is_sign_negative() { "-" } else { "" };
    let text = format!("{:.16e}", x.abs());
    let (m, e) = text.split_once('e').unwrap();
    let e = e.parse::<i32>().unwrap();
    let digits = m.replace('.', "");
    let digits = digits.trim_end_matches('0');
    if (-4..17).contains(&e) {
        if e >= 0 {
            let n = e as usize + 1;
            if digits.len() <= n {
                format!("{sign}{digits}{}", "0".repeat(n - digits.len()))
            } else {
                format!("{sign}{}.{}", &digits[..n], &digits[n..])
            }
        } else {
            format!("{sign}0.{}{digits}", "0".repeat((-e - 1) as usize))
        }
    } else {
        format!(
            "{sign}{}{}e{}{:02}",
            &digits[..1],
            if digits.len() > 1 {
                format!(".{}", &digits[1..])
            } else {
                String::new()
            },
            if e >= 0 { "+" } else { "-" },
            e.abs()
        )
    }
}

include!("simd_vm.rs");
