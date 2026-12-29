// Typed single-writer compute kernels. DLM buffer reads use the invocation's own index.
use dlm_core::native::{Expr, Function, Mir, Op, Scalar, Stmt, Ty};
use std::{collections::BTreeMap, fmt::Write, fs, path::Path, process::Command};

const U32: Ty = Ty::Scalar(Scalar::U32);
const INDEX: Ty = Ty::Scalar(Scalar::USize);

#[derive(Clone)]
struct Scope {
    index: String,
    buffers: BTreeMap<String, String>,
    vars: BTreeMap<String, String>,
}

fn literal(text: &str) -> Option<u32> {
    let s = text.replace('_', "");
    if let Some(hex) = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
        u32::from_str_radix(hex, 16).ok()
    } else {
        s.parse().ok()
    }
}

impl Scope {
    fn expr(&self, e: &Expr) -> Result<String, String> {
        let bad = || {
            format!("line {}: expected U32, Bool or a read at the current index; checked arithmetic requires explicit wrapping operations", e.line)
        };
        if *e.ty() != U32 && *e.ty() != Ty::Bool {
            return Err(bad());
        }
        Ok(match &e.op {
            Op::Number(s) => format!("{}u", literal(s).ok_or_else(bad)?),
            Op::Bool(x) => x.to_string(),
            Op::Name(n) => self.vars.get(n).ok_or_else(bad)?.clone(),
            Op::Index(a, i) | Op::IndexProven(a, i) => {
                let (Op::Name(n), Op::Name(at)) = (&a.op, &i.op) else {
                    return Err(bad());
                };
                if at != &self.index || *i.ty() != INDEX {
                    return Err(bad());
                }
                self.buffers.get(n).ok_or_else(bad)?.clone()
            }
            Op::Unary(op, x) if matches!(op.as_str(), "!" | "~") => {
                format!("({op}{})", self.expr(x)?)
            }
            Op::Binary(op, a, b)
                if matches!(
                    op.as_str(),
                    "==" | "!=" | "<" | "<=" | ">" | ">=" | "&&" | "||" | "&" | "|" | "^"
                ) =>
            {
                format!("({} {op} {})", self.expr(a)?, self.expr(b)?)
            }
            Op::Binary(op, a, b)
                if matches!(op.as_str(), "<<" | ">>")
                    && matches!(&b.op,Op::Number(s) if literal(s).is_some_and(|v|v<32)) =>
            {
                format!("({} {op} {})", self.expr(a)?, self.expr(b)?)
            }
            Op::Call(n, _, args) => match (n.as_str(), args.as_slice()) {
                ("U32" | "cast", [x]) if matches!(&x.op,Op::Name(k) if k==&self.index) => {
                    "idx".into()
                }
                ("U32" | "cast", [x]) if *x.ty() == U32 => self.expr(x)?,
                ("wrapping_add" | "wrapping_sub" | "wrapping_mul", [a, b]) => {
                    let op = match n.as_str() {
                        "wrapping_add" => "+",
                        "wrapping_sub" => "-",
                        _ => "*",
                    };
                    format!("({} {op} {})", self.expr(a)?, self.expr(b)?)
                }
                _ => return Err(bad()),
            },
            _ => return Err(bad()),
        })
    }

    fn block(&mut self, body: &[Stmt], out: &mut String) -> Result<(), String> {
        for stmt in body {
            match stmt {
                Stmt::Let {
                    name,
                    ty,
                    value,
                    mutable: false,
                    line,
                } if *ty == U32 || *ty == Ty::Bool => {
                    let code = self.expr(value)?;
                    let id = format!("v{}", self.vars.len());
                    if name == &self.index
                        || self.buffers.contains_key(name)
                        || self.vars.insert(name.clone(), id.clone()).is_some()
                    {
                        return Err(format!("line {line}: shadowing is unsupported in a kernel"));
                    }
                    let t = if *ty == U32 { "uint" } else { "bool" };
                    writeln!(out, "{t} {id}={code};").unwrap();
                }
                Stmt::If(cond, yes, no) => {
                    writeln!(out, "if({}){{", self.expr(cond)?).unwrap();
                    self.clone().block(yes, out)?;
                    out.push_str("}else{\n");
                    self.clone().block(no, out)?;
                    out.push_str("}\n");
                }
                Stmt::Return(Some(x), _) => writeln!(out, "return {};", self.expr(x)?).unwrap(),
                _ => {
                    return Err("kernel requires immutable bindings, branches and one result per invocation".into());
                }
            }
        }
        Ok(())
    }
}

