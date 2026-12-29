fn simd_cap(name: &str) -> String {
    format!("(UINT64_C(1)<<{})", simd::feature_id(name).unwrap())
}
fn simd_runtime(out: &mut String, m: &Mir) {
    use simd::{Register::*, State::*};
    out.push_str(
        r#"
#if DN_X86
#include <cpuid.h>
#endif
static inline bool dn_simd_disjoint(const void *p,const void *q,size_t bytes){
    uintptr_t a=(uintptr_t)p,b=(uintptr_t)q;
    return a==b || (a>b?a-b:b-a)>=bytes;
}
static uint64_t dn_simd_caps(void){
    static DN_TLS uint64_t cache;
    if(cache)return cache;
    uint64_t bits=UINT64_C(1)<<63;
#if DN_X86
    unsigned a,b,c,d,one_c,one_d,b7=0,c7=0,d7=0,a71=0;
    const unsigned max=__get_cpuid_max(0,NULL);
    if(!max || DN_CPU_PROFILE==1)return bits;
    __cpuid(1,a,b,one_c,one_d);
    unsigned xcr=0;
    if((one_c & 0x18000000u)==0x18000000u){
        __asm__ volatile("xgetbv":"=a"(xcr),"=d"(d):"c"(0));
    }
    if(max>=7){
        __cpuid_count(7,0,a,b7,c7,d7);
        if(a>=1)__cpuid_count(7,1,a71,b,c,d);
    }
    const bool ymm=(xcr&6)==6;
    const bool zmm=ymm && (xcr&0xe0)==0xe0 && (b7&(1u<<16));
"#,
    );
    for &(name, reg, bit, state) in simd::FEATURES {
        let reg = match reg {
            OneC => "one_c",
            OneD => "one_d",
            SevenB => "b7",
            SevenC => "c7",
            SevenD => "d7",
            SevenOneA => "a71",
        };
        let os = match state {
            Base => "1",
            Ymm => "ymm",
            Zmm => "zmm",
        };
        let cap = if name == "sse2" {
            2
        } else if state == Zmm {
            4
        } else {
            3
        };
        writeln!(out,"    if((!DN_CPU_PROFILE || DN_CPU_PROFILE>={cap}) && {os} && ({reg}&(1u<<{bit})))bits|={};",simd_cap(name)).unwrap();
    }
    out.push_str("#endif\n    cache=bits;return bits;\n}\n");
    writeln!(out,"static int dn_cpu_profile(void){{uint64_t f=dn_simd_caps();return f&{}?4:f&{}?3:f&{}?2:1;}}",
        simd_cap("avx512f"),simd_cap("avx2"),simd_cap("sse2")).unwrap();
    out.push_str("#define DN_SIMD_BYTES 16\n#define DN_SIMD_FUSED 0\n");
    let mut used = BTreeSet::new();
    let mut half = all_types(m).iter().any(|t| t.half_format().is_some());
    let mut vnni = false;
    let mut compress32 = false;
    for f in &m.unit.functions {
        if let Some(b) = &f.body {
            simd::visit(b, &mut |op, e, args| {
                if let Some(inst) = op.instruction() {
                    used.insert((op, if inst.immediate { simd::imm8(args) } else { 0 }));
                }
                vnni |= op == SimdOp::DotU8I8;
                compress32 |= op == SimdOp::Compress
                    && matches!(e.ty().simd_storage(), Some((s, 8 | 16)) if s.bits() == 32);
                half |= matches!(
                    op,
                    SimdOp::Half | SimdOp::Bfloat | SimdOp::FromHalf | SimdOp::FromBfloat
                );
            });
        }
    }
    if half {
        out.push_str(include_str!("simd_half.c"));
    }
    if compress32 {
        simd_compress_table(out);
    }
    if vnni {
        out.push_str(r#"
__attribute__((target("avx512vnni"))) static void dn_dot_u8_i8_512(void *dst,const void *acc,const void *u,const void *i){
    __m512i a,b,c;memcpy(&a,acc,64);memcpy(&b,u,64);memcpy(&c,i,64);
    a=_mm512_dpbusd_epi32(a,b,c);memcpy(dst,&a,64);
}
"#);
    }
    for (op, imm) in used {
        let i = op.instruction().unwrap();
        let name = op.name();
        let mut params = String::new();
        let mut loads = String::new();
        let mut args = Vec::new();
        let reg = format!("__m{}i", i.bits);
        for k in 0..i.operands.len() {
            write!(params, ",const void *p{k}").unwrap();
            write!(loads, "{reg} x{k};memcpy(&x{k},p{k},sizeof x{k});").unwrap();
            args.push(format!("x{k}"));
        }
        if i.immediate {
            args.push(imm.to_string())
        }
        writeln!(out,"__attribute__((target(\"{}\"))) static void dn_ins_{name}_{imm}(void *dst{params}){{{loads}{reg} r={}({});memcpy(dst,&r,sizeof r);}}",
            i.feature,i.intrinsic,args.join(",")).unwrap();
    }
}

// One 2 KiB table per translation unit. Sign extension gives each padding
// index an all-ones dword, so the permuted tail can be cleared in parallel.
fn simd_compress_table(out: &mut String) {
    out.push_str(
        r#"
#if DN_X86 && (!DN_CPU_PROFILE || DN_CPU_PROFILE >= 3)
static const int8_t dn_compress8_index[256][8] = {
"#,
    );
    for mask in 0u8..=255 {
        let lanes = (0..8).filter(|i| mask & (1 << i) != 0);
        out.push('{');
        for lane in lanes.chain(std::iter::repeat(-1)).take(8) {
            write!(out, "{lane},").unwrap();
        }
        out.push_str("},\n");
    }
    out.push_str(
        r#"};
__attribute__((target("avx2"))) static inline __m256i dn_compress8x32(const void *src,uint8_t mask){
    __m256i x;memcpy(&x,src,32);
    __m128i row=_mm_setzero_si128();memcpy(&row,dn_compress8_index[mask],8);
    __m256i index=_mm256_cvtepi8_epi32(row);
    x=_mm256_permutevar8x32_epi32(x,index);
    return _mm256_andnot_si256(_mm256_srai_epi32(index,31),x);
}
#endif
"#,
    );
}

// Specialize a whole kernel, never the struct ABI of its arguments. The
// width is a ceiling. Short vectors stay narrow even on a wider host.
fn simd_function(out: &mut String, f: &Function, loop_bytes: usize, body: &str) {
    use SimdOp::*;
    let (mut width, mut bw, mut fma) = (loop_bytes, false, false);
    if let Some(b) = &f.body {
        simd::visit(b, &mut |op, e, args| {
            if op.instruction().is_some() || matches!(op, Profile | Has | Lut) {
                return;
            }
            for t in args.iter().map(Expr::ty).chain(std::iter::once(e.ty())) {
                if let Some((s, n)) = t.simd_storage() {
                    width = width.max(s.bits() as usize * n / 8);
                    bw |= s.bits() < 32;
                }
            }
            fma |= op == Fma;
        });
    }
    let base = cname(&f.name);
    let definition = |name: &str| format!("static {} {{\n{body}\n}}\n", signature(f, name));
    if width < 32 && !fma {
        out.push_str(&definition(&base));
        return;
    }
    let scalar = format!("dn_baseline_{}", f.name);
    out.push_str(&definition(&scalar));
    let mut choices = String::new();
    for bytes in [32, 64] {
        if bytes > width && !(bytes == 32 && fma) {
            continue;
        }
        let mut isa = vec!["avx2"];
        if bytes == 64 {
            isa.push("avx512f");
            if bw {
                isa.push("avx512bw")
            }
        }
        if fma {
            isa.push("fma")
        }
        let required = isa
            .iter()
            .map(|x| simd_cap(x))
            .collect::<Vec<_>>()
            .join("|");
        let name = format!("dn_v{bytes}_{}", f.name);
        let level = if bytes == 32 { 3 } else { 4 };
        let guard = format!("#if DN_X86 && (!DN_CPU_PROFILE || DN_CPU_PROFILE>={level})");
        writeln!(out,"{guard}\n#undef DN_SIMD_BYTES\n#define DN_SIMD_BYTES {bytes}\n#undef DN_SIMD_FUSED\n#define DN_SIMD_FUSED {}\n__attribute__((target(\"{}\")))\n{}#endif",
            usize::from(fma),isa.join(","),definition(&name)).unwrap();
        writeln!(
            choices,
            "{guard}\n if((features&({required}))==({required}))impl={name};\n#endif"
        )
        .unwrap();
    }
    let argv = f
        .params
        .iter()
        .map(|(n, _)| local(n))
        .collect::<Vec<_>>()
        .join(",");
    writeln!(out,"#undef DN_SIMD_BYTES\n#define DN_SIMD_BYTES 16\n#undef DN_SIMD_FUSED\n#define DN_SIMD_FUSED 0\nstatic {} {{
#if !DN_X86 || DN_CPU_PROFILE==1 || DN_CPU_PROFILE==2
 return {scalar}({argv});
#else
 static DN_TLS __typeof__(&{base}) cached;
 __typeof__(&{base}) impl=cached;
 if(!impl){{
    uint64_t features=dn_simd_caps();
    impl={scalar};
{choices}
    cached=impl;
 }}
 return impl({argv});
#endif
}}",signature(f,&base)).unwrap();
}

fn simd_binary_c(op: SimdOp, s: Scalar, x: &str, y: &str) -> String {
    use SimdOp::*;
    let op = op.scalar();
    let t = s.name();
    let c = s.c();
    if let Some(sym) = op.compare() {
        return format!("({x}{sym}{y})");
    }
    if s.float() {
        if let Some(sym) = match op {
            Add => Some("+"),
            Sub => Some("-"),
            Mul => Some("*"),
            Div => Some("/"),
            _ => None,
        } {
            return format!("({x}{sym}{y})");
        }
    }
    let suffix = match op {
        Add => "add",
        Sub => "sub",
        Mul => "mul",
        Div => "div",
        Rem => "mod",
        Shl => "shl",
        Shr => "shr",
        WrapAdd => "wrap_add",
        WrapSub => "wrap_sub",
        WrapMul => "wrap_mul",
        SatAdd => "sat_add",
        SatSub => "sat_sub",
        SatMul => "sat_mul",
        And => return format!("({x}&{y})"),
        Or => return format!("({x}|{y})"),
        Xor => return format!("({x}^{y})"),
        AndNot => return format!("({x}&~{y})"),
        Min => return format!("({y}<{x}?{y}:{x})"),
        Max => return format!("({y}>{x}?{y}:{x})"),
        Avg | AvgRound => {
            return format!(
                "(({c})(((__int128){x}+(__int128){y}+{})>>1))",
                usize::from(op == AvgRound)
            )
        }
        Rotl | Rotr => {
            let b = s.bits();
            let mask = b - 1;
            let sign = if op == Rotr { "-" } else { "" };
            return format!("({{uint64_t w=(uint{b}_t){x};unsigned k={sign}(unsigned){y}&{mask};dn_{t}_bits((w<<k)|(w>>((-k)&{mask})));}})");
        }
        _ => unreachable!(),
    };
    format!("dn_{t}_{suffix}({x},{y})")
}
fn simd_unary_c(op: SimdOp, s: Scalar, x: &str) -> String {
    use SimdOp::*;
    let t = s.name();
    let b = s.bits();
    let u = format!("((uint{b}_t){x})");
    let suffix = if s == Scalar::F32 { "f" } else { "" };
    match op {
        Neg if s.float() => format!("(-{x})"),
        Neg => format!("dn_{t}_neg({x})"),
        Abs if s.signed() => format!("({x}<0?dn_{t}_neg({x}):{x})"),
        Abs if !s.float() => x.into(),
        Not => format!("(~{x})"),
        Popcnt => format!("__builtin_popcountll({u})"),
        Clz => format!("({u}?__builtin_clzll({u})-{}:{b})", 64 - b),
        Ctz => format!("({u}?__builtin_ctzll({u}):{b})"),
        SwapBytes if b == 8 => x.into(),
        SwapBytes => format!("dn_{t}_bits(__builtin_bswap{b}({u}))"),
        IsZero => format!("({x}==0)"),
        IsNegZero => format!("({x}==0&&signbit({x}))"),
        IsSubnormal => format!("(fpclassify({x})==FP_SUBNORMAL)"),
        IsNormal | IsNan | IsInf | IsFinite | SignBit => {
            let f = op.name().trim_start_matches("simd_").replace('_', "");
            format!("({f}({x})!=0)")
        }
        _ => {
            // nearbyint depends on the caller's floating-point environment.
            if op == RoundEven {
                return format!("({{ {ty} a={x},t=trunc{suffix}(a); isfinite(a)&&fabs{suffix}(a-t)==0.5&&fmod{suffix}(t,2)==0?t:round{suffix}(a); }})",ty=s.c());
            }
            let f = match op {
                Abs => "fabs",
                _ => op.name().trim_start_matches("simd_"),
            };
            format!("{f}{suffix}({x})")
        }
    }
}

// Mask lane i is bit (i % 64) of word i / 64. High padding is always zero.
fn simd_mask_c(op: SimdOp, v: &[String], n: usize, c: &str) -> String {
    use SimdOp::*;
    let (a, b, d) = (
        v.first().map_or("", String::as_str),
        v.get(1).map_or("", String::as_str),
        v.get(2).map_or("", String::as_str),
    );
    let words = n.div_ceil(64);
    let tail = format!("(UINT64_MAX>>{})", (64 - n % 64) % 64);
    let x = format!("{a}.bits[i]");
    let y = format!("{b}.bits[i]");
    let z = format!("{d}.bits[i]");
    let val = match op {
        MaskOut => return format!("{a}.bits[0]"),
        MaskTest => return format!("({{dn_index({b},{n});({a}.bits[{b}/64]>>({b}%64))&1;}})"),
        MaskAny | MaskEvery | MaskEmpty | MaskCount | MaskFirst | MaskLast => {
            let mut s = String::new();
            for j in 0..words {
                let word = format!("{a}.bits[{j}]");
                let piece = match op {
                    MaskFirst => format!("({word}?{}+__builtin_ctzll({word}):", 64 * j),
                    MaskLast => format!("({word}?{}-__builtin_clzll({word}):", 64 * j + 63),
                    MaskCount => format!("__builtin_popcountll({word})+"),
                    MaskEvery => format!(
                        "({word}=={})&&",
                        if j == words - 1 { &tail } else { "UINT64_MAX" }
                    ),
                    _ => format!("{word}|"),
                };
                if op == MaskLast {
                    s.insert_str(0, &piece)
                } else {
                    s.push_str(&piece)
                }
            }
            return match op {
                MaskFirst | MaskLast => format!("({s}{n}{})", ")".repeat(words)),
                MaskEvery => format!("({s}1)"),
                MaskCount => format!("({s}0)"),
                MaskAny => format!("(({s}0)!=0)"),
                _ => format!("(({s}0)==0)"),
            };
        }
        MaskAll => "UINT64_MAX".into(),
        MaskNone => "0".into(),
        MaskBits => a.into(),
        MaskNot => format!("~{x}"),
        MaskAnd => format!("{x}&{y}"),
        MaskOr => format!("{x}|{y}"),
        MaskXor => format!("{x}^{y}"),
        MaskAndNot => format!("{x}&~{y}"),
        MaskSelect => format!("({x}&{y})|(~{x}&{z})"),
        MaskCountIn | MaskRange | MaskSuffix => {
            let lo = match op {
                MaskRange => a.to_string(),
                MaskSuffix => format!("({a}>={n}?0:{n}-{a})"),
                _ => "0".into(),
            };
            let hi = match op {
                MaskRange => b.to_string(),
                MaskSuffix => n.to_string(),
                _ => a.to_string(),
            };
            let below = |k: String| {
                format!("({k}<=64*i?0:{k}>=64*i+64?UINT64_MAX:(UINT64_C(1)<<({k}-64*i))-1)")
            };
            format!("{} & ~{}", below(hi), below(lo))
        }
        MaskShl | MaskShr => {
            let (cond, index) = if op == MaskShl {
                (format!("{b}<=i"), format!("i-{b}"))
            } else {
                (format!("{b}<{n}-i"), format!("i+{b}"))
            };
            return format!("({{{c} r={{0}};for(size_t i=0;i<{n};i++)if({cond}){{size_t j={index};r.bits[i/64]|=(({a}.bits[j/64]>>(j%64))&1)<<(i%64);}} r;}})");
        }
        _ => unreachable!(),
    };
    format!(
        "({{{c} r;for(size_t i=0;i<{words};i++)r.bits[i]={val};r.bits[{}]&={tail};r;}})",
        words - 1
    )
}

fn simd_memory_c(op: SimdOp, args: &[Expr], v: &[String], ret: &Ty) -> String {
    let Ty::Ref(storage, _) = args[0].ty() else {
        unreachable!()
    };
    let len = match &**storage {
        Ty::Array(_, n) => n.to_string(),
        _ => format!("{}->len", v[0]),
    };
    let t = if op.writes() {
        args.last().unwrap().ty()
    } else {
        ret
    };

    let addr = &v[0];
    let off = &v[1];
    let active = if op.masked() {
        format!("(({}.bits[i/64]>>(i%64))&1)", v[2])
    } else {
        "1".into()
    };
    let (check, index) = if op.indexed() {
        (format!("{off}.data[i]>=len"), format!("{off}.data[i]"))
    } else {
        (format!("{off}>=len||i>=len-{off}"), format!("{off}+i"))
    };
    let (s, n) = t.simd_storage().unwrap();
    let mut prologue = format!("size_t len={len};");
    let mut end = String::new();
    if !op.indexed() {
        let fast = simd_masked_memory(op, s, n, v);
        end = simd_end_guards(&fast);
        prologue.push_str(&fast);
    }
    write!(
        prologue,
        "for(size_t i=0;i<{n};i++)if({active}&&({check}))dn_fail(\"SIMD memory out of bounds\");"
    )
    .unwrap();
    if op.indexed() && matches!(args[1].ty(), Ty::Simd(Scalar::U32, _)) {
        let width = n * s.bits() as usize;
        if width == 512 {
            prologue.push_str(&simd_indexed_c(op, s, n, v));
        }
        if width >= 256 && !op.writes() {
            prologue.push_str(&simd_gather_avx2(op, s, n, v));
        }
    }
    if op.writes() {
        let src = v.last().unwrap();
        format!("({{{prologue}for(size_t i=0;i<{n};i++)if({active}){addr}->data[{index}]={src}.data[i];{end}0;}})")
    } else {
        let init = if op.merge() { v[3].as_str() } else { "{0}" };
        format!("({{{} r={init};{prologue}for(size_t i=0;i<{n};i++)if({active})r.data[i]={addr}->data[{index}];{end}r;}})",c_type(ret))
    }
}

fn simd_pack_c(
    op: SimdOp,
    v: &[String],
    s: Scalar,
    d: Scalar,
    n: usize,
    m: usize,
    c: &str,
) -> String {
    use SimdOp::*;
    let a = &v[0];
    let mut fast = String::new();
    let x = match op {
        Half | FromHalf => {
            if n >= 8 {
                let intrinsic = if op == Half {
                    "dn_f16c_store"
                } else {
                    "dn_f16c_load"
                };
                fast=format!("\n#if DN_X86\nif(dn_simd_caps()&{}){intrinsic}(r.data,{a}.data,{n});else\n#endif\n",simd_cap("f16c"))
            }
            let f = if op == Half {
                "dn_pack_half"
            } else {
                "dn_unpack_half"
            };
            format!("{f}({a}.data[i])")
        }
        Bfloat => format!("dn_pack_bfloat({a}.data[i])"),
        FromBfloat => format!("dn_f32_from_bits((uint32_t){a}.data[i]<<16)"),
        Narrow => {
            let lo = if d.signed() {
                -(1i64 << (d.bits() - 1))
            } else {
                0
            };
            let hi = (1i64 << (d.bits() - u32::from(d.signed()))) - 1;
            format!(
                "({{__int128 x=i<{n}?{a}.data[i]:{}.data[i-{n}];x<{lo}?{lo}:x>{hi}?{hi}:x;}})",
                v[1]
            )
        }
        DotI16 => {
            let b = &v[1];
            fast = simd_packed_int("madd_epi16", v, n * s.bits() as usize / 8);
            format!("dn_I32_bits((int64_t){a}.data[i*2]*{b}.data[i*2]+(int64_t){a}.data[i*2+1]*{b}.data[i*2+1])")
        }
        DotU8I8 => {
            if n == 16 {
                fast=format!("if(DN_SIMD_BYTES==64 && (dn_simd_caps()&{}))dn_dot_u8_i8_512(r.data,{a}.data,{}.data,{}.data);else ",simd_cap("avx512vnni"),v[1],v[2]);
            }
            format!("({{uint32_t sum=(uint32_t){a}.data[i];for(size_t j=4*i;j<4*i+4;j++)sum+=(uint32_t)((int){}.data[j]*{}.data[j]);dn_I32_bits(sum);}})",v[1],v[2])
        }
        _ => unreachable!(),
    };
    format!(
        "({{{c} r;{fast}for(size_t i=0;i<{m};i++)r.data[i]={x};{}r;}})",
        simd_end_guards(&fast)
    )
}

// All loads into register values use memcpy, so neither alignment nor the
// effective type of a user buffer changes at an ISA boundary.
fn simd_packed_int(intrinsic: &str, v: &[String], bytes: usize) -> String {
    let mut out = String::new();
    for width in [64, 32, 16] {
        if width > bytes {
            continue;
        }
        let reg = format!("__m{}i", width * 8);
        let prefix = match width {
            16 => "_mm",
            32 => "_mm256",
            _ => "_mm512",
        };
        writeln!(out,"\n#if DN_CPU_PROFILE!=1 && DN_SIMD_BYTES>={width}\n{{for(size_t j=0;j<{bytes};j+={width}){{
            {reg} a,b;memcpy(&a,(const unsigned char*){}.data+j,{width});memcpy(&b,(const unsigned char*){}.data+j,{width});
            {reg} z={prefix}_{intrinsic}(a,b);memcpy((unsigned char*)r.data+j,&z,{width});}}}}\n#else",v[0],v[1]).unwrap();
    }
    out
}

