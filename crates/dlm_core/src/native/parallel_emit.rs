fn parallel_helpers(m: &Mir, all: &BTreeSet<Ty>) -> String {
    let mut out = String::new();
    for f in &m.unit.functions {
        let buffer = Ty::Buffer(Box::new(f.ret.clone()));
        let map = all.contains(&buffer);
        let offsets = Ty::Buffer(Box::new(Ty::Scalar(Scalar::U32)));
        let scatter = f.ret.simd_storage().filter(|(s, _)| {
            all.contains(&offsets) && all.contains(&Ty::Buffer(Box::new(Ty::Scalar(*s))))
        });
        if !check::parallel_callback(f, &m.unit.records) || (!map && f.ret != Ty::Unit && scatter.is_none()) {
            continue;
        }
        let name = &f.name;
        let result = c_type(&f.ret);
        let mut fields = String::new();
        let mut params = String::new();
        let mut init = String::new();
        let mut arguments = String::from("index");
        for (i, (_, t)) in f.params.iter().enumerate().skip(1) {
            let c = c_type(t);
            write!(fields, " {c} arg{i};").unwrap();
            write!(params, ", {c} arg{i}").unwrap();
            write!(init, ", .arg{i}=arg{i}").unwrap();
            write!(arguments, ", state->arg{i}").unwrap();
        }
        let invoke = format!("{}({arguments})", cname(name));
        let retain = if check::owned(&f.ret, &m.unit.records) {
            format!(" {}(&state->out[pos]);", retain_name(&f.ret))
        } else {
            String::new()
        };
        writeln!(
            out,
            "typedef struct {{ size_t first; {result} *out;{fields} }} dn_parallel_args_{name};"
        )
        .unwrap();
        writeln!(out, "static void dn_parallel_visit_{name}(void *raw, size_t index) {{\n \
            dn_parallel_args_{name} *state=raw;\n \
            {result} value={invoke};\n \
            if (state->out) {{ size_t pos=index-state->first; state->out[pos]=value;{retain} }}\n}}").unwrap();
        let signature =
            format!("dn_executor *const *executor, size_t first, size_t end, size_t grain{params}");
        let setup = "dn_pool *pool=dn_executor_pool(*executor); if (!grain) dn_fail(\"parallel grain must be positive\");";
        let run = format!("dn_parallel(pool,first,end,grain,dn_parallel_visit_{name},&state)");
        if f.ret == Ty::Unit {
            writeln!(
                out,
                "static uint8_t dn_parallel_for_{name}({signature}) {{\n \
                {setup}\n \
                dn_parallel_args_{name} state={{ .first=first{init} }};\n \
                dn_parallel_check({run}); return 0;\n}}"
            )
            .unwrap();
            let indices = Ty::Buffer(Box::new(Ty::Scalar(Scalar::USize)));
            if all.contains(&indices) {
                let c = c_type(&indices);
                writeln!(
                    out,
                    "static uint8_t dn_dag_for_{name}(dn_executor *const *executor, const {c} *offsets, const {c} *edges, size_t grain{params}) {{\n \
                    {setup}\n \
                    dn_parallel_args_{name} state={{ .first=0{init} }};\n \
                    dnp_dag(pool,offsets->data,offsets->len,edges->data,edges->len,grain,dn_parallel_visit_{name},&state); return 0;\n}}"
                )
                .unwrap();
            }
        }
        if let Some((scalar, lanes)) = scatter {
            let offsets = c_type(&offsets);
            let dest = c_type(&Ty::Buffer(Box::new(Ty::Scalar(scalar))));
            let element = scalar.c();
            writeln!(out, "typedef struct {{ const uint32_t *offsets; {element} *out;{fields} }} dn_scatter_args_{name};\n\
                static void dn_scatter_visit_{name}(void *raw, size_t index) {{\n \
                dn_scatter_args_{name} *state=raw;\n \
                size_t first=state->offsets[index], count=state->offsets[index+1]-first;\n \
                {result} value={invoke};\n \
                if (count) memcpy(state->out+first,value.data,count*sizeof *state->out);\n}}\n\
                static uint8_t dn_scatter_into_{name}(dn_executor *const *executor, const {offsets} *offsets, size_t n, size_t grain, {dest} *output{params}) {{\n \
                {setup}\n \
                if (output->data && (const void *)output->data==(const void *)offsets->data) dn_fail(\"overlapping argument borrows\");\n \
                dnp_check_scatter(offsets->data,offsets->len,n,{lanes},output->len);\n \
                dn_scatter_args_{name} state={{ .offsets=offsets->data, .out=output->data{init} }};\n \
                dn_parallel_check(dn_parallel(pool,0,n,grain,dn_scatter_visit_{name},&state)); return 0;\n}}").unwrap();
        }
        if map {
            let c = c_type(&buffer);
            if !check::affine(&f.ret, &m.unit.records) {
                writeln!(
                    out,
                    "static uint8_t dn_parallel_into_{name}(dn_executor *const *executor, size_t first, size_t end, size_t grain, {c} *output{params}) {{\n \
                    {setup}\n \
                    if (end>first && end-first>output->len) dn_fail(\"parallel_map_into destination too short\");\n \
                    dn_parallel_args_{name} state={{ .first=first, .out=output->data{init} }};\n \
                    dn_parallel_check({run}); return 0;\n}}"
                )
                .unwrap();
            }
            writeln!(
                out,
                "static {c} dn_parallel_map_{name}({signature}) {{\n \
                {setup}\n \
                {c} output=dn_new_{}(end>first ? end-first : 0);\n \
                dn_parallel_args_{name} state={{ .first=first, .out=output.data{init} }};\n \
                unsigned status={run};\n \
                if (status!=2) {{ {}(&output); dn_parallel_check(status); }}\n \
                return output;\n}}",
                key(&buffer),
                drop_name(&buffer)
            )
            .unwrap();
        }
    }
    out
}
