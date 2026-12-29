"""Run the embedded AKEngine visibility shaders in an attachment-free Vulkan frame."""
import argparse
import os
from pathlib import Path
import re
import struct
import subprocess
import sys
import tempfile

TOOLS = Path(__file__).resolve().parent


def run(*args):
    subprocess.run(args, check=True)


def extract(source, binary):
    text = source.read_text(encoding="utf-8-sig")
    match = re.search(r"array<Array<U32,(\d+)>>\(([^)]*)\)", text)
    if not match:
        raise ValueError(f"Missing embedded SPIR-V in {source}")
    count = int(match[1])
    words = [int(value.strip(), 0) for value in match[2].strip().rstrip(",").split(",")]
    if len(words) != count or count < 5 or words[0] != 0x07230203:
        raise ValueError(f"Invalid embedded SPIR-V in {source}")
    binary.write_bytes(struct.pack(f"<{count}I", *words))
    run("spirv-val", "--target-env", "vulkan1.1", binary)
    return binary


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("engine", type=Path, help="AKENGINE checkout")
    parser.add_argument("--oracle", type=Path, help="Precompiled test_batch_vulkan executable")
    parser.add_argument("--cc", default=os.environ.get("CC", "cc"))
    args = parser.parse_args()
    shaders = args.engine / "engine/dlm/ak"
    with tempfile.TemporaryDirectory(prefix="dlm-ak-") as directory:
        work = Path(directory)
        reference = extract(shaders / "vk_compute_shaders.dlm", work / "reference.spv")
        shared = extract(shaders / "vk_batch_shared.dlm", work / "shared.spv")
        subgroup = extract(shaders / "vk_batch_subgroup.dlm", work / "subgroup.spv")
        vertex = work / "indirect.spv"
        run("glslangValidator", "-V", "--target-env", "vulkan1.1",
            TOOLS / "test_batch_indirect.vert", "-o", vertex)
        run("spirv-val", "--target-env", "vulkan1.1", vertex)
        if args.oracle:
            oracle = args.oracle.resolve(strict=True)
        else:
            windows = sys.platform == "win32"
            oracle = work / ("oracle.exe" if windows else "oracle")
            flags = []
            if windows and os.environ.get("VULKAN_SDK"):
                sdk = Path(os.environ["VULKAN_SDK"])
                flags = ["-I", sdk / "Include", "-L", sdk / "Lib"]
            run(args.cc, "-std=c11", "-O2", TOOLS / "test_batch_vulkan.c", *flags,
                "-lvulkan-1" if windows else "-lvulkan", "-o", oracle)
        run(oracle, "--frame-emit", reference, shared, vertex, subgroup)


if __name__ == "__main__":
    main()