fn simd_vector_c(op: SimdOp, s: Scalar, n: usize, v: &[String]) -> String {
    use SimdOp::*;
    let bytes = n * s.bits() as usize / 8;
    if matches!(op, SatAdd | SatSub | AvgRound) && s.bits() <= 16 && !(op == AvgRound && s.signed())
    {
        let verb = match op {
            SatAdd => "adds",
            SatSub => "subs",
            _ => "avg",
        };
        let ty = if s.signed() { "epi" } else { "epu" };
        return simd_packed_int(&format!("{verb}_{ty}{}", s.bits()), v, bytes);
    }
    let symbol = match op {
        Add if s.float() => "+",
        Sub if s.float() => "-",
        Mul if s.float() => "*",
        Div if s.float() => "/",
        WrapAdd => "+",
        WrapSub => "-",
        WrapMul => "*",
        And => "&",
        Or => "|",
        Xor => "^",
        AndNot => "& ~",
        _ => return String::new(),
    };
    let t = if s.float() {
        s.c().into()
    } else {
        format!("uint{}_t", s.bits())
    };
    format!("if(DN_CPU_PROFILE!=1){{
        typedef {t} V __attribute__((vector_size(DN_SIMD_BYTES<{bytes}?DN_SIMD_BYTES:{bytes})));
        for(size_t j=0;j<{bytes};j+=sizeof(V)){{
            V a,b;memcpy(&a,(const unsigned char*){}.data+j,sizeof a);memcpy(&b,(const unsigned char*){}.data+j,sizeof b);
            V z=a {symbol} b;memcpy((unsigned char*)r.data+j,&z,sizeof z);
        }}
    }}else ",v[0],v[1])
}

