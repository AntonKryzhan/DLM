#![cfg(any(target_os = "windows", target_os = "linux"))]

use std::{fs, path::Path, process::Command};

fn run(cmd: &mut Command) {
    let output = cmd.output().unwrap();
    assert!(
        output.status.success(),
        "{cmd:?}\n{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn gpu_stream_and_cpu_fallback() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let temp = std::env::temp_dir().join(format!("dlm-stream-{}", std::process::id()));
    fs::create_dir_all(&temp).unwrap();
    let exe = temp.join(if cfg!(windows) {
        "stream.exe"
    } else {
        "stream"
    });
    let build = || {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_dlm"));
        cmd.current_dir(&root).env_remove("DLM_PATH").arg("build");
        cmd
    };
    run(build()
        .args([
            "tools/test_gpu_stream.dlm",
            "--allow-unsafe",
            "--lib",
            "lib",
            "-o",
        ])
        .arg(&exe));
    run(Command::new(&exe).env("DLM_MATH_BACKEND", "cpu"));
    run(Command::new(&exe)
        .env("DLM_MATH_BACKEND", "auto")
        .env("DLM_VULKAN_DEVICE", "invalid"));

    // Enable on Vulkan hosts with glslangValidator and spirv-val in PATH.
    if std::env::var("DLM_TEST_VULKAN").as_deref() == Ok("1") {
        let mut stream = Command::new(&exe);
        stream.env("DLM_MATH_BACKEND", "vulkan");
        for prefix in ["", "subgroup-"] {
            for mode in ["reduce", "scan", "compact"] {
                let kernel = if mode == "scan" {
                    "batch_read_u32"
                } else {
                    "batch_match_flags"
                };
                let shader = temp.join(format!("{prefix}{mode}.spv"));
                let mut cmd = build();
                cmd.args([
                    "lib/std/batch.dlm",
                    "--spirv-kernel",
                    kernel,
                    "--spirv-mode",
                ])
                .arg(format!("{prefix}{mode}"));
                if mode == "compact" {
                    cmd.args(["--spirv-scatter", "batch_index_offset"]);
                }
                run(cmd.arg("-o").arg(&shader));
                stream.arg(shader);
            }
        }
        run(&mut stream);
    }
    fs::remove_dir_all(temp).unwrap();
}
