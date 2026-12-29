// Every varying stream in a group has the same lane index. The scalar region
// remains the authority for short, overlapping or out-of-bounds spans.
#[derive(Clone, Copy)]
enum DenseIndex<'a> {
    Loop(&'a str),
    Pack(u64),
}

struct DenseLoop<'a> {
    index: DenseIndex<'a>,
    element: Scalar,
    width: usize,
    inputs: BTreeMap<String, String>,
    stores: BTreeMap<String, String>,
    locals: BTreeMap<String, (String, bool)>,
    points: BTreeSet<(String, String)>,
    uniform: BTreeMap<String, String>,
    results: BTreeMap<String, String>,
    guards: BTreeSet<String>,
    setup: String,
    code: String,
}

type DenseResult<T> = Result<T, &'static str>;

impl<'a> DenseLoop<'a> {
    fn new(index: DenseIndex<'a>, element: Scalar, width: usize) -> Self {
        Self {
            index,
            element,
            width,
            inputs: BTreeMap::new(),
            stores: BTreeMap::new(),
            locals: BTreeMap::new(),
            points: BTreeSet::new(),
            uniform: BTreeMap::new(),
            results: BTreeMap::new(),
            guards: BTreeSet::new(),
            setup: String::new(),
            code: String::new(),
        }
    }

    fn plan(
        emitter: &mut Emitter<'_>,
        index: &'a str,
        limit: &str,
        graph: &Graph,
        body: &[Region],
        max_len: Option<u64>,
    ) -> DenseResult<Self> {
        // Bound generated code and the quadratic number of span comparisons.
        if body.len() > 16 {
            return Err("statement-budget");
        }
        let element = match body.first() {
            Some(Region::Step(pc)) => match &graph.nodes[*pc] {
                Node::Set(dst, _) => dst.ty(),
                _ => return Err("non-assignment"),
            },
            Some(Region::Let(pc, _)) => match &graph.nodes[*pc] {
                Node::Eval(_, e) => e.ty(),
                _ => return Err("non-assignment"),
            },
            None => return Err("empty-loop"),
            _ => return Err("control-flow"),
        };
        let element = element.scalar().filter(|s| s.float()).ok_or("non-float")?;
        // A four-float loop can use SSE even on an AVX-512 host. Do not
        // clone the whole containing function for widths that cannot fit.
        let available = max_len
            .unwrap_or(u64::MAX)
            .saturating_mul(u64::from(element.bits() / 8));
        let width = match available {
            0..=15 => return Err("short-trip-count"),
            16..=31 => 16,
            32..=63 => 32,
            _ => 64,
        };
        let mut plan = Self::new(DenseIndex::Loop(index), element, width);
        for region in body {
            let (target, src, local) = match region {
                Region::Step(pc) => {
                    let Node::Set(dst, src) = &graph.nodes[*pc] else {
                        return Err("non-assignment");
                    };
                    (plan.address(emitter, dst, limit)?, src, false)
                }
                Region::Let(pc, _) => {
                    let Node::Eval(id, src) = &graph.nodes[*pc] else {
                        return Err("non-assignment");
                    };
                    (graph.slots[*id].name.clone(), src, true)
                }
                _ => return Err("control-flow"),
            };
            let (rhs, vector) = plan.value(emitter, src, limit)?;
            if local {
                let binding = if vector { plan.result(rhs, true) } else { rhs };
                plan.locals.insert(target, (binding, vector));
            } else {
                let binding = plan.result(rhs, vector);
                plan.stores.insert(target, binding);
            }
        }
        if plan.stores.is_empty() {
            return Err("no-output");
        }
        if plan.stores.len() > 8 || plan.inputs.len() + plan.points.len() > 16 {
            return Err("stream-budget");
        }
        Ok(plan)
    }

    // Every stream load and every forwarded store has a distinct immutable
    // binding, so reusing a result never reads through a subsequent write.
    fn result(&mut self, rhs: String, vector: bool) -> String {
        if let Some(binding) = self.results.get(&rhs) {
            return binding.clone();
        }
        let binding = format!("dn_result{}", self.results.len());
        if vector {
            writeln!(self.code, "dn_v {binding}={rhs};").unwrap();
        } else {
            // A real splat preserves the sign of zero.
            writeln!(
                self.setup,
                "dn_v {binding};for(size_t k=0;k<dn_lanes;k++){binding}[k]={rhs};"
            )
            .unwrap();
        }
        self.results.insert(rhs, binding.clone());
        binding
    }