impl Emitter<'_> {
    fn simd(&mut self, op: SimdOp, types: &[Ty], args: &[Expr], ret: &Ty) -> String {
        use simd::Form;
        use SimdOp::*;
        if op == Splat && ret.half_format().is_none()
            || matches!(op, Load | LoadAligned | Store | StoreAligned | Lut)
        {
            return self.call(op.name(), types, args, ret);
        }
        let c = c_type(ret);
        let lanes = |t: &Ty| match t {
            Ty::Simd(_, n) | Ty::Simd16(_, n) | Ty::Mask(n) => *n,
            _ => unreachable!(),
        };
        let element = |t: &Ty| t.simd_storage().unwrap().0;
        let (p, v) = self.seq(args);
        let src_fmt = args.first().and_then(|a| a.ty().half_format());
        let pack = |x: &str| match ret.half_format() {
            Some(Float16::F16) => format!("dn_pack_half({x})"),
            Some(Float16::BF16) => format!("dn_pack_bfloat({x})"),
            None => x.to_string(),
        };
        let unpack = |x: &str| match src_fmt {
            Some(Float16::F16) => format!("dn_unpack_half({x})"),
            Some(Float16::BF16) => format!("dn_f32_from_bits((uint32_t)({x})<<16)"),
            None => x.to_string(),
        };
        let code = match op.form() {
            Form::Cpu if op == Profile => "dn_cpu_profile()".into(),
            Form::Cpu => {
                let Op::Text(name) = &args[0].op else {
                    unreachable!()
                };
                format!("((dn_simd_caps()&{})!=0)", simd_cap(name))
            }
            Form::Create if op == Lanes => lanes(&types[0]).to_string(),
            Form::Create if op == Zero => format!("({c}){{0}}"),
            Form::Create => {
                let n = lanes(ret);
                let x = if ret.half_format().is_some() {
                    pack(if op == Splat { &v[0] } else { "(float)i" })
                } else if element(ret).float() {
                    "i".into()
                } else {
                    format!("dn_{}_bits(i)", element(ret).name())
                };
                format!("({{{c} r;for(size_t i=0;i<{n};i++)r.data[i]={x};r;}})")
            }
            Form::X86 => {
                let inst = op.instruction().unwrap();
                let imm = if inst.immediate { simd::imm8(args) } else { 0 };
                let ptrs = v[..inst.operands.len()]
                    .iter()
                    .map(|x| format!(",{x}.data"))
                    .collect::<String>();
                let mut guard = simd_cap(inst.feature);
                if inst.bits == 512 {
                    guard.push('|');
                    guard.push_str(&simd_cap("avx2"))
                }
                format!("({{{c} r;if((dn_simd_caps()&({guard}))!=({guard}))dn_fail(\"unavailable SIMD feature: {}\");dn_ins_{}_{imm}(r.data{ptrs});r;}})",inst.feature,op.name())
            }
            Form::Memory => simd_memory_c(op, args, &v, ret),
            Form::Predicate => simd_mask_c(op, &v, lanes(ret), &c),
            Form::Mask => simd_mask_c(op, &v, lanes(args[0].ty()), &c),
            Form::Select => {
                let n = lanes(ret);
                let active = format!("(({}.bits[i/64]>>(i%64))&1)", v[0]);
                let a = &v[1];
                let body = match op {
                    Compress => format!("if({active})r.data[k++]={a}.data[i];"),
                    Expand => format!("if({active})r.data[i]={a}.data[k++];"),
                    Select => format!("r.data[i]={active}?{a}.data[i]:{}.data[i];", v[2]),
                    _ => {
                        let x = simd_binary_c(
                            op,
                            element(ret),
                            &format!("{}.data[i]", v[2]),
                            &format!("{}.data[i]", v[3]),
                        );
                        format!("r.data[i]={active}?{x}:{a}.data[i];")
                    }
                };
                let fast = simd_select_c(op, element(ret), n, &v);
                format!(
                    "({{{c} r={{0}};{fast}size_t k=0;for(size_t i=0;i<{n};i++){{{body}}}{}r;}})",
                    simd_end_guards(&fast)
                )
            }
            Form::Lane => {
                let n = lanes(args[0].ty());
                let (a, k) = (&v[0], &v[1]);
                match op{
                    Extract=>unpack(&format!("{a}.data[dn_index({k},{n})]")),
                    Insert=>format!("({{{c} r={a};r.data[dn_index({k},{n})]={};r;}})",pack(&v[2])),
                    _=>format!("({{{c} r;dn_index({k},{n});for(size_t i=0;i<{n};i++)r.data[i]={a}.data[{k}];r;}})")
                }
            }
            Form::Cast => {
                let (n, d, s) = (lanes(ret), element(ret), element(args[0].ty()));
                let a = &v[0];
                if op == Convert && (src_fmt.is_some() || ret.half_format().is_some()) {
                    let convert = match (src_fmt, ret.half_format()) {
                        (Some(Float16::F16), _) => FromHalf,
                        (Some(Float16::BF16), _) => FromBfloat,
                        (_, Some(Float16::F16)) => Half,
                        _ => Bfloat,
                    };
                    simd_pack_c(convert, &v, s, d, n, n, &c)
                } else if op == Bitcast {
                    format!("({{{c} r;memcpy(&r,&{a},sizeof r);r;}})")
                } else {
                    let x = if op == WidenHi {
                        format!("{a}.data[i+{n}]")
                    } else {
                        format!("{a}.data[i]")
                    };
                    let mut guard = String::new();
                    if op == Convert && !d.float() && s != d {
                        let hi = d.bits() - u32::from(d.signed());
                        let lo = if d.signed() {
                            format!("-(1.0L*0x1p{hi}L)")
                        } else {
                            "0".into()
                        };
                        let test = if s.float() {
                            format!("!isfinite({x})||truncl({x})!={x}||{x}<{lo}||(long double){x}>=0x1p{hi}L")
                        } else {
                            let min = if d.signed() {
                                format!("(-((__int128)1<<{hi}))")
                            } else {
                                "0".into()
                            };
                            format!("(__int128){x}<{min}||(__int128){x}>=((__int128)1<<{hi})")
                        };
                        guard = format!("if({test})dn_fail(\"numeric conversion out of range\");");
                    }
                    format!(
                        "({{{c} r;for(size_t i=0;i<{n};i++){{{guard}r.data[i]=({}){x};}}r;}})",
                        d.c()
                    )
                }
            }
            Form::Permute => {
                let n = lanes(ret);
                let a = &v[0];
                let idx = v.last().unwrap();
                let x = if op == Shuffle {
                    format!("j<{n}?{a}.data[j]:{}.data[j-{n}]", v[1])
                } else {
                    format!("{a}.data[j]")
                };
                let fast = if element(ret).bits() == element(args.last().unwrap().ty()).bits() {
                    simd_permute_c(op, element(ret).bits(), n, &v)
                } else {
                    String::new()
                };
                format!("({{{c} r;{fast}for(size_t i=0;i<{n};i++){{size_t j=dn_index({idx}.data[i],{});r.data[i]={x};}}{}r;}})",n*(v.len()-1),simd_end_guards(&fast))
            }
            Form::Pack => simd_pack_c(
                op,
                &v,
                element(args[0].ty()),
                element(ret),
                lanes(args[0].ty()),
                lanes(ret),
                &c,
            ),
            Form::Reduce | Form::Prefix => {
                let t = args[0].ty();
                let (s, n) = (element(t), lanes(t));
                let value = |k: &str| {
                    let a = format!("{}.data[{k}]", v[0]);
                    if op == Dot {
                        simd_binary_c(Mul, s, &a, &format!("{}.data[{k}]", v[1]))
                    } else {
                        a
                    }
                };
                let (mut init, mut step, mut output) = (String::new(), String::new(), "acc");
                if matches!(op, Argmin | Argmax) {
                    init = "size_t index=0;".into();
                    step = format!(
                        "if(x{}acc){{acc=x;index=i;}}",
                        if op == Argmin { "<" } else { ">" }
                    );
                    output = "index";
                } else {
                    write!(
                        step,
                        "acc={};",
                        simd_binary_c(if op == Dot { Add } else { op }, s, "acc", "x")
                    )
                    .unwrap();
                    if op.form() == Form::Prefix {
                        init = format!("{c} r;r.data[0]=acc;");
                        step.push_str("r.data[i]=acc;");
                        output = "r";
                    }
                }
                let ty = s.c();
                format!("({{{ty} acc={};{init}for(size_t i=1;i<{n};i++){{{ty} x={};{step}}}{output};}})",value("0"),value("i"))
            }
            Form::Compare | Form::Unary | Form::Binary | Form::Ternary => {
                let t = args[0].ty();
                let (s, n) = (element(t), lanes(t));
                let a = &v[0];
                let x = format!("{a}.data[i]");
                let y = || format!("{}.data[i]", v[1]);
                let lane = if src_fmt.is_some() && matches!(op, IsNormal | IsSubnormal) {
                    let exp = if src_fmt == Some(Float16::F16) {
                        0x7c00
                    } else {
                        0x7f80
                    };
                    if op == IsNormal {
                        format!("(({x}&{exp})!=0&&({x}&{exp})!={exp})")
                    } else {
                        format!("(({x}&0x7fff)!=0&&({x}&{exp})==0)")
                    }
                } else if src_fmt.is_some() && op != Reverse {
                    let a = unpack(&x);
                    let value = if v.len() == 1 {
                        simd_unary_c(op, Scalar::F32, &a)
                    } else {
                        simd_binary_c(op, Scalar::F32, &a, &unpack(&y()))
                    };
                    pack(&value)
                } else {
                    match op {
                        Reverse => format!("{a}.data[{n}-1-i]"),
                        ZipLo | ZipHi => format!(
                            "((i&1)?{}.data[i/2+{}]:{a}.data[i/2+{}])",
                            v[1],
                            if op == ZipHi { n / 2 } else { 0 },
                            if op == ZipHi { n / 2 } else { 0 }
                        ),
                        UnzipLo | UnzipHi => {
                            let j = format!("(2*i)%{n}+{}", usize::from(op == UnzipHi));
                            format!("(i<{n}/2?{a}.data[{j}]:{}.data[{j}])", v[1])
                        }
                        Clamp => simd_binary_c(
                            Min,
                            s,
                            &simd_binary_c(Max, s, &x, &y()),
                            &format!("{}.data[i]", v[2]),
                        ),
                        Fma => format!(
                            "__builtin_fma{}({x},{},{}.data[i])",
                            if s == Scalar::F32 { "f" } else { "" },
                            y(),
                            v[2]
                        ),
                        _ if v.len() == 1 => simd_unary_c(op, s, &x),
                        _ => simd_binary_c(op, s, &x, &y()),
                    }
                };
                if op.form() == Form::Compare {
                    let fast = if src_fmt.is_some() {
                        String::new()
                    } else {
                        simd_compare_c(op, s, n, &v)
                    };
                    format!("({{{c} r={{0}};{fast}for(size_t i=0;i<{n};i++)r.bits[i/64]|=(uint64_t)({lane})<<(i%64);{}r;}})",simd_end_guards(&fast))
                } else {
                    let fast = if op == Fma {
                        // Use the existing pointer-ABI FMA kernels on Win64;
                        // they retain hardware dispatch without builtin loop lowering.
                        format!("\n#if defined(_WIN32)\n dn_simd_fma_{}(r.data,{a}.data,{}.data,{}.data,{n});\n#else\n if(!DN_SIMD_FUSED)dn_simd_fma_{}(r.data,{a}.data,{}.data,{}.data,{n});else ",if s==Scalar::F32{"f32"}else{"f64"},v[1],v[2],if s==Scalar::F32{"f32"}else{"f64"},v[1],v[2])
                    } else {
                        simd_vector_c(op, s, n, &v)
                    };
                    format!(
                        "({{{c} r;{fast}for(size_t i=0;i<{n};i++)r.data[i]={lane};{}r;}})",
                        simd_end_guards(&fast)
                    )
                }
            }
        };
        format!("({{{p}{code};}})")
    }
}