fn function<'a>(m: &'a Mir, name: &str) -> Result<&'a Function, String> {
    let f = m
        .unit
        .functions
        .iter()
        .find(|f| f.name == name)
        .ok_or_else(|| format!("unknown native kernel {name}"))?;
    if f.unsafe_
        || f.async_
        || !f.guarantees.contains("ThreadSafe")
        || f.ret != U32
        || !matches!(f.params.first(),Some((_,t)) if *t==INDEX)
    {
        return Err(format!("{name}: expected a safe synchronous ThreadSafe function (USize, &Buffer<U32>..., U32...) -> U32"));
    }
    Ok(f)
}

// An embedding can keep its own storage layout, bindings and command buffer.
// Buffer parameters become values loaded by the caller at the logical index.
fn compact_include(m: &Mir, name: &str, scatter: Option<&str>) -> Result<String, String> {
    let mut out = String::from("// Generated by dlm build --spirv-mode compact-include\n");
    let target = scatter.ok_or("compact-include requires --spirv-scatter")?;
    for (entry, symbol) in [(name, "dlmPredicate"), (target, "dlmProject")] {
        let f = function(m, entry)?;
        let mut env = Scope {
            index: f.params[0].0.clone(),
            buffers: BTreeMap::new(),
            vars: BTreeMap::new(),
        };
        write!(out, "uint {symbol}(uint idx").unwrap();
        for (i, (arg, ty)) in f.params[1..].iter().enumerate() {
            write!(out, ",uint p{i}").unwrap();
            if *ty == U32 {
                env.vars.insert(arg.clone(), format!("p{i}"));
            } else if symbol == "dlmPredicate"
                && matches!(ty,Ty::Ref(q,false) if matches!(&**q,Ty::Buffer(item) if **item==U32))
            {
                env.buffers.insert(arg.clone(), format!("p{i}"));
            } else {
                return Err(format!("{entry}: use U32 captures and indexed U32 inputs for the predicate only"));
            }
        }
        if f.params.len() > 33 || env.buffers.len() > 3 {
            return Err(format!("{entry}: too many kernel arguments"));
        }
        out.push_str("){\n");
        env.block(f.body.as_deref().ok_or("kernel needs a body")?, &mut out)?;
        out.push_str("}\n");
    }
    out.push_str(COLLECTIVE);
    Ok(out)
}

