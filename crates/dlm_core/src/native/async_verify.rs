use super::*;
use std::collections::VecDeque;
use std::fmt::Write;

impl Node {
    pub(in crate::native) fn line(&self, f: &Function) -> usize {
        match self {
            Node::Eval(_, e) | Node::Discard(e) | Node::Set(e, _) | Node::Branch(e, ..) | Node::Return(e) => e.line,
            Node::Await { line, .. } | Node::ReturnUnit(line) => *line,
            Node::Drop(_) | Node::Jump(_) => f.line,
        }
    }

    fn successors(&self, pc: usize) -> [Option<usize>; 2] {
        match self {
            Node::Return(_) | Node::ReturnUnit(_) => [None, None],
            Node::Jump(to) => [Some(*to), None],
            Node::Branch(e, yes, no) => match e.op {
                Op::Bool(true) => [Some(*yes), None],
                Op::Bool(false) => [Some(*no), None],
                _ => [Some(*yes), Some(*no)],
            },
            _ => [Some(pc + 1), None],
        }
    }
}

// A slot may be read only if initialized on every path to the instruction.
// Drops may also cover temporaries belonging to an untaken short-circuit arm.
#[derive(Clone)]
struct Live(Vec<u64>);
impl Live {
    fn set(&mut self, i: usize) {
        self.0[i / 64] |= 1 << (i % 64);
    }
    fn clear(&mut self, i: usize) {
        self.0[i / 64] &= !(1 << (i % 64));
    }
    fn has(&self, i: usize) -> bool {
        self.0[i / 64] & (1 << (i % 64)) != 0
    }
    fn intersect(&mut self, other: &Self) -> bool {
        let mut changed = false;
        for (word, mask) in self.0.iter_mut().zip(&other.0) {
            changed |= *word & !mask != 0;
            *word &= mask;
        }
        changed
    }
}

struct Verifier<'a> {
    graph: &'a Graph,
    unit: &'a Unit,
    symbols: &'a Symbols,
    function: &'a Function,
}
type Check<T> = Result<T, &'static str>;