// Form the packed result directly. Aggregating one bit per lane using a
// scalar shift loop can otherwise induce several widening trees per block.
fn simd_compare_c(op: SimdOp, s: Scalar, n: usize, v: &[String]) -> String {
    use SimdOp::*;
    let Some(symbol) = op.compare() else {
        return String::new();
    };
    let bytes = n * s.bits() as usize / 8;
    let (a, b) = (&v[0], &v[1]);
    let mut out = String::new();
    for width in [64, 32, 16] {
        if width > bytes {
            continue;
        }
        let count = width * 8 / s.bits() as usize;
        let (ty, compare) = if width == 64 {
            let imm = match op {
                Eq => 0,
                Ne => 4,
                Lt => 1,
                Le => 2,
                Gt => 6,
                Ge => 5,
                _ => unreachable!(),
            };
            if s.float() {
                let (ty, suffix) = if s == Scalar::F32 {
                    ("__m512", "ps")
                } else {
                    ("__m512d", "pd")
                };
                let pred = match op {
                    Eq => "_CMP_EQ_OQ",
                    Ne => "_CMP_NEQ_UQ",
                    Lt => "_CMP_LT_OQ",
                    Le => "_CMP_LE_OQ",
                    Gt => "_CMP_GT_OQ",
                    Ge => "_CMP_GE_OQ",
                    _ => unreachable!(),
                };
                (
                    ty.to_string(),
                    format!("_mm512_cmp_{suffix}_mask(a,b,{pred})"),
                )
            } else {
                (
                    "__m512i".into(),
                    format!(
                        "_mm512_cmp_{}{}_mask(a,b,{imm})",
                        if s.signed() { "epi" } else { "epu" },
                        s.bits()
                    ),
                )
            }
        } else if s.bits() == 16 {
            // Compress signed true (-1) and false (0) words before movemask.
            // Packing the two halves explicitly preserves lane order on AVX2.
            let ty = format!("{} __attribute__((vector_size({width})))", s.c());
            let packed = if width == 16 {
                format!("_mm_packs_epi16((__m128i)(a{symbol}b),_mm_setzero_si128())")
            } else {
                format!("({{__m256i x=(__m256i)(a{symbol}b);_mm_packs_epi16(_mm256_castsi256_si128(x),_mm256_extracti128_si256(x,1));}})")
            };
            (ty, format!("_mm_movemask_epi8({packed})"))
        } else {
            let ty = format!("{} __attribute__((vector_size({width})))", s.c());
            let suffix = match s.bits() {
                8 => "epi8",
                32 => "ps",
                _ => "pd",
            };
            let kind = match s.bits() {
                8 => "i",
                32 => "",
                _ => "d",
            };
            let prefix = if width == 16 { "_mm" } else { "_mm256" };
            (
                ty,
                format!(
                    "(uint32_t){prefix}_movemask_{suffix}((__m{}{kind})(a{symbol}b))",
                    width * 8
                ),
            )
        };
        writeln!(
            out,
            "\n#if DN_SIMD_BYTES >= {width} && DN_CPU_PROFILE != 1
        {{for(size_t i=0;i<{n};i+={count}){{
            typedef {ty} V;V a,b;memcpy(&a,{a}.data+i,{width});memcpy(&b,{b}.data+i,{width});
            r.bits[i/64]|=(uint64_t)({compare})<<(i%64);
        }}}}
        #else"
        )
        .unwrap();
    }
    out
}
fn simd_end_guards(code: &str) -> String {
    "\n#endif\n".repeat(code.matches("#else").count())
}

