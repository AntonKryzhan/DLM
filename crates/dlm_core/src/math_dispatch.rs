//! Execution plans for the dense numerical builtins shared by the interpreter and C backend.
//! CPU implementations preserve each output's accumulation order and use separate multiply/add.

use crate::backend_capability::BackendCapability;
use crate::ordinary::OrdinaryType;
use crate::prelude_lowering::PreludeLoweringTarget;
use std::fmt;

pub(crate) mod config;
pub mod vulkan;

pub const NTT_MODULUS: u32 = config::NTT_MODULUS as u32;
pub const NTT_MAX: usize = config::NTT_MAX;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MathOperation {
    Matmul,
    Fourier,
    RealConvolution,
    ModularConvolution,
    SparseMatvec,
    LinearSolve,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NumericalContract {
    OrderedBinary64,
    ExactModular,
    BoundedAbsolute,
    ExactSigned,
    CertifiedResidual,
}

impl fmt::Display for NumericalContract {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::OrderedBinary64 => f.write_str("strict binary64"),
            Self::ExactModular => write!(f, "exact modulo {NTT_MODULUS}"),
            Self::BoundedAbsolute => f.write_str("absolute error bounded against strict binary64"),
            Self::ExactSigned => f.write_str("exact signed integer coefficients"),
            Self::CertifiedResidual => f.write_str("certified forward error in the infinity norm"),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Algorithm {
    ScalarMatmul,
    BlockedMatmul,
    Avx2Matmul,
    Radix2Fft,
    TableDft,
    FftConvolution,
    DirectModularConvolution,
    NttConvolution,
    CsrMatvec,
    ParallelCsrMatvec,
    VulkanMatmul,
    VulkanFourier,
    VulkanRealConvolution,
    VulkanCsrMatvec,
    VulkanNttConvolution,
    CertifiedIntegerConvolution,
    CertifiedSolve,
}

#[derive(Clone, Copy, Debug)]
pub struct Registration {
    pub algorithm: Algorithm,
    pub operation: MathOperation,
    pub name: &'static str,
    pub target: PreludeLoweringTarget,
    pub capabilities: &'static [BackendCapability],
    pub numerical_contract: NumericalContract,
    pub requirements: &'static str,
    pub complexity: &'static str,
}

use Algorithm::*;
use BackendCapability::{Batchable, Deterministic, GpuResident, Pure, ValuePreserving, Vectorizable};
use MathOperation::*;
use NumericalContract::{BoundedAbsolute, CertifiedResidual, ExactModular, ExactSigned, OrderedBinary64};
use PreludeLoweringTarget::{GpuBatch, NativeScalar, NativeVector};

const SCALAR: &[BackendCapability] = &[Deterministic, Pure, ValuePreserving];
const VECTOR: &[BackendCapability] = &[Deterministic, Pure, ValuePreserving, Vectorizable];
const GPU: &[BackendCapability] = &[Batchable, GpuResident];

pub const ALGORITHMS: &[Registration] = &[
    Registration {
        algorithm: ScalarMatmul,
        operation: Matmul,
        name: "scalar-matmul",
        target: NativeScalar,
        capabilities: SCALAR,
        numerical_contract: OrderedBinary64,
        requirements: "row-major dense matrices",
        complexity: "rows * inner * columns",
    },
    Registration {
        algorithm: BlockedMatmul,
        operation: Matmul,
        name: "blocked-matmul",
        target: NativeScalar,
        capabilities: SCALAR,
        numerical_contract: OrderedBinary64,
        requirements: "finite row-major dense matrices",
        complexity: "rows * inner * columns",
    },
    Registration {
        algorithm: Avx2Matmul,
        operation: Matmul,
        name: "avx2-matmul",
        target: NativeVector,
        capabilities: VECTOR,
        numerical_contract: OrderedBinary64,
        requirements: "CPU with AVX2, finite row-major dense matrices",
        complexity: "rows * inner * columns",
    },
    Registration {
        algorithm: Radix2Fft,
        operation: Fourier,
        name: "radix2-fft",
        target: NativeScalar,
        capabilities: SCALAR,
        numerical_contract: OrderedBinary64,
        requirements: "empty or power-of-two interleaved complex vector",
        complexity: "n log2(n)",
    },
    Registration {
        algorithm: TableDft,
        operation: Fourier,
        name: "table-dft",
        target: NativeScalar,
        capabilities: SCALAR,
        numerical_contract: OrderedBinary64,
        requirements: "non-power-of-two interleaved complex vector within DFT limit",
        complexity: "n²",
    },
    Registration {
        algorithm: FftConvolution,
        operation: RealConvolution,
        name: "fft-convolution",
        target: NativeScalar,
        capabilities: SCALAR,
        numerical_contract: OrderedBinary64,
        requirements: "real vectors with power-of-two padding",
        complexity: "n log2(n) for padded length n",
    },
    Registration {
        algorithm: DirectModularConvolution,
        operation: ModularConvolution,
        name: "direct-modular-convolution",
        target: NativeScalar,
        capabilities: SCALAR,
        numerical_contract: ExactModular,
        requirements: "Nat coefficients reduced modulo the registered prime",
        complexity: "left * right",
    },
    Registration {
        algorithm: NttConvolution,
        operation: ModularConvolution,
        name: "radix2-ntt-convolution",
        target: NativeScalar,
        capabilities: SCALAR,
        numerical_contract: ExactModular,
        requirements: "Nat coefficients and padding within the prime's radix-2 order",
        complexity: "n log2(n) for padded length n",
    },
    Registration {
        algorithm: CsrMatvec,
        operation: SparseMatvec,
        name: "csr-matvec",
        target: NativeScalar,
        capabilities: SCALAR,
        numerical_contract: OrderedBinary64,
        requirements: "validated CSR offsets and column indices",
        complexity: "rows + nonzeros",
    },
    Registration {
        algorithm: ParallelCsrMatvec,
        operation: SparseMatvec,
        name: "parallel-csr-matvec",
        target: NativeScalar,
        capabilities: &[Batchable, Deterministic, Pure, ValuePreserving],
        numerical_contract: OrderedBinary64,
        requirements: "large finite CSR operands and multiple CPU cores",
        complexity: "rows + nonzeros, independent row ranges",
    },
    Registration {
        algorithm: VulkanMatmul,
        operation: Matmul,
        name: "vulkan-matmul",
        target: GpuBatch,
        capabilities: GPU,
        numerical_contract: BoundedAbsolute,
        requirements: "compute queue, dense matrices, FP32 or shaderFloat64 within tolerance",
        complexity: "rows * inner * columns",
    },
    Registration {
        algorithm: VulkanFourier,
        operation: Fourier,
        name: "vulkan-radix2-fft",
        target: GpuBatch,
        capabilities: GPU,
        numerical_contract: BoundedAbsolute,
        requirements: "compute queue, power-of-two length and a sufficient tolerance",
        complexity: "n log2(n)",
    },
    Registration {
        algorithm: VulkanRealConvolution,
        operation: RealConvolution,
        name: "vulkan-fft-convolution",
        target: GpuBatch,
        capabilities: GPU,
        numerical_contract: BoundedAbsolute,
        requirements: "compute queue, supported padding and a sufficient tolerance",
        complexity: "n log2(n) for padded length n",
    },
    Registration {
        algorithm: VulkanCsrMatvec,
        operation: SparseMatvec,
        name: "vulkan-csr-matvec",
        target: GpuBatch,
        capabilities: GPU,
        numerical_contract: BoundedAbsolute,
        requirements: "compute queue, validated CSR and a sufficient tolerance",
        complexity: "rows + nonzeros",
    },
    Registration {
        algorithm: VulkanNttConvolution,
        operation: ModularConvolution,
        name: "vulkan-radix2-ntt-convolution",
        target: GpuBatch,
        capabilities: &[Batchable, GpuResident, Deterministic, ValuePreserving],
        numerical_contract: ExactModular,
        requirements: "compute queue with 32-bit integer shaders and padding within the prime's radix-2 order",
        complexity: "n log2(n) for padded length n",
    },
    Registration {
        algorithm: CertifiedIntegerConvolution,
        operation: RealConvolution,
        name: "certified-integer-convolution",
        target: NativeScalar,
        capabilities: SCALAR,
        numerical_contract: ExactSigned,
        requirements: "integer coefficients with a verified signed residue bound",
        complexity: "min(left * right, n log2(n))",
    },
    Registration {
        algorithm: CertifiedSolve,
        operation: LinearSolve,
        name: "certified-linear-solve",
        target: NativeScalar,
        capabilities: &[Pure, Deterministic],
        numerical_contract: CertifiedResidual,
        requirements: "verified positive definiteness or row dominance, finite residual within tolerance",
        complexity: "n^3",
    },
];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct MathPlan {
    pub algorithm: Algorithm,
    pub work_units: u128,
    /// Points in the transform, including padding when needed.
    pub transform_points: usize,
}

impl MathPlan {
    pub fn registration(self) -> &'static Registration {
        ALGORITHMS
            .iter()
            .find(|r| r.algorithm == self.algorithm)
            .expect("registered kernel")
    }
}

impl fmt::Display for MathPlan {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let registration = self.registration();
        self.fmt_with_registration(f, registration.name, registration.requirements)
    }
}

