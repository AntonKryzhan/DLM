#include <math.h>
#include <stdbool.h>
#include <stddef.h>
#include <stdlib.h>
#include <string.h>

#ifndef DN_CPU_PROFILE
#define DN_CPU_PROFILE 0
#endif

#if (defined(__x86_64__) || defined(_M_X64)) && (defined(__GNUC__) || defined(__clang__))
#include <immintrin.h>
#define DM_CPU_X86 1
#else
#define DM_CPU_X86 0
#endif

enum {
    DM_TRANSPOSE_BLOCK = 32,
    DM_TRANSPOSE_BLOCK_MIN_CELLS = 256,
    DM_TRANSPOSE_AVX512_MIN_CELLS = 4096,
    DM_FFT_AVX2_MIN_POINTS = 128,
    DM_FFT_AVX512_MIN_POINTS = 1024,
};

static bool dm_has_avx2(void) {
#if DM_CPU_X86
    return DN_CPU_PROFILE != 1 && DN_CPU_PROFILE != 2 && __builtin_cpu_supports("avx2");
#else
    return false;
#endif
}

static bool dm_has_avx512(void) {
#if DM_CPU_X86
    return DN_CPU_PROFILE != 1 && DN_CPU_PROFILE != 2 && DN_CPU_PROFILE != 3
        && __builtin_cpu_supports("avx512f");
#else
    return false;
#endif
}

static double dm_matmul_cell(const double *a, const double *b, size_t inner, size_t columns, size_t j) {
    double sum = 0.0;
    for (size_t l = 0; l < inner; l++) {
        double product = a[l] * b[l * columns + j];
        sum = sum + product;
    }
    return sum;
}

static void dm_matmul_blocked(
    const double *a, const double *b, double *restrict out, size_t rows, size_t inner, size_t columns
) {
    memset(out, 0, rows * columns * sizeof(double));
    for (size_t i = 0; i < rows; i++) {
        double *dst = out + i * columns;
        for (size_t start = 0; start < columns; start += DLM_MATH_MATMUL_BLOCK_COLUMNS) {
            size_t end = start + DLM_MATH_MATMUL_BLOCK_COLUMNS;
            if (end > columns) end = columns;
            for (size_t l = 0; l < inner; l++) {
                double left = a[i * inner + l];
                const double *right = b + l * columns;
                for (size_t j = start; j < end; j++) dst[j] = dst[j] + left * right[j];
            }
        }
    }
}

#if DM_CPU_X86
/* The caller supplies constant tile sizes so these short loops stay in registers. */
__attribute__((target("avx2"), always_inline))
static inline void dm_matmul_tile(
    const double *a, const double *b, double *out, size_t inner, size_t columns,
    size_t row_count, size_t groups
) {
    __m256d sums[2][4];
    #pragma GCC unroll 2
    for (size_t r = 0; r < row_count; r++) {
        #pragma GCC unroll 4
        for (size_t g = 0; g < groups; g++)
            sums[r][g] = _mm256_setzero_pd();
    }
    for (size_t l = 0; l < inner; l++) {
        __m256d right[4];
        #pragma GCC unroll 4
        for (size_t g = 0; g < groups; g++) right[g] = _mm256_loadu_pd(b + l * columns + 4 * g);
        #pragma GCC unroll 2
        for (size_t r = 0; r < row_count; r++) {
            __m256d left = _mm256_set1_pd(a[r * inner + l]);
            #pragma GCC unroll 4
            for (size_t g = 0; g < groups; g++)
                sums[r][g] = _mm256_add_pd(sums[r][g], _mm256_mul_pd(left, right[g]));
        }
    }
    #pragma GCC unroll 2
    for (size_t r = 0; r < row_count; r++) {
        #pragma GCC unroll 4
        for (size_t g = 0; g < groups; g++)
            _mm256_storeu_pd(out + r * columns + 4 * g, sums[r][g]);
    }
}