impl Verifier<'_> {
    fn slot(&self, id: usize) -> Check<&Ty> {
        self.graph
            .slots
            .get(id)
            .map(|s| &s.ty)
            .ok_or("invalid slot")
    }

    fn local(&self, name: &str, ty: &Ty) -> Check<usize> {
        let id = slot_index(name).ok_or("unresolved local")?;
        if self.slot(id)? != ty || self.graph.slots[id].name != name {
            return Err("local type or identity mismatch");
        }
        Ok(id)
    }

    // Callback operands name declarations, not local values. Check the lowered
    // argument list against that declaration, including runtime-supplied inputs.
    fn callback(&self, target: Target, name: &str, args: &[Expr], result: &Ty) -> Check<()> {
        let executor = |e: &Expr| matches!(e.ty(), Ty::Ref(t, _) if **t == Ty::Executor);
        if target == Target::SpawnFuture {
            return match (args, result) {
                ([pool, value], Ty::Task(ret)) if executor(pool)
                    && matches!(value.ty(), Ty::Future(t) if t == ret) => Ok(()),
                _ => Err("spawn future signature mismatch"),
            };
        }
        let Some(index) = target.callback() else { return Ok(()) };
        let operand = args.get(index).ok_or("missing callback")?;
        let Op::Name(label) = &operand.op else { return Err("unresolved callback") };
        let id = self.symbols.function_id(label).ok_or("unresolved callback")?;
        let f = &self.unit.functions[id];
        let records = &self.unit.records;
        let signature = |ty: &Ty| matches!(ty, Ty::FnPtr(params, ret)
            if **ret == f.ret && params.iter().eq(f.params.iter().map(|(_, t)| t)));
        let threaded = !f.async_ && !f.unsafe_ && f.body.is_some()
            && f.guarantees.contains("ThreadSafe");
        let (start, implicit) = match target {
            Target::FnPtr | Target::Trusted => {
                let valid = !f.async_ && operand.ty.as_ref().is_some_and(signature)
                    && f.params.iter().all(|(_, t)| check::abi(t, records))
                    && check::abi(&f.ret, records);
                if !valid { return Err("callback declaration signature mismatch"); }
                if target == Target::FnPtr {
                    return if args.len() == 1 && signature(result) { Ok(()) }
                        else { Err("function pointer signature mismatch") };
                }
                if f.library.is_none() || result != &f.ret || !args.get(1).is_some_and(|e|
                    e.ty() == &Ty::RawFnPtr || signature(e.ty()))
                {
                    return Err("trusted callback signature mismatch");
                }
                (2, 0)
            }
            Target::Spawn | Target::Blocking => {
                if !threaded || !matches!(result, Ty::Task(t) if **t == f.ret)
                    || !check::sendable(&f.ret, records)
                    || !f.params.iter().all(|(_, t)| check::sendable(t, records))
                    || (target == Target::Spawn && !executor(&args[0]))
                    || (target == Target::Blocking && !self.function.async_)
                {
                    return Err("task callback signature mismatch");
                }
                (index + 1, 0)
            }
            Target::Parallel => {
                let output = if name == "parallel_for" {
                    f.ret == Ty::Unit && result == &Ty::Unit
                } else {
                    matches!(result, Ty::Buffer(t) if **t == f.ret)
                };
                if !output || !check::parallel_callback(f, records) || !executor(&args[0])
                    || args[1..4].iter().any(|e| e.ty() != &Ty::Scalar(Scalar::USize))
                {
                    return Err("parallel callback signature mismatch");
                }
                (5, 1)
            }
            Target::Lock => {
                let payload = match args[0].ty() {
                    Ty::Ref(t, _) => match (name, t.as_ref()) {
                        ("mutex_with", Ty::Mutex(t)) | ("rw_read" | "rw_write", Ty::RwLock(t)) => t,
                        _ => return Err("invalid callback lock"),
                    },
                    _ => return Err("invalid callback lock"),
                };
                if !threaded || result != &f.ret || !check::sendable(result, records)
                    || !matches!(f.params.first(), Some((_, Ty::Ref(t, mutable)))
                        if t == payload && *mutable == (name != "rw_read"))
                {
                    return Err("lock callback signature mismatch");
                }
                (2, 1)
            }
            _ => return Err("invalid callback target"),
        };
        let params = &f.params[implicit..];
        let actual = &args[start..];
        if params.len() != actual.len() || actual.iter().zip(params)
            .any(|(arg, (_, want))| !check::compatible(arg.ty(), want))
        {
            return Err("callback argument mismatch");
        }
        Ok(())
    }

    fn expr<'a>(&self, e: &'a Expr, live: &mut Live) -> Check<&'a Ty> {
        let ty = e.ty.as_ref().ok_or("missing expression type")?;
        match &e.op {
            Op::Await(_) => return Err("suspension inside instruction"),
            Op::Name(n) => {
                if atomic_vm::AtomicValue::ordering_literal(n).is_some() {
                    if *ty != Ty::Scalar(Scalar::U32) {
                        return Err("invalid atomic order type");
                    }
                } else if !live.has(self.local(n, ty)?) {
                    return Err("read of uninitialized slot");
                }
            }
            Op::Move(a) => {
                let src = self.expr(a, live)?;
                if src != ty {
                    return Err("move type mismatch");
                }
                if let Op::Name(name) = &a.op {
                    if check::affine(src, &self.unit.records) {
                        live.clear(self.local(name, src)?);
                    }
                }
            }
            Op::Borrow(a, mutable) => {
                let src = self.expr(a, live)?;
                if !matches!(ty, Ty::Ref(t, m) if m == mutable && t.as_ref() == src) {
                    return Err("borrow type mismatch");
                }
            }
            Op::Unary(op, a) => {
                let src = self.expr(a, live)?;
                let valid = match op.as_str() {
                    "*" => matches!(src, Ty::Ref(t, _) | Ty::Boxed(t) | Ty::Ptr(t)
                        | Ty::NonNull(t) | Ty::BorrowedPtr(t) if t.as_ref() == ty),
                    "!" => src == &Ty::Bool && src == ty,
                    "-" | "~" => src.scalar().is_some() && src == ty,
                    _ => false,
                };
                if !valid {
                    return Err("unary operand type mismatch");
                }
            }
            Op::Field(a, name) => {
                let src = self.expr(a, live)?;
                let base = match src {
                    Ty::Ref(t, _) | Ty::Boxed(t) => t.as_ref(),
                    _ => src,
                };
                let valid = match base {
                    Ty::Split(t) => matches!(name.as_str(), "left" | "right")
                        && matches!(ty, Ty::Slice(q, true) if q == t),
                    Ty::Record(n) => self.symbols.record_id(n).is_some_and(|id| {
                        self.unit.records[id].fields.iter().any(|(n, t)| n == name && t == ty)
                    }),
                    _ => false,
                };
                if !valid {
                    return Err("field type mismatch");
                }
            }
            Op::Index(a, b) | Op::IndexProven(a, b) => {
                let src = self.expr(a, live)?;
                let base = if let Ty::Ref(t, _) = src { t.as_ref() } else { src };
                if self.expr(b, live)? != &Ty::Scalar(Scalar::USize)
                    || !matches!(base, Ty::Array(t, _) | Ty::Buffer(t) | Ty::Slice(t, _)
                        | Ty::ForeignBuffer(t) if t.as_ref() == ty)
                {
                    return Err("index type mismatch");
                }
            }
            Op::Binary(op, a, b) => {
                let left = self.expr(a, live)?;
                let right = self.expr(b, live)?;
                let valid = match op.as_str() {
                    "&&" | "||" => left == &Ty::Bool && ty == left,
                    "==" | "!=" | "<" | ">" | "<=" | ">=" => ty == &Ty::Bool,
                    "+" | "-" | "*" | "/" | "%" | "&" | "|" | "^" | "<<" | ">>" =>
                        left.scalar().is_some() && ty == left,
                    _ => false,
                };
                if !valid || left != right {
                    return Err("binary operand type mismatch");
                }
            }
            Op::Invoke(callee, args) => {
                let Ty::FnPtr(params, ret) = self.expr(callee, live)? else {
                    return Err("indirect call requires FnPtr");
                };
                if params.len() != args.len() || ret.as_ref() != ty {
                    return Err("indirect call signature mismatch");
                }
                for (a, want) in args.iter().zip(params) {
                    if !check::compatible(self.expr(a, live)?, want) {
                        return Err("indirect call argument mismatch");
                    }
                }
            }
            Op::Call(name, _, args) => {
                let target = self.symbols.resolve(name, args);
                let callback = target.callback();
                for (i, a) in args.iter().enumerate() {
                    if callback != Some(i) {
                        self.expr(a, live)?;
                    }
                }
                let params = match target {
                    Target::Function(id) => {
                        let f = &self.unit.functions[id];
                        let matches = if f.async_ {
                            matches!(ty, Ty::Future(result) if **result == f.ret)
                        } else {
                            ty == &f.ret
                        };
                        if !matches {
                            return Err("call result type mismatch");
                        }
                        Some(&f.params)
                    }
                    Target::Record(id) => {
                        let record = &self.unit.records[id];
                        if !matches!(ty, Ty::Record(n) if *n == record.name) {
                            return Err("constructor result type mismatch");
                        }
                        Some(&record.fields)
                    }
                    _ => {
                        self.callback(target, name, args, ty)?;
                        None
                    }
                };
                if let Some(params) = params {
                    if args.len() != params.len()
                        || args
                            .iter()
                            .zip(params)
                            .any(|(arg, (_, want))| !check::compatible(arg.ty(), want))
                    {
                        return Err("call argument mismatch");
                    }
                }
            }
            Op::Simd(_, _, args) => {
                for a in args {
                    self.expr(a, live)?;
                }
            }
            Op::Bool(_) if *ty != Ty::Bool => return Err("invalid boolean type"),
            Op::Number(_) if ty.scalar().is_none() => return Err("invalid numeric type"),
            Op::Text(_) if *ty != Ty::Str => return Err("invalid text type"),
            Op::Number(_) | Op::Text(_) | Op::Bool(_) => {}
        }
        Ok(ty)
    }

    fn step(&self, node: &Node, live: &mut Live) -> Check<()> {
        match node {
            Node::Eval(id, e) => {
                if !check::compatible(self.expr(e, live)?, self.slot(*id)?) {
                    return Err("store type mismatch");
                }
                live.set(*id);
            }
            Node::Discard(e) => {
                if check::owned(self.expr(e, live)?, &self.unit.records) {
                    return Err("discarded owning result");
                }
            }
            Node::Set(dst, src) => {
                let got = self.expr(src, live)?;
                let want = dst.ty.as_ref().ok_or("untyped destination")?;
                if !check::compatible(got, want) {
                    return Err("assignment type mismatch");
                }
                match &dst.op {
                    Op::Name(n) => live.set(self.local(n, want)?),
                    Op::Field(..) | Op::Index(..) | Op::IndexProven(..) => {
                        self.expr(dst, live)?;
                    }
                    Op::Unary(op, _) if op == "*" => {
                        self.expr(dst, live)?;
                    }
                    _ => return Err("invalid assignment destination"),
                }
            }
            Node::Drop(ids) => {
                for &id in ids {
                    self.slot(id)?;
                    live.clear(id);
                }
            }
            Node::Branch(e, ..) => {
                if self.expr(e, live)? != &Ty::Bool {
                    return Err("branch requires Bool");
                }
            }
            Node::Jump(_) => {}
            Node::Await { input, output, .. } => {
                if !self.function.async_ {
                    return Err("await in synchronous graph");
                }
                let (Ty::Task(result) | Ty::Future(result)) = self.slot(*input)? else {
                    return Err("await requires Task or Future");
                };
                if !live.has(*input) {
                    return Err("uninitialized await operand");
                }
                if **result != *self.slot(*output)? {
                    return Err("await result type mismatch");
                }
                live.clear(*input);
                live.set(*output);
            }
            Node::ReturnUnit(_) => {
                if self.function.ret != Ty::Unit {
                    return Err("return type mismatch");
                }
            }
            Node::Return(e) => {
                if !check::compatible(self.expr(e, live)?, &self.function.ret) {
                    return Err("return type mismatch");
                }
            }
        }
        Ok(())
    }
}