impl MathPlan {
    fn fmt_with_registration(&self, f: &mut fmt::Formatter<'_>, name: &str, requirements: &str) -> fmt::Result {
        let r = self.registration();
        write!(f, "algorithm: {}\ntarget: {}\nnumerical contract: {}\nrequirements: {}\ncomplexity: {}\nwork units: {}",
            name, r.target, r.numerical_contract, requirements, r.complexity, self.work_units)?;
        if self.transform_points != 0 {
            write!(f, "\ntransform points: {}", self.transform_points)?;
        }
        Ok(())
    }
}

pub fn host_avx2() -> bool {
    #[cfg(target_arch = "x86_64")]
    {
        std::is_x86_feature_detected!("avx2")
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        false
    }
}

pub fn plan_matmul(rows: usize, inner: usize, columns: usize, avx2: bool) -> MathPlan {
    let work_units = matmul_work(rows, inner, columns);
    let routes = matmul_routes_for_work(rows, inner, columns, work_units);
    let algorithm = if avx2 && routes & config::MATMUL_ROUTE_AVX2 != 0 {
        Avx2Matmul
    } else if routes & config::MATMUL_ROUTE_BLOCKED != 0 {
        BlockedMatmul
    } else {
        ScalarMatmul
    };
    MathPlan {
        algorithm,
        work_units,
        transform_points: 0,
    }
}