__attribute__((target("avx2"), always_inline))
static inline void dm_matmul_rows(
    const double *a, const double *b, double *out, size_t inner, size_t columns, size_t row_count
) {
    size_t j = 0;
    for (; j + 16 <= columns; j += 16)
        dm_matmul_tile(a, b + j, out + j, inner, columns, row_count, 4);
    for (; j + 4 <= columns; j += 4)
        dm_matmul_tile(a, b + j, out + j, inner, columns, row_count, 1);
    for (size_t r = 0; r < row_count; r++)
        for (size_t col = j; col < columns; col++)
            out[r * columns + col] = dm_matmul_cell(a + r * inner, b, inner, columns, col);
}

__attribute__((target("avx2")))
static void dm_matmul_avx2(
    const double *a, const double *b, double *out, size_t rows, size_t inner, size_t columns
) {
    size_t i = 0;
    for (; i + 2 <= rows; i += 2)
        dm_matmul_rows(a + i * inner, b, out + i * columns, inner, columns, 2);
    if (i < rows) dm_matmul_rows(a + i * inner, b, out + i * columns, inner, columns, 1);
}

__attribute__((target("avx512f"), always_inline))
static inline void dm_matmul_tile512(
    const double *a, const double *b, double *out, size_t inner, size_t columns,
    size_t row_count, size_t groups
) {
    __m512d sums[4][4];
    #pragma GCC unroll 4
    for (size_t r = 0; r < row_count; r++) {
        #pragma GCC unroll 4
        for (size_t g = 0; g < groups; g++)
            sums[r][g] = _mm512_setzero_pd();
    }
    for (size_t l = 0; l < inner; l++) {
        __m512d right[4];
        #pragma GCC unroll 4
        for (size_t g = 0; g < groups; g++)
            right[g] = _mm512_loadu_pd(b + l * columns + 8 * g);
        #pragma GCC unroll 4
        for (size_t r = 0; r < row_count; r++) {
            __m512d left = _mm512_set1_pd(a[r * inner + l]);
            #pragma GCC unroll 4
            for (size_t g = 0; g < groups; g++)
                sums[r][g] = _mm512_add_pd(sums[r][g], _mm512_mul_pd(left, right[g]));
        }
    }
    #pragma GCC unroll 4
    for (size_t r = 0; r < row_count; r++) {
        #pragma GCC unroll 4
        for (size_t g = 0; g < groups; g++)
            _mm512_storeu_pd(out + r * columns + 8 * g, sums[r][g]);
    }
}

__attribute__((target("avx512f"), always_inline))
static inline void dm_matmul_tail512(
    const double *a, const double *b, double *out, size_t inner, size_t columns,
    size_t row_count, __mmask8 mask
) {
    __m512d sums[4];
    #pragma GCC unroll 4
    for (size_t r = 0; r < row_count; r++) sums[r] = _mm512_setzero_pd();
    for (size_t l = 0; l < inner; l++) {
        __m512d right = _mm512_maskz_loadu_pd(mask, b + l * columns);
        #pragma GCC unroll 4
        for (size_t r = 0; r < row_count; r++) {
            __m512d left = _mm512_set1_pd(a[r * inner + l]);
            sums[r] = _mm512_add_pd(sums[r], _mm512_mul_pd(left, right));
        }
    }
    #pragma GCC unroll 4
    for (size_t r = 0; r < row_count; r++) _mm512_mask_storeu_pd(out + r * columns, mask, sums[r]);
}

__attribute__((target("avx512f"), always_inline))
static inline void dm_matmul_rows512(
    const double *a, const double *b, double *out, size_t inner, size_t columns, size_t row_count
) {
    size_t j = 0;
    for (; j + 32 <= columns; j += 32)
        dm_matmul_tile512(a, b + j, out + j, inner, columns, row_count, 4);
    if (j + 16 <= columns) {
        dm_matmul_tile512(a, b + j, out + j, inner, columns, row_count, 2);
        j += 16;
    }
    if (j + 8 <= columns) {
        dm_matmul_tile512(a, b + j, out + j, inner, columns, row_count, 1);
        j += 8;
    }
    if (j < columns)
        dm_matmul_tail512(a, b + j, out + j, inner, columns, row_count, (__mmask8)((1u << (columns - j)) - 1u));
}

