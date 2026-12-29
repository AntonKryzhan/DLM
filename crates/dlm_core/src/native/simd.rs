//! Fixed-length native MIR. The same catalogue drives resolution, arity,
//! type checking, interpretation, instruction selection and CLI inventory.
use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Form {
    Create,
    Memory,
    Predicate,
    Mask,
    Select,
    Lane,
    Cast,
    Compare,
    Unary,
    Binary,
    Ternary,
    Reduce,
    Prefix,
    Permute,
    Pack,
    Cpu,
    X86,
}

macro_rules! catalogue {
    ($($form:ident { $($id:ident $name:literal $arity:literal),+ $(,)? })+) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
        pub enum SimdOp { $($($id,)+)+ }
        impl SimdOp {
            pub const ALL: &'static [Self] = &[$($(Self::$id,)+)+];
            pub fn parse(name:&str)->Option<Self> {
                match name { $($($name=>Some(Self::$id),)+)+ _=>None }
            }
            pub fn name(self)->&'static str {
                match self { $($(Self::$id=>$name,)+)+ }
            }
            pub fn arity(self)->usize {
                match self { $($(Self::$id=>$arity,)+)+ }
            }
            pub(super) fn form(self)->Form {
                match self { $($(Self::$id=>Form::$form,)+)+ }
            }
        }
    }
}

