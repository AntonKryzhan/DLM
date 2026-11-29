use dlm_core::math_dispatch as math;
use dlm_core::math_dispatch::vulkan::{self, ComputeDevice};
use dlm_core::prelude_lowering::PreludeLoweringTarget;
use dlm_core::{float, linalg, math_compute, spectral};
use std::process;

pub fn run(args: &[String]) {
    if let Err(message) = report(args) {
        eprintln!("math-plan: {message}");
        process::exit(2);
    }
}

fn report(args: &[String]) -> Result<(), String> {
    let args: Vec<_> = args.iter().map(String::as_str).collect();
    let plan = match args.as_slice() {
        [] | ["list"] => {
            for entry in math::ALGORITHMS {
                println!("{}\t{}\t{}\t{}", entry.name, entry.target, entry.numerical_contract, entry.complexity);
            }
            return Ok(());
        }
        ["matmul", rows, inner, columns] => {
            let (rows, inner, columns) = (dimension(rows)?, dimension(inner)?, dimension(columns)?);
            if [(rows, inner), (inner, columns), (rows, columns)]
                .iter()
                .any(|(a, b)| a.checked_mul(*b).is_none_or(|n| n > dlm_core::float::VEC_MAX))
            {
                return Err("matrix exceeds the FloatVec capacity".into());
            }
            println!("{}", math::plan_host_matmul(rows, inner, columns));
            return Ok(());
        }
        ["fft", points] => {
            let points = dimension(points)?;
            if points > dlm_core::float::VEC_MAX / 2 {
                return Err("interleaved complex vector exceeds the FloatVec capacity".into());
            }
            math::plan_fourier(points)
        }
        ["convolve", left, right] => math::plan_real_convolution(dimension(left)?, dimension(right)?),
        ["ntt", left, right] => math::plan_modular_convolution(dimension(left)?, dimension(right)?),
        ["vulkan"] => {
            show_vulkan();
            return Ok(());
        }
        ["vulkan", "--verify"] => return verify_vulkan(),
        _ => return Err("expected list, matmul ROWS INNER COLS, fft POINTS, convolve LEFT RIGHT, ntt LEFT RIGHT, or vulkan [--verify]".into()),
    };
    let plan = plan.ok_or("no registered algorithm accepts this shape")?;
    println!("{plan}");
    Ok(())
}

fn dimension(text: &str) -> Result<usize, String> {
    text.parse()
        .map_err(|_| format!("invalid dimension '{text}'"))
}

fn show_vulkan() {
    println!(
        "Vulkan executor in this compiler: {}",
        if dlm_core::math_compute::VULKAN_EXECUTOR_COMPILED {
            "enabled"
        } else {
            "unavailable"
        }
    );
    match vulkan::compute_devices() {
        Ok(devices) => {
            println!("Vulkan physical devices: {}", devices.len());
            for device in devices {
                print_device(&device);
            }
        }
        Err(error) if math_compute::VULKAN_EXECUTOR_COMPILED => {
            println!("Vulkan device discovery: {error}")
        }
        Err(_) => match vulkan::probe() {
            Ok(devices) => {
                for d in devices {
                    println!("device {}: compute_queue={:?} dedicated={} shaderFloat64={} shaderInt64={}",
                        d.index, d.compute_queue_family, d.dedicated_compute, d.shader_float64, d.shader_int64);
                }
            }
            Err(error) => println!("Vulkan device discovery: {error}"),
        },
    }
    let registered = math::ALGORITHMS
        .iter()
        .filter(|a| a.target == PreludeLoweringTarget::GpuBatch)
        .count();
    println!("registered GPU algorithms: {registered}");
}

fn print_device(d: &ComputeDevice) {
    const MIB: u64 = 1024 * 1024;
    let family = d
        .device
        .compute_queue_family
        .map_or_else(|| "none".into(), |n| n.to_string());
    let (major, minor, patch) = d.api_version;
    println!(
        "device {}: {} [{:?}, {:04x}:{:04x}] Vulkan {major}.{minor}.{patch}",
        d.device.index, d.name, d.kind, d.vendor_id, d.device_id
    );
    println!("  compute_queue={family} dedicated={} timeline={} sync2={} timestamp_bits={} shaderFloat64={} shaderInt64={}",
        d.device.dedicated_compute, d.timeline_semaphore, d.synchronization2, d.timestamp_bits,
        d.device.shader_float64, d.device.shader_int64);
    let budget = d
        .device_local_budget
        .map_or_else(|| "unavailable".into(), |n| (n / MIB).to_string());
    println!("  device_local_mib={} host_visible_local_mib={} budget_mib={budget} max_storage_bytes={} max_shared_bytes={}",
        d.device_local_bytes / MIB, d.host_visible_local_bytes / MIB, d.max_storage_bytes, d.max_shared_bytes);
}