__attribute__((target("avx512f")))
static void dm_matmul_avx512(
    const double *a, const double *b, double *out, size_t rows, size_t inner, size_t columns
) {
    size_t i = 0;
    for (; i + 4 <= rows; i += 4)
        dm_matmul_rows512(a + i * inner, b, out + i * columns, inner, columns, 4);
    for (; i < rows; i++)
        dm_matmul_rows512(a + i * inner, b, out + i * columns, inner, columns, 1);
}
#endif

static bool dvf_matmul_finite(const double *values, size_t len) {
    for (size_t i = 0; i < len; i++) if (!isfinite(values[i])) return false;
    return true;
}

static unsigned dm_matmul_routes(size_t rows, size_t inner, size_t columns) {
    if (columns < DLM_MATH_MATMUL_MIN_COLUMNS || inner < DLM_MATH_MATMUL_MIN_INNER)
        return 0;
    size_t cells = rows * columns;
    unsigned routes = 0;
    if (cells > (DLM_MATH_MATMUL_BLOCK_WORK - 1) / inner) routes |= DLM_MATH_MATMUL_ROUTE_BLOCKED;
    if (cells > (DLM_MATH_MATMUL_AVX2_WORK - 1) / inner) routes |= DLM_MATH_MATMUL_ROUTE_AVX2;
    if (rows >= DLM_MATH_MATMUL_AVX512_MIN_ROWS && columns >= DLM_MATH_MATMUL_AVX512_MIN_COLUMNS
        && inner >= DLM_MATH_MATMUL_AVX512_MIN_INNER && cells > (DLM_MATH_MATMUL_AVX512_WORK - 1) / inner)
        routes |= DLM_MATH_MATMUL_ROUTE_AVX512;
    return routes;
}

DM_API unsigned dlm_math_cpu_matmul_route(unsigned routes) {
    if (DN_CPU_PROFILE == 1) return 0;
    if ((routes & DLM_MATH_MATMUL_ROUTE_AVX512) && dm_has_avx512())
        return DLM_MATH_MATMUL_ROUTE_AVX512;
    if ((routes & DLM_MATH_MATMUL_ROUTE_AVX2) && dm_has_avx2())
        return DLM_MATH_MATMUL_ROUTE_AVX2;
    return routes & DLM_MATH_MATMUL_ROUTE_BLOCKED;
}

/* Shapes may be calculated during emission. ISA availability is always tested
 * on the executing machine. A rejected result is overwritten by the caller. */
static int dm_matmul_execute(
    const double *a, const double *b, double *out, size_t rows, size_t inner, size_t columns, unsigned routes
) {
    unsigned route = dlm_math_cpu_matmul_route(routes);
    if (!route) return 0;
    if (!dvf_matmul_finite(a, rows * inner) || !dvf_matmul_finite(b, inner * columns)) return 0;
#if DM_CPU_X86
    if (route == DLM_MATH_MATMUL_ROUTE_AVX512) dm_matmul_avx512(a, b, out, rows, inner, columns);
    else if (route == DLM_MATH_MATMUL_ROUTE_AVX2) dm_matmul_avx2(a, b, out, rows, inner, columns);
    else
#endif
        dm_matmul_blocked(a, b, out, rows, inner, columns);
    return dvf_matmul_finite(out, rows * columns);
}

DM_API int dlm_math_cpu_matmul(
    const double *a, const double *b, double *out, size_t rows, size_t inner, size_t columns
) {
    return dm_matmul_execute(a, b, out, rows, inner, columns, dm_matmul_routes(rows, inner, columns));
}