catalogue! {
    Create { Splat "simd_splat" 1, Zero "simd_zero" 0, Iota "simd_iota" 0, Lanes "simd_lanes" 0 }
    Memory {
        Load "simd_load" 2, Store "simd_store" 3, LoadAligned "simd_load_aligned" 2, StoreAligned "simd_store_aligned" 3,
        LoadMasked "simd_masked_load" 3, LoadMerge "simd_masked_load_merge" 4, StoreMasked "simd_masked_store" 4,
        Gather "simd_gather" 2, Scatter "simd_scatter" 3, GatherMasked "simd_masked_gather" 3,
        GatherMerge "simd_masked_gather_merge" 4, ScatterMasked "simd_masked_scatter" 4,
        Lut "simd_lut_linear" 2
    }
    Predicate {
        MaskAll "mask_all" 0, MaskNone "mask_none" 0, MaskBits "mask_from_bits" 1,
        MaskCountIn "mask_from_count" 1, MaskRange "mask_from_range" 2, MaskSuffix "mask_suffix" 1
    }
    Mask {
        MaskOut "mask_to_bits" 1, MaskTest "mask_test" 2, MaskAny "mask_any" 1,
        MaskEvery "mask_all_true" 1, MaskEmpty "mask_none_true" 1, MaskCount "mask_count" 1,
        MaskFirst "mask_first_true" 1, MaskLast "mask_last_true" 1,
        MaskAnd "mask_and" 2, MaskOr "mask_or" 2, MaskXor "mask_xor" 2, MaskAndNot "mask_and_not" 2,
        MaskNot "mask_not" 1, MaskSelect "mask_select" 3, MaskShl "mask_shl" 2, MaskShr "mask_shr" 2
    }
    Select {
        Select "simd_select" 3, Compress "simd_compress" 2, Expand "simd_expand" 2,
        MaskedAdd "simd_masked_add" 4, MaskedSub "simd_masked_sub" 4, MaskedMul "simd_masked_mul" 4,
        MaskedDiv "simd_masked_div" 4
    }
    Lane { Extract "simd_extract_lane" 2, Insert "simd_insert_lane" 3, Broadcast "simd_broadcast_lane" 2 }
    Cast { Bitcast "simd_bitcast" 1, Convert "simd_convert" 1, WidenLo "simd_widen_low" 1, WidenHi "simd_widen_high" 1 }
    Compare {
        Eq "simd_cmp_eq" 2, Ne "simd_cmp_ne" 2, Lt "simd_cmp_lt" 2, Le "simd_cmp_le" 2,
        Gt "simd_cmp_gt" 2, Ge "simd_cmp_ge" 2, IsNan "simd_is_nan" 1,
        IsFinite "simd_is_finite" 1, IsInf "simd_is_inf" 1, SignBit "simd_signbit" 1,
        IsNormal "simd_is_normal" 1, IsSubnormal "simd_is_subnormal" 1, IsZero "simd_is_zero" 1,
        IsNegZero "simd_is_negative_zero" 1
    }
    Unary {
        Neg "simd_neg" 1, Abs "simd_abs" 1, Not "simd_not" 1, Popcnt "simd_popcount" 1,
        Clz "simd_clz" 1, Ctz "simd_ctz" 1, SwapBytes "simd_byteswap" 1, Reverse "simd_reverse" 1,
        Sqrt "simd_sqrt" 1, Floor "simd_floor" 1, Ceil "simd_ceil" 1, Trunc "simd_trunc" 1,
        Round "simd_round" 1, RoundEven "simd_round_even" 1, Sin "simd_sin" 1, Cos "simd_cos" 1,
        Exp "simd_exp" 1, Log "simd_log" 1, Log2 "simd_log2" 1, Exp2 "simd_exp2" 1, Tanh "simd_tanh" 1
    }
    Binary {
        Add "simd_add" 2, Sub "simd_sub" 2, Mul "simd_mul" 2, Div "simd_div" 2, Rem "simd_rem" 2,
        NumericEq "simd_eq" 2, Min "simd_min" 2, Max "simd_max" 2,
        WrapAdd "simd_wrapping_add" 2, WrapSub "simd_wrapping_sub" 2, WrapMul "simd_wrapping_mul" 2,
        SatAdd "simd_saturating_add" 2, SatSub "simd_saturating_sub" 2, SatMul "simd_saturating_mul" 2,
        Avg "simd_average_floor" 2, AvgRound "simd_average_rounded" 2,
        And "simd_and" 2, Or "simd_or" 2, Xor "simd_xor" 2, AndNot "simd_and_not" 2,
        Shl "simd_shl" 2, Shr "simd_shr" 2, Rotl "simd_rotl" 2, Rotr "simd_rotr" 2,
        ZipLo "simd_zip_low" 2, ZipHi "simd_zip_high" 2, UnzipLo "simd_unzip_even" 2, UnzipHi "simd_unzip_odd" 2
    }
    Ternary { Fma "simd_fma" 3, Clamp "simd_clamp" 3 }
    Reduce {
        Sum "simd_reduce_add" 1, Product "simd_reduce_mul" 1, Difference "simd_reduce_sub" 1,
        Least "simd_reduce_min" 1, Greatest "simd_reduce_max" 1, Argmin "simd_reduce_argmin" 1,
        Argmax "simd_reduce_argmax" 1, ReduceAnd "simd_reduce_and" 1, ReduceOr "simd_reduce_or" 1,
        ReduceXor "simd_reduce_xor" 1, SatSum "simd_reduce_saturating_sum" 1, Dot "simd_dot" 2
    }
    Prefix {
        ScanAdd "simd_prefix_sum" 1, ScanMin "simd_prefix_min" 1, ScanMax "simd_prefix_max" 1,
        ScanAnd "simd_prefix_and" 1, ScanOr "simd_prefix_or" 1, ScanXor "simd_prefix_xor" 1
    }
    Permute { Permute "simd_permute" 2, Shuffle "simd_shuffle" 3 }
    Pack {
        Narrow "simd_narrow_saturating" 2, DotI16 "simd_madd_i16" 2, DotU8I8 "simd_dot_u8_i8" 3,
        Half "simd_to_f16_bits" 1, Bfloat "simd_to_bf16_bits" 1,
        FromHalf "simd_from_f16_bits" 1, FromBfloat "simd_from_bf16_bits" 1
    }
    Cpu { Profile "simd_cpu_profile" 0, Has "simd_cpu_has" 1 }
    X86 {
        Paddusb "x86_paddusb" 2, Vpaddusb256 "x86_vpaddusb256" 2, Vpaddusb512 "x86_vpaddusb512" 2,
        Pshufb "x86_pshufb" 2, Vpshufb256 "x86_vpshufb256" 2, Vpshufb512 "x86_vpshufb512" 2,
        Pmaddwd "x86_pmaddwd" 2, Vpmaddwd256 "x86_vpmaddwd256" 2, Vpmaddwd512 "x86_vpmaddwd512" 2,
        Vpdpbusd "x86_vpdpbusd512" 3, Vpopcntd "x86_vpopcntd512" 1, Pshufd "x86_pshufd" 2
    }
}

