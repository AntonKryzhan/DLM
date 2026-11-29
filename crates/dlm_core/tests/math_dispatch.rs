use dlm_core::{
    build_c_executable_with_flags, default_c_compiler, emit_c, float, lower_program, math_dispatch,
    parse_module, spectral, CheckPolicy, Runtime,
};
use std::process::Command;

use math_dispatch::Algorithm;

#[test]
fn plans_follow_dimension_and_isa_boundaries() {
    let plan = math_dispatch::plan_matmul(2, 2, 2, true);
    assert_eq!(plan.algorithm, Algorithm::ScalarMatmul);
    assert_eq!(plan.work_units, 8);
    assert_eq!(
        math_dispatch::plan_matmul(1024, 1, 16, true).algorithm,
        Algorithm::ScalarMatmul
    );
    assert_eq!(
        math_dispatch::plan_matmul(64, 128, 49, false).algorithm,
        Algorithm::BlockedMatmul
    );
    assert_eq!(
        math_dispatch::plan_matmul(64, 128, 49, true).algorithm,
        Algorithm::Avx2Matmul
    );
    assert_eq!(
        math_dispatch::plan_fourier(128).unwrap().algorithm,
        Algorithm::Radix2Fft
    );
    assert_eq!(
        math_dispatch::plan_fourier(127).unwrap().algorithm,
        Algorithm::TableDft
    );
    assert!(math_dispatch::plan_fourier(spectral::DFT_MAX + 1).is_none());
    assert_eq!(
        math_dispatch::plan_real_convolution(33, 17)
            .unwrap()
            .transform_points,
        64
    );
    assert!(math_dispatch::plan_real_convolution(usize::MAX, 2).is_none());
    assert!(math_dispatch::plan_modular_convolution(math_dispatch::NTT_MAX, 2).is_none());
}

fn reference_matmul(a: &[f64], b: &[f64], n: usize, m: usize, k: usize) -> Vec<f64> {
    let mut out = vec![0.0; n * k];
    for i in 0..n {
        for j in 0..k {
            let mut s = 0.0;
            for l in 0..m {
                s += a[i * m + l] * b[l * k + j];
            }
            out[i * k + j] = s;
        }
    }
    out
}

#[test]
fn matrix_dispatch_preserves_per_cell_binary64_accumulation() {
    check_matmul(19, 53, 27);
    check_matmul(37, 47, 63);
    assert_eq!(float::matmul(&[], &[], 3, 0, 5), Some(vec![0.0; 15]));
    assert_eq!(float::matmul(&[], &[], u128::MAX, 0, 0), Some(vec![]));
    assert_eq!(float::matmul(&[1.0], &[1.0], u128::MAX, 2, 1), None);
}

fn check_matmul(n: usize, m: usize, k: usize) {
    let mut a: Vec<_> = (0..n * m)
        .map(|i| (i as f64 % 73.0 - 20.25) / 37.0)
        .collect();
    let mut b: Vec<_> = (0..m * k)
        .map(|i| (i as f64 % 91.0 - 25.75) / 63.0)
        .collect();
    a[7] = -0.0;
    b[5] = f64::from_bits(1);
    for (a0, b0) in [
        (a[0], b[0]),
        (f64::MAX, f64::MAX),
        (f64::NAN, f64::INFINITY),
    ] {
        a[0] = a0;
        b[0] = b0;
        let expected = reference_matmul(&a, &b, n, m, k);
        let actual = float::matmul(&a, &b, n as u128, m as u128, k as u128).unwrap();
        for (x, y) in actual.into_iter().zip(expected) {
            assert!(
                x.to_bits() == y.to_bits() || (x.is_nan() && y.is_nan()),
                "{x:?} versus {y:?}"
            );
        }
    }
}

#[test]
fn transpose_preserves_bits_at_tile_boundaries() {
    assert_eq!(float::transpose(&[], u128::MAX, 0), Some(Vec::new()));
    assert_eq!(float::transpose(&[0.0], u128::MAX, 2), None);
    for (rows, columns) in [
        (1, 257),
        (257, 1),
        (3, 87),
        (4, 64),
        (19, 31),
        (35, 33),
        (64, 65),
        (73, 69),
    ] {
        let data: Vec<_> = (0..=rows * columns)
            .map(|i| {
                f64::from_bits(match i % 5 {
                    0 => 0x8000_0000_0000_0000,
                    1 => 0x7ff8_0000_0000_0000 | i as u64,
                    2 => 0x7ff0_0000_0000_0000 | i as u64,
                    _ => i as u64,
                })
            })
            .collect();
        let input = &data[1..];
        let actual = float::transpose(input, rows as u128, columns as u128).unwrap();
        for i in 0..rows {
            for j in 0..columns {
                assert_eq!(
                    actual[j * rows + i].to_bits(),
                    input[i * columns + j].to_bits()
                );
            }
        }
    }
}