fn simd_select_c(op: SimdOp, s: Scalar, n: usize, v: &[String]) -> String {
    use SimdOp::*;
    let mut avx2 = String::new();
    if op == Compress && s.bits() == 32 && matches!(n, 8 | 16) {
        write!(avx2, "\n#if DN_SIMD_BYTES >= 32\n {{unsigned m=(unsigned){}.bits[0];__m256i lo=dn_compress8x32({}.data,m);", v[0], v[1]).unwrap();
        if n == 16 {
            // VPERMD wraps negative indices mod 8. Those lanes belong to
            // the upper result. The others fill the zeros after lo, with
            // no variable-offset stores or reloads across the two halves.
            write!(avx2, "
    __m256i hi=dn_compress8x32({}.data+8,m>>8);
    __m256i shift=_mm256_sub_epi32(_mm256_setr_epi32(0,1,2,3,4,5,6,7),_mm256_set1_epi32(__builtin_popcount(m&255u)));
    __m256i rotated=_mm256_permutevar8x32_epi32(hi,shift);
    __m256i neg=_mm256_srai_epi32(shift,31);
    lo=_mm256_or_si256(lo,_mm256_andnot_si256(neg,rotated));
    hi=_mm256_and_si256(neg,rotated);
    memcpy(r.data+8,&hi,32);", v[1]).unwrap();
        }
        avx2.push_str("memcpy(r.data,&lo,32);}\n#else\n");
    }
    if n * s.bits() as usize != 512 || !matches!(op, Compress | Expand | Select) {
        return avx2;
    }
    let bits = s.bits();
    if bits < 32 && op != Select {
        return String::new();
    }
    let (ty, kind) = if s.float() {
        if s == Scalar::F32 {
            ("__m512", "ps".into())
        } else {
            ("__m512d", "pd".into())
        }
    } else {
        ("__m512i", format!("epi{bits}"))
    };
    let expr = match op {
        Select => format!(
            "{ty} y;memcpy(&y,{}.data,64);x=_mm512_mask_blend_{kind}(m,y,x);",
            v[2]
        ),
        Compress => format!("x=_mm512_maskz_compress_{kind}(m,x);"),
        Expand => format!("x=_mm512_maskz_expand_{kind}(m,x);"),
        _ => unreachable!(),
    };
    format!("\n#if DN_SIMD_BYTES == 64\n {{uint64_t m={}.bits[0];{ty} x;memcpy(&x,{}.data,64);{expr}memcpy(r.data,&x,64);}}\n#else\n{avx2}",v[0],v[1])
}

// Masked memory is fault-suppressing, including at the end of a page.
// Do not form an out-of-object pointer even for an all-zero hardware mask.
fn simd_masked_memory(op: SimdOp, s: Scalar, n: usize, v: &[String]) -> String {
    use SimdOp::*;
    let (a, b) = (&v[0], &v[1]);
    let mask = &v[2];
    let last = v.last().unwrap();
    let bits = s.bits();
    let mut result = String::new();
    let guard = format!("{{uint64_t live={mask}.bits[0];if(live){{if({b}>=len||63u-__builtin_clzll(live)>=len-{b})dn_fail(\"SIMD memory out of bounds\");");
    let addr = format!("{a}->data+{b}");
    if n * bits as usize == 512 {
        write!(result, "\n#if DN_SIMD_BYTES == 64\n{guard}").unwrap();
        if op == StoreMasked {
            write!(
                result,
                "__m512i x;memcpy(&x,{last}.data,64);_mm512_mask_storeu_epi{bits}({addr},live,x);"
            )
            .unwrap();
        } else {
            write!(result,"__m512i x;memcpy(&x,r.data,64);x=_mm512_mask_loadu_epi{bits}(x,live,{addr});memcpy(r.data,&x,64);").unwrap();
        }
        result.push_str("}}\n#else\n");
    }
    if op == StoreMasked && bits == 32 && matches!(n, 8 | 16) {
        let (ty, ptr, kind) = if s == Scalar::F32 {
            ("__m256", "float", "ps")
        } else {
            ("__m256i", "int", "epi32")
        };
        write!(result, "
#if DN_SIMD_BYTES >= 32
{guard}
for(size_t j=0;j<{n};j+=8){{
    unsigned part=(unsigned)(live>>j)&255u;
    if(part){{
        {ty} x;memcpy(&x,{last}.data+j,32);
        __m256i signs=_mm256_sllv_epi32(_mm256_set1_epi32(part),_mm256_setr_epi32(31,30,29,28,27,26,25,24));
        _mm256_maskstore_{kind}(({ptr}*)({addr}+j),signs,x);
    }}
}}}}}}
#else
").unwrap();
    }
    result
}

