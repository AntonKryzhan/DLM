use super::*;

#[path = "async_verify.rs"]
mod verify;

#[derive(Debug, Clone)]
pub(super) struct Slot {
    pub name: String,
    pub ty: Ty,
}
pub(super) fn slot_index(name: &str) -> Option<usize> {
    name.strip_prefix("slot_")?.parse().ok()
}
#[derive(Debug, Clone)]
pub(super) enum Node {
    Eval(usize, Expr),
    Set(Expr, Expr),
    Discard(Expr),
    Drop(Vec<usize>),
    Branch(Expr, usize, usize),
    Jump(usize),
    Await { input: usize, output: usize, line: usize },
    Return(Expr),
    ReturnUnit(usize),
}
#[derive(Debug, Clone)]
pub(super) struct Graph {
    pub function: usize,
    pub slots: Vec<Slot>,
    pub nodes: Vec<Node>,
    pub parameters: Vec<usize>,
    pub regions: Vec<Region>,
}

// Structured regions refer to instructions, never to an unchecked second body.
// The C backend needs lexical cleanup scopes and counted loops for SIMD dispatch.
#[derive(Debug, Clone)]
pub(super) enum Region {
    Let(usize, bool),
    Step(usize),
    Block(Vec<Region>),
    If(usize, Vec<Region>, Vec<Region>),
    While(usize, Vec<Region>),
    For(usize, Vec<Region>),
    Transfer(usize, bool),
}
struct Loop {
    start: usize,
    breaks: Vec<usize>,
    continues: Vec<usize>,
    depth: usize,
}
struct Builder<'a> {
    symbols: &'a Symbols,
    records: &'a [Record],
    graph: Graph,
    sync: bool,
    bindings: BTreeMap<String, usize>,
    scopes: Vec<Vec<usize>>,
    loops: Vec<Loop>,
}
fn named(slot: &Slot, line: usize) -> Expr {
    Expr {
        op: Op::Name(slot.name.clone()),
        ty: Some(slot.ty.clone()),
        line,
    }
}
pub(super) fn suspends(e: &Expr) -> bool {
    match &e.op {
        Op::Await(_) => true,
        Op::Unary(_, a) | Op::Borrow(a, _) | Op::Move(a) | Op::Field(a, _) => suspends(a),
        Op::Binary(_, a, b) | Op::Index(a, b) | Op::IndexProven(a, b) => suspends(a) || suspends(b),
        Op::Call(_, _, a) | Op::Simd(_, _, a) => a.iter().any(suspends),
        Op::Invoke(f, a) => suspends(f) || a.iter().any(suspends),
        _ => false,
    }
}
impl Builder<'_> {
    fn slot(&mut self, ty: Ty) -> usize {
        let id = self.graph.slots.len();
        self.graph.slots.push(Slot {
            name: format!("slot_{id}"),
            ty,
        });
        self.scopes.last_mut().unwrap().push(id);
        id
    }
    fn emit(&mut self, n: Node) -> usize {
        let i = self.graph.nodes.len();
        self.graph.nodes.push(n);
        i
    }
    fn value(&self, id: usize, line: usize) -> Expr {
        let e = named(&self.graph.slots[id], line);
        if super::check::affine(e.ty(), self.records) {
            Expr {
                ty: e.ty.clone(),
                line,
                op: Op::Move(Box::new(e)),
            }
        } else {
            e
        }
    }
    fn save(&mut self, e: Expr, temps: &mut Vec<usize>) -> usize {
        let id = self.slot(e.ty().clone());
        temps.push(id);
        self.emit(Node::Eval(id, e));
        id
    }
    // Keep the computed operand, but end its internal argument lifetimes
    // before another operand can suspend (e.g. read(await a(), &x), await b()).
    fn save_expr(&mut self, e: &Expr, temps: &mut Vec<usize>) -> usize {
        let mut inputs = Vec::new();
        let value = self.expr(e, &mut inputs);
        let id = self.save(value, temps);
        self.drop_temps(inputs);
        id
    }
    fn renamed(&self, e: &Expr) -> Expr {
        let mut e = e.clone();
        self.rename(&mut e);
        e
    }
    fn rename(&self, e: &mut Expr) {
        match &mut e.op {
            Op::Name(n) => {
                if let Some(id) = self.bindings.get(n) {
                    *n = self.graph.slots[*id].name.clone();
                }
            }
            Op::Unary(_, a) | Op::Borrow(a, _) | Op::Move(a) | Op::Await(a) | Op::Field(a, _) => {
                self.rename(a)
            }
            Op::Binary(_, a, b) | Op::Index(a, b) | Op::IndexProven(a, b) => {
                self.rename(a);
                self.rename(b);
            }
            Op::Simd(_, _, args) => {
                for a in args { self.rename(a); }
            }
            Op::Call(n, _, args) => {
                let callback = self.symbols.resolve(n, args).callback();
                for (i, a) in args.iter_mut().enumerate() {
                    if callback != Some(i) {
                        self.rename(a);
                    }
                }
            }
            Op::Invoke(f, args) => {
                self.rename(f);
                for a in args {
                    self.rename(a);
                }
            }
            _ => {}
        }
    }
    fn place(&mut self, e: &Expr, temps: &mut Vec<usize>) -> Expr {
        self.project(e, temps, false)
    }
    fn project(&mut self, e: &Expr, temps: &mut Vec<usize>, before_await: bool) -> Expr {
        let op = match &e.op {
            Op::Name(_) => return self.renamed(e),
            Op::Field(a, n) => Op::Field(Box::new(self.project(a, temps, before_await)), n.clone()),
            Op::Index(a, b) | Op::IndexProven(a, b) => {
                let waits = suspends(b);
                let base = Box::new(self.project(a, temps, before_await || waits));
                let index = if before_await && !matches!(b.op, Op::Number(_) | Op::Name(_)) {
                    let id = self.save_expr(b, temps);
                    self.value(id, b.line)
                } else {
                    self.expr(b, temps)
                };
                if matches!(e.op, Op::IndexProven(..)) && !waits {
                    Op::IndexProven(base, Box::new(index))
                } else {
                    Op::Index(base, Box::new(index))
                }
            }
            Op::Unary(n, a) if n == "*" => {
                Op::Unary(n.clone(), Box::new(self.project(a, temps, before_await)))
            }
            _ => return self.expr(e, temps),
        };
        let place = Expr { op, line: e.line, ty: e.ty.clone() };
        if before_await && matches!(place.op, Op::Index(..)) {
            // Validate each prefix before the next index runs. Carry only the
            // indices into the continuation, never an address into the frame.
            self.emit(Node::Discard(Expr {
                op: Op::Borrow(Box::new(place.clone()), false),
                ty: Some(Ty::Ref(Box::new(place.ty().clone()), false)),
                line: place.line,
            }));
        }
        place
    }
    fn expr(&mut self, e: &Expr, temps: &mut Vec<usize>) -> Expr {
        if self.sync || !suspends(e) {
            return self.renamed(e);
        }
        let mut out = e.clone();
        out.op = match &e.op {
            Op::Await(a) => {
                let input = self.save_expr(a, temps);
                let output = self.slot(e.ty().clone());
                temps.push(output);
                self.emit(Node::Await { input, output, line: e.line });
                return self.value(output, e.line);
            }
            Op::Binary(n, a, b) if n == "&&" || n == "||" => {
                let mut left = Vec::new();
                let a = self.expr(a, &mut left);
                let result = self.slot(Ty::Bool);
                temps.push(result);
                let branch = self.emit(Node::Branch(a, 0, 0));
                let yes = self.graph.nodes.len();
                self.drop_temps(left.clone());
                let mut right = Vec::new();
                let b = self.expr(b, &mut right);
                self.emit(Node::Eval(result, b));
                self.drop_temps(right);
                let jump = self.emit(Node::Jump(0));
                let no = self.graph.nodes.len();
                self.drop_temps(left);
                self.emit(Node::Eval(
                    result,
                    Expr {
                        op: Op::Bool(n == "||"),
                        ty: Some(Ty::Bool),
                        line: e.line,
                    },
                ));
                let end = self.graph.nodes.len();
                self.graph.nodes[jump] = Node::Jump(end);
                if let Node::Branch(_, a, b) = &mut self.graph.nodes[branch] {
                    if n == "&&" {
                        *a = yes;
                        *b = no;
                    } else {
                        *a = no;
                        *b = yes;
                    }
                }
                return self.value(result, e.line);
            }
            Op::Binary(n, a, b) => {
                let id = self.save_expr(a, temps);
                let b = self.expr(b, temps);
                Op::Binary(n.clone(), Box::new(self.value(id, e.line)), Box::new(b))
            }
            Op::Simd(op, types, args) => {
                let mut values = Vec::new();
                for a in args {
                    if matches!(a.op, Op::Text(_) | Op::Number(_)) {
                        values.push(a.clone());
                    } else {
                        let id = self.save_expr(a, temps);
                        values.push(self.value(id, e.line));
                    }
                }
                Op::Simd(*op, types.clone(), values)
            }
            Op::Call(n, types, args) => {
                let callback = self.symbols.resolve(n, args).callback();
                let mut values = Vec::new();
                for (i, a) in args.iter().enumerate() {
                    if callback == Some(i) {
                        values.push(a.clone());
                        continue;
                    }
                    let id = self.save_expr(a, temps);
                    values.push(self.value(id, e.line));
                }
                Op::Call(n.clone(), types.clone(), values)
            }
            Op::Invoke(f, args) => {
                let fid = self.save_expr(f, temps);
                let mut values = Vec::new();
                for a in args {
                    let id = self.save_expr(a, temps);
                    values.push(self.value(id, e.line));
                }
                Op::Invoke(Box::new(self.value(fid, e.line)), values)
            }
            Op::Borrow(a, m) => Op::Borrow(Box::new(self.place(a, temps)), *m),
            Op::Move(a) => Op::Move(Box::new(self.place(a, temps))),
            Op::Unary(n, a) => Op::Unary(n.clone(), Box::new(self.expr(a, temps))),
            Op::Field(a, n) => {
                let id = self.save_expr(a, temps);
                Op::Field(Box::new(named(&self.graph.slots[id], e.line)), n.clone())
            }
            Op::Index(..) | Op::IndexProven(..) => return self.place(e, temps),
            _ => unreachable!("checked suspension expression"),
        };
        out
    }
    fn patch(&mut self, pc: usize, target: usize) {
        self.graph.nodes[pc] = Node::Jump(target);
    }
    fn drop_temps(&mut self, temps: Vec<usize>) {
        if !temps.is_empty() {
            self.emit(Node::Drop(temps));
        }
    }
    fn block(&mut self, body: &[Stmt]) -> Vec<Region> {
        self.scopes.push(Vec::new());
        let mut regions = Vec::new();
        for stmt in body {
            let region = self.stmt(stmt);
            if self.sync {
                regions.push(region);
            }
        }
        let vars = self.scopes.pop().unwrap();
        self.drop_temps(vars);
        // The checker forbids shadowing live bindings. Restore only this scope.
        for stmt in body {
            if let Stmt::Let { name, .. } = stmt {
                self.bindings.remove(name);
            }
        }
        regions
    }
    fn exit_loop(&mut self, is_break: bool) -> Region {
        let depth = self.loops.last().unwrap().depth;
        let scopes = self.scopes[depth..]
            .iter()
            .flatten()
            .copied()
            .collect::<Vec<_>>();
        self.drop_temps(scopes);
        let pc = self.emit(Node::Jump(0));
        let l = self.loops.last_mut().unwrap();
        if is_break {
            l.breaks.push(pc)
        } else {
            l.continues.push(pc)
        }
        Region::Transfer(pc, is_break)
    }
    fn stmt(&mut self, s: &Stmt) -> Region {
        let pc = self.graph.nodes.len();
        match s {
            Stmt::Let {
                name, ty, value, mutable, ..
            } => {
                let mut temps = Vec::new();
                let value = self.expr(value, &mut temps);
                let id = self.slot(ty.clone());
                self.emit(Node::Eval(id, value));
                self.bindings.insert(name.clone(), id);
                self.drop_temps(temps);
                Region::Let(pc, *mutable)
            }
            Stmt::Set(a, b) if self.sync => {
                self.emit(Node::Set(self.renamed(a), self.renamed(b)));
                Region::Step(pc)
            }
            Stmt::Set(a, b) => {
                let mut temps = Vec::new();
                let id = self.save_expr(b, &mut temps);
                let a = self.place(a, &mut temps);
                self.emit(Node::Set(a, self.value(id, b_line(s))));
                self.drop_temps(temps);
                Region::Step(pc)
            }
            Stmt::Expr(e) if self.sync => {
                self.emit(Node::Discard(self.renamed(e)));
                Region::Step(pc)
            }
            Stmt::Expr(e) => {
                let mut temps = Vec::new();
                let e = self.expr(e, &mut temps);
                self.save(e, &mut temps);
                self.drop_temps(temps);
                Region::Step(pc)
            }
            Stmt::Return(Some(e), _) => {
                let value = self.expr(e, &mut Vec::new());
                self.emit(Node::Return(value));
                Region::Step(pc)
            }
            Stmt::Return(None, line) => {
                self.emit(Node::ReturnUnit(*line));
                Region::Step(pc)
            }
            Stmt::If(c, a, b) => {
                let mut temps = Vec::new();
                let c = self.expr(c, &mut temps);
                let branch = self.emit(Node::Branch(c, 0, 0));
                let yes = self.graph.nodes.len();
                self.drop_temps(temps.clone());
                let then_body = self.block(a);
                let jump = self.emit(Node::Jump(0));
                let no = self.graph.nodes.len();
                self.drop_temps(temps);
                let else_body = self.block(b);
                let end = self.graph.nodes.len();
                self.patch(jump, end);
                if let Node::Branch(_, a, b) = &mut self.graph.nodes[branch] {
                    *a = yes;
                    *b = no;
                }
                Region::If(branch, then_body, else_body)
            }
            Stmt::While(c, b) => {
                let start = self.graph.nodes.len();
                let mut temps = Vec::new();
                let c = self.expr(c, &mut temps);
                let branch = self.emit(Node::Branch(c, 0, 0));
                let body = self.graph.nodes.len();
                self.drop_temps(temps.clone());
                self.loops.push(Loop {
                    start,
                    breaks: Vec::new(),
                    continues: Vec::new(),
                    depth: self.scopes.len(),
                });
                let region = self.block(b);
                self.emit(Node::Jump(start));
                let end = self.graph.nodes.len();
                self.drop_temps(temps);
                if let Node::Branch(_, a, b) = &mut self.graph.nodes[branch] {
                    *a = body;
                    *b = end;
                }
                let l = self.loops.pop().unwrap();
                let after = self.graph.nodes.len();
                for pc in l.breaks {
                    self.patch(pc, after)
                }
                for pc in l.continues {
                    self.patch(pc, l.start)
                }
                Region::While(branch, region)
            }
            Stmt::For(name, a, b, body) => {
                let line = a.line;
                let mut temps = Vec::new();
                let a = self.expr(a, &mut temps);
                let index = self.slot(a.ty().clone());
                self.emit(Node::Eval(index, a));
                self.drop_temps(std::mem::take(&mut temps));
                let end = self.save_expr(b, &mut temps);
                let old = self.bindings.insert(name.clone(), index);
                let start = self.graph.nodes.len();
                let cond = Expr {
                    op: Op::Binary(
                        "<".into(),
                        Box::new(self.value(index, line)),
                        Box::new(self.value(end, line)),
                    ),
                    ty: Some(Ty::Bool),
                    line,
                };
                let branch = self.emit(Node::Branch(cond, 0, 0));
                let body_pc = self.graph.nodes.len();
                self.loops.push(Loop {
                    start,
                    breaks: Vec::new(),
                    continues: Vec::new(),
                    depth: self.scopes.len(),
                });
                let region = self.block(body);
                let increment = self.graph.nodes.len();
                let add = Expr {
                    op: Op::Binary(
                        "+".into(),
                        Box::new(self.value(index, line)),
                        Box::new(Expr {
                            op: Op::Number("1".into()),
                            ty: Some(self.graph.slots[index].ty.clone()),
                            line,
                        }),
                    ),
                    ty: Some(self.graph.slots[index].ty.clone()),
                    line,
                };
                self.emit(Node::Eval(index, add));
                self.emit(Node::Jump(start));
                let after = self.graph.nodes.len();
                if let Node::Branch(_, a, b) = &mut self.graph.nodes[branch] {
                    *a = body_pc;
                    *b = after;
                }
                let l = self.loops.pop().unwrap();
                for pc in l.breaks {
                    self.patch(pc, after)
                }
                for pc in l.continues {
                    self.patch(pc, increment)
                }
                temps.push(index);
                self.drop_temps(temps);
                if let Some(old) = old {
                    self.bindings.insert(name.clone(), old);
                } else {
                    self.bindings.remove(name);
                }
                Region::For(pc, region)
            }
            Stmt::Break(_) => self.exit_loop(true),
            Stmt::Continue(_) => self.exit_loop(false),
            Stmt::Block(b) | Stmt::Unsafe(b) => Region::Block(self.block(b)),
        }
    }
}
fn b_line(s: &Stmt) -> usize {
    if let Stmt::Set(_, b) = s {
        b.line
    } else {
        0
    }
}
pub(super) fn lower(function: usize, unit: &Unit, symbols: &Symbols) -> Result<Graph, Diagnostic> {
    let f = &unit.functions[function];
    let body = f.body.as_ref().ok_or_else(|| error(f.line, "missing native body").in_source(&f.source))?;
    let mut b = Builder {
        symbols,
        records: &unit.records,
        graph: Graph {
            function,
            slots: Vec::new(),
            nodes: Vec::new(),
            parameters: Vec::new(),
            regions: Vec::new(),
        },
        sync: !f.async_,
        bindings: BTreeMap::new(),
        scopes: vec![Vec::new()],
        loops: Vec::new(),
    };
    for (name, ty) in &f.params {
        let id = b.slot(ty.clone());
        b.graph.parameters.push(id);
        b.bindings.insert(name.clone(), id);
    }
    b.graph.regions = b.block(body);
    if f.ret == Ty::Unit {
        b.emit(Node::ReturnUnit(f.line));
    }
    b.graph.optimize(f, unit, symbols)?;
    Ok(b.graph)
}