fn matmul_work(rows: usize, inner: usize, columns: usize) -> u128 {
    (rows as u128)
        .saturating_mul(inner as u128)
        .saturating_mul(columns as u128)
}

pub(crate) fn matmul_routes(rows: usize, inner: usize, columns: usize) -> usize {
    matmul_routes_for_work(rows, inner, columns, matmul_work(rows, inner, columns))
}

fn matmul_routes_for_work(rows: usize, inner: usize, columns: usize, work: u128) -> usize {
    use config::*;
    if columns < MATMUL_MIN_COLUMNS || inner < MATMUL_MIN_INNER {
        return 0;
    }
    let mut routes = 0;
    if work >= MATMUL_AVX2_WORK as u128 {
        routes |= MATMUL_ROUTE_AVX2;
    }
    if work >= MATMUL_BLOCK_WORK as u128 {
        routes |= MATMUL_ROUTE_BLOCKED;
    }
    if rows >= MATMUL_AVX512_MIN_ROWS
        && inner >= MATMUL_AVX512_MIN_INNER
        && columns >= MATMUL_AVX512_MIN_COLUMNS
        && work >= MATMUL_AVX512_WORK as u128
    {
        routes |= MATMUL_ROUTE_AVX512;
    }
    routes
}

/// Describes the current host's finite-input CPU path for this shape.
pub fn plan_host_matmul(rows: usize, inner: usize, columns: usize) -> impl fmt::Display {
    struct HostPlan(MathPlan, bool);
    impl fmt::Display for HostPlan {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            if self.1 {
                self.0.fmt_with_registration(f, "avx512-matmul", "CPU with AVX-512F, finite row-major dense matrices")
            } else {
                fmt::Display::fmt(&self.0, f)
            }
        }
    }

    #[cfg(dlm_math_compute)]
    let (plan, avx512) = {
        extern "C" {
            fn dlm_math_cpu_matmul_route(routes: std::ffi::c_uint) -> std::ffi::c_uint;
        }
        let work_units = matmul_work(rows, inner, columns);
        let routes = matmul_routes_for_work(rows, inner, columns, work_units);
        // SAFETY: there are no pointers and the mask contains only known routes.
        let route = unsafe { dlm_math_cpu_matmul_route(routes as _) } as usize;
        let algorithm = match route {
            config::MATMUL_ROUTE_AVX2 | config::MATMUL_ROUTE_AVX512 => Avx2Matmul,
            config::MATMUL_ROUTE_BLOCKED => BlockedMatmul,
            _ => ScalarMatmul,
        };
        (MathPlan { algorithm, work_units, transform_points: 0 }, route == config::MATMUL_ROUTE_AVX512)
    };
    #[cfg(not(dlm_math_compute))]
    let (plan, avx512) = (plan_matmul(rows, inner, columns, host_avx2()), false);
    HostPlan(plan, avx512)
}