fn simd_indexed_c(op: SimdOp, s: Scalar, n: usize, v: &[String]) -> String {
    let (a, b) = (&v[0], &v[1]);
    let (ty, suffix) = match s {
        Scalar::F32 => ("__m512", "ps"),
        Scalar::F64 => ("__m512d", "pd"),
        Scalar::I32 | Scalar::U32 => ("__m512i", "epi32"),
        Scalar::I64 | Scalar::U64 => ("__m512i", "epi64"),
        _ => return String::new(),
    };
    let scale = s.bits() / 8;
    let idx = if n == 16 { "__m512i" } else { "__m256i" };
    let mask = if op.masked() {
        format!("{}.bits[0]", v[2])
    } else {
        format!("((1u<<{n})-1)")
    };
    let mut out = format!("\n#if DN_SIMD_BYTES == 64\nuint64_t live={mask};bool fast=true;");
    // AVX-512 sign extends dword indices. A collision in this conservative
    // filter also takes the ordered path, so duplicates always keep the last lane.
    if op.writes() {
        out.push_str("uint64_t seen=0;")
    }
    write!(out,"for(size_t i=0;i<{n};i++)if((live>>i)&1){{uint32_t j={b}.data[i];if(j>INT32_MAX)fast=false;").unwrap();
    if op.writes() {
        out.push_str("uint64_t bit=UINT64_C(1)<<(j&63);if(seen&bit)fast=false;seen|=bit;")
    }
    write!(
        out,
        "}}if(fast){{if(live){{{idx} ix;memcpy(&ix,{b}.data,sizeof ix);{ty} x;"
    )
    .unwrap();
    if op.writes() {
        write!(
            out,
            "memcpy(&x,{}.data,64);_mm512_mask_i32scatter_{suffix}({a}->data,live,ix,x,{scale});",
            v.last().unwrap()
        )
        .unwrap();
    } else {
        write!(out,"memcpy(&x,r.data,64);x=_mm512_mask_i32gather_{suffix}(x,live,ix,{a}->data,{scale});memcpy(r.data,&x,64);").unwrap();
    }
    out.push_str("}}else\n#endif\n");
    out
}