impl Region {
    fn compact(body: &mut Vec<Self>, nodes: &[Node], reachable: &[bool], remap: &[usize]) {
        body.retain_mut(|region| {
            let pc = match region {
                Self::Block(body) => {
                    Self::compact(body, nodes, reachable, remap);
                    return !body.is_empty();
                }
                Self::Let(pc, _) | Self::Step(pc) | Self::If(pc, ..) | Self::While(pc, _)
                | Self::For(pc, _) | Self::Transfer(pc, _) => pc,
            };
            if !reachable[*pc] {
                return false;
            }
            let node = &nodes[*pc];
            *pc = remap[*pc];
            match region {
                Self::If(_, a, b) => {
                    if let Node::Branch(Expr { op: Op::Bool(value), .. }, ..) = node {
                        let taken = if *value { a } else { b };
                        Self::compact(taken, nodes, reachable, remap);
                        *region = Self::Block(std::mem::take(taken));
                    } else {
                        Self::compact(a, nodes, reachable, remap);
                        Self::compact(b, nodes, reachable, remap);
                    }
                }
                Self::While(_, body) | Self::For(_, body) => {
                    if matches!(node, Node::Branch(Expr { op: Op::Bool(false), .. }, ..)) {
                        return false;
                    }
                    Self::compact(body, nodes, reachable, remap);
                }
                _ => {}
            }
            true
        });
    }
}