use SimdOp::*;
impl SimdOp {
    pub(super) fn operator(symbol: &str, mask: bool) -> Option<Self> {
        Some(if mask {
            match symbol {
                "&" => MaskAnd,
                "|" => MaskOr,
                "^" => MaskXor,
                "!" | "~" => MaskNot,
                _ => return None,
            }
        } else {
            match symbol {
                "+" => Add,
                "-" => Sub,
                "*" => Mul,
                "/" => Div,
                "%" => Rem,
                "==" => Eq,
                "!=" => Ne,
                "<" => Lt,
                "<=" => Le,
                ">" => Gt,
                ">=" => Ge,
                "&" => And,
                "|" => Or,
                "^" => Xor,
                "~" => Not,
                "<<" => Shl,
                ">>" => Shr,
                _ => return None,
            }
        })
    }

    pub(super) fn scalar(self) -> Self {
        match self {
            Sum | ScanAdd | MaskedAdd => Add,
            Difference | MaskedSub => Sub,
            Product | MaskedMul => Mul,
            MaskedDiv => Div,
            ScanMin | Least | Argmin => Min,
            ScanMax | Greatest | Argmax => Max,
            SatSum => SatAdd,
            ScanAnd | ReduceAnd => And,
            ScanOr | ReduceOr => Or,
            ScanXor | ReduceXor => Xor,
            _ => self,
        }
    }

    pub(super) fn writes(self) -> bool {
        matches!(
            self,
            Store | StoreAligned | StoreMasked | Scatter | ScatterMasked
        )
    }
    pub(super) fn indexed(self) -> bool {
        matches!(
            self,
            Gather | GatherMasked | GatherMerge | Scatter | ScatterMasked
        )
    }
    pub(super) fn masked(self) -> bool {
        matches!(
            self,
            LoadMasked | LoadMerge | StoreMasked | GatherMasked | GatherMerge | ScatterMasked
        )
    }
    pub(super) fn merge(self) -> bool {
        matches!(self, LoadMerge | GatherMerge)
    }
    pub(super) fn checked(self, s: Scalar) -> bool {
        s.signed() && self == Abs
            || !s.float()
                && matches!(
                    self.scalar(),
                    Add | Sub | Mul | Div | Rem | Shl | Shr | Neg | Dot
                )
    }
    pub(super) fn compare(self) -> Option<&'static str> {
        Some(match self {
            Eq | NumericEq => "==",
            Ne => "!=",
            Lt => "<",
            Le => "<=",
            Gt => ">",
            Ge => ">=",
            _ => return None,
        })
    }
}