static void dm_transpose_scalar(
    const double *a, double *restrict out, size_t rows, size_t columns,
    size_t row_start, size_t row_end, size_t col_start, size_t col_end
) {
    for (size_t i = row_start; i < row_end; i++)
        for (size_t j = col_start; j < col_end; j++)
            out[j * rows + i] = a[i * columns + j];
}

#if DM_CPU_X86
__attribute__((target("avx2")))
static void dm_transpose_avx2(const double *a, double *out, size_t rows, size_t columns) {
    const size_t block = DM_TRANSPOSE_BLOCK;
    size_t vector_rows = rows & ~(size_t)3, vector_columns = columns & ~(size_t)3;
    for (size_t row = 0; row < vector_rows; row += block) {
        size_t row_end = row + block < vector_rows ? row + block : vector_rows;
        for (size_t col = 0; col < vector_columns; col += block) {
            size_t col_end = col + block < vector_columns ? col + block : vector_columns;
            for (size_t j = col; j < col_end; j += 4) {
                for (size_t i = row; i < row_end; i += 4) {
                    const double *p = a + i * columns + j;
                    __m256d r0 = _mm256_loadu_pd(p);
                    __m256d r1 = _mm256_loadu_pd(p + columns);
                    __m256d r2 = _mm256_loadu_pd(p + 2 * columns);
                    __m256d r3 = _mm256_loadu_pd(p + 3 * columns);
                    __m256d lo01 = _mm256_unpacklo_pd(r0, r1), hi01 = _mm256_unpackhi_pd(r0, r1);
                    __m256d lo23 = _mm256_unpacklo_pd(r2, r3), hi23 = _mm256_unpackhi_pd(r2, r3);
                    double *dst = out + j * rows + i;
                    _mm256_storeu_pd(dst, _mm256_permute2f128_pd(lo01, lo23, 0x20));
                    _mm256_storeu_pd(dst + rows, _mm256_permute2f128_pd(hi01, hi23, 0x20));
                    _mm256_storeu_pd(dst + 2 * rows, _mm256_permute2f128_pd(lo01, lo23, 0x31));
                    _mm256_storeu_pd(dst + 3 * rows, _mm256_permute2f128_pd(hi01, hi23, 0x31));
                }
            }
        }
    }
    dm_transpose_scalar(a, out, rows, columns, 0, vector_rows, vector_columns, columns);
    dm_transpose_scalar(a, out, rows, columns, vector_rows, rows, 0, columns);
}

__attribute__((target("avx512f"), always_inline))
static inline void dm_transpose_store512(
    double *out, size_t stride, __m512d a, __m512d b, __m512d c, __m512d d
) {
    __m512d lo_ab = _mm512_shuffle_f64x2(a, b, 0x88), hi_ab = _mm512_shuffle_f64x2(a, b, 0xdd);
    __m512d lo_cd = _mm512_shuffle_f64x2(c, d, 0x88), hi_cd = _mm512_shuffle_f64x2(c, d, 0xdd);
    _mm512_storeu_pd(out, _mm512_shuffle_f64x2(lo_ab, lo_cd, 0x88));
    _mm512_storeu_pd(out + 2 * stride, _mm512_shuffle_f64x2(hi_ab, hi_cd, 0x88));
    _mm512_storeu_pd(out + 4 * stride, _mm512_shuffle_f64x2(lo_ab, lo_cd, 0xdd));
    _mm512_storeu_pd(out + 6 * stride, _mm512_shuffle_f64x2(hi_ab, hi_cd, 0xdd));
}