impl Graph {
    fn verify(
        &self,
        f: &Function,
        unit: &Unit,
        symbols: &Symbols,
    ) -> Result<Vec<bool>, Diagnostic> {
        let fail = |pc: usize, reason: &str| {
            let line = self.nodes.get(pc).map_or(f.line, |n| n.line(f));
            let mode = if f.async_ { "async" } else { "sync" };
            error(line, format!("{mode} CFG {} pc {pc}: {reason}", f.name)).in_source(&f.source)
        };
        if self.nodes.is_empty() || self.parameters.len() != f.params.len() {
            return Err(fail(0, "missing entry or parameter count mismatch"));
        }
        let verifier = Verifier {
            graph: self,
            symbols,
            function: f,
            unit,
        };
        let mut entry = Live(vec![0; self.slots.len().div_ceil(64)]);
        for (&id, (_, ty)) in self.parameters.iter().zip(&f.params) {
            if verifier.slot(id) != Ok(ty) || entry.has(id) {
                return Err(fail(0, "parameter slot mismatch"));
            }
            entry.set(id);
        }
        // Only joins need persistent data-flow state. Walk straight-line regions
        // with one bitset even for large generated functions.
        let mut predecessors = vec![0u8; self.nodes.len()];
        predecessors[0] = 1;
        for (pc, node) in self.nodes.iter().enumerate() {
            for successor in node.successors(pc).into_iter().flatten() {
                if let Some(count) = predecessors.get_mut(successor) {
                    *count = count.saturating_add(1);
                }
            }
        }
        let mut reachable = vec![false; self.nodes.len()];
        let mut joins = BTreeMap::<usize, Live>::new();
        let mut pending = VecDeque::from([(0, entry)]);
        while let Some((mut pc, mut live)) = pending.pop_front() {
            loop {
                let node = &self.nodes[pc];
                if predecessors[pc] > 1 {
                    if let Some(previous) = joins.get_mut(&pc) {
                        if !previous.intersect(&live) {
                            break;
                        }
                        live.clone_from(previous);
                    } else {
                        joins.insert(pc, live.clone());
                    }
                }
                reachable[pc] = true;
                verifier
                    .step(node, &mut live)
                    .map_err(|reason| fail(pc, reason))?;
                let edges = node.successors(pc);
                if edges.iter().flatten().any(|&next| next >= self.nodes.len()) {
                    return Err(fail(pc, "invalid continuation"));
                }
                let [Some(next), alternate] = edges else {
                    break;
                };
                if let Some(other) = alternate {
                    pending.push_back((other, live.clone()));
                }
                pc = next;
            }
        }
        Ok(reachable)
    }