// CPUID and XCR0 requirements are shared by the VM and generated C.
#[derive(Clone, Copy, Debug)]
pub(super) enum Register {
    OneC,
    OneD,
    SevenB,
    SevenC,
    SevenD,
    SevenOneA,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum State {
    Base,
    Ymm,
    Zmm,
}
pub(super) const FEATURES: &[(&str, Register, u8, State)] = {
    use Register::*;
    use State::*;
    &[
        ("sse2", OneD, 26, Base),
        ("sse3", OneC, 0, Base),
        ("ssse3", OneC, 9, Base),
        ("sse4.1", OneC, 19, Base),
        ("sse4.2", OneC, 20, Base),
        ("avx", OneC, 28, Ymm),
        ("avx2", SevenB, 5, Ymm),
        ("fma", OneC, 12, Ymm),
        ("f16c", OneC, 29, Ymm),
        ("avx512f", SevenB, 16, Zmm),
        ("avx512bw", SevenB, 30, Zmm),
        ("avx512vl", SevenB, 31, Zmm),
        ("avx512dq", SevenB, 17, Zmm),
        ("avx512vnni", SevenC, 11, Zmm),
        ("avx512vpopcntdq", SevenC, 14, Zmm),
        ("avx512vbmi2", SevenC, 6, Zmm),
        ("avx512bitalg", SevenC, 12, Zmm),
        ("avx512bf16", SevenOneA, 5, Zmm),
        ("avx512fp16", SevenD, 23, Zmm),
        ("avx512vbmi", SevenC, 1, Zmm),
        ("avx512ifma", SevenB, 21, Zmm),
        ("avx512cd", SevenB, 28, Zmm),
        ("avx512vp2intersect", SevenD, 8, Zmm),
        ("avxvnni", SevenOneA, 4, Ymm),
        ("aes", OneC, 25, Base),
        ("pclmulqdq", OneC, 1, Base),
        ("popcnt", OneC, 23, Base),
        ("bmi1", SevenB, 3, Base),
        ("bmi2", SevenB, 8, Base),
        ("sha", SevenB, 29, Base),
        ("gfni", SevenC, 8, Base),
        ("vaes", SevenC, 9, Ymm),
        ("vpclmulqdq", SevenC, 10, Ymm),
    ]
};
pub(super) fn feature_id(name: &str) -> Option<usize> {
    FEATURES.iter().position(|&(s, ..)| s == name)
}

#[cfg(target_arch = "x86_64")]
pub(super) fn available(name: &str) -> bool {
    use std::arch::x86_64::{__cpuid, __cpuid_count, _xgetbv};
    use Register::*;
    let Some(id) = feature_id(name) else {
        return false;
    };
    // SAFETY: CPUID is mandatory on x86-64. XGETBV is guarded by OSXSAVE.
    unsafe {
        let max = __cpuid(0).eax;
        if max < 1 {
            return false;
        }
        let a = __cpuid(1);
        let b = if max >= 7 {
            __cpuid_count(7, 0)
        } else {
            std::arch::x86_64::CpuidResult {
                eax: 0,
                ebx: 0,
                ecx: 0,
                edx: 0,
            }
        };
        let (_, reg, bit, state) = FEATURES[id];
        if state != State::Base {
            if (a.ecx & 0x18000000) != 0x18000000 {
                return false;
            }
            let x = _xgetbv(0);
            if x & 6 != 6 || state == State::Zmm && (x & 0xe0 != 0xe0 || b.ebx & (1 << 16) == 0) {
                return false;
            }
        }
        let r = match reg {
            OneC => a.ecx,
            OneD => a.edx,
            SevenB => b.ebx,
            SevenC => b.ecx,
            SevenD => b.edx,
            SevenOneA if b.eax > 0 => __cpuid_count(7, 1).eax,
            SevenOneA => 0,
        };
        r & (1 << bit) != 0
    }
}
#[cfg(not(target_arch = "x86_64"))]
pub(super) fn available(_: &str) -> bool {
    false
}

pub(super) struct Instruction {
    pub feature: &'static str,
    pub bits: usize,
    pub intrinsic: &'static str,
    pub operands: &'static [Scalar],
    pub result: Scalar,
    pub immediate: bool,
}
impl SimdOp {
    pub(super) fn instruction(self) -> Option<Instruction> {
        use Scalar::*;
        let (feature, bits, intrinsic, operands, result): (_, _, _, &'static [Scalar], _) =
            match self {
                Paddusb => ("sse2", 128, "_mm_adds_epu8", &[U8, U8], U8),
                Vpaddusb256 => ("avx2", 256, "_mm256_adds_epu8", &[U8, U8], U8),
                Vpaddusb512 => ("avx512bw", 512, "_mm512_adds_epu8", &[U8, U8], U8),
                Pshufb => ("ssse3", 128, "_mm_shuffle_epi8", &[U8, U8], U8),
                Vpshufb256 => ("avx2", 256, "_mm256_shuffle_epi8", &[U8, U8], U8),
                Vpshufb512 => ("avx512bw", 512, "_mm512_shuffle_epi8", &[U8, U8], U8),
                Pmaddwd => ("sse2", 128, "_mm_madd_epi16", &[I16, I16], I32),
                Vpmaddwd256 => ("avx2", 256, "_mm256_madd_epi16", &[I16, I16], I32),
                Vpmaddwd512 => ("avx512bw", 512, "_mm512_madd_epi16", &[I16, I16], I32),
                Vpdpbusd => (
                    "avx512vnni",
                    512,
                    "_mm512_dpbusd_epi32",
                    &[I32, U8, I8],
                    I32,
                ),
                Vpopcntd => ("avx512vpopcntdq", 512, "_mm512_popcnt_epi32", &[U32], U32),
                Pshufd => ("sse2", 128, "_mm_shuffle_epi32", &[U32], U32),
                _ => return None,
            };
        Some(Instruction {
            feature,
            bits,
            intrinsic,
            operands,
            result,
            immediate: self == Pshufd,
        })
    }
}

// Used for MIR output, per-function specialization and emitting only the
// instruction wrappers reachable from this translation unit.
pub(super) fn visit(body: &[Stmt], f: &mut impl FnMut(SimdOp, &Expr, &[Expr])) {
    fn walk(e: &Expr, f: &mut impl FnMut(SimdOp, &Expr, &[Expr])) {
        match &e.op {
            Op::Call(_, _, args) | Op::Simd(_, _, args) => {
                for a in args {
                    walk(a, f)
                }
                if let Op::Simd(op, _, _) = &e.op {
                    f(*op, e, args)
                }
            }
            Op::Invoke(a, args) => {
                walk(a, f);
                for a in args {
                    walk(a, f)
                }
            }
            Op::Index(a, b) | Op::IndexProven(a, b) | Op::Binary(_, a, b) => {
                walk(a, f);
                walk(b, f)
            }
            Op::Borrow(a, _) | Op::Unary(_, a) | Op::Move(a) | Op::Field(a, _) | Op::Await(a) => {
                walk(a, f)
            }
            _ => {}
        }
    }
    for stmt in body {
        match stmt {
            Stmt::Let { value: e, .. } | Stmt::Expr(e) | Stmt::Return(Some(e), _) => walk(e, f),
            Stmt::Set(a, b) => {
                walk(a, f);
                walk(b, f)
            }
            Stmt::For(_, a, b, body) => {
                walk(a, f);
                walk(b, f);
                visit(body, f)
            }
            Stmt::While(a, body) => {
                walk(a, f);
                visit(body, f)
            }
            Stmt::If(a, b, c) => {
                walk(a, f);
                visit(b, f);
                visit(c, f)
            }
            Stmt::Block(b) | Stmt::Unsafe(b) => visit(b, f),
            _ => {}
        }
    }
}

pub(super) fn imm8(args: &[Expr]) -> u8 {
    let Op::Number(text) = &args[1].op else {
        unreachable!()
    };
    integer_literal(text).unwrap() as u8
}

// Half precision is a lane format, not a new scalar ABI. Register arithmetic
// widens to F32, then explicitly rounds once at each packed output.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Float16 {
    F16,
    BF16,
}

impl Ty {
    pub(super) fn simd_storage(&self) -> Option<(Scalar, usize)> {
        match self {
            Ty::Simd(s, n) => Some((*s, *n)),
            Ty::Simd16(_, n) => Some((Scalar::U16, *n)),
            _ => None,
        }
    }
    pub(super) fn half_format(&self) -> Option<Float16> {
        if let Ty::Simd16(f, _) = self {
            Some(*f)
        } else {
            None
        }
    }
}

/// Report declared lowering paths. Host availability is not evidence that
/// a particular program or its machine code has been tested.
pub fn inventory() -> String {
    use std::fmt::Write;
    let mut json = String::from(
        r#"{"schema":"dlm.simd.v1","abi":"x86_64","vector_bits":[64,128,256,512,1024,2048],"elements":["I8","U8","I16","U16","I32","U32","I64","U64","F16","BF16","F32","F64"],"half_arithmetic":"F32 intermediate, round to nearest even on packing","mask_max_lanes":256,"features":["#,
    );
    for (i, &(name, reg, bit, state)) in FEATURES.iter().enumerate() {
        if i > 0 {
            json.push(',')
        }
        let register = match reg {
            Register::OneC => "1.0.ecx",
            Register::OneD => "1.0.edx",
            Register::SevenB => "7.0.ebx",
            Register::SevenC => "7.0.ecx",
            Register::SevenD => "7.0.edx",
            Register::SevenOneA => "7.1.eax",
        };
        let xcr = match state {
            State::Base => 0,
            State::Ymm => 6,
            State::Zmm => 230,
        };
        write!(json,r#"{{"name":"{name}","cpuid":"{register}","bit":{bit},"required_xcr0":{xcr},"host":{}}}"#,available(name)).unwrap();
    }
    json.push_str(r#"],"operations":["#);
    for (index, &op) in SimdOp::ALL.iter().enumerate() {
        if index > 0 {
            json.push(',')
        }
        write!(
            json,
            r#"{{"name":"{}","form":"{:?}","arity":{}"#,
            op.name(),
            op.form(),
            op.arity()
        )
        .unwrap();
        if let Some(i) = op.instruction() {
            let ty = |s: Scalar| Ty::Simd(s, i.bits / s.bits() as usize).name();
            let args = i.operands.iter().map(|s| ty(*s)).collect::<Vec<_>>();
            let name = op
                .name()
                .trim_start_matches("x86_")
                .trim_end_matches("512")
                .trim_end_matches("256")
                .to_ascii_uppercase();
            let imm = if i.immediate { "[0,255]" } else { "null" };
            let extra = if i.bits == 512 {
                r#","avx2","avx512f""#
            } else {
                ""
            };
            write!(json,r#","lowering":"guarded intrinsic","instruction":"{name}","intrinsic":"{}","features":["{}"{extra}],"bits":{},"vector_arguments":{args:?},"return":"{}","immediate":{imm},"fallback":false"#,i.intrinsic,i.feature,i.bits,ty(i.result)).unwrap();
        } else {
            let path = match op {
                Add | Sub | Mul | Div => {
                    "packed F32/F64, checked integer or widened half scalar lanes"
                }
                WrapAdd | WrapSub | WrapMul | And | Or | Xor | AndNot => {
                    "packed unsigned vector expression"
                }
                SatAdd | SatSub => "packed 8/16, checked wide fallback",
                AvgRound => "packed U8/U16, wide fallback",
                Fma => "AVX FMA or AVX512F, fused libm fallback",
                DotI16 => "PMADDWD or split vector, modulo 32 bits",
                DotU8I8 => "AVX512VNNI for 512 bits, modulo 32 bits",
                Half | FromHalf => "F16C for multiples of 8, integer conversion fallback",
                Lut => "AVX2 or AVX512F gather, bounded blocks",
                Eq | Ne | Lt | Le | Gt | Ge => {
                    "packed compare and movemask or k mask where supported"
                }
                Compress => {
                    "AVX512 for 512-bit dword/qword vectors, AVX2 stable dword permutation for 8/16 lanes, ordered fallback"
                }
                Expand | Select => {
                    "AVX512 for eligible 512-bit values, ordered lane fallback"
                }
                Load | Store | LoadAligned | StoreAligned | Bitcast => {
                    "checked storage or representation copy"
                }
                StoreMasked => {
                    "AVX512 for 512-bit values, AVX2 masked dword stores for 8/16 lanes, active lanes only"
                }
                LoadMasked | LoadMerge => {
                    "AVX512 for 512-bit values, active lanes only"
                }
                Permute | Shuffle => "AVX2 dword permutation or AVX512 word/dword/qword permutation for matching widths, checked lane fallback",
                Gather | GatherMasked | GatherMerge => "AVX2 or AVX512 with bounded dword indices, ordered fallback",
                Scatter | ScatterMasked => "AVX512 for disjoint bounded dword indices, ordered fallback",
                Profile | Has => "thread-local capability query",
                Lanes => "constant",
                _ if matches!(op.form(), Form::Mask | Form::Predicate) => "packed mask words",
                _ if matches!(op.form(), Form::Reduce | Form::Prefix) => "ordered scalar fold",
                _ => "portable lane fallback, backend may vectorize",
            };
            write!(json, r#","lowering":"{path}","fallback":true"#).unwrap();
        }
        json.push('}');
    }
    json.push_str(r#"],"outside_scope":["scalable vectors","tile registers","AMX","AVX10","NEON","SVE","SME","RVV","Wasm SIMD","full ISA catalogue"]}"#);
    json
}