#[test]
fn paired_fft_and_striped_fft2_match_independent_transforms() {
    let data = |len| {
        (0..len)
            .map(|i| if i % 17 == 0 { -0.0 } else { (i as f64 % 73.0 - 34.5) / 37.0 })
            .collect::<Vec<_>>()
    };
    let bits = |x: &[f64]| x.iter().map(|x| x.to_bits()).collect::<Vec<_>>();
    for (left, right) in [(1usize, 1usize), (71, 94), (259, 743), (1025, 1003)] {
        let points = (left + right - 1).next_power_of_two();
        let pad = |len| {
            let mut padded = vec![0.0; 2 * points];
            for (x, y) in padded.iter_mut().step_by(2).zip(data(len)) { *x = y; }
            padded
        };
        let a = spectral::fft(&pad(left), false).unwrap();
        let b = spectral::fft(&pad(right), false).unwrap();
        let mut product = Vec::with_capacity(2 * points);
        for (a, b) in a.chunks_exact(2).zip(b.chunks_exact(2)) {
            product.extend([a[0] * b[0] - a[1] * b[1], a[0] * b[1] + a[1] * b[0]]);
        }
        let expected: Vec<_> = spectral::fft(&product, true).unwrap().into_iter()
            .step_by(2).take(left + right - 1).collect();
        let actual = spectral::convolve(&data(left), &data(right)).unwrap();
        assert_eq!(bits(&actual), bits(&expected));
    }
    for (r, c) in [(1, 1), (1, 128), (128, 1), (16, 8), (64, 128), (17, 5)] {
        let x = data(2 * r * c);
        for inverse in [false, true] {
            let mut expected: Vec<_> = x.chunks_exact(2 * c)
                .flat_map(|row| spectral::fft(row, inverse).unwrap()).collect();
            for j in 0..c {
                let col: Vec<_> = expected.chunks_exact(2 * c)
                    .flat_map(|row| [row[2 * j], row[2 * j + 1]]).collect();
                let transformed = spectral::fft(&col, inverse).unwrap();
                for (row, pair) in expected.chunks_exact_mut(2 * c).zip(transformed.chunks_exact(2)) {
                    row[2 * j..2 * j + 2].copy_from_slice(pair);
                }
            }
            let actual = spectral::fft2(&x, r as u128, c as u128, inverse).unwrap();
            assert_eq!(bits(&actual), bits(&expected));
        }
    }
}

fn modular_oracle(a: &[u128], b: &[u128]) -> Vec<u128> {
    let p = u128::from(math_dispatch::NTT_MODULUS);
    let mut result = vec![0; a.len() + b.len() - 1];
    for (i, &x) in a.iter().enumerate() {
        for (j, &y) in b.iter().enumerate() {
            result[i + j] = (result[i + j] + (x % p) * (y % p)) % p;
        }
    }
    result
}

#[test]
fn modular_convolution_is_exact_on_both_routes() {
    assert_eq!(spectral::ntt_convolve(&[], &[1]), Some(Vec::new()));
    assert_eq!(spectral::ntt_convolve(&[0], &[u128::MAX]), Some(vec![0]));
    for (left, right, algorithm) in [
        (11, 13, Algorithm::DirectModularConvolution),
        (64, 64, Algorithm::DirectModularConvolution),
        (67, 63, Algorithm::DirectModularConvolution),
        (4, 8192, Algorithm::DirectModularConvolution),
        (256, 256, Algorithm::NttConvolution),
        (257, 199, Algorithm::NttConvolution),
    ] {
        let p = u128::from(math_dispatch::NTT_MODULUS);
        let a: Vec<_> = (0..left)
            .map(|n| u128::MAX - n as u128 * p + n as u128 % 2)
            .collect();
        let b: Vec<_> = (0..right)
            .map(|n| (n as u128 * 17 + 3) * p - n as u128 * 19)
            .collect();
        assert_eq!(
            math_dispatch::plan_modular_convolution(left, right)
                .unwrap()
                .algorithm,
            algorithm
        );
        assert_eq!(
            spectral::ntt_convolve(&a, &b).unwrap(),
            modular_oracle(&a, &b)
        );
    }
}