__attribute__((target("avx512f")))
static void dm_transpose_avx512(const double *a, double *out, size_t rows, size_t columns) {
    const size_t block = DM_TRANSPOSE_BLOCK;
    size_t vector_rows = rows & ~(size_t)7, vector_columns = columns & ~(size_t)7;
    for (size_t row = 0; row < vector_rows; row += block) {
        size_t row_end = row + block < vector_rows ? row + block : vector_rows;
        for (size_t col = 0; col < vector_columns; col += block) {
            size_t col_end = col + block < vector_columns ? col + block : vector_columns;
            for (size_t j = col; j < col_end; j += 8) {
                for (size_t i = row; i < row_end; i += 8) {
                    const double *p = a + i * columns + j;
                    __m512d even[4], odd[4];
                    #pragma GCC unroll 4
                    for (size_t pair = 0; pair < 4; pair++) {
                        __m512d lo = _mm512_loadu_pd(p + 2 * pair * columns);
                        __m512d hi = _mm512_loadu_pd(p + (2 * pair + 1) * columns);
                        even[pair] = _mm512_unpacklo_pd(lo, hi);
                        odd[pair] = _mm512_unpackhi_pd(lo, hi);
                    }
                    double *dst = out + j * rows + i;
                    dm_transpose_store512(dst, rows, even[0], even[1], even[2], even[3]);
                    dm_transpose_store512(dst + rows, rows, odd[0], odd[1], odd[2], odd[3]);
                }
            }
        }
    }
    dm_transpose_scalar(a, out, rows, columns, 0, vector_rows, vector_columns, columns);
    dm_transpose_scalar(a, out, rows, columns, vector_rows, rows, 0, columns);
}
#endif

DM_API void dlm_math_cpu_transpose(const double *a, double *out, size_t rows, size_t columns) {
    const size_t block = DM_TRANSPOSE_BLOCK;
    if (rows == 1 || columns == 1) {
        memcpy(out, a, rows * columns * sizeof(double));
        return;
    }
    if (rows * columns < DM_TRANSPOSE_BLOCK_MIN_CELLS || rows < 4 || columns < 4) {
        dm_transpose_scalar(a, out, rows, columns, 0, rows, 0, columns);
        return;
    }
#if DM_CPU_X86
    if (rows >= 16 && columns >= 16 && rows * columns >= DM_TRANSPOSE_AVX512_MIN_CELLS
        && dm_has_avx512()) {
        dm_transpose_avx512(a, out, rows, columns);
        return;
    }
    if (dm_has_avx2()) {
        dm_transpose_avx2(a, out, rows, columns);
        return;
    }
#endif
    for (size_t row = 0; row < rows; row += block) {
        size_t row_end = row + block < rows ? row + block : rows;
        for (size_t col = 0; col < columns; col += block) {
            size_t col_end = col + block < columns ? col + block : columns;
            dm_transpose_scalar(a, out, rows, columns, row, row_end, col, col_end);
        }
    }
}

static void dm_fft_block(
    double *a, size_t n, size_t step, size_t start, const double *factors, size_t count
) {
    for (size_t i = 0; i < n; i += step) {
        double *p = a + 2 * (i + start), *q = p + step;
        for (size_t j = 0; j < count; j++, p += 2, q += 2) {
            double wr = factors[2 * j], wi = factors[2 * j + 1];
            double br = q[0], bi = q[1];
            double vr = br * wr - bi * wi, vi = br * wi + bi * wr;
            double ur = p[0], ui = p[1];
            p[0] = ur + vr; p[1] = ui + vi;
            q[0] = ur - vr; q[1] = ui - vi;
        }
    }
}

#if DM_CPU_X86
/* SIMD groups pack whole complex values. Each lane performs the scalar
 * multiply and add/subtract separately. Butterfly pairs are disjoint. */
__attribute__((target("avx2"), always_inline))
static inline __m256d dm_complex_mul_avx2(__m256d a, __m256d b) {
    __m256d x = _mm256_mul_pd(_mm256_movedup_pd(a), b);
    __m256d y = _mm256_mul_pd(_mm256_permute_pd(a, 0x0f), _mm256_permute_pd(b, 0x05));
    return _mm256_addsub_pd(x, y);
}

__attribute__((target("avx512f"), always_inline))
static inline __m512d dm_complex_mul_avx512(__m512d a, __m512d b) {
    __m512d x = _mm512_mul_pd(_mm512_movedup_pd(a), b);
    __m512d y = _mm512_mul_pd(_mm512_permute_pd(a, 0xff), _mm512_permute_pd(b, 0x55));
    __m512d v = _mm512_mask_sub_pd(x, 0x55, x, y);
    return _mm512_mask_add_pd(v, 0xaa, x, y);
}

