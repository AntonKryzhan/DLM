// Only accept a single pointwise assignment. Skipped iterations must have
// no observable call, checked arithmetic or access to a different index.
struct DenseLoop<'a> {
    index: &'a str,
    element: Scalar,
    inputs: BTreeMap<String, String>,
    guards: BTreeSet<String>,
}
impl DenseLoop<'_> {
    fn address(&mut self, emitter: &Emitter<'_>, e: &Expr, limit: &str) -> Option<String> {
        let (base, index) = match &e.op {
            Op::Index(a, i) | Op::IndexProven(a, i) => (a, i),
            _ => return None,
        };
        let Op::Name(name) = &base.op else {
            return None;
        };
        if !matches!(&index.op,Op::Name(i) if i==self.index) {
            return None;
        }
        let local = emitter.local(name);
        let (t, access) = match base.ty() {
            Ty::Ref(q, _) => (q.as_ref(), "->"),
            t => (t, "."),
        };
        let len = match t {
            Ty::Array(_, n) => n.to_string(),
            Ty::Buffer(_) | Ty::Slice(..) | Ty::ForeignBuffer(_) => format!("{local}{access}len"),
            _ => return None,
        };
        self.guards.insert(format!("{limit}<={len}"));
        Some(format!("{local}{access}data"))
    }
    fn value(&mut self, emitter: &mut Emitter<'_>, e: &Expr, limit: &str) -> Option<String> {
        if e.ty().scalar() != Some(self.element) {
            return None;
        }
        match &e.op {
            Op::Index(..) | Op::IndexProven(..) => {
                let data = self.address(emitter, e, limit)?;
                let k = self.inputs.len();
                Some(
                    self.inputs
                        .entry(data)
                        .or_insert_with(|| format!("dn_lhs{k}"))
                        .clone(),
                )
            }
            Op::Number(_) | Op::Name(_) => Some(emitter.expr(e)),
            Op::Unary(op, x) if op == "-" => Some(format!("(-{})", self.value(emitter, x, limit)?)),
            Op::Binary(op, x, y) if matches!(op.as_str(), "+" | "-" | "*" | "/") => {
                let x = self.value(emitter, x, limit)?;
                let y = self.value(emitter, y, limit)?;
                Some(format!("({x}{op}{y})"))
            }
            _ => None,
        }
    }
}

impl Emitter<'_> {
    fn simd_loop(
        &mut self,
        index: &str,
        start: &str,
        limit: &str,
        graph: &Graph,
        body: &[Region],
    ) -> Option<String> {
        if self.frame {
            return None;
        }
        let [Region::Step(pc)] = body else { return None };
        let Node::Set(dst, src) = &graph.nodes[*pc] else {
            return None;
        };
        let element = dst.ty().scalar()?;
        if !element.float() {
            return None;
        }
        let mut plan = DenseLoop {
            index,
            element,
            inputs: BTreeMap::new(),
            guards: BTreeSet::new(),
        };
        let target = plan.address(self, dst, limit)?;
        let rhs = plan.value(self, src, limit)?;
        if plan.inputs.is_empty() || plan.inputs.len() > 4 {
            return None;
        }
        let mut loads = String::new();
        for (addr, v) in &plan.inputs {
            if addr != &target {
                plan.guards.insert(format!(
                    "dn_simd_disjoint({target},{addr},{limit}*sizeof({}))",
                    element.c()
                ));
            }
            writeln!(loads, "dn_v {v};memcpy(&{v},{addr}+{start},sizeof(dn_v));").unwrap();
        }
        let guard = plan.guards.into_iter().collect::<Vec<_>>().join(" && ");
        let t = element.c();
        // On failed guards run the original loop unchanged, preserving even
        // the writes preceding a checked access failure. The original loop
        // also handles every remainder without overreading.
        Some(format!(
            "\n#if DN_CPU_PROFILE != 1
        typedef {t} dn_v __attribute__((vector_size(DN_SIMD_BYTES)));
        if({start}<{limit} && {limit}-{start}>=sizeof(dn_v)/sizeof({t}) &&
           {limit}<=SIZE_MAX/sizeof({t}) && {guard}){{
            for(;{limit}-{start}>=sizeof(dn_v)/sizeof({t});{start}+=sizeof(dn_v)/sizeof({t})){{
                {loads}dn_v dn_y={rhs};
                memcpy({target}+{start},&dn_y,sizeof dn_y);
            }}
        }}
        #endif\n"
        ))
    }
}
