impl Check<'_> {
    fn simd_value(&mut self, op: SimdOp, t: &Ty, l: usize) -> Result<Ty, Diagnostic> {
        use SimdOp::*;
        if let Ty::Mask(_) = t {
            if matches!(op, MaskNot | MaskAnd | MaskOr | MaskXor) {
                return Ok(t.clone());
            }
        }
        if let Ty::Simd16(_, n) = *t {
            return match op {
                Add | Sub | Mul | Div | Neg | Abs | Min | Max | Reverse | Sqrt => Ok(t.clone()),
                _ if op.form() == simd::Form::Compare => Ok(Ty::Mask(n)),
                _ => Err(error(
                    l,
                    "use simd_convert to F32 for this half-precision operation",
                )),
            };
        }
        let Ty::Simd(s, n) = *t else {
            return Err(error(l, format!("{} requires Simd", op.name())));
        };
        let int_only = matches!(
            op.scalar(),
            WrapAdd
                | WrapSub
                | WrapMul
                | SatAdd
                | SatSub
                | SatMul
                | Rem
                | Avg
                | AvgRound
                | Not
                | Popcnt
                | Clz
                | Ctz
                | SwapBytes
                | And
                | Or
                | Xor
                | AndNot
                | Shl
                | Shr
                | Rotl
                | Rotr
        );
        let fp_only = matches!(
            op,
            Sqrt | Floor
                | Ceil
                | Round
                | RoundEven
                | Trunc
                | Sin
                | Cos
                | Exp
                | Exp2
                | Tanh
                | Log
                | Log2
                | Fma
                | IsNan
                | IsInf
                | IsFinite
                | IsNormal
                | IsSubnormal
                | SignBit
                | IsNegZero
        );
        if int_only && s.float() {
            return Err(error(l, "SIMD operation requires integer lanes"));
        }
        if fp_only && !s.float() {
            return Err(error(l, "SIMD operation requires F32 or F64 lanes"));
        }
        if op == Neg && !s.float() && !s.signed() {
            return Err(error(l, "negation requires signed or floating lanes"));
        }
        if matches!(op, ZipLo | ZipHi | UnzipLo | UnzipHi) && n < 2 {
            return Err(error(l, "interleave requires at least two lanes"));
        }
        self.effect.fail |= op.checked(s);
        Ok(match op.form() {
            simd::Form::Compare => Ty::Mask(n),
            simd::Form::Reduce if matches!(op, Argmin | Argmax) => Ty::Scalar(Scalar::USize),
            simd::Form::Reduce => Ty::Scalar(s),
            _ => t.clone(),
        })
    }

    fn simd(
        &mut self,
        op: SimdOp,
        types: &[Ty],
        args: &mut [Expr],
        want: Option<&Ty>,
        env: &mut Env,
        l: usize,
    ) -> Result<Ty, Diagnostic> {
        use simd::Form;
        use SimdOp::*;
        let name = op.name();
        if args.len() != op.arity() {
            return Err(error(l, format!("{name} expects {} arguments", op.arity())));
        }
        let generic = matches!(op.form(), Form::Create | Form::Predicate | Form::Cast)
            || matches!(
                op,
                Load | LoadAligned
                    | LoadMasked
                    | LoadMerge
                    | Gather
                    | GatherMasked
                    | GatherMerge
                    | Narrow
            );
        if types.len() > usize::from(generic) {
            return Err(error(l, format!("unexpected type argument for {name}")));
        }
        if op == Lanes && types.is_empty() {
            return Err(error(l, "simd_lanes requires a SIMD or mask type argument"));
        }
        let target = || -> Result<Ty, Diagnostic> {
            let t = types
                .first()
                .or(want)
                .ok_or_else(|| error(l, format!("{name} needs an explicit result type")))?;
            validate_ty(t, self.records, l)?;
            Ok(t.clone())
        };
        let vector = |t: &Ty| {
            t.simd_storage()
                .ok_or_else(|| error(l, format!("{name} requires Simd")))
        };
        let mask = |t: &Ty| match t {
            Ty::Mask(n) => Ok(*n),
            _ => Err(error(l, format!("{name} requires Mask"))),
        };
        let us = Ty::Scalar(Scalar::USize);
        let u64t = Ty::Scalar(Scalar::U64);
        let vwant = want.filter(|t| t.simd_storage().is_some());
        let mwant = want.filter(|t| matches!(t, Ty::Mask(_)));
        let index_ty = |t: &Ty, n: usize| -> Result<(), Diagnostic> {
            if !matches!(t,Ty::Simd(Scalar::U8|Scalar::U16|Scalar::U32|Scalar::U64,k) if *k==n) {
                return Err(error(
                    l,
                    "indices must be unsigned SIMD lanes matching the data lane count",
                ));
            }
            Ok(())
        };
        match op.form() {
            Form::Cpu => {
                if op == Profile {
                    return Ok(us);
                }
                self.expect(&mut args[0], &Ty::Str, env)?;
                if !matches!(&args[0].op,Op::Text(s) if simd::feature_id(s).is_some()) {
                    return Err(error(
                        l,
                        "simd_cpu_has requires a known literal CPU feature",
                    ));
                }
                Ok(Ty::Bool)
            }
            Form::Create => {
                let t = target()?;
                if op == Lanes && matches!(t, Ty::Mask(_)) {
                    return Ok(us);
                }
                let (s, _) = vector(&t)?;
                if op == Splat {
                    self.expect(
                        &mut args[0],
                        &Ty::Scalar(if t.half_format().is_some() {
                            Scalar::F32
                        } else {
                            s
                        }),
                        env,
                    )?
                }
                Ok(if op == Lanes { us } else { t })
            }
            Form::Predicate => {
                let t = target()?;
                let n = mask(&t)?;
                if op == MaskBits && n > 64 {
                    return Err(error(l, "mask_from_bits requires at most 64 lanes"));
                }
                for a in args {
                    self.expect(a, if op == MaskBits { &u64t } else { &us }, env)?;
                }
                Ok(t)
            }
            Form::Mask => {
                let t = self.expr(&mut args[0], mwant, env)?;
                let n = mask(&t)?;
                if op == MaskOut && n > 64 {
                    return Err(error(l, "mask_to_bits requires at most 64 lanes"));
                }
                for a in &mut args[1..] {
                    self.expect(
                        a,
                        if matches!(op, MaskTest | MaskShl | MaskShr) {
                            &us
                        } else {
                            &t
                        },
                        env,
                    )?;
                }
                self.effect.fail |= op == MaskTest;
                Ok(match op {
                    MaskTest | MaskAny | MaskEvery | MaskEmpty => Ty::Bool,
                    MaskCount | MaskFirst | MaskLast => us,
                    MaskOut => u64t,
                    _ => t,
                })
            }
            Form::Select => {
                let m = self.expr(&mut args[0], None, env)?;
                let t = self.expr(&mut args[1], vwant, env)?;
                let (s, n) = vector(&t)?;
                if mask(&m)? != n {
                    return Err(error(l, "SIMD mask lane count mismatch"));
                }
                for a in &mut args[2..] {
                    self.expect(a, &t, env)?
                }
                if t.half_format().is_some() && !matches!(op, Select | Compress | Expand) {
                    return Err(error(l, "masked arithmetic requires full-precision lanes"));
                }
                self.effect.fail |= op.checked(s);
                Ok(t)
            }
            Form::Lane => {
                let t = self.expr(&mut args[0], vwant, env)?;
                let (s, n) = vector(&t)?;
                self.expect(&mut args[1], &us, env)?;
                if let Op::Number(v) = &args[1].op {
                    if integer_literal(v).is_some_and(|k| k >= n as u128) {
                        return Err(error(l, "SIMD lane out of range"));
                    }
                } else {
                    self.effect.fail = true
                }
                let s = if t.half_format().is_some() {
                    Scalar::F32
                } else {
                    s
                };
                if op == Insert {
                    self.expect(&mut args[2], &Ty::Scalar(s), env)?
                }
                Ok(if op == Extract { Ty::Scalar(s) } else { t })
            }
            Form::Cast => {
                let t = target()?;
                let (d, m) = vector(&t)?;
                let src = self.expr(&mut args[0], None, env)?;
                let (s, n) = vector(&src)?;
                let valid = match op {
                    Convert if t.half_format().is_some() || src.half_format().is_some() => {
                        m == n && (s == Scalar::F32 || d == Scalar::F32)
                    }
                    WidenLo | WidenHi
                        if t.half_format().is_some() || src.half_format().is_some() =>
                    {
                        false
                    }
                    Bitcast => d.bits() as usize * m == s.bits() as usize * n,
                    Convert => {
                        self.effect.fail |= s != d && !d.float();
                        m == n
                    }
                    _ => {
                        d.bits() == 2 * s.bits()
                            && 2 * m == n
                            && d.float() == s.float()
                            && d.signed() == s.signed()
                    }
                };
                if !valid {
                    return Err(error(l, "incompatible SIMD cast widths or lane types"));
                }
                Ok(t)
            }
            Form::Memory => {
                let storage = self.expr(&mut args[0], None, env)?;
                let Ty::Ref(q, exclusive) = storage else {
                    return Err(error(l, "SIMD memory needs a borrow"));
                };
                let item = match &*q {
                    Ty::Array(v, _) | Ty::Buffer(v) => v,
                    Ty::Slice(v, m) if !op.writes() || *m => v,
                    _ => return Err(error(l, "expected dense SIMD storage")),
                };
                if op.writes() && !exclusive {
                    return Err(error(l, "SIMD store requires an exclusive mutable borrow"));
                }
                let t = if op == Lut {
                    self.expr(&mut args[1], vwant, env)?
                } else if op.writes() {
                    self.expr(args.last_mut().unwrap(), None, env)?
                } else {
                    target()?
                };
                let (s, n) = vector(&t)?;
                if **item != Ty::Scalar(s) || op == Lut && !s.float() {
                    return Err(error(l,"SIMD memory requires matching dense scalar lanes, LUT requires floating lanes"));
                }
                if op.indexed() {
                    index_ty(&self.expr(&mut args[1], None, env)?, n)?
                } else if op != Lut {
                    self.expect(&mut args[1], &us, env)?
                }
                if op.masked() {
                    self.expect(&mut args[2], &Ty::Mask(n), env)?
                }
                if op.merge() {
                    self.expect(&mut args[3], &t, env)?
                }
                self.effect.fail = true;
                Ok(if op.writes() { Ty::Unit } else { t })
            }
            Form::Permute => {
                let t = self.expr(&mut args[0], vwant, env)?;
                let (_, n) = vector(&t)?;
                if op == Shuffle {
                    self.expect(&mut args[1], &t, env)?
                }
                index_ty(&self.expr(args.last_mut().unwrap(), None, env)?, n)?;
                self.effect.fail = true;
                Ok(t)
            }
            Form::Pack => {
                let t = self.expr(&mut args[0], None, env)?;
                let (s, n) = vector(&t)?;
                if t.half_format().is_some() {
                    return Err(error(l, "expected integer or F32 SIMD lanes"));
                }
                let result = match op {
                    Narrow => {
                        self.expect(&mut args[1], &t, env)?;
                        let dst = target()?;
                        let (d, m) = vector(&dst)?;
                        if dst.half_format().is_some()
                            || m != 2 * n
                            || s.bits() != d.bits() * 2
                            || s.float()
                            || d.float()
                        {
                            return Err(error(
                                l,
                                "saturating narrow needs twice as many half-width integer lanes",
                            ));
                        }
                        dst
                    }
                    DotI16 if s == Scalar::I16 => {
                        self.expect(&mut args[1], &t, env)?;
                        Ty::Simd(Scalar::I32, n / 2)
                    }
                    DotU8I8 if s == Scalar::I32 => {
                        self.expect(&mut args[1], &Ty::Simd(Scalar::U8, n * 4), env)?;
                        self.expect(&mut args[2], &Ty::Simd(Scalar::I8, n * 4), env)?;
                        t
                    }
                    Half | Bfloat if s == Scalar::F32 => Ty::Simd(Scalar::U16, n),
                    FromHalf | FromBfloat if s == Scalar::U16 => Ty::Simd(Scalar::F32, n),
                    _ => {
                        return Err(error(
                            l,
                            format!("incompatible SIMD pack operands for {name}"),
                        ))
                    }
                };
                validate_ty(&result, self.records, l)?;
                Ok(result)
            }
            Form::X86 => {
                let inst = op.instruction().unwrap();
                let ty = |s: Scalar| Ty::Simd(s, inst.bits / s.bits() as usize);
                for (a, &s) in args.iter_mut().zip(inst.operands) {
                    self.expect(a, &ty(s), env)?
                }
                if inst.immediate {
                    self.expect(&mut args[1], &Ty::Scalar(Scalar::U8), env)?;
                    if !matches!(args[1].op, Op::Number(_)) {
                        return Err(error(l, "expected literal imm8"));
                    }
                }
                self.effect.fail = true;
                Ok(ty(inst.result))
            }
            Form::Unary
            | Form::Binary
            | Form::Compare
            | Form::Ternary
            | Form::Reduce
            | Form::Prefix => {
                let t = self.expr(&mut args[0], vwant, env)?;
                vector(&t)?;
                for a in &mut args[1..] {
                    self.expect(a, &t, env)?
                }
                self.simd_value(op, &t, l)
            }
        }
    }
}