    fn hoist(&mut self, rhs: String) -> String {
        if let Some(binding) = self.uniform.get(&rhs) {
            return binding.clone();
        }
        let binding = format!("dn_uniform{}", self.uniform.len());
        writeln!(self.setup, "const {} {binding}={rhs};", self.element.c()).unwrap();
        self.uniform.insert(rhs, binding.clone());
        binding
    }

    fn storage(emitter: &mut Emitter<'_>, base: &Expr) -> DenseResult<(String, String)> {
        if !Self::plain_place(emitter, base, true) {
            return Err("indirect-base");
        }
        let local = emitter.place(base);
        let (t, access) = match base.ty() {
            Ty::Ref(q, _) => (q.as_ref(), "->"),
            t => (t, "."),
        };
        let len = match t {
            Ty::Array(_, n) => n.to_string(),
            Ty::Buffer(_) | Ty::Slice(..) | Ty::ForeignBuffer(_) => format!("{local}{access}len"),
            _ => return Err("unsupported-storage"),
        };
        Ok((format!("{local}{access}data"), len))
    }

    fn address(&mut self, emitter: &mut Emitter<'_>, e: &Expr, limit: &str) -> DenseResult<String> {
        let (base, index) = match &e.op {
            Op::Index(a, i) | Op::IndexProven(a, i) => (a, i),
            _ => return Err("non-indexed-store"),
        };
        let unit = match (self.index, &index.op) {
            (DenseIndex::Loop(name), Op::Name(i)) => i == name,
            (DenseIndex::Pack(lane), Op::Number(n)) => integer_literal(n) == Some(u128::from(lane)),
            _ => false,
        };
        if !unit {
            return Err("non-unit-index");
        }
        let (data, len) = Self::storage(emitter, base)?;
        if !emitter.range_proofs || !matches!(e.op, Op::IndexProven(..)) {
            self.guards.insert(format!("{limit}<={len}"));
        }
        Ok(data)
    }

    // No checked dereferences, calls, or indexed record lookups in a guard.
    fn plain_place(emitter: &Emitter<'_>, e: &Expr, by_ref: bool) -> bool {
        match &e.op {
            Op::Name(_) => true,
            Op::Field(base, _) if emitter.range_proofs => {
                let ty = match base.ty() {
                    Ty::Ref(t, _) if by_ref => t.as_ref(),
                    t => t,
                };
                // Union projections can alias a supposedly uniform scalar with an output.
                match ty {
                    Ty::Record(name) => {
                        let Some(id) = emitter.plan.symbols.record_id(name) else {
                            return false;
                        };
                        let r = &emitter.mir.unit.records[id];
                        if r.union || r.packed {
                            return false;
                        }
                    }
                    Ty::Split(_) if by_ref => {}
                    _ => return false,
                }
                Self::plain_place(emitter, base, by_ref)
            }
            _ => false,
        }
    }

    // The bool distinguishes a lane expression from a uniform value.
    fn value(
        &mut self,
        emitter: &mut Emitter<'_>,
        e: &Expr,
        limit: &str,
    ) -> DenseResult<(String, bool)> {
        if e.ty().scalar() != Some(self.element) {
            return Err("mixed-types");
        }
        match &e.op {
            Op::Index(base, at) | Op::IndexProven(base, at) => {
                if let DenseIndex::Loop(index) = self.index {
                    // A point read needs both a bounds proof and a disjointness
                    // proof against every store, including a later statement.
                    if matches!(&at.op, Op::Number(_))
                        || matches!(&at.op, Op::Name(n) if n != index && !self.locals.contains_key(n))
                    {
                        let (data, len) = Self::storage(emitter, base)?;
                        let ix = emitter.expr(at);
                        if !emitter.range_proofs || !matches!(e.op, Op::IndexProven(..)) {
                            self.guards.insert(format!("{ix}<{len}"));
                        }
                        let scalar = self.hoist(format!("{data}[{ix}]"));
                        self.points.insert((data, ix));
                        return Ok((scalar, false));
                    }
                }
                let data = self.address(emitter, e, limit)?;
                // Forward the last write to this exact stream, even across lets.
                if let Some(v) = self.stores.get(&data) {
                    return Ok((v.clone(), true));
                }
                let k = self.inputs.len();
                let v = self
                    .inputs
                    .entry(data)
                    .or_insert_with(|| format!("dn_lhs{k}"));
                Ok((v.clone(), true))
            }
            Op::Name(n) => match self.locals.get(n) {
                Some(v) => Ok(v.clone()),
                None => Ok((emitter.expr(e), false)),
            },
            Op::Number(_) => Ok((emitter.expr(e), false)),
            Op::Field(..) if Self::plain_place(emitter, e, false) => Ok((emitter.place(e), false)),
            Op::Unary(op, x) if op == "-" => {
                let (x, vector) = self.value(emitter, x, limit)?;
                Ok((format!("(-{x})"), vector))
            }
            Op::Binary(op, x, y) if matches!(op.as_str(), "+" | "-" | "*" | "/") => {
                let (x, vx) = self.value(emitter, x, limit)?;
                let (y, vy) = self.value(emitter, y, limit)?;
                let rhs = format!("({x}{op}{y})");
                if vx || vy {
                    Ok((rhs, true))
                } else {
                    Ok((self.hoist(rhs), false))
                }
            }
            Op::Call(..) | Op::Invoke(..) => Err("call"),
            _ => Err("unsupported-expression"),
        }
    }