fn shader(m: &Mir, name: &str, mode: &str, scatter: Option<&str>) -> Result<String, String> {
    let f = function(m, name)?;
    let collective = mode.strip_prefix("subgroup-").unwrap_or(mode);
    let parallel = collective != mode;
    if !matches!(collective, "scan" | "reduce" | "compact")
        && !matches!(mode, "map" | "mask" | "subgroup")
    {
        return Err("expected map, mask, subgroup, [subgroup-]reduce, [subgroup-]scan or [subgroup-]compact".into());
    }
    let mut env = Scope {
        index: f.params[0].0.clone(),
        buffers: BTreeMap::new(),
        vars: BTreeMap::new(),
    };
    let mut s = String::from("#version 450\n");
    if mode == "subgroup" {
        s.push_str("#extension GL_KHR_shader_subgroup_basic : require\n#extension GL_KHR_shader_subgroup_ballot : require\n");
    } else if parallel {
        s.push_str("#extension GL_KHR_shader_subgroup_basic : require\n#extension GL_KHR_shader_subgroup_arithmetic : require\n");
        if collective != "reduce" {
            s.push_str("#extension GL_KHR_shader_subgroup_shuffle : require\n");
        }
        s.push_str("#define DLM_SUBGROUP\n");
    }
    s.push_str("layout(local_size_x=64) in;\n");
    let mut push = String::from("layout(push_constant,std430) uniform Args{uint count;");
    // Reject multidimensional dispatches, overflowing group indices and
    // short descriptors before any lane writes.
    let mut valid = String::from(
        "gl_NumWorkGroups.y==1u && gl_NumWorkGroups.z==1u && gl_WorkGroupID.x<0x4000000u",
    );
    for (arg, t) in &f.params[1..] {
        if *t == U32 {
            let i = env.vars.len();
            write!(push, "uint p{i};").unwrap();
            env.vars.insert(arg.clone(), format!("pc.p{i}"));
        } else if matches!(t,Ty::Ref(q,false) if matches!(&**q,Ty::Buffer(item) if **item==U32)) {
            let i = env.buffers.len();
            env.buffers.insert(arg.clone(), format!("src{i}.v[idx]"));
            writeln!(
                s,
                "layout(set=0,binding={i},std430) readonly buffer In{i}{{uint v[];}} src{i};"
            )
            .unwrap();
            write!(valid, " && pc.count<=uint(src{i}.v.length())").unwrap();
        } else {
            return Err(format!(
                "unsupported kernel parameter {arg}; use U32 or &Buffer<U32>"
            ));
        }
    }
    let binding = env.buffers.len();
    let mut constants = env.vars.len();
    let mut projection = String::new();
    if let Some(target) = scatter {
        if collective != "compact" {
            return Err("--spirv-scatter requires compact or subgroup-compact".into());
        }
        let project = function(m, target)?;
        let mut scope = Scope {
            index: project.params[0].0.clone(),
            buffers: BTreeMap::new(),
            vars: BTreeMap::new(),
        };
        for (arg, t) in &project.params[1..] {
            if *t != U32 {
                return Err(format!("{target}: scatter captures must be U32 scalars"));
            }
            write!(push, "uint p{constants};").unwrap();
            scope.vars.insert(arg.clone(), format!("pc.p{constants}"));
            constants += 1;
        }
        projection.push_str("uint project(uint idx){\n");
        scope.block(
            project.body.as_deref().ok_or("scatter needs a body")?,
            &mut projection,
        )?;
        projection.push_str("}\n");
    } else if collective == "compact" {
        projection.push_str("#define project(i) (i)\n");
    }
    if binding > 3 || constants > 31 {
        return Err("at most 3 input buffers and 31 push parameters".into());
    }
    writeln!(s,"{push}}} pc;\nlayout(set=0,binding={binding},std430) writeonly buffer Out{{uint v[];}} dst;").unwrap();
    if collective == "compact" {
        if binding > 2 {
            return Err(
                "compact needs one extra binding for offsets; at most 2 input buffers".into(),
            );
        }
        writeln!(
            s,
            "layout(set=0,binding={},std430) readonly buffer Bases{{uint v[];}} bases;",
            binding + 1
        )
        .unwrap();
    }
    s.push_str(&projection);
    s.push_str("uint kernel(uint idx){\n");
    env.block(f.body.as_deref().ok_or("kernel needs a body")?, &mut s)?;
    writeln!(s, "}}\nbool valid(){{return {valid};}}").unwrap();
    if mode == "map" {
        s.push_str("void main(){uint i=gl_GlobalInvocationID.x;if(valid() && pc.count<=uint(dst.v.length()) && i<pc.count) dst.v[i]=kernel(i);}\n");
        return Ok(s);
    }
    if matches!(collective, "reduce" | "scan" | "compact") {
        writeln!(s, "#define DLM_{}", collective.to_ascii_uppercase()).unwrap();
        s.push_str(COLLECTIVE);
        s.push_str(COLLECTIVE_MAIN);
        return Ok(s);
    }
    if mode == "subgroup" {
        s.push_str("shared uint parts[64];\n");
    }
    s.push_str(
        r#"
shared uint words[2];
void storeWord(uint w, uint bits) {
    if (w<uint(dst.v.length()) && w*32u<pc.count) dst.v[w]=bits;
}
void main(){
    if(!valid() || pc.count==0u || (pc.count-1u)/32u>=uint(dst.v.length())) return;
    uint lane=gl_LocalInvocationIndex;
    uint base=gl_WorkGroupID.x*64u;
"#,
    );
    if mode == "subgroup" {
        // Logical positions follow subgroup IDs, independent of the local invocation order.
        s.push_str(
            r#"
    if(gl_NumSubgroups*gl_SubgroupSize==64u){
        uint pos=gl_SubgroupID*gl_SubgroupSize;
        uint idx=base+pos+gl_SubgroupInvocationID;
        bool keep=false;
        if(idx<pc.count) keep=kernel(idx)!=0u;
        uvec4 votes=subgroupBallot(keep);
        if(gl_SubgroupSize<32u){
            if(subgroupElect()) parts[gl_SubgroupID]=votes.x;
            barrier();
            if(lane<2u){
                uint perWord=32u/gl_SubgroupSize;
                uint bits=0u;
                for(uint j=0u;j<perWord;j++)
                    bits|=parts[lane*perWord+j]<<(j*gl_SubgroupSize);
                storeWord(base/32u+lane,bits);
            }
        }else if(subgroupElect()){
            storeWord((base+pos)/32u,votes.x);
            if(gl_SubgroupSize==64u) storeWord(base/32u+1u,votes.y);
        }
        return;
    }
"#,
        );
    }
    s.push_str(
        r#"
    if(lane<2u) words[lane]=0u;
    barrier();
    uint i=base+lane;
    if(i<pc.count && kernel(i)!=0u) atomicOr(words[lane/32u],1u<<(lane%32u));
    barrier();
    if(lane<2u) storeWord(base/32u+lane,words[lane]);
}
"#,
    );
    Ok(s)
}