// Hardware masks permutation indices. Check the discarded bits in parallel
// so an invalid index remains a checked DLM error on every backend.
fn simd_permute_c(op: SimdOp, bits: u32, n: usize, v: &[String]) -> String {
    let width = n * bits as usize;
    let bound = n * (v.len() - 1);
    let src = &v[0];
    let other = &v[1];
    let index = v.last().unwrap();
    let code = if width == 512 && bits >= 16 {
        let prefix = format!("_mm512_test_epi{bits}_mask(i,_mm512_set1_epi{bits}(-{bound}))");
        let body = if op == SimdOp::Shuffle {
            format!("__m512i b;memcpy(&b,{other}.data,64);a=_mm512_permutex2var_epi{bits}(a,i,b);")
        } else {
            format!("a=_mm512_permutexvar_epi{bits}(i,a);")
        };
        format!("\n#if DN_SIMD_BYTES == 64\n{{__m512i a,i;memcpy(&i,{index}.data,64);memcpy(&a,{src}.data,64);
            if({prefix})dn_fail(\"SIMD permutation out of bounds\");
            {body}memcpy(r.data,&a,64);}}")
    } else if width == 256 && bits == 32 {
        let second = if op == SimdOp::Shuffle {
            format!(
                "__m256i b;memcpy(&b,{other}.data,32);
            b=_mm256_permutevar8x32_epi32(b,i);
            a=_mm256_blendv_epi8(a,b,_mm256_cmpgt_epi32(i,_mm256_set1_epi32(7)));"
            )
        } else {
            String::new()
        };
        format!("\n#if DN_SIMD_BYTES >= 32\n{{__m256i a,i;memcpy(&i,{index}.data,32);memcpy(&a,{src}.data,32);
            if(!_mm256_testz_si256(i,_mm256_set1_epi32(-{bound})))dn_fail(\"SIMD permutation out of bounds\");
            a=_mm256_permutevar8x32_epi32(a,i);{second}memcpy(r.data,&a,32);}}")
    } else {
        return String::new();
    };
    format!("{code}\n#else\n")
}

