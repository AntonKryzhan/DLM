use crate::compile::{IrExpr, IrInit, IrOp, IrProgram};
use crate::float::VEC_MAX;
use crate::math_dispatch::{self, Algorithm};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Shape {
    Vector(usize),
    SomeVector(usize),
}

fn nat(expr: &IrExpr) -> Option<usize> {
    match expr.op {
        IrOp::Nat(n) => usize::try_from(n).ok(),
        _ => None,
    }
}

fn capacity(elements: usize) -> Option<usize> {
    (elements <= VEC_MAX).then_some(elements)
}

fn area(rows: usize, cols: usize) -> Option<usize> {
    capacity(rows.checked_mul(cols)?)
}

fn vector(expr: &IrExpr, globals: &[Option<Shape>], locals: &[Option<Shape>]) -> Option<usize> {
    match shape(expr, globals, locals)? {
        Shape::Vector(len) => Some(len),
        Shape::SomeVector(_) => None,
    }
}

pub(super) fn shape(
    expr: &IrExpr,
    globals: &[Option<Shape>],
    locals: &[Option<Shape>],
) -> Option<Shape> {
    match &expr.op {
        IrOp::Global(id) => globals.get(*id).copied().flatten(),
        IrOp::Local(id) => locals.get(*id).copied().flatten(),
        IrOp::If(_, a, b) => {
            let a = shape(a, globals, locals)?;
            (shape(b, globals, locals) == Some(a)).then_some(a)
        }
        IrOp::UnwrapOr(value, fallback) => match shape(value, globals, locals) {
            Some(Shape::SomeVector(len)) => Some(Shape::Vector(len)),
            _ if matches!(value.op, IrOp::Empty("none")) => shape(fallback, globals, locals),
            _ => None,
        },
        IrOp::Builtin { name, args } => {
            let len = |x| vector(x, globals, locals);
            match (name.as_str(), args.as_slice()) {
                ("fv_empty", []) => Some(Shape::Vector(0)),
                ("some", [value]) => Some(Shape::SomeVector(len(value)?)),
                ("fv_new", [count, _]) => Some(Shape::SomeVector(capacity(nat(count)?)?)),
                ("fv_from_list", [list]) => match &list.op {
                    IrOp::Builtin { name, args } if name == "list" => {
                        Some(Shape::SomeVector(capacity(args.len())?))
                    }
                    _ => None,
                },
                ("fv_set", [value, index, _]) => {
                    let count = len(value)?;
                    (nat(index)? < count).then_some(Shape::SomeVector(count))
                }
                ("fv_slice", [value, start, count]) => {
                    let available = len(value)?.checked_sub(nat(start)?)?;
                    let count = nat(count)?;
                    (count <= available).then_some(Shape::SomeVector(count))
                }
                ("fv_concat", [a, b]) => {
                    Some(Shape::SomeVector(capacity(len(a)?.checked_add(len(b)?)?)?))
                }
                ("fv_scale", [value, _]) => Some(Shape::Vector(len(value)?)),
                ("fv_add" | "fv_sub" | "fv_mul", [a, b]) | ("fv_axpy", [_, a, b]) => {
                    let count = len(a)?;
                    (len(b)? == count).then_some(Shape::SomeVector(count))
                }
                ("fv_matmul", [a, b, rows, inner, cols]) => {
                    let (r, m, c) = (nat(rows)?, nat(inner)?, nat(cols)?);
                    (len(a)? == area(r, m)? && len(b)? == area(m, c)?)
                        .then_some(Shape::SomeVector(area(r, c)?))
                }
                ("fv_transpose", [x, rows, cols]) => {
                    let count = area(nat(rows)?, nat(cols)?)?;
                    (len(x)? == count).then_some(Shape::SomeVector(count))
                }
                ("fft_forward" | "fft_inverse", [x]) => {
                    let count = len(x)?;
                    (count % 2 == 0 && math_dispatch::plan_fourier(count / 2).is_some())
                        .then_some(Shape::SomeVector(count))
                }
                ("fft_convolve", [a, b]) => {
                    let (a, b) = (len(a)?, len(b)?);
                    math_dispatch::plan_real_convolution(a, b)?;
                    Some(Shape::SomeVector(math_dispatch::convolution_len(a, b)?))
                }
                _ => None,
            }
        }
        _ => None,
    }
}

pub(super) fn global_shapes(program: &IrProgram) -> Vec<Option<Shape>> {
    let mut shapes = vec![None; program.globals.len()];
    for init in &program.init {
        if let IrInit::Global { index, expr } = init {
            let value = match &expr.op {
                IrOp::Call { function, args } if args.is_empty() => program
                    .functions
                    .get(*function)
                    .filter(|f| f.declaration.is_none() && !f.is_lambda && f.captures == 0)
                    .map_or(expr, |f| &f.body),
                _ => expr,
            };
            shapes[*index] = shape(value, &shapes, &[]);
        }
    }
    shapes
}

pub(super) struct Call {
    pub symbol: &'static str,
    pub value_count: usize,
    pub constants: Vec<usize>,
}

pub(super) fn specialize(
    name: &str,
    args: &[IrExpr],
    globals: &[Option<Shape>],
    locals: &[Option<Shape>],
) -> Option<Call> {
    let (symbol, value_count, constants) = match (name, args) {
        ("fv_matmul", [_, _, rows, inner, cols]) => {
            let (r, m, c) = (
                capacity(nat(rows)?)?,
                capacity(nat(inner)?)?,
                capacity(nat(cols)?)?,
            );
            area(r, m)?;
            area(m, c)?;
            area(r, c)?;
            (
                "dvb_fv_matmul_sized",
                2,
                vec![r, m, c, math_dispatch::matmul_routes(r, m, c)],
            )
        }
        ("fv_transpose", [_, rows, cols]) => {
            let (r, c) = (capacity(nat(rows)?)?, capacity(nat(cols)?)?);
            area(r, c)?;
            ("dvb_fv_transpose_sized", 1, vec![r, c])
        }
        ("fft2_forward" | "fft2_inverse", [_, rows, cols]) => {
            let (r, c) = (capacity(nat(rows)?)?, capacity(nat(cols)?)?);
            area(area(r, c)?, 2)?;
            (
                "dvb_fft2_sized",
                1,
                vec![r, c, usize::from(name == "fft2_inverse")],
            )
        }
        ("fft_forward" | "fft_inverse", [x]) => {
            let count = vector(x, globals, locals)?;
            if count % 2 != 0 {
                return None;
            }
            let plan = math_dispatch::plan_fourier(count / 2)?;
            let radix2 = usize::from(plan.algorithm == Algorithm::Radix2Fft);
            (
                "dvb_fft_sized",
                1,
                vec![count, usize::from(name == "fft_inverse"), radix2],
            )
        }
        ("fft_convolve", [a, b]) => {
            let (a, b) = (vector(a, globals, locals)?, vector(b, globals, locals)?);
            let plan = math_dispatch::plan_real_convolution(a, b)?;
            (
                "dvb_fft_convolve_sized",
                2,
                vec![a, b, plan.transform_points],
            )
        }
        _ => return None,
    };
    Some(Call {
        symbol,
        value_count,
        constants,
    })
}