// Reduction and scan are unsigned modulo 2^32. A full group of 64 logical
// lanes owns one segment, even on devices with a different subgroup width.
// Partial hardware subgroups retain the shared-memory algorithm.
const COLLECTIVE: &str = r#"
shared uint dlmTotals[64];
#ifdef DLM_COMPACT
shared uint blockCount;
#endif

uint dlmLane(){
#ifdef DLM_SUBGROUP
    if(gl_NumSubgroups*gl_SubgroupSize==64u)
        return gl_SubgroupID*gl_SubgroupSize+gl_SubgroupInvocationID;
#endif
    return gl_LocalInvocationIndex;
}

uint dlmScan(uint pos, uint value, uint wordsUsed){
    uint width=64u;
    uint part=pos;
    uint previous=0u;
#ifdef DLM_SUBGROUP
    if(gl_NumSubgroups*gl_SubgroupSize==64u){
        width=gl_NumSubgroups;
        part=gl_SubgroupID;
        uint k=gl_SubgroupInvocationID;
#ifdef DLM_REDUCE
        uint subsum=subgroupAdd(value);
        if(width==1u) return subsum;
        if(k==0u) dlmTotals[part]=subsum;
#else
        previous=subgroupInclusiveAdd(value);
        if(width==1u) return previous;
        if(k==gl_SubgroupSize-1u) dlmTotals[part]=previous;
#endif
        barrier();
        if(width<=gl_SubgroupSize){
            uint subtotal=k<width ? dlmTotals[k] : 0u;
#ifdef DLM_REDUCE
            return subgroupAdd(subtotal);
#else
            uint preceding=subgroupExclusiveAdd(subtotal);
            return previous+subgroupShuffle(preceding,part);
#endif
        }
    }else
#endif
    {
        width=wordsUsed;
        if(pos<width) dlmTotals[pos]=value;
        barrier();
    }
#ifdef DLM_REDUCE
    for(uint d=width/2u;d!=0u;d>>=1u){
        if(pos<d) dlmTotals[pos]+=dlmTotals[pos+d];
        barrier();
    }
    return dlmTotals[0];
#else
    // Scan either one value per invocation or the small set of subtotals
    // left when no single subgroup can process them all.
    for(uint d=1u;d<width;d<<=1u){
        uint delta=pos>=d && pos<width ? dlmTotals[pos-d] : 0u;
        barrier();
        if(pos<width) dlmTotals[pos]+=delta;
        barrier();
    }
#ifdef DLM_SUBGROUP
    if(gl_NumSubgroups*gl_SubgroupSize==64u && width!=64u)
        return previous+(part==0u ? 0u : dlmTotals[part-1u]);
#endif
    return pos<width ? dlmTotals[pos] : 0u;
#endif
}

"#;