fn verify_vulkan() -> Result<(), String> {
    let allow_software = std::env::var("DLM_MATH_BACKEND").as_deref() == Ok("vulkan");
    // Set the verification policy before loading drivers or starting work.
    std::env::set_var(
        "DLM_MATH_BACKEND",
        if allow_software { "vulkan" } else { "hardware" },
    );
    std::env::set_var("DLM_VULKAN_PROFILE", "1");
    let selected = std::env::var("DLM_VULKAN_DEVICE")
        .ok()
        .map(|x| {
            x.parse::<u32>()
                .ok()
                .filter(|i| *i != u32::MAX && x.bytes().all(|b| b.is_ascii_digit()))
                .ok_or("invalid DLM_VULKAN_DEVICE")
        })
        .transpose()?;
    let devices = vulkan::compute_devices().map_err(|e| e.to_string())?;
    let suitable = |d: &ComputeDevice| {
        (allow_software || d.kind.is_physical_gpu())
            && d.device.compute_queue_family.is_some()
            && selected.is_none_or(|i| i as usize == d.device.index)
    };
    if !devices.iter().any(suitable) {
        return Err("no matching Vulkan compute device for the requested policy".into());
    }
    for device in devices.iter().filter(|d| suitable(d)) {
        print_device(device);
    }
    let sample = |n, seed| {
        (0..n)
            .map(|i| ((i * seed % 73) as f64 - 36.0) / 128.0)
            .collect::<Vec<_>>()
    };
    let (rows, inner, cols) = (37, 29, 35);
    let a = sample(rows * inner, 19);
    let b = sample(inner * cols, 23);
    let matrix = float::matmul(&a, &b, rows, inner, cols).unwrap();
    check_float(
        "matmul",
        math_compute::matmul_bounded(&a, &b, rows, inner, cols, 0.01),
        &matrix,
        0.01,
    )?;
    if devices
        .iter()
        .any(|d| suitable(d) && d.device.shader_float64)
    {
        check_float(
            "matmul FP64",
            math_compute::matmul_bounded(&a, &b, rows, inner, cols, 1e-8),
            &matrix,
            1e-8,
        )?;
    }
    let input = sample(512, 11);
    let fft = spectral::fft(&input, true).unwrap();
    check_float(
        "FFT",
        math_compute::fft_bounded(&input, true, 0.01),
        &fft,
        0.01,
    )?;
    let inputs: Vec<_> = input[..100].iter().map(|x| x / 512.0).collect();
    let (left, right) = inputs.split_at(53);
    let convolution = spectral::convolve(left, right).unwrap();
    check_float(
        "convolution",
        math_compute::convolve_bounded(left, right, 0.01),
        &convolution,
        0.01,
    )?;
    let (rp, ci, val, x) = (
        [0, 3, 3, 5],
        [0, 1, 2, 1, 2],
        [1.0, -2.0, 0.5, -8.0, 3.0],
        [3.0, 7.0, -2.0],
    );
    let csr = linalg::csr_matvec(&rp, &ci, &val, &x).unwrap();
    check_float(
        "CSR",
        math_compute::csr_bounded(&rp, &ci, &val, &x, 0.001),
        &csr,
        0.001,
    )?;
    let a: Vec<_> = (0..257).map(|i| u128::MAX - i * 17).collect();
    let b: Vec<_> = (0..123).map(|i| i * i * 1_003_000_542).collect();
    let (out, true) = math_compute::ntt_accel(&a, &b).ok_or("NTT refused the input")? else {
        return Err("NTT fell back to CPU".into());
    };
    if Some(out) != spectral::ntt_convolve(&a, &b) {
        return Err("NTT disagrees with the exact CPU reference".into());
    }
    print_execution("NTT")
}

fn check_float(
    name: &str,
    result: Option<math_compute::BoundedVector>,
    expected: &[f64],
    tolerance: f64,
) -> Result<(), String> {
    let result = result
        .filter(|r| r.vulkan)
        .ok_or_else(|| format!("{name} fell back to CPU or failed"))?;
    if !(0.0..=tolerance).contains(&result.error)
        || result.values.len() != expected.len()
        || !result
            .values
            .iter()
            .zip(expected)
            .all(|(a, b)| (a - b).abs() <= result.error)
    {
        return Err(format!("{name} disagrees with the ordered CPU reference"));
    }
    print_execution(name)
}

fn print_execution(name: &str) -> Result<(), String> {
    let exec = vulkan::last_compute_execution().ok_or("missing Vulkan execution details")?;
    let memory = exec.memory_paths().collect::<Vec<_>>().join(",");
    print!(
        "{name}: OK device={} kernel={} memory={memory} timeline={} sync2={}",
        exec.device_index, exec.kernel, exec.timeline_semaphore, exec.synchronization2
    );
    if let Some(ns) = exec.gpu_nanoseconds {
        print!(" gpu_batch_ms={:.4}", ns / 1e6);
    }
    println!();
    Ok(())
}
