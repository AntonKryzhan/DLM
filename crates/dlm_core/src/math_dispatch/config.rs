pub const MATMUL_BLOCK_WORK: usize = 32768;
pub const MATMUL_AVX2_WORK: usize = 4096;
pub const MATMUL_AVX512_WORK: usize = 32768;
pub const MATMUL_MIN_COLUMNS: usize = 8;
pub const MATMUL_MIN_INNER: usize = 4;
pub const MATMUL_AVX512_MIN_ROWS: usize = 4;
pub const MATMUL_AVX512_MIN_COLUMNS: usize = 32;
pub const MATMUL_AVX512_MIN_INNER: usize = 8;
pub const MATMUL_ROUTE_BLOCKED: usize = 1;
pub const MATMUL_ROUTE_AVX2: usize = 2;
pub const MATMUL_ROUTE_AVX512: usize = 4;
// Used by the Rust fallback and exported by build.rs to C.
#[allow(dead_code)]
pub const MATMUL_BLOCK_COLUMNS: usize = 64;
#[allow(dead_code)]
pub const FFT_TWIDDLE_BLOCK: usize = 32;
pub const CSR_PARALLEL_ROWS: usize = 256;
pub const CSR_PARALLEL_NNZ: usize = 1 << 18;
pub const DFT_MAX: usize = 1 << 13;
pub const NTT_MODULUS: usize = 998_244_353;
pub const NTT_ROOT: usize = 3;
pub const NTT_MAX: usize = 1 << 23;
pub const NTT_DIRECT_FACTOR: usize = 5;