    fn emit(mut self, start: &str, limit: &str, single: bool) -> String {
        let t = self.element.c();
        let mut loads = String::new();
        for (addr, v) in &self.inputs {
            writeln!(loads, "dn_v {v};memcpy(&{v},{addr}+{start},sizeof(dn_v));").unwrap();
        }
        // Inputs may freely alias each other. Compare every other pair once.
        // Equal addresses under different names can hide a read-after-write.
        let streams: BTreeSet<_> = self.inputs.keys().chain(self.stores.keys()).collect();
        for (target, result) in &self.stores {
            for &addr in &streams {
                if addr == target || (addr < target && self.stores.contains_key(addr)) {
                    continue;
                }
                let same = if single {
                    String::new()
                } else {
                    format!("{target}!={addr} && ")
                };
                self.guards.insert(format!(
                    "{same}dn_simd_disjoint({target},{addr},({limit}-{start})*sizeof({t}))"
                ));
            }
            writeln!(
                self.code,
                "memcpy({target}+{start},&{result},sizeof(dn_v));"
            )
            .unwrap();
        }
        // All length guards must precede pointer arithmetic. Comparing the
        // two half-open spans also catches an interior alias via foreign().
        let mut guards = self.guards.into_iter().collect::<Vec<_>>();
        for (data, ix) in &self.points {
            for target in self.stores.keys() {
                guards.push(if data == target {
                    format!("({ix}<{start} || {ix}>={limit})")
                } else {
                    format!("((uintptr_t)({data}+{ix}+1)<=(uintptr_t)({target}+{start}) || (uintptr_t)({data}+{ix})>=(uintptr_t)({target}+{limit}))")
                });
            }
        }
        let guard = if guards.is_empty() {
            "1".into()
        } else {
            guards.join(" && ")
        };
        let bytes = match self.width {
            16 => "16",
            32 => "(DN_SIMD_BYTES < 32 ? DN_SIMD_BYTES : 32)",
            _ => "DN_SIMD_BYTES",
        };
        let setup = self.setup;
        let code = self.code;
        if matches!(self.index, DenseIndex::Pack(_)) {
            return format!(
                "\n#if DN_CPU_PROFILE != 1
        if({guard}){{
            typedef {t} dn_v __attribute__((vector_size(16)));
            const size_t dn_lanes=sizeof(dn_v)/sizeof({t});
            {setup}{loads}{code}
        }}else
        #endif\n"
            );
        }
        format!(
            "\n#if DN_CPU_PROFILE != 1
        typedef {t} dn_v __attribute__((vector_size({bytes})));
        const size_t dn_lanes=sizeof(dn_v)/sizeof({t});
        if({start}<{limit} && {limit}-{start}>=dn_lanes &&
           {limit}<=SIZE_MAX/sizeof({t}) && {guard}){{
            {setup}for(;{limit}-{start}>=dn_lanes;{start}+=dn_lanes){{
                {loads}{code}
            }}
        }}
        #endif\n"
        )
    }
}