__attribute__((target("avx2")))
static void dm_fft_block_avx2(
    double *a, size_t n, size_t step, size_t start, const double *factors, size_t count
) {
    for (size_t i = 0; i < n; i += step) {
        double *p = a + 2 * (i + start), *q = p + step;
        for (size_t j = 0; j < count; j += 2, p += 4, q += 4) {
            __m256d w = _mm256_loadu_pd(factors + 2 * j);
            __m256d b = _mm256_loadu_pd(q), u = _mm256_loadu_pd(p);
            __m256d v = dm_complex_mul_avx2(b, w);
            _mm256_storeu_pd(p, _mm256_add_pd(u, v));
            _mm256_storeu_pd(q, _mm256_sub_pd(u, v));
        }
    }
}

__attribute__((target("avx512f")))
static void dm_fft_block_avx512(
    double *a, size_t n, size_t step, size_t start, const double *factors, size_t count
) {
    for (size_t i = 0; i < n; i += step) {
        double *p = a + 2 * (i + start), *q = p + step;
        for (size_t j = 0; j < count; j += 4, p += 8, q += 8) {
            __m512d w = _mm512_loadu_pd(factors + 2 * j);
            __m512d b = _mm512_loadu_pd(q), u = _mm512_loadu_pd(p);
            __m512d v = dm_complex_mul_avx512(b, w);
            _mm512_storeu_pd(p, _mm512_add_pd(u, v));
            _mm512_storeu_pd(q, _mm512_sub_pd(u, v));
        }
    }
}

__attribute__((target("avx2")))
static void dm_fft_product_avx2(double *left, const double *right, size_t n) {
    for (size_t i = 0; i < 2 * n; i += 4)
        _mm256_storeu_pd(left + i, dm_complex_mul_avx2(_mm256_loadu_pd(left + i), _mm256_loadu_pd(right + i)));
}

__attribute__((target("avx512f")))
static void dm_fft_product_avx512(double *left, const double *right, size_t n) {
    for (size_t i = 0; i < 2 * n; i += 8)
        _mm512_storeu_pd(left + i, dm_complex_mul_avx512(_mm512_loadu_pd(left + i), _mm512_loadu_pd(right + i)));
}
#endif

static void dm_fft_permute(double *a, size_t n) {
    for (size_t i = 1, j = 0; i < n; i++) {
        size_t bit = n / 2;
        while (j & bit) { j ^= bit; bit >>= 1; }
        j ^= bit;
        if (i < j) {
            double re = a[2 * i], im = a[2 * i + 1];
            a[2 * i] = a[2 * j]; a[2 * i + 1] = a[2 * j + 1];
            a[2 * j] = re; a[2 * j + 1] = im;
        }
    }
}

typedef void (*DmFftPass)(double *, size_t, size_t, size_t, const double *, size_t);

/* Each input contains n complex points. Paired transforms share their factors. */
static void dm_fft_apply(double *a, double *other, size_t n, double sign) {
    dm_fft_permute(a, n);
    if (other) dm_fft_permute(other, n);
    const double tau = 6.283185307179586;
#if DM_CPU_X86
    bool avx2 = n >= DM_FFT_AVX2_MIN_POINTS && dm_has_avx2();
    bool avx512 = n >= DM_FFT_AVX512_MIN_POINTS && dm_has_avx512();
#endif
    for (size_t step = 2; step <= n; step *= 2) {
        double ang = sign * tau / (double)step;
        size_t half = step / 2;
        double factors[2 * DLM_MATH_FFT_TWIDDLE_BLOCK];
        for (size_t start = 0; start < half; start += DLM_MATH_FFT_TWIDDLE_BLOCK) {
            size_t count = half - start;
            if (count > DLM_MATH_FFT_TWIDDLE_BLOCK) count = DLM_MATH_FFT_TWIDDLE_BLOCK;
            for (size_t j = 0; j < count; j++) {
                double t = ang * (double)(start + j);
                factors[2 * j] = cos(t); factors[2 * j + 1] = sin(t);
            }
            DmFftPass pass = dm_fft_block;
#if DM_CPU_X86
            if (avx512 && count % 4 == 0)
                pass = dm_fft_block_avx512;
            else if (avx2 && count % 2 == 0)
                pass = dm_fft_block_avx2;
#endif
            pass(a, n, step, start, factors, count);
            if (other) pass(other, n, step, start, factors, count);
        }
    }
}

