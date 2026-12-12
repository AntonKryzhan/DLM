// Independent scalar semantics, including strict left-to-right reductions.
fn simd_seq(values: Vec<Value>) -> Value {
    Value::Seq(Rc::new(RefCell::new(
        values.into_iter().map(cell).collect(),
    )))
}
fn simd_at(v: &Value, i: usize) -> Result<Value, String> {
    let Value::Seq(a) = v else {
        return Err("expected SIMD value".into());
    };
    let a = a.borrow();
    let x = a.get(i).ok_or("SIMD lane out of range")?.borrow().clone();
    Ok(x)
}
fn simd_int(a: &Value) -> i128 {
    match a {
        Value::I(x) => *x as i128,
        Value::U(x) => *x as i128,
        _ => unreachable!(),
    }
}
fn simd_number(n: u64, s: Scalar) -> Value {
    match s {
        Scalar::F32 => Value::F32(n as u32),
        Scalar::F64 => Value::F(f64::from_bits(n)),
        _ => from_bits(n, s),
    }
}
fn simd_binary(op: SimdOp, s: Scalar, a: Value, b: Value) -> Result<Value, String> {
    use SimdOp::*;
    let op = op.scalar();
    if let Some(cmp) = op.compare() {
        let v = binary(cmp, a, b, Some(s), "checked")?;
        return if op == NumericEq {
            cast(&Value::U(v.bool()? as u64), s)
        } else {
            Ok(v)
        };
    }
    let symbol = match op {
        Add | WrapAdd | SatAdd => "+",
        Sub | WrapSub | SatSub => "-",
        Mul | WrapMul | SatMul => "*",
        Div => "/",
        Rem => "%",
        And => "&",
        Or => "|",
        Xor => "^",
        Shl => "<<",
        Shr => ">>",
        AndNot => return Ok(from_bits(bits(&a)? & !bits(&b)?, s)),
        Avg | AvgRound => {
            return Ok(from_bits(
                ((simd_int(&a) + simd_int(&b) + i128::from(op == AvgRound)) >> 1) as u64,
                s,
            ))
        }
        Rotl | Rotr => {
            let shift = (bits(&b)? as u32) & (s.bits() - 1);
            let back = shift.wrapping_neg() & (s.bits() - 1);
            let (lo, hi) = if op == Rotl {
                (shift, back)
            } else {
                (back, shift)
            };
            let x = bits(&a)? & (u64::MAX >> (64 - s.bits()));
            return Ok(from_bits((x << lo) | (x >> hi), s));
        }
        // Ordered comparison, retaining the first operand on ties and unordered pairs.
        Min | Max => {
            return if binary(
                if op == Min { "<" } else { ">" },
                b.clone(),
                a.clone(),
                Some(s),
                "checked",
            )?
            .bool()?
            {
                Ok(b)
            } else {
                Ok(a)
            }
        }
        _ => unreachable!(),
    };
    let mode = match op {
        WrapAdd | WrapSub | WrapMul => "wrapping",
        SatAdd | SatSub | SatMul => "saturating",
        _ => "checked",
    };
    binary(symbol, a, b, Some(s), mode)
}