pub fn plan_fourier(points: usize) -> Option<MathPlan> {
    let (algorithm, work_units) = if points == 0 || points.is_power_of_two() {
        (Radix2Fft, butterflies(points))
    } else if points <= config::DFT_MAX {
        (TableDft, (points as u128).pow(2))
    } else {
        return None;
    };
    Some(MathPlan {
        algorithm,
        work_units,
        transform_points: points,
    })
}

pub fn plan_real_convolution(left: usize, right: usize) -> Option<MathPlan> {
    let len = convolution_len(left, right)?;
    let points = padded_points(len, crate::float::VEC_MAX / 2)?;
    Some(MathPlan {
        algorithm: FftConvolution,
        work_units: 3 * butterflies(points) + points as u128,
        transform_points: points,
    })
}

pub fn plan_modular_convolution(left: usize, right: usize) -> Option<MathPlan> {
    let len = convolution_len(left, right)?;
    let points = padded_points(len, NTT_MAX)?;
    let work = (left as u128) * (right as u128);
    let transform_work = 3 * butterflies(points) + points as u128;
    if work <= transform_work * config::NTT_DIRECT_FACTOR as u128 {
        return Some(MathPlan {
            algorithm: DirectModularConvolution,
            work_units: work,
            transform_points: 0,
        });
    }
    Some(MathPlan {
        algorithm: NttConvolution,
        work_units: transform_work,
        transform_points: points,
    })
}

pub(crate) fn convolution_len(left: usize, right: usize) -> Option<usize> {
    if left == 0 || right == 0 {
        return Some(0);
    }
    left.checked_add(right - 1)
}

fn padded_points(len: usize, limit: usize) -> Option<usize> {
    if len == 0 {
        return Some(0);
    }
    len.checked_next_power_of_two().filter(|n| *n <= limit)
}

fn butterflies(points: usize) -> u128 {
    (points / 2) as u128 * points.checked_ilog2().unwrap_or(0) as u128
}

/// Shape-dependent kernels have the same typed call boundary for all implementations.
pub(crate) fn builtin_signature(name: &str) -> Option<(Vec<OrdinaryType>, OrdinaryType)> {
    use OrdinaryType::{Bool, Float, FloatVec, Nat, NatVec, Option, Product};
    let bounded = || Product(Box::new(FloatVec), Box::new(Product(Box::new(Float), Box::new(Bool))));
    let (parameters, elements) = match name {
        "fv_matmul" => (vec![FloatVec, FloatVec, Nat, Nat, Nat], FloatVec),
        "fft_forward" | "fft_inverse" => (vec![FloatVec], FloatVec),
        "fft_convolve" => (vec![FloatVec, FloatVec], FloatVec),
        "fft2_forward" | "fft2_inverse" => (vec![FloatVec, Nat, Nat], FloatVec),
        "ntt_convolve" => (vec![NatVec, NatVec], NatVec),
        "fv_matmul_bounded" => (vec![FloatVec, FloatVec, Nat, Nat, Nat, Float], bounded()),
        "fft_bounded" => (vec![FloatVec, Bool, Float], bounded()),
        "fft_convolve_bounded" => (vec![FloatVec, FloatVec, Float], bounded()),
        "la_csr_matvec_bounded" => (vec![NatVec, NatVec, FloatVec, FloatVec, Float], bounded()),
        "ntt_convolve_accel" => (vec![NatVec, NatVec], Product(Box::new(NatVec), Box::new(Bool))),
        "fft_convolve_integer" => (vec![FloatVec, FloatVec], FloatVec),
        "la_solve_certified" => (vec![FloatVec, FloatVec, Nat, Float], bounded()),
        _ => return None,
    };
    Some((parameters, Option(Box::new(elements))))
}