    // Region references are compacted together with their instructions. Check
    // them before the backend relies on a lexical scope or a counted-loop pair.
    fn verify_regions(&self, body: &[Region], depth: usize) -> Result<(), usize> {
        for region in body {
            let bad = match region {
                Region::Let(pc, _) => {
                    if matches!(self.nodes.get(*pc), Some(Node::Eval(..))) { continue; }
                    *pc
                }
                Region::Step(pc) => {
                    if matches!(self.nodes.get(*pc), Some(Node::Set(..) | Node::Discard(_)
                        | Node::Return(_) | Node::ReturnUnit(_))) { continue; }
                    *pc
                }
                Region::Block(body) => {
                    self.verify_regions(body, depth)?;
                    continue;
                }
                Region::If(pc, a, b) => {
                    if matches!(self.nodes.get(*pc), Some(Node::Branch(..))) {
                        self.verify_regions(a, depth)?;
                        self.verify_regions(b, depth)?;
                        continue;
                    }
                    *pc
                }
                Region::While(pc, body) => {
                    if matches!(self.nodes.get(*pc), Some(Node::Branch(..) | Node::Jump(_))) {
                        self.verify_regions(body, depth + 1)?;
                        continue;
                    }
                    *pc
                }
                Region::For(pc, body) => {
                    if let Some([Node::Eval(i, _), Node::Eval(end, _), Node::Branch(c, ..), ..])
                        = self.nodes.get(*pc..)
                    {
                        let index = &self.slots[*i];
                        let limit = &self.slots[*end];
                        if index.ty == Ty::Scalar(Scalar::USize) && index.ty == limit.ty
                            && matches!(&c.op, Op::Binary(op, a, b) if op == "<"
                                && matches!(&a.op, Op::Name(n) if n == &index.name)
                                && matches!(&b.op, Op::Name(n) if n == &limit.name))
                        {
                            self.verify_regions(body, depth + 1)?;
                            continue;
                        }
                    }
                    *pc
                }
                Region::Transfer(pc, _) => {
                    if depth != 0 && matches!(self.nodes.get(*pc), Some(Node::Jump(_))) {
                        continue;
                    }
                    *pc
                }
            };
            return Err(bad);
        }
        Ok(())
    }