fn simd_unary(op: SimdOp, s: Scalar, a: Value) -> Result<Value, String> {
    use SimdOp::*;
    if !s.float() {
        let x = bits(&a)? & (u64::MAX >> (64 - s.bits()));
        return Ok(match op {
            IsZero => Value::Bool(x == 0),
            Not => from_bits(!x, s),
            Popcnt => from_bits(x.count_ones() as u64, s),
            Clz => from_bits((x.leading_zeros() - (64 - s.bits())) as u64, s),
            Ctz => from_bits(x.trailing_zeros().min(s.bits()) as u64, s),
            SwapBytes => from_bits(x.swap_bytes() >> (64 - s.bits()), s),
            Neg => checked_int(-simd_int(&a), s, "checked")?,
            Abs => checked_int(simd_int(&a).abs(), s, "checked")?,
            _ => unreachable!(),
        });
    }
    macro_rules! unary {
        ($x:expr) => {{
            let x = $x;
            match op {
                IsZero => return Ok(Value::Bool(x == 0.0)),
                IsNegZero => return Ok(Value::Bool(x == 0.0 && x.is_sign_negative())),
                IsNan => return Ok(Value::Bool(x.is_nan())),
                IsInf => return Ok(Value::Bool(x.is_infinite())),
                IsFinite => return Ok(Value::Bool(x.is_finite())),
                SignBit => return Ok(Value::Bool(x.is_sign_negative())),
                IsNormal => return Ok(Value::Bool(x.is_normal())),
                IsSubnormal => return Ok(Value::Bool(x.is_subnormal())),
                Neg => -x,
                Abs => x.abs(),
                Sqrt => x.sqrt(),
                Trunc => x.trunc(),
                Round => x.round(),
                RoundEven => x.round_ties_even(),
                Floor => x.floor(),
                Ceil => x.ceil(),
                Sin => x.sin(),
                Cos => x.cos(),
                Exp => x.exp(),
                Exp2 => x.exp2(),
                Tanh => x.tanh(),
                Log => x.ln(),
                Log2 => x.log2(),
                _ => unreachable!(),
            }
        }};
    }
    Ok(match a {
        Value::F32(b) => Value::F32(unary!(f32::from_bits(b)).to_bits()),
        Value::F(x) => Value::F(unary!(x)),
        _ => unreachable!(),
    })
}

// Binary16 conversion with round-to-nearest-even, preserving signed zero
// and the high payload of NaNs, quieting signalling inputs.
fn simd_half(x: u32) -> u16 {
    let sign = ((x >> 16) & 0x8000) as u16;
    let e = ((x >> 23) & 255) as i32;
    let m = x & 0x7fffff;
    if e == 255 && m != 0 {
        return sign | 0x7e00 | (m >> 13) as u16;
    }
    if e > 142 {
        return sign | 0x7c00;
    }
    if e < 102 {
        return sign;
    }
    let (a, shift) = if e < 113 {
        (m | 0x800000, 126 - e)
    } else {
        (m | (((e - 112) as u32) << 23), 13)
    };
    let hi = a >> shift;
    let low = a & ((1 << shift) - 1);
    let half = 1 << (shift - 1);
    sign | (hi + u32::from(low > half || low == half && hi & 1 == 1)) as u16
}
fn simd_pack16(f: Float16, a: Value) -> Result<Value, String> {
    let x = bits(&a)? as u32;
    Ok(Value::U(match f {
        Float16::F16 => simd_half(x) as u64,
        Float16::BF16 if f32::from_bits(x).is_nan() => ((x >> 16) | 64) as u64,
        Float16::BF16 => ((x + 0x7fff + ((x >> 16) & 1)) >> 16) as u64,
    }))
}
fn simd_unpack16(f: Float16, a: Value) -> Result<Value, String> {
    let x = bits(&a)? as u32;
    Ok(Value::F32(match f {
        Float16::F16 => simd_f32(x),
        Float16::BF16 => x << 16,
    }))
}
fn simd_f32(h: u32) -> u32 {
    let (sign, e, m) = ((h & 0x8000) << 16, (h >> 10) & 31, h & 1023);
    sign | match e {
        0 => (m as f32 * (1.0 / 16777216.0)).to_bits(),
        31 => 0x7f800000 | (m << 13) | if m != 0 { 0x400000 } else { 0 },
        _ => ((e + 112) << 23) | (m << 13),
    }
}