const COLLECTIVE_MAIN: &str = r#"
void main(){
    uint g=gl_WorkGroupID.x;
    uint first=g*64u;
    if(!valid() || first>=pc.count) return;
    uint groups=(pc.count-1u)/64u+1u;
    uint cap=uint(dst.v.length());
#ifdef DLM_COMPACT
    if(groups>64u || uint(bases.v.length())<=groups || cap<pc.count) return;
#elif defined(DLM_SCAN)
    if(cap<pc.count || cap-pc.count<groups) return;
#else
    if(cap<groups) return;
#endif
    uint pos=dlmLane();
    uint i=first+pos;
    uint value=i<pc.count ? kernel(i) : 0u;
#ifdef DLM_COMPACT
    value=uint(value!=0u);
    // All groups validate the entire prefix concurrently. An invalid pair
    // contributes a high bit to the same scan, preventing conflicting stores
    // even for non-adjacent groups and forged or overflowing offsets.
    if(pos<groups){
        uint a=bases.v[pos], b=bases.v[pos+1u];
        if((pos==0u && a!=0u) || a>b || b>pc.count || b-a>min(64u,pc.count-pos*64u))
            value|=128u;
    }
#endif
    uint sum=dlmScan(pos,value,64u);
#ifdef DLM_REDUCE
    if(pos==0u) dst.v[g]=sum;
#elif defined(DLM_SCAN)
    if(i<pc.count) dst.v[i]=sum-value;
    if(pos==63u) dst.v[pc.count+g]=sum;
#else
    if(pos==63u) blockCount=sum;
    barrier();
    uint start=bases.v[g];
    if(blockCount<=64u && blockCount==bases.v[g+1u]-start && value==1u)
        dst.v[start+(sum-1u)]=project(i);
#endif
}
"#;