    pub(super) fn optimize(
        &mut self,
        f: &Function,
        unit: &Unit,
        symbols: &Symbols,
    ) -> Result<(), Diagnostic> {
        let reachable = self.verify(f, unit, symbols)?;
        let mut remap = vec![0; self.nodes.len()];
        let mut len = 0;
        for (pc, &used) in reachable.iter().enumerate() {
            if used {
                remap[pc] = len;
                len += 1;
            }
        }
        Region::compact(&mut self.regions, &self.nodes, &reachable, &remap);
        let mut compact = Vec::with_capacity(len);
        for (pc, node) in self.nodes.drain(..).enumerate() {
            if !reachable[pc] {
                continue;
            }
            compact.push(match node {
                Node::Branch(e, yes, no) => match e.op {
                    Op::Bool(value) => Node::Jump(remap[if value { yes } else { no }]),
                    _ => Node::Branch(e, remap[yes], remap[no]),
                },
                Node::Jump(target) => Node::Jump(remap[target]),
                other => other,
            });
        }
        self.nodes = compact;
        self.verify(f, unit, symbols)?;
        self.verify_regions(&self.regions, 0).map_err(|pc| {
            let line = self.nodes.get(pc).map_or(f.line, |n| n.line(f));
            error(line, format!("sync CFG {} pc {pc}: invalid structured region", f.name))
                .in_source(&f.source)
        })
    }