impl Vm<'_> {
    fn simd(
        &mut self,
        op: SimdOp,
        types: &[Ty],
        args: &[Expr],
        v: Vec<Value>,
        ret: &Ty,
    ) -> Result<Value, String> {
        use simd::Form;
        use SimdOp::*;
        let at = |arg: usize, i: usize| simd_at(&v[arg], i);
        let test = |arg, i| at(arg, i)?.bool();
        let size = |arg: usize| v[arg].unsigned().map(|x| x as usize);
        let map = |n: usize, f: &dyn Fn(usize) -> Result<Value, String>| {
            (0..n).map(f).collect::<Result<Vec<_>, _>>().map(simd_seq)
        };
        let lanes = |t: &Ty| match t {
            Ty::Simd(_, n) | Ty::Simd16(_, n) | Ty::Mask(n) => *n,
            _ => unreachable!(),
        };
        let element = |t: &Ty| t.simd_storage().unwrap().0;
        if let Some(inst) = op.instruction() {
            if !simd::available(inst.feature) || (inst.bits == 512 && !simd::available("avx2")) {
                return Err(format!("unavailable SIMD feature: {}", inst.feature));
            }
        }
        if let Some(fmt) = ret.half_format() {
            match op {
                Splat => return Ok(simd_seq(vec![simd_pack16(fmt, v[0].clone())?; lanes(ret)])),
                Iota => {
                    return map(lanes(ret), &|i| {
                        simd_pack16(fmt, Value::F32((i as f32).to_bits()))
                    })
                }
                Convert => return map(lanes(ret), &|i| simd_pack16(fmt, at(0, i)?)),
                _ => {}
            }
        }
        if let Some(fmt) = args.first().and_then(|a| a.ty().half_format()) {
            let n = lanes(args[0].ty());
            // Widening a binary16 subnormal makes it a normal binary32 number.
            if matches!(op, IsNormal | IsSubnormal) {
                let exp = if fmt == Float16::F16 { 0x7c00 } else { 0x7f80 };
                return map(n, &|i| {
                    let x = bits(&at(0, i)?)? & 0x7fff;
                    Ok(Value::Bool(if op == IsNormal {
                        x & exp != 0 && x & exp != exp
                    } else {
                        x != 0 && x & exp == 0
                    }))
                });
            }
            let get = |j, i| simd_unpack16(fmt, at(j, i)?);
            if op == Convert {
                return map(n, &|i| get(0, i));
            }
            if op == Extract {
                return get(0, size(1)?);
            }
            if op == Insert {
                let k = size(1)?;
                at(0, k)?;
                return map(n, &|i| {
                    if i == k {
                        simd_pack16(fmt, v[2].clone())
                    } else {
                        at(0, i)
                    }
                });
            }
            if op != Reverse && matches!(op.form(), Form::Binary | Form::Compare | Form::Unary) {
                return map(n, &|i| {
                    let a = get(0, i)?;
                    let x = if v.len() == 1 {
                        simd_unary(op, Scalar::F32, a)?
                    } else {
                        simd_binary(op, Scalar::F32, a, get(1, i)?)?
                    };
                    if matches!(x, Value::Bool(_)) {
                        Ok(x)
                    } else {
                        simd_pack16(fmt, x)
                    }
                });
            }
        }
        if matches!(
            op,
            Fma | Lut | Splat | Load | LoadAligned | Store | StoreAligned
        ) {
            return self.intrinsic(op.name(), types, v, ret, args);
        }
        match op.form() {
            Form::Cpu => {
                return Ok(if op == Profile {
                    Value::U(1)
                } else {
                    Value::Bool(simd::available(&v[0].text()))
                })
            }
            Form::Create => {
                return match op {
                    Zero => Ok(self.zero(ret)),
                    Lanes => Ok(Value::U(lanes(&types[0]) as u64)),
                    Iota => map(lanes(ret), &|i| {
                        Ok(if element(ret).float() {
                            cast(&Value::U(i as u64), element(ret))?
                        } else {
                            from_bits(i as u64, element(ret))
                        })
                    }),
                    _ => unreachable!(),
                }
            }
            Form::Predicate => {
                let n = lanes(ret);
                return map(n, &|i| {
                    Ok(Value::Bool(match op {
                        MaskAll => true,
                        MaskNone => false,
                        MaskBits => (v[0].unsigned()? >> i) & 1 != 0,
                        MaskCountIn => i < size(0)?,
                        MaskRange => i >= size(0)? && i < size(1)?,
                        MaskSuffix => i >= n.saturating_sub(size(0)?),
                        _ => unreachable!(),
                    }))
                });
            }
            Form::Mask => {
                let n = lanes(args[0].ty());
                if op == MaskTest {
                    return at(0, size(1)?);
                }
                if matches!(ret, Ty::Mask(_)) {
                    return map(n, &|i| {
                        let a = test(0, i)?;
                        Ok(Value::Bool(match op {
                            MaskNot => !a,
                            MaskAnd => a && test(1, i)?,
                            MaskOr => a || test(1, i)?,
                            MaskXor => a ^ test(1, i)?,
                            MaskAndNot => a && !test(1, i)?,
                            MaskSelect => test(if a { 1 } else { 2 }, i)?,
                            MaskShl => size(1)? <= i && test(0, i - size(1)?)?,
                            MaskShr => size(1)? < n - i && test(0, i + size(1)?)?,
                            _ => unreachable!(),
                        }))
                    });
                }
                let (mut first, mut last, mut count, mut word) = (n, n, 0, 0u64);
                for i in 0..n {
                    if test(0, i)? {
                        first = first.min(i);
                        last = i;
                        count += 1;
                        if op == MaskOut {
                            word |= 1u64 << i
                        }
                    }
                }
                return Ok(match op {
                    MaskAny => Value::Bool(count > 0),
                    MaskEmpty => Value::Bool(count == 0),
                    MaskEvery => Value::Bool(count == n),
                    MaskCount => Value::U(count as u64),
                    MaskFirst => Value::U(first as u64),
                    MaskLast => Value::U(last as u64),
                    MaskOut => Value::U(word),
                    _ => unreachable!(),
                });
            }
            Form::Memory => {
                let (data, base, len) = self.storage(v[0].clone())?;
                let n = lanes(if op.writes() {
                    args.last().unwrap().ty()
                } else {
                    ret
                });
                let mut offsets = Vec::with_capacity(n);
                for i in 0..n {
                    if op.masked() && !test(2, i)? {
                        offsets.push(None);
                        continue;
                    }
                    let j = if op.indexed() {
                        at(1, i)?.unsigned()? as usize
                    } else {
                        size(1)?.checked_add(i).ok_or("SIMD offset overflow")?
                    };
                    if j >= len {
                        return Err("SIMD memory out of bounds".into());
                    }
                    offsets.push(Some(base + j))
                }
                if op.writes() {
                    for (i, p) in offsets.into_iter().enumerate() {
                        if let Some(j) = p {
                            *data.borrow()[j].borrow_mut() = at(v.len() - 1, i)?
                        }
                    }
                    return Ok(Value::Unit);
                }
                return map(n, &|i| match offsets[i] {
                    Some(j) => Ok(data.borrow()[j].borrow().clone()),
                    None if op.merge() => at(3, i),
                    None => Ok(self.zero(&Ty::Scalar(element(ret)))),
                });
            }
            Form::Select => {
                let n = lanes(ret);
                if matches!(op, Compress | Expand) {
                    let mut out = vec![self.zero(&Ty::Scalar(element(ret))); n];
                    let mut k = 0;
                    for i in 0..n {
                        if test(0, i)? {
                            if op == Compress {
                                out[k] = at(1, i)?
                            } else {
                                out[i] = at(1, k)?
                            }
                            k += 1
                        }
                    }
                    return Ok(simd_seq(out));
                }
                return map(n, &|i| {
                    if op == Select {
                        at(if test(0, i)? { 1 } else { 2 }, i)
                    } else if test(0, i)? {
                        simd_binary(op, element(ret), at(2, i)?, at(3, i)?)
                    } else {
                        at(1, i)
                    }
                });
            }
            _ => {}
        }
        let s = element(args[0].ty());
        let n = lanes(args[0].ty());
        match op.form() {
            Form::Lane => {
                let k = size(1)?;
                let a = at(0, k)?;
                if op == Extract {
                    return Ok(a);
                }
                map(n, &|i| {
                    if op == Broadcast {
                        Ok(a.clone())
                    } else if i == k {
                        Ok(v[2].clone())
                    } else {
                        at(0, i)
                    }
                })
            }
            Form::Cast => {
                let d = element(ret);
                if op == Bitcast {
                    let mut bytes = Vec::new();
                    for i in 0..n {
                        bytes.extend_from_slice(
                            &bits(&at(0, i)?)?.to_le_bytes()[..s.bits() as usize / 8],
                        )
                    }
                    let size = d.bits() as usize / 8;
                    return map(lanes(ret), &|i| {
                        let mut b = [0u8; 8];
                        b[..size].copy_from_slice(&bytes[i * size..(i + 1) * size]);
                        Ok(simd_number(u64::from_le_bytes(b), d))
                    });
                }
                map(lanes(ret), &|i| {
                    cast(&at(0, i + if op == WidenHi { n / 2 } else { 0 })?, d)
                })
            }
            Form::Permute => map(n, &|i| {
                let j = at(v.len() - 1, i)?.unsigned()? as usize;
                if j >= n * (v.len() - 1) {
                    return Err("SIMD permutation out of bounds".into());
                }
                at(j / n, j % n)
            }),
            Form::Pack | Form::X86 => map(lanes(ret), &|i| {
                let a = |k| at(0, k).and_then(|x| bits(&x)).map(|x| x as u32);
                Ok(match op {
                    Half => Value::U(simd_half(a(i)?) as u64),
                    FromHalf => Value::F32(simd_f32(a(i)?)),
                    Bfloat => {
                        let x = a(i)?;
                        Value::U(if f32::from_bits(x).is_nan() {
                            (x >> 16) | 64
                        } else {
                            (x + 0x7fff + ((x >> 16) & 1)) >> 16
                        } as u64)
                    }
                    FromBfloat => Value::F32(a(i)? << 16),
                    Narrow => {
                        checked_int(simd_int(&at(i / n, i % n)?), element(ret), "saturating")?
                    }
                    DotI16 | Pmaddwd | Vpmaddwd256 | Vpmaddwd512 => {
                        let mut sum = 0;
                        for j in i * 2..i * 2 + 2 {
                            sum += simd_int(&at(0, j)?) * simd_int(&at(1, j)?)
                        }
                        from_bits(sum as u64, Scalar::I32)
                    }
                    DotU8I8 | Vpdpbusd => {
                        let mut sum = simd_int(&at(0, i)?);
                        for j in i * 4..i * 4 + 4 {
                            sum += simd_int(&at(1, j)?) * simd_int(&at(2, j)?)
                        }
                        from_bits(sum as u64, Scalar::I32)
                    }
                    Pshufb | Vpshufb256 | Vpshufb512 => {
                        let b = at(1, i)?.unsigned()? as usize;
                        if b & 128 != 0 {
                            Value::U(0)
                        } else {
                            at(0, (i & !15) + (b & 15))?
                        }
                    }
                    Pshufd => at(0, (size(1)? >> (2 * i)) & 3)?,
                    Vpopcntd => simd_unary(Popcnt, s, at(0, i)?)?,
                    Paddusb | Vpaddusb256 | Vpaddusb512 => {
                        simd_binary(SatAdd, s, at(0, i)?, at(1, i)?)?
                    }
                    _ => unreachable!(),
                })
            }),
            Form::Reduce | Form::Prefix => {
                let value = |i| {
                    if op == Dot {
                        simd_binary(Mul, s, at(0, i)?, at(1, i)?)
                    } else {
                        at(0, i)
                    }
                };
                let mut acc = value(0)?;
                let mut index = 0;
                let prefix = op.form() == Form::Prefix;
                let mut out = Vec::new();
                if prefix {
                    out.push(acc.clone())
                }
                for i in 1..n {
                    let x = value(i)?;
                    if matches!(op, Argmin | Argmax) {
                        if binary(
                            if op == Argmin { "<" } else { ">" },
                            x.clone(),
                            acc.clone(),
                            Some(s),
                            "checked",
                        )?
                        .bool()?
                        {
                            index = i;
                            acc = x
                        }
                    } else {
                        acc = simd_binary(if op == Dot { Add } else { op }, s, acc, x)?;
                        if prefix {
                            out.push(acc.clone())
                        }
                    }
                }
                Ok(if prefix {
                    simd_seq(out)
                } else if matches!(op, Argmin | Argmax) {
                    Value::U(index as u64)
                } else {
                    acc
                })
            }
            _ => map(n, &|i| match op {
                Reverse => at(0, n - 1 - i),
                ZipLo | ZipHi => at(i % 2, i / 2 + if op == ZipHi { n / 2 } else { 0 }),
                UnzipLo | UnzipHi => at(i / (n / 2), i * 2 % n + usize::from(op == UnzipHi)),
                Clamp => simd_binary(
                    Min,
                    s,
                    simd_binary(Max, s, at(0, i)?, at(1, i)?)?,
                    at(2, i)?,
                ),
                _ if v.len() == 1 => simd_unary(op, s, at(0, i)?),
                _ => simd_binary(op, s, at(0, i)?, at(1, i)?),
            }),
        }
    }
}
