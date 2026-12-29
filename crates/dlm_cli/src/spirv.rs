// Typed single-writer compute kernels. All buffer accesses use the invocation's own index.
use dlm_core::native::{Expr, Mir, Op, Scalar, Stmt, Ty};
use std::{collections::BTreeMap, fmt::Write, fs, path::Path, process::Command};

const U32: Ty = Ty::Scalar(Scalar::U32);
const INDEX: Ty = Ty::Scalar(Scalar::USize);

#[derive(Clone)]
struct Scope {
    index: String,
    buffers: BTreeMap<String, usize>,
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
                format!("src{}.v[idx]", self.buffers.get(n).ok_or_else(bad)?)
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

fn shader(m: &Mir, name: &str, mode: &str) -> Result<String, String> {
    let f = m
        .unit
        .functions
        .iter()
        .find(|f| f.name == name)
        .ok_or_else(|| format!("unknown native kernel {name}"))?;
    if !matches!(mode, "map" | "mask" | "subgroup") {
        return Err("expected map, mask or subgroup".into());
    }
    if f.unsafe_
        || f.async_
        || !f.guarantees.contains("ThreadSafe")
        || f.ret != U32
        || !matches!(f.params.first(),Some((_,t)) if *t==INDEX)
    {
        return Err("expected a safe synchronous ThreadSafe function (USize, &Buffer<U32>..., U32...) -> U32".into());
    }
    let mut env = Scope {
        index: f.params[0].0.clone(),
        buffers: BTreeMap::new(),
        vars: BTreeMap::new(),
    };
    let mut s = String::from("#version 450\n");
    if mode == "subgroup" {
        s.push_str("#extension GL_KHR_shader_subgroup_basic : require\n#extension GL_KHR_shader_subgroup_ballot : require\n");
    }
    s.push_str("layout(local_size_x=64) in;\n");
    let mut push = String::from("layout(push_constant,std430) uniform Args{uint count;");
    // Each invocation owns a single output. Reject multidimensional dispatches,
    // overflowing group indices and short descriptors before any lane writes.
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
            env.buffers.insert(arg.clone(), i);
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
    if binding > 3 || env.vars.len() > 31 {
        return Err("at most 3 input buffers and 31 push parameters".into());
    }
    writeln!(s,"{push}}} pc;\nlayout(set=0,binding={binding},std430) writeonly buffer Out{{uint v[];}} dst;").unwrap();
    s.push_str("uint kernel(uint idx){\n");
    env.block(f.body.as_deref().ok_or("kernel needs a body")?, &mut s)?;
    writeln!(s, "}}\nbool valid(){{return {valid};}}").unwrap();
    if mode == "map" {
        s.push_str("void main(){uint i=gl_GlobalInvocationID.x;if(valid() && pc.count<=uint(dst.v.length()) && i<pc.count) dst.v[i]=kernel(i);}\n");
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

pub fn build(m: &Mir, name: &str, mode: &str, file: &str) -> Result<(), String> {
    let source = shader(m, name, mode)?;
    let output = Path::new(file);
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
            let s = shader(&m, "batch_match_flags", mode).unwrap();
            assert_eq!(s.matches("writeonly buffer").count(), 1);
            assert!(s.contains("binding=1") && s.contains("uint count;uint p0;uint p1;"));
            assert!(s.contains("pc.count<=uint(src0.v.length())"));
            assert_eq!(s.contains("subgroupBallot"), mode == "subgroup");
            assert_eq!(s.contains("atomicOr"), mode != "map");
        }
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
}"#,
        );
        let src = shader(&m, "combine", "map").unwrap();
        assert!(src.contains("binding=2") && src.contains("src1.v[idx]") && src.contains("pc.p0"));
        for f in [
            "absent",
            "offset",
            "checked_add",
            "sink",
            "unchecked",
            "shifted",
        ] {
            assert!(shader(&m, f, "map").is_err(), "{f}");
        }
        assert!(shader(&m, "combine", "bad-mode").is_err());
    }
}