DM_API void dlm_math_cpu_fft(double *a, size_t n, double sign) {
    dm_fft_apply(a, NULL, n, sign);
}

static void dm_fft_product(double *left, const double *right, size_t n) {
#if DM_CPU_X86
    if (n >= DM_FFT_AVX512_MIN_POINTS && dm_has_avx512()) {
        dm_fft_product_avx512(left, right, n);
        return;
    }
    if (n >= DM_FFT_AVX2_MIN_POINTS && dm_has_avx2()) {
        dm_fft_product_avx2(left, right, n);
        return;
    }
#endif
    for (size_t i = 0; i < 2 * n; i += 2) {
        double ar = left[i], ai = left[i + 1], br = right[i], bi = right[i + 1];
        left[i] = ar * br - ai * bi;
        left[i + 1] = ar * bi + ai * br;
    }
}

/* left and right are already zero-padded. The caller extracts the real result
 * and divides it by n, without materializing an extra complex vector. */
DM_API void dlm_math_cpu_convolve(double *left, double *right, size_t n) {
    dm_fft_apply(left, right, n, -1.0);
    dm_fft_product(left, right, n);
    dlm_math_cpu_fft(left, n, 1.0);
}

static void dm_fft_pair(double *row, double *next, size_t n, int inverse) {
    dm_fft_apply(row, next, n, inverse ? 1.0 : -1.0);
    if (inverse) {
        double d = (double)n;
        for (size_t i = 0; i < 2 * n; i++) row[i] = row[i] / d;
        if (next) for (size_t i = 0; i < 2 * n; i++) next[i] = next[i] / d;
    }
}

/* Keep a small stripe of contiguous complex columns when feasible. Allocate
 * before touching the input so the caller can fall back if scratch is scarce. */
DM_API int dlm_math_cpu_fft2(double *a, size_t rows, size_t columns, int inverse) {
    if (!rows || !columns || (rows & (rows - 1)) || (columns & (columns - 1))) return 0;
    size_t stripe = 4096 / rows;
    if (stripe > 8) stripe = 8;
    if (stripe > columns) stripe = columns;
    if (!stripe) stripe = 1;
    double *scratch = malloc(2 * rows * stripe * sizeof(double));
    if (!scratch) return 0;
    for (size_t i = 0; i < rows; i += 2) {
        double *row = a + 2 * i * columns;
        double *next = i + 1 < rows ? row + 2 * columns : NULL;
        dm_fft_pair(row, next, columns, inverse);
    }
    for (size_t start = 0; start < columns; start += stripe) {
        for (size_t i = 0; i < rows; i++)
            for (size_t j = 0; j < stripe; j++)
                memcpy(scratch + 2 * (j * rows + i), a + 2 * (i * columns + start + j), 2 * sizeof(double));
        for (size_t j = 0; j < stripe; j += 2) {
            double *col = scratch + 2 * j * rows;
            double *next = j + 1 < stripe ? col + 2 * rows : NULL;
            dm_fft_pair(col, next, rows, inverse);
        }
        for (size_t i = 0; i < rows; i++)
            for (size_t j = 0; j < stripe; j++)
                memcpy(a + 2 * (i * columns + start + j), scratch + 2 * (j * rows + i), 2 * sizeof(double));
    }
    free(scratch);
    return 1;
}