struct SimdReport<'a> {
    cpu: &'a str,
    text: &'a mut String,
}
impl SimdReport<'_> {
    fn record(&mut self, f: &Function, line: usize, plan: Result<&DenseLoop<'_>, &'static str>) {
        let out = &mut self.text;
        if let Some(path) = &f.source.path {
            write!(out, "simd {}", path.display()).unwrap();
        } else {
            write!(out, "simd {}", f.source.id).unwrap();
        }
        write!(out, ":{line} {} cpu={} ", f.name, self.cpu).unwrap();
        if self.cpu == "scalar" {
            out.push_str("scalar cpu-profile\n");
        } else {
            match plan {
                Ok(p) => writeln!(
                    out,
                    "{} {} stores={} inputs={} max-bytes={} licm={} point-loads={} bounds={}",
                    match p.index {
                        DenseIndex::Loop(_) => "guarded",
                        DenseIndex::Pack(_) => "slp",
                    },
                    p.element.name(),
                    p.stores.len(),
                    p.inputs.len(),
                    p.width.min(match self.cpu {
                        "sse2" => 16,
                        "avx2" => 32,
                        _ => 64,
                    }),
                    p.uniform.len(),
                    p.points.len(),
                    p.guards.len()
                )
                .unwrap(),
                Err(reason) => writeln!(out, "scalar {reason}").unwrap(),
            }
        }
    }

    fn async_loops(&mut self, f: &Function, stmts: &[Stmt]) {
        for s in stmts {
            match s {
                Stmt::For(_, start, _, body) => {
                    self.record(f, start.line, Err("async-frame"));
                    self.async_loops(f, body);
                }
                Stmt::If(_, yes, no) => {
                    self.async_loops(f, yes);
                    self.async_loops(f, no);
                }
                Stmt::Block(body) | Stmt::Unsafe(body) | Stmt::While(_, body) => {
                    self.async_loops(f, body)
                }
                _ => {}
            }
        }
    }
}

impl Emitter<'_> {
    // Pack a straight-line group of adjacent stores into one baseline vector.
    // Every varying input must advance in lockstep with the destination. Each
    // candidate is lowered into the same stream table so operand identities
    // and evaluation order must agree, even when the types happen to match.
    fn simd_pack(&mut self, graph: &Graph, body: &[Region]) -> Option<(usize, String)> {
        let Region::Step(first) = body.first()? else {
            return None;
        };
        let Node::Set(dst, _) = &graph.nodes[*first] else {
            return None;
        };
        let element = dst.ty().scalar().filter(|s| s.float())?;
        let lanes = 128 / element.bits() as usize;
        let entries = body.get(..lanes)?;
        let (Op::Index(_, ix) | Op::IndexProven(_, ix)) = &dst.op else {
            return None;
        };
        let Op::Number(n) = &ix.op else { return None };
        let start = u64::try_from(integer_literal(n)?).ok()?;
        let end = start.checked_add(lanes as u64)?;
        if end > u64::MAX / u64::from(element.bits() / 8) {
            return None;
        }
        let limit = format!("{end}ULL");
        let mut plan = DenseLoop::new(DenseIndex::Pack(start), element, 16);
        let mut pattern = None;
        for (i, region) in entries.iter().enumerate() {
            let Region::Step(pc) = region else {
                return None;
            };
            let Node::Set(target, src) = &graph.nodes[*pc] else {
                return None;
            };
            plan.index = DenseIndex::Pack(start + i as u64);
            let data = plan.address(self, target, &limit).ok()?;
            let rhs = plan.value(self, src, &limit).ok()?;
            let current = (data, rhs);
            if pattern.as_ref().is_some_and(|p| *p != current) || plan.inputs.len() > 16 {
                return None;
            }
            pattern = Some(current);
        }
        let (target, (rhs, vector)) = pattern?;
        let binding = plan.result(rhs, vector);
        plan.stores.insert(target, binding);
        if let Some(report) = &mut self.report {
            report.record(
                &self.mir.unit.functions[graph.function],
                dst.line,
                Ok(&plan),
            );
        }
        let mut code = plan.emit(&format!("{start}ULL"), &limit, true);
        code.push_str("{\n");
        for s in entries {
            code.push_str(&self.region(graph, s));
        }
        code.push_str("}\n");
        Some((lanes, code))
    }

    fn simd_loop(
        &mut self,
        index: &str,
        start: &str,
        limit: &str,
        graph: &Graph,
        body: &[Region],
        line: usize,
        max_len: Option<u64>,
    ) -> String {
        let plan = DenseLoop::plan(self, index, limit, graph, body, max_len);
        if let Some(report) = &mut self.report {
            report.record(
                &self.mir.unit.functions[graph.function],
                line,
                plan.as_ref().map_err(|s| *s),
            );
        }
        match plan {
            Ok(plan) => {
                self.loop_bytes = self.loop_bytes.max(plan.width);
                plan.emit(start, limit, body.len() == 1)
            }
            Err(_) => String::new(),
        }
    }
}