pub fn build(
    m: &Mir,
    name: &str,
    mode: &str,
    scatter: Option<&str>,
    file: &str,
) -> Result<(), String> {
    let output = Path::new(file);
    if mode == "compact-include" {
        if output.extension().and_then(|v| v.to_str()) != Some("glsl") {
            return Err("compact-include output must end in .glsl".into());
        }
        return fs::write(output, compact_include(m, name, scatter)?).map_err(|e| e.to_string());
    }
    let source = shader(m, name, mode, scatter)?;
    if output.extension().and_then(|v| v.to_str()) != Some("spv") {
        return Err("output must end in .spv".into());
    }
    static SERIAL: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let serial = SERIAL.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let folder = std::env::temp_dir().join(format!("dlm-kernel-{}-{serial}", std::process::id()));
    fs::create_dir(&folder).map_err(|e| e.to_string())?;
    let result = (|| {
        let input = folder.join("kernel.comp");
        let binary = folder.join("kernel.spv");
        fs::write(&input, source).map_err(|e| e.to_string())?;
        for tool in ["glslangValidator", "spirv-val"] {
            let mut cmd = Command::new(tool);
            if tool == "glslangValidator" {
                cmd.args(["-V", "-g0"]).arg(&input).arg("-o");
            }
            let r = cmd
                .arg(&binary)
                .args(["--target-env", "vulkan1.1"])
                .output()
                .map_err(|e| format!("{tool}: {e}"))?;
            if !r.status.success() {
                return Err(format!(
                    "{tool}: {}{}",
                    String::from_utf8_lossy(&r.stdout),
                    String::from_utf8_lossy(&r.stderr)
                ));
            }
        }
        let bytes = fs::read(&binary).map_err(|e| e.to_string())?;
        fs::write(output, bytes).map_err(|e| e.to_string())
    })();
    let _ = fs::remove_dir_all(folder);
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use dlm_core::{lower_program, parse_module, CheckPolicy, Program};

    fn checked(source: &str) -> Mir {
        let module = parse_module(source).unwrap();
        lower_program(&Program::single(module), CheckPolicy::default())
            .unwrap()
            .native
    }

    #[test]
    fn flags_kernel_has_one_output_and_subgroup_fallback() {
        let m = checked(include_str!("../../../lib/std/batch.dlm"));
        for mode in ["map", "mask", "subgroup"] {
            let s = shader(&m, "batch_match_flags", mode, None).unwrap();
            assert_eq!(s.matches("writeonly buffer").count(), 1);
            assert!(s.contains("binding=1") && s.contains("uint count;uint p0;uint p1;"));
            assert!(s.contains("pc.count<=uint(src0.v.length())"));
            assert_eq!(s.contains("subgroupBallot"), mode == "subgroup");
            assert_eq!(s.contains("atomicOr"), mode != "map");
        }
    }

    #[test]
    fn collective_bindings_and_capabilities() {
        let m = checked(include_str!("../../../lib/std/batch.dlm"));
        for op in ["reduce", "scan", "compact"] {
            for prefix in ["", "subgroup-"] {
                let mode = format!("{prefix}{op}");
                let s = shader(&m, "batch_match_flags", &mode, None).unwrap();
                assert!(s.contains(&format!("#define DLM_{}", op.to_ascii_uppercase())));
                assert!(s.contains("binding=1,std430) writeonly buffer Out"));
                assert_eq!(
                    s.contains("binding=2,std430) readonly buffer Bases"),
                    op == "compact"
                );
                assert_eq!(
                    s.contains("GL_KHR_shader_subgroup_arithmetic"),
                    !prefix.is_empty()
                );
                assert_eq!(
                    s.contains("GL_KHR_shader_subgroup_shuffle"),
                    !prefix.is_empty() && op != "reduce"
                );
            }
        }
        assert!(shader(&m, "batch_match_flags", "subgroup-map", None).is_err());
    }

    #[test]
    fn embedded_compaction_preserves_arguments_and_owns_no_descriptors() {
        let m = checked(include_str!("../../../lib/std/batch.dlm"));
        let s = compact_include(&m, "batch_match_flags", Some("batch_index_offset")).unwrap();
        assert!(s.contains("uint dlmPredicate(uint idx,uint p0,uint p1,uint p2)"));
        assert!(s.contains("uint v2=p0;") && s.contains("uint dlmProject(uint idx,uint p0,uint p1)"));
        assert!(s.contains("uint dlmScan(") && s.contains("subgroupInclusiveAdd"));
        assert!(!s.contains("layout(") && !s.contains("void main") && !s.contains("src0"));
        assert!(compact_include(&m, "batch_match_flags", None).is_err());
        assert!(compact_include(&m, "batch_read_u32", Some("batch_match_flags")).is_err());
    }

    #[test]
    fn fused_scatter_appends_scalar_captures_only() {
        let m = checked(include_str!("../../../lib/std/batch.dlm"));
        let emit = |mode, scatter| shader(&m, "batch_match_flags", mode, Some(scatter));
        for mode in ["compact", "subgroup-compact"] {
            let s = emit(mode, "batch_index_offset").unwrap();
            assert!(s.contains("uint count;uint p0;uint p1;uint p2;uint p3;"));
            assert!(s.contains("uint project(uint idx)"));
            assert!(s.contains("pc.p2") && s.contains("pc.p3"));
            assert_eq!(s.matches("layout(set=0,binding=").count(), 3);
            assert!(emit(mode, "batch_read_u32").unwrap_err().contains("scalar"));
            assert!(emit(mode, "absent").is_err());
        }
        assert!(emit("map", "batch_index_offset").is_err());
    }

    #[test]
    fn only_safe_indexed_reads_and_explicit_wrapping_math() {
        let m = checked(
            r#"module test.gpu
native {
    fn combine(i:USize,a:&Buffer<U32>,add:U32,b:&Buffer<U32>)->U32 guarantees(ThreadSafe){
        let value:U32=wrapping_add(a[i],add);
        return wrapping_mul(value,b[i]) ^ U32(i);
    }
    fn offset(i:USize,a:&Buffer<U32>)->U32 guarantees(ThreadSafe){return a[i+1];}
    fn checked_add(i:USize,a:&Buffer<U32>)->U32 guarantees(ThreadSafe){return a[i]+1;}
    fn sink(i:USize,a:&mut Buffer<U32>)->U32 guarantees(ThreadSafe){a[0]=0;return a[i];}
    fn unchecked(i:USize)->U32{return U32(i);}
    fn shifted(i:USize,a:&Buffer<U32>)->U32 guarantees(ThreadSafe){return a[i] << U32(i);}
    fn triple(i:USize,a:&Buffer<U32>,b:&Buffer<U32>,c:&Buffer<U32>)->U32 guarantees(ThreadSafe){return a[i]&b[i]&c[i];}
}"#,
        );
        let src = shader(&m, "combine", "map", None).unwrap();
        assert!(src.contains("binding=2") && src.contains("src1.v[idx]") && src.contains("pc.p0"));
        for f in [
            "absent",
            "offset",
            "checked_add",
            "sink",
            "unchecked",
            "shifted",
        ] {
            assert!(shader(&m, f, "map", None).is_err(), "{f}");
        }
        assert!(shader(&m, "combine", "bad-mode", None).is_err());
        assert!(shader(&m, "triple", "map", None).is_ok());
        assert!(shader(&m, "triple", "compact", None).is_err());
        assert!(shader(&m, "combine", "compact", Some("unchecked")).is_err());
    }
}