    pub(in crate::native) fn render(&self, out: &mut String, f: &Function) {
        writeln!(
            out,
            "    {} CFG {} params {:?}",
            if f.async_ { "async" } else { "sync" }, f.source.id, self.parameters
        )
        .unwrap();
        for slot in &self.slots {
            writeln!(out, "      {}: {}", slot.name, slot.ty.name()).unwrap();
        }
        for (pc, node) in self.nodes.iter().enumerate() {
            write!(out, "      pc {pc} L{} ", node.line(f)).unwrap();
            match node {
                Node::Eval(i, e) => writeln!(out, "eval slot_{i}: {}", e.ty().name()),
                Node::Discard(e) => writeln!(out, "discard {}", e.ty().name()),
                Node::Set(dst, _) => writeln!(out, "set {}", dst.ty().name()),
                Node::Drop(ids) => writeln!(out, "drop {ids:?}"),
                Node::Branch(_, yes, no) => writeln!(out, "branch {yes} {no}"),
                Node::Jump(to) => writeln!(out, "jump {to}"),
                Node::Await { input, output, .. } => {
                    writeln!(out, "await slot_{input} -> slot_{output}")
                }
                Node::ReturnUnit(_) => writeln!(out, "return Unit"),
                Node::Return(e) => writeln!(out, "return {}", e.ty().name()),
            }
            .unwrap();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> (Unit, Graph) {
        let module = crate::parse_module(
            "module test.cfg\nnative { async fn read(flag: Bool) -> Bool { await yield_now(); return flag; } }",
        ).unwrap();
        let unit = check_program(&Program::single(module)).unwrap().unit;
        let graph = lower(0, &unit, &Symbols::new(&unit)).unwrap();
        (unit, graph)
    }

    fn reject(unit: &Unit, graph: &Graph, reason: &str) {
        let diagnostic = graph
            .verify(&unit.functions[0], unit, &Symbols::new(unit))
            .unwrap_err();
        assert!(diagnostic.message.contains(reason), "{diagnostic:?}");
    }

    #[test]
    fn invalid_edges_parameters_and_stale_suspensions_are_rejected() {
        let (unit, mut g) = fixture();
        let flag = named(&g.slots[0], 22);
        g.nodes = vec![Node::Branch(flag.clone(), 1, 2), Node::Return(flag.clone())];
        reject(&unit, &g, "invalid continuation");
        g.nodes = vec![Node::Return(flag.clone())];
        g.parameters[0] = usize::MAX;
        reject(&unit, &g, "parameter slot mismatch");
        g.parameters[0] = 0;
        g.nodes.insert(0, Node::Drop(vec![usize::MAX]));
        reject(&unit, &g, "invalid slot");
        g.nodes[0] = Node::Return(Expr {
            op: Op::Await(Box::new(flag)),
            ty: Some(Ty::Bool),
            line: 7,
        });
        reject(&unit, &g, "suspension inside instruction");
    }

    #[test]
    fn declared_calls_keep_signature_and_async_result_type() {
        let (unit, mut g) = fixture();
        let flag = named(&g.slots[0], 19);
        let mut call = Expr {
            op: Op::Call("read".into(), vec![], vec![flag.clone()]),
            ty: Some(Ty::Bool),
            line: 19,
        };
        g.nodes = vec![Node::Return(call.clone())];
        reject(&unit, &g, "call result type mismatch");
        call.ty = Some(Ty::Future(Box::new(Ty::Bool)));
        g.slots.push(Slot {
            name: format!("slot_{}", g.slots.len()),
            ty: call.ty().clone(),
        });
        let id = g.slots.len() - 1;
        g.nodes = vec![Node::Eval(id, call), Node::Return(flag)];
        g.verify(&unit.functions[0], &unit, &Symbols::new(&unit))
            .unwrap();
        let Node::Eval(
            _,
            Expr {
                op: Op::Call(_, _, args),
                ..
            },
        ) = &mut g.nodes[0]
        else {
            unreachable!()
        };
        args.clear();
        reject(&unit, &g, "call argument mismatch");
    }

    #[test]
    fn callback_operands_cannot_switch_signature_or_drop_captures() {
        let module = crate::parse_module(r#"module test.callbacks
native {
    async fn run() -> U64 {
        let task: Task<U64> = spawn_blocking(work, U64(7));
        return await move task;
    }
    fn work(n: U64) -> U64 guarantees(ThreadSafe) { return n; }
    fn wrong(n: U64) -> Bool guarantees(ThreadSafe) { return true; }
}"#).unwrap();
        let unit = check_program(&Program::single(module)).unwrap().unit;
        let graph = lower(0, &unit, &Symbols::new(&unit)).unwrap();
        for (case, reason) in [(0, "task callback signature"), (1, "callback argument"),
            (2, "unresolved callback"), (3, "missing callback")] {
            let mut bad = graph.clone();
            let args = bad.nodes.iter_mut().find_map(|node| match node {
                Node::Eval(_, Expr { op: Op::Call(n, _, args), .. }) if n == "spawn_blocking" => Some(args),
                _ => None,
            }).unwrap();
            match case {
                0 => args[0].op = Op::Name("wrong".into()),
                1 => args.truncate(1),
                2 => args[0].op = Op::Name("slot_0".into()),
                _ => args.clear(),
            }
            reject(&unit, &bad, reason);
        }
    }

    #[test]
    fn callback_pointer_must_match_both_the_declaration_and_the_result_slot() {
        let module = crate::parse_module(r#"module test.pointers
native {
    fn main() -> Unit { let f: FnPtr<U64,U64> = fn_ptr(work); }
    fn work(n: U64) -> U64 { return n; }
}"#).unwrap();
        let unit = check_program(&Program::single(module)).unwrap().unit;
        let mut graph = lower(0, &unit, &Symbols::new(&unit)).unwrap();
        let mut bad = graph.clone();
        let Node::Eval(_, Expr { op: Op::Call(_, _, args), .. }) = &mut bad.nodes[0] else { panic!() };
        args[0].ty = None;
        reject(&unit, &bad, "callback declaration signature");
        let Node::Eval(_, call) = &mut graph.nodes[0] else { panic!() };
        call.ty = Some(Ty::FnPtr(vec![Ty::Bool], Box::new(Ty::Bool)));
        reject(&unit, &graph, "function pointer signature");
    }

    #[test]
    fn await_consumes_a_matching_future_exactly_once() {
        let (unit, mut g) = fixture();
        let pc = g
            .nodes
            .iter()
            .position(|n| matches!(n, Node::Await { .. }))
            .unwrap();
        g.nodes.insert(pc, g.nodes[pc].clone());
        reject(&unit, &g, "uninitialized await operand");
        let Node::Await { output, .. } = &mut g.nodes[pc] else {
            unreachable!()
        };
        *output = 0;
        reject(&unit, &g, "await result type mismatch");
        g.nodes[pc] = Node::Await {
            input: 0,
            output: 0,
            line: 17,
        };
        reject(&unit, &g, "await requires Task or Future");
    }

    #[test]
    fn definite_initialization_intersects_merges_and_loop_back_edges() {
        let (unit, mut g) = fixture();
        let flag = named(&g.slots[0], 22);
        let value = Expr {
            op: Op::Bool(true),
            ty: Some(Ty::Bool),
            line: 20,
        };
        g.slots.extend((g.slots.len()..=65).map(|id| Slot {
            name: format!("slot_{id}"),
            ty: Ty::Bool,
        }));
        let result = named(&g.slots[65], 23);
        g.nodes = vec![
            Node::Branch(flag.clone(), 1, 3),
            Node::Eval(65, value.clone()),
            Node::Jump(4),
            Node::Drop(vec![65]),
            Node::Return(result.clone()),
        ];
        reject(&unit, &g, "read of uninitialized slot");
        g.nodes[3] = Node::Eval(65, value.clone());
        g.verify(&unit.functions[0], &unit, &Symbols::new(&unit))
            .unwrap();
        g.nodes = vec![
            Node::Eval(65, value),
            Node::Branch(flag, 2, 4),
            Node::Drop(vec![65]),
            Node::Jump(1),
            Node::Return(result),
        ];
        reject(&unit, &g, "read of uninitialized slot");
    }

    #[test]
    fn sync_rejects_suspension_and_corrupt_typed_operands() {
        let (mut unit, mut g) = fixture();
        unit.functions[0].async_ = false;
        reject(&unit, &g, "await in synchronous graph");
        let flag = named(&g.slots[0], 9);
        let bad = |op| Node::Return(Expr { op, ty: Some(Ty::Bool), line: 9 });
        for (op, reason) in [
            (Op::Borrow(Box::new(flag.clone()), false), "borrow type mismatch"),
            (Op::Unary("*".into(), Box::new(flag.clone())), "unary operand"),
            (Op::Invoke(Box::new(flag.clone()), vec![]), "indirect call"),
            (Op::Index(Box::new(flag.clone()), Box::new(flag.clone())), "index type"),
            (Op::Field(Box::new(flag.clone()), "absent".into()), "field type"),
            (Op::Binary("+".into(), Box::new(flag.clone()), Box::new(flag.clone())), "binary operand"),
        ] {
            g.nodes = vec![bad(op)];
            reject(&unit, &g, reason);
        }
    }

    #[test]
    fn sync_regions_reject_stale_loop_indices_and_escaped_transfers() {
        let module = crate::parse_module(
            "module test.loops\nnative { fn main() -> Unit { if false {print(1);} for i in 0..2 { continue; } } }",
        ).unwrap();
        let unit = check_program(&Program::single(module)).unwrap().unit;
        let g = lower(0, &unit, &Symbols::new(&unit)).unwrap();
        let Some(Region::For(pc, body)) = g.regions.last() else { panic!("missing loop") };
        g.verify_regions(&g.regions, 0).unwrap();
        assert_eq!(g.verify_regions(&[Region::For(*pc + 1, body.clone())], 0), Err(*pc + 1));
        assert!(g.verify_regions(body, 0).is_err());
        assert_eq!(g.verify_regions(&[Region::Step(usize::MAX)], 0), Err(usize::MAX));
    }

    #[test]
    fn optimized_graph_preserves_only_reachable_typed_returns() {
        let (unit, mut g) = fixture();
        let flag = named(&g.slots[0], 3);
        let yes = Expr {
            op: Op::Bool(true),
            ty: Some(Ty::Bool),
            line: 3,
        };
        g.nodes = vec![
            Node::Branch(yes, 2, 1),
            Node::Jump(1),
            Node::Return(flag.clone()),
            Node::Drop(vec![0]),
        ];
        g.optimize(&unit.functions[0], &unit, &Symbols::new(&unit))
            .unwrap();
        assert!(matches!(
            g.nodes.as_slice(),
            [Node::Jump(1), Node::Return(_)]
        ));
        let number = Expr {
            op: Op::Number("1".into()),
            ty: Some(Ty::Scalar(Scalar::U64)),
            line: 3,
        };
        g.nodes[1] = Node::ReturnUnit(3);
        reject(&unit, &g, "return type mismatch");
        g.nodes[1] = Node::Return(number.clone());
        reject(&unit, &g, "return type mismatch");
        g.nodes[0] = Node::Branch(number.clone(), 1, 1);
        reject(&unit, &g, "branch requires Bool");
        g.nodes[0] = Node::Eval(0, number);
        reject(&unit, &g, "store type mismatch");
    }
}