#[test]
fn typed_calls_agree_in_interpreter_and_c_cpu_profiles() {
    let program = dlm_core::Program::single(
        parse_module(
            r#"module test.dispatch
theory T {
    fn fv(n: Nat, x: Float) -> FloatVec = unwrap_or(fv_new(n, x), fv_empty())
    fn nv(n: Nat, x: Nat) -> NatVec = unwrap_or(nv_new(n, x), nv_empty())
    fn local_fft(value: Float) -> Option<FloatVec> =
        let row = unwrap_or(fv_new(256, value), fv_empty()) in fft_forward(row)
    fn dynamic_fft(data: FloatVec) -> Option<FloatVec> = fft_inverse(data)
    fn dynamic_mat(a: FloatVec, b: FloatVec, r: Nat) -> Option<FloatVec> = fv_matmul(a, b, r, 17, 58)
    fn observed(label: Text, data: FloatVec) -> FloatVec =
        let _ = print_line(label) in data
    let a = unwrap_or(fv_set(fv(901, 0.27), 57, -1.73), fv_empty())
    let b = unwrap_or(fv_set(fv(986, -1.02), 19, 253.13), fv_empty())
    let c = unwrap_or(fv_matmul(a, b, 53, 17, 58), fv_empty())
    let x = unwrap_or(fv_set(unwrap_or(fv_new(256, -0.13), fv_empty()), 117, 3.892), fv_empty())
    let y = unwrap_or(fv_set(unwrap_or(fv_new(130, 0.37), fv_empty()), 25, -5.89), fv_empty())
    let p = unwrap_or(ntt_convolve(nv(256, 998244352), nv(256, 998244352)), nv_empty())
    print_line(fl_to_text(fv_sum(c)))
    print_line(nat_to_text(fv_len(c)))
    print_symbolic(unwrap_or(fft_forward(x), fv_empty()))
    print_symbolic(unwrap_or(fft_inverse(y), fv_empty()))
    print_line(nat_to_text(nv_len(p)))
    print_line(nat_to_text(unwrap_or(nv_get(p, 255), 0)))
    print_symbolic(unwrap_or(ntt_convolve(nv(2, 998244352), nv(2, 3)), nv_empty()))
    let big = unwrap_or(fv_set(fv(4096, -0.041), 3001, 1.31), fv_empty())
    print_symbolic(unwrap_or(fft_forward(big), fv_empty()))
    print_symbolic(unwrap_or(fft_inverse(big), fv_empty()))
    print_symbolic(unwrap_or(fft_convolve(x, y), fv_empty()))
    let t = unwrap_or(fv_set(fv(1155, -0.0), 1146, fl_from_bits(9221120237041090626)), fv_empty())
    let tt = unwrap_or(fv_transpose(t, 35, 33), fv_empty())
    print_line(nat_to_text(fl_bits(unwrap_or(fv_get(tt, 874), 0.0))))
    print_line(nat_to_text(fl_bits(unwrap_or(fv_get(tt, 1154), 0.0))))
    print_symbolic(unwrap_or(fft2_forward(x, 8, 16), fv_empty()))
    print_symbolic(unwrap_or(fft2_inverse(x, 16, 8), fv_empty()))
    print_symbolic(unwrap_or(local_fft(0.37), fv_empty()))
    print_symbolic(unwrap_or(dynamic_fft(y), fv_empty()))
    print_symbolic(is_none(fv_matmul(observed("left", a), observed("right", b), 52, 17, 58)))
    print_symbolic(is_none(fv_transpose(x, 9, 33)))
    print_symbolic(is_none(fft2_inverse(x, 3, 42)))
    print_line(fl_to_text(fv_sum(unwrap_or(dynamic_mat(a, b, 53), fv_empty()))))
}
"#,
        )
        .unwrap(),
    );
    let ir = lower_program(&program, CheckPolicy::trusted_only()).unwrap();
    assert!(ir.render().contains("ntt_convolve("));
    let reference = Runtime::new().run_program(&program).unwrap().output;
    assert_eq!(
        &reference[4..7],
        &["511", "256", "nvec[998244350, 998244347, 998244350]"]
    );
    assert_eq!(reference[1], "3074");
    assert_eq!(
        &reference[10..12],
        &["9221120237041090626", "9223372036854775808"]
    );
    assert_eq!(&reference[16..18], &["left", "right"]);

    let dir = std::env::temp_dir().join(format!("dlm-math-dispatch-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let c_source = emit_c(&ir);
    let (_, body) = c_source.split_once("/* ---- program ---- */").unwrap();
    for expected in [
        "dvb_fv_matmul_sized(",
        "dvb_fv_transpose_sized(",
        "dvb_fft_convolve_sized(",
        "dvb_fft2_sized(",
        "dvb_fft_sized(",
        "dvb_fv_matmul(",
        "dvb_fft_inverse(",
    ] {
        assert!(body.contains(expected), "{expected}");
    }
    for (profile, flags) in [
        ("auto", &[][..]),
        ("scalar", &["-DDN_CPU_PROFILE=1"][..]),
        ("sse2", &["-DDN_CPU_PROFILE=2"][..]),
        ("avx2", &["-DDN_CPU_PROFILE=3"][..]),
        ("avx512", &["-DDN_CPU_PROFILE=4"][..]),
    ] {
        let exe = build_c_executable_with_flags(
            &c_source,
            &dir.join(format!("{profile}.c")),
            &dir.join(profile),
            &default_c_compiler(),
            flags,
        )
        .unwrap();
        let result = Command::new(exe).output().unwrap();
        assert!(
            result.status.success(),
            "{profile}: {}",
            String::from_utf8_lossy(&result.stderr)
        );
        assert_eq!(
            String::from_utf8(result.stdout)
                .unwrap()
                .lines()
                .collect::<Vec<_>>(),
            reference
        );
    }
    std::fs::remove_dir_all(dir).ok();
}