// AVX2 interprets indices as signed. Bounds for every active lane have
// already been checked. Use the ordered path for offsets above INT32_MAX.
fn simd_gather_avx2(op: SimdOp, s: Scalar, n: usize, v: &[String]) -> String {
    let (ty, suffix, base) = match s {
        Scalar::F32 => ("__m256", "ps", "float"),
        Scalar::F64 => ("__m256d", "pd", "double"),
        Scalar::I32 | Scalar::U32 => ("__m256i", "epi32", "int"),
        Scalar::I64 | Scalar::U64 => ("__m256i", "epi64", "long long"),
        _ => return String::new(),
    };
    let (a, b) = (&v[0], &v[1]);
    let bits = s.bits();
    let k = 256 / bits;
    let bytes = bits / 8;
    let idx = if bits == 32 { "__m256i" } else { "__m128i" };
    let guard = if n * bits as usize == 512 {
        "== 32"
    } else {
        ">= 32"
    };
    let mask = if op.masked() {
        format!("{}.bits[0]", v[2])
    } else {
        format!("(UINT64_MAX>>{})", 64 - n)
    };
    let gather = if op.masked() {
        let lanes = if bits == 32 {
            "_mm256_setr_epi32(1,2,4,8,16,32,64,128)"
        } else {
            "_mm256_setr_epi64x(1,2,4,8)"
        };
        let splat = if bits == 32 {
            "_mm256_set1_epi32((int)(live>>i))"
        } else {
            "_mm256_set1_epi64x((long long)(live>>i))"
        };
        format!("__m256i m=_mm256_cmpgt_epi{bits}(_mm256_and_si256({splat},{lanes}),_mm256_setzero_si256());
            memcpy(&x,r.data+i,32);x=_mm256_mask_i32gather_{suffix}(x,(const {base}*){a}->data,ix,({ty})m,{bytes});")
    } else {
        format!("x=_mm256_i32gather_{suffix}((const {base}*){a}->data,ix,{bytes});")
    };
    format!(
        "\n#if DN_SIMD_BYTES {guard}\nuint64_t live={mask};bool fast=true;
        for(size_t i=0;i<{n};i++)if(((live>>i)&1)&&{b}.data[i]>INT32_MAX)fast=false;
        if(fast){{if(live)for(size_t i=0;i<{n};i+={k}){{
            {idx} ix;memcpy(&ix,{b}.data+i,sizeof ix);{ty} x;
            {gather}memcpy(r.data+i,&x,32);
        }}}}else\n#endif\n"
    )
}
