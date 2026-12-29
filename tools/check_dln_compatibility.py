#!/usr/bin/env python3
"""Verify the v0.134 compiler/stdlib baseline and existing network C ABI.

The versioned snapshot is an engineering compatibility gate, not a proof
certificate. New symbols/files are permitted; admitted old functions keep
their source bodies and ABI declarations. No third-party Python dependency.
"""
import argparse
import hashlib
import json
from pathlib import Path
import re
import sys

# Keep historical snapshots intact; admit only reviewed source revisions.
REVIEWED_SOURCE_UPDATES = {
    "crates/dlm_core/src/backend_c_runtime.c": (
        "3016d7a83573a04c009ddd4a9b6f5a1b8a7079b18276f58f0fe74b8ab1e6f50e",
        "5dd11a83d68fd38bda34dde0f12a86c13f47b2f82dc4be8f8f6b44c0ca4537dd",
        "Windows compatibility fixes and v0.151.0 math compute runtime integration",
    ),
    "crates/dlm_core/src/native/network.c": (
        "39834f4c0ff5a87dfba895c96595ffcfd503991deea91b5caa096b0ca897c129",
        "50655336e7c20d8adae261a0f92569589392e9fcf4db3c9c50c3e9611b188fb8",
        "Windows Hogweed 7/6 dynamic loader compatibility; existing network C ABI unchanged",
    ),
    "crates/dlm_core/src/os.rs": (
        "95a0083920938dcca4dd0411133915b43405efbe71763323cf961c5df601f9e4",
        "6b80f90a38259a6e8f71eae2ccfc8a006f4dc2e5b5b830d45c28ae0d9102d2ff",
        "Windows interpreter NotFound and ConnectionRefused error normalization",
    ),
    "crates/dlm_core/src/runtime/ordinary_surface.rs": (
        "f5e1741e2070194d7c3d3b7635d410cf3cae3bbcc37f7fae10c59f744f4a5bad",
        "cf77e2008fc20c35df6b39110fd50873e34891889c2bf31a6a5cea7816e8228f",
        "Windows interpreter compatibility and v0.151.0 math dispatch integration",
    ),
}

# Admit only the reviewed cumulative v0.150.0 native extensions, without
# rewriting any historical DLN baseline or weakening the old network C ABI gate.
REVIEWED_NATIVE_S2_UPDATES = {
    "crates/dlm_core/src/native/check.rs": (
        ("d524a11875ddc1d881b6316073a28926d75772ec21ffdc6cd151e02c8a2dc99c",),
        "2c12f89e4441d275ae4c64c4be1d305dc18fe5e0144ec37afa04caca230b8a4e",
        "v0.150.0 checked parallel, async, ownership, ABI, SQL and HTTP intrinsics",
    ),
    "crates/dlm_core/src/native/emit.rs": (
        (
            "ff5bf192c9ffdf52a3cd1a8282ff73c5c7ca085ec6426a31d069a8223906aed5",
            "4ab50592188ff2bdd88fda1f0418a08a48713a21c13a40359c2e2d2aba8b323e",
        ),
        "25dfc80490556ec152c8b48e8d1465e121d7ce572d92dc6c5c33e3f456d4d008",
        "v0.150.0 parallel, async, SQL and HTTP native emission",
    ),
    "crates/dlm_core/src/native/mod.rs": (
        ("2e9c9ad203bd2ef252fd9d0f076e1bdea8a4df548826a84422fd2098dc46d9ed",),
        "bba097c9064260010720f70005fb7e42a663e8fda7116ee8e4429ab0be26f388",
        "v0.150.0 native concurrency and database type declarations",
    ),
    "crates/dlm_core/src/native/runtime.c": (
        ("1b8621c82b50a824cb5fab5bfac89689a5fe7ce9e0339a8c3eb1b52946c43265",),
        "4bed4ed58c12c4540d35de239cbf95f2883d1b10d5a53cfa5d1bad9468e3bf4a",
        "v0.150.0 locale-independent decimal parsing for JSON",
    ),
    "crates/dlm_core/src/native/syntax.rs": (
        ("5757b4aa201ce0754f8202e22d818ddc18bad905897bd40078ccfd5f58496e16",),
        "b456964e5ef2f0c51e856e99f43117ed3cc38752f3bb494a4e53e6d3e0d03900",
        "v0.150.0 concurrency and DbPool native type syntax",
    ),
    "crates/dlm_core/src/native/vm.rs": (
        ("bf1ad257925ec86e6cf590cd4417f14447adbe6d0452d49d161cbc7de4f15250",),
        "5d567045aa413d6905ec7e4bfbd95734e7fef90ebcfc5a8bb9167cd6de22ece9",
        "v0.150.0 parallel, async and JSON native VM integration",
    ),
    "crates/dlm_core/src/runtime.rs": (
        ("ce2b1acb4ca6224db4f7681f83753acc58b0157ff2715576101ce7f4fb391f47",),
        "efe9b6eff6f9548735fca761c11a6cd97359acab3e8dda2ad66668a8cb5bef5c",
        "v0.150.0 native concurrency and v0.151.0 math runtime integration",
    ),
}

# Admit the exact v0.152.1 Windows SEH unwind fix without replacing the
# previously reviewed native runtime revision or historical snapshot digests.
REVIEWED_WINDOWS_SEH_UPDATES = {
    "crates/dlm_core/src/native/runtime.c": (
        REVIEWED_NATIVE_S2_UPDATES["crates/dlm_core/src/native/runtime.c"][0],
        "17fdcac62699020c96b2c2623e498521c29af7b9a0c3bfb691790819ac5c51aa",
        "v0.152.1 MinGW x86-64 SEH longjmp establisher frame correction",
    ),
}

# The final v0.151.0 math patchset changes these protected compiler sources.
# Keep every historical baseline digest and the network C ABI snapshots intact.
REVIEWED_MATH_UPDATES = {
    "crates/dlm_core/src/ast.rs": (
        "652e50a82efe9a9cc2be6806082c1bb2de32bbd8023cbabb8b65f2ef099a1f3c",
        "584a9009150642d9e925d30168d55d9876359872e58955c91df8d3cc38a0988f",
    ),
    "crates/dlm_core/src/audit.rs": (
        "9f50f66052b0d444800631bc012b02f83771eb3f3444ff4c95bfdbe5ffa3808f",
        "e2456d7e6a05e1e9cbab1f6cb2c59846e4e0ebae50d90bdcf5930468e7e071a2",
    ),
    "crates/dlm_core/src/backend_c.rs": (
        "de59203e7209d5904b41680ca121dccad4b45260ea8701c544674f09ed608e45",
        "9ba3e0791def6333d757aa054b500e0f368f15f1af02cc08b1cf65508155660c",
    ),
    "crates/dlm_core/src/certificate.rs": (
        "af1ab9fb74f92d5ef5f8b7970a7e993173dd580686833402fe5bad30fcc96d58",
        "bf9ef870169a0f21f41ab1836f0c04c5b1b865b681f99c549a1f8a15f535fbbe",
    ),
    "crates/dlm_core/src/certificate_audit.rs": (
        "263f4bbe9eada4f4cf382bf80ba84ea04bbf25a91b813efe919dc7b62db243bb",
        "dce9848a3aebd71ba21ecabc3a0180c8d91cc63c139d9873db15db339c6081d9",
    ),
    "crates/dlm_core/src/checker.rs": (
        "bcc417b252db57fbbf3f8d0b2a775132f31ce3a1ba6c8d05f7e83a74dbd85d3b",
        "72723700c38f487fef1f3674daa0592678ed4253a8dbc05a2082203c18808280",
    ),
    "crates/dlm_core/src/checker/modules.rs": (
        "9cd017ff6e6c79add47df950efc53798974818ab4164da6d1a5657a1c5029420",
        "c9196c49d0d3d81e50f474203d326e58bcaa0e9e2c1982416ac44a51a9d03806",
    ),
    "crates/dlm_core/src/checker/ordinary_surface.rs": (
        "88ace1a86883f7652f50424812e8ef2c23e2efc99198cdb560e025ebc2e21c83",
        "5f30e481fb250fb839e7db865db9a21064309942579ea175d1dde7b6f60bf2ec",
    ),
    "crates/dlm_core/src/checker/statements.rs": (
        "dae7d5f3b51d6ac2966ea38760e085bb2cfb9487ba565315d141332c6ff24d31",
        "3573b367b3f857644d9a520aed972c426a18afc791209de09671f836d6655325",
    ),
    "crates/dlm_core/src/compile.rs": (
        "804a48db6971ff861e426a0cf930d85a412d1f875e3b1f0737efec0af4d7fe2e",
        "1aa3d0bb062005e430bcdfbf8dafae033f518dd7975035a3a19577bec2c7f8fc",
    ),
    "crates/dlm_core/src/float.rs": (
        "089ff48d17c448031fe5a31f27c801ac55faebed747d586bbdde1f34b209bbe3",
        "91b815e3c186a493702cbe792c6bf767234b8c932d472fa88b8c4d31cd065381",
    ),
    "crates/dlm_core/src/generics.rs": (
        "67858020c6a8f2fd3f77119a966958f91e25a6cda724fd1f14b8fce73ff5fbe0",
        "aec24490f779eb487528e71612353f2d30b6790a318c64145fae9a65d0c3e94c",
    ),
    "crates/dlm_core/src/ir_verify/builtins.rs": (
        "3e3babd0fe59adf4770fc94e0632ed5ee78c58ea754377f344dfbe481dca5f9d",
        "da44ddb08dc0fe8256e51e3583645fbd222337e6e726ca06775b447eacbc0238",
    ),
    "crates/dlm_core/src/lib.rs": (
        "4e75a842b05d350d88173451c2ce29678fc3eb327d39184557b818349add6c84",
        "97891f65299a6834630fd3079ebbbceeb8141c2af79af7c079810eb1f4279dbd",
    ),
    "crates/dlm_core/src/linalg.rs": (
        "0b759ce0cfa1534836f4ac73747ed2366e11b522dcb341d8ab9098c3f944aac2",
        "5c97ce993c16152b4e651d6e941aaeb9f64352bf3de2f3eedd6f71cc4bbac247",
    ),
    "crates/dlm_core/src/math/mod.rs": (
        "47147433a38e294c0537806cf83dc32dadc9ccae7948ddd17d33bdf04ae81014",
        "fa2644b83479cff1ee567b7fe94176a4488170bf90eb6369522fe5b12a45c6de",
    ),
    "crates/dlm_core/src/native/build.rs": (
        "96d491892c36bd52f0127432b69ab6df0578e9604fa3f797474364bf958262bd",
        "b0930362751e4efdfb40e08ddec3532f466414795d6d232222a351052b0217ad",
    ),
    "crates/dlm_core/src/parser.rs": (
        "b1649d39bddd72912d24ad63ef63cb2752218a0ff90360150156b0481bd0db8c",
        "a6b0f1c921bc4df0e2b0029efcc30e9f69beb6cc674e001481659f1402b419c7",
    ),
    "crates/dlm_core/src/resolve.rs": (
        "d9ddb7129d9feb0fa78b379fe63910ba903fec816b04205e982e7e17e8bb2544",
        "58d0fa757da702735fab71aed2a9c8903dbc215bb62281ddc3e03d667faccc3c",
    ),
    "crates/dlm_core/src/spectral.rs": (
        "7e0b9ca688f0059dd1176a3926ae118ca061b6e1ecda7c1c591b147ecafff1ce",
        "7aa45f6122944769671e760df29dedfc505afedaefa5aa750a485c6ae55fc374",
    ),
    "crates/dlm_core/src/typed_core.rs": (
        "49cc3ed3734fecd7f413ba2de3985d604dff4b2e3cb6045fed7928f14c33822f",
        "66c0f908127a31410f276b0003986eff4bb9bf19382d181c7b76d2733e31bb3d",
    ),
}

# The v0.152.0 CPU/Vulkan patch adds exact, independently reviewed revisions.
# Previous v0.151.0 digests above remain admissible for their original baselines.
REVIEWED_CPU_VULKAN_UPDATES = {
    "crates/dlm_core/src/backend_c_runtime.c": (
        REVIEWED_SOURCE_UPDATES["crates/dlm_core/src/backend_c_runtime.c"][0],
        "50242711fcfc67797da7248bee8f0c63f22a6daa6bf0e8b1b19a5caf8c5c2456",
    ),
    "crates/dlm_core/src/backend_c.rs": (
        REVIEWED_MATH_UPDATES["crates/dlm_core/src/backend_c.rs"][0],
        "357981f2f823db8f3fc511a9b84885d841c32d1524a3ca8b9ab26042565561d4",
    ),
    "crates/dlm_core/src/float.rs": (
        REVIEWED_MATH_UPDATES["crates/dlm_core/src/float.rs"][0],
        "ba50136a1e6d805f269c750c6945f4645dbddebb40d937c4320261cde6c22e4f",
    ),
    "crates/dlm_core/src/spectral.rs": (
        REVIEWED_MATH_UPDATES["crates/dlm_core/src/spectral.rs"][0],
        "fc1831008fb34752ac9ef9b1ea656b54716b5a571f02007c0b5bb6500204b8eb",
    ),
}

# QShield adds an optional provider entry point and preserves the network C ABI.
REVIEWED_QUIC_UPDATES = {
    "crates/dlm_core/src/native/network.c": (
        REVIEWED_SOURCE_UPDATES["crates/dlm_core/src/native/network.c"][0],
        "3d648846d7c63ecb1d8a631550296d8cfdad4b8b535de9912b7b4690cf6884f7",
        "QShield loader admission for the optional hybrid QUIC profile",
    ),
    "native/quic/provider.c": (
        "97e325eeaa238824dd7c5613de6afae76f71a12720ca1658cf707297c0fe69fc",
        "98c5b23f4eda318ab7755fd3b27e3503bebec4f9bbcc6a79706931d5fd4e1ea5",
        "QShield TLS 1.3 group enforcement in the QUIC provider",
    ),
}


# Exact cumulative native/AKENGINE and Real-Time DSP revisions at e31becd.
# Historical baseline digests and the per-function network ABI gate remain intact.
REVIEWED_REALTIME_UPDATES = {
    "crates/dlm_core/src/backend_c_embedding.c": (
        ("5b64cd91b4a54309d4654d01acafcbcd98c9ecdf2b720f34d345de99dc85b0e3",),
        "30ba00fa8cf25422e3a9a12ed2f15fc4eb34606effffe34facb78fbe7d409b74",
        "Native window embedding retains the selected X11 event mask",
    ),
    "crates/dlm_core/src/backend_c_runtime.c": (
        ("3016d7a83573a04c009ddd4a9b6f5a1b8a7079b18276f58f0fe74b8ab1e6f50e",),
        "b2895f7a7b8b2ce8178a86d5c585f31f47389eeed8693ecb4ac5ce24ad89a70f",
        "Native window keyboard focus, pointer capture and presentation extensions",
    ),
    "crates/dlm_core/src/native/build.rs": (
        ("96d491892c36bd52f0127432b69ab6df0578e9604fa3f797474364bf958262bd",),
        "ed5e4ba32acd3a4c85f1eca6e8be3e4edb6deb56441029aa10adc71684866062",
        "Native build profiles and C-only CPU profile propagation",
    ),
    "crates/dlm_core/src/native/check.rs": (
        ("d524a11875ddc1d881b6316073a28926d75772ec21ffdc6cd151e02c8a2dc99c",),
        "8192af0a6922eeb95861192f752b9b6343bb214b3baa85ab79a64d25ff627036",
        "Native OS and graphics extensions; typed DSP primitives and USize range proofs",
    ),
    "crates/dlm_core/src/native/emit.rs": (
        ("ff5bf192c9ffdf52a3cd1a8282ff73c5c7ca085ec6426a31d069a8223906aed5", "4ab50592188ff2bdd88fda1f0418a08a48713a21c13a40359c2e2d2aba8b323e",),
        "66c39b78c48fe9581587503e3745b5efa2589d1de19c7f9f4f662453ab45e26a",
        "Native OS and graphics emission; checked arithmetic and SIMD DSP emission",
    ),
    "crates/dlm_core/src/native/mod.rs": (
        ("2e9c9ad203bd2ef252fd9d0f076e1bdea8a4df548826a84422fd2098dc46d9ed",),
        "1601d82b895cc24512edeaf9031c5304c2eff1eb87ca8a25165bd830f9f006fa",
        "Native procedure pointer declarations",
    ),
    "crates/dlm_core/src/native/runtime.c": (
        ("1b8621c82b50a824cb5fab5bfac89689a5fe7ce9e0339a8c3eb1b52946c43265",),
        "35ba37af44b7d8aa93ea2479672c905b89f9f7f1c1c53eb5fdc09f5895b1f6eb",
        "Native numeric parsing, SIMD reductions and cached CPU dispatch; retains SEH fix",
    ),
    "crates/dlm_core/src/native/syntax.rs": (
        ("5757b4aa201ce0754f8202e22d818ddc18bad905897bd40078ccfd5f58496e16",),
        "bfb2fec77c1cf9fdecbc3dc674faea592b28ae4682311850e5ba1143dbfed56d",
        "Typed native procedure pointer syntax",
    ),
    "crates/dlm_core/src/native/vm.rs": (
        ("bf1ad257925ec86e6cf590cd4417f14447adbe6d0452d49d161cbc7de4f15250",),
        "bbf0ae406c9c77418de06944be89a1b10ae922abbb6acde5d27b50404388c31e",
        "Native numeric and graphics extensions; DSP interpreter semantics",
    ),
    "crates/dlm_core/src/native/window.c": (
        ("fd31c81362fb0914ba777b16653b5b7dc462232024b7c4805376dcec684adf8b",),
        "5a6dfcfa89d0bb109fc463c00a71a59ecf3f5ebd493cec06d485174f4086f160",
        "Native key events, software pixel presentation and surface queries",
    ),
    "crates/dlm_core/src/window.rs": (
        ("1348b326b583b3b4fc0786d38234850becb7e24b588972034b861f148076ceff",),
        "e00ec61be85157a7e46750674b85194b2cc0532b7a6b90e0b95ce295228a5663",
        "Native window event handling and opt-in physical key transitions",
    ),
}


REVIEWED_SIMD_UPDATES = {
    "crates/dlm_core/src/native/build.rs": (
        REVIEWED_REALTIME_UPDATES["crates/dlm_core/src/native/build.rs"][0],
        "81673a42c41962fe4c4c2b7543b56b1d28c801e75298d50e6de87720a178e6e5",
        "Disable compiler auto-vectorization in the explicit scalar profile",
    ),
    "crates/dlm_core/src/native/check.rs": (
        REVIEWED_REALTIME_UPDATES["crates/dlm_core/src/native/check.rs"][0],
        "2c5b38e97bfd0efc88659a8f83ec7505bcd7dcf8a7c3f8a28255452b1dd86fd3",
        "Validate SIMD and mask types, checked operations, typed memory borrows and ABI eligibility",
    ),
    "crates/dlm_core/src/native/emit.rs": (
        REVIEWED_REALTIME_UPDATES["crates/dlm_core/src/native/emit.rs"][0],
        "84aa93df61d07cde5848a27e4290f7f597ed2dc5dbf4e364cd912367f2db3091",
        "Emit SIMD code from verified MIR and dispatch specialized function bodies",
    ),
    "crates/dlm_core/src/native/mod.rs": (
        REVIEWED_REALTIME_UPDATES["crates/dlm_core/src/native/mod.rs"][0],
        "7dcfe87f587baa6e643f30326e95bd2f0e659825eba4ecd3d738773396ddd87c",
        "Add mask and 16-bit SIMD types and typed MIR operations",
    ),
    "crates/dlm_core/src/native/runtime.c": (
        REVIEWED_REALTIME_UPDATES["crates/dlm_core/src/native/runtime.c"][0],
        "020d37f3eda4725fc6c8e9d4bb5c768243c1630f80ed97fb09df5cab3370ad4d",
        "Use generated CPU feature dispatch and replace legacy float vector helpers",
    ),
    "crates/dlm_core/src/native/syntax.rs": (
        REVIEWED_REALTIME_UPDATES["crates/dlm_core/src/native/syntax.rs"][0],
        "23cf56c3f151f3ad87775d9d4bfc09313cef19a12d8f49ae40ba6f42fc17c6cc",
        "Parse fixed-width SIMD element types and masks",
    ),
    "crates/dlm_core/src/native/vm.rs": (
        REVIEWED_REALTIME_UPDATES["crates/dlm_core/src/native/vm.rs"][0],
        "6e96b3a343ad3887d0abbfdc5e2c1c4a1f4fa6241b8cc33beb5757a6965476d9",
        "Interpret SIMD MIR and mask values, preserving existing scalar and DSP semantics",
    ),
}


REVIEWED_ARRAY_UPDATES = {
    "crates/dlm_core/src/native/emit.rs": (
        REVIEWED_SIMD_UPDATES["crates/dlm_core/src/native/emit.rs"][0],
        "51a562ebb819a297c76f223d218b76c21f4ee853acc0c89987634aa4d23817bd",
        "Emit fixed-size scalar literal tables directly, preserving ordered evaluation for expressions",
    ),
}


REVIEWED_ASYNC_CLOSE_UPDATES = {
    "crates/dlm_core/src/native/check.rs": (
        REVIEWED_SIMD_UPDATES["crates/dlm_core/src/native/check.rs"][0],
        "bc8b89f7119ff779d201421a247912de42d29470be1710ae17dc325cdbd7a5d0",
        "Check typed asynchronous receive fallback with owned message semantics",
    ),
    "crates/dlm_core/src/native/emit.rs": (
        REVIEWED_ARRAY_UPDATES["crates/dlm_core/src/native/emit.rs"][0],
        "c5af8ad6b17fb3bf43b5e29605a4036469fec3a819b5fad86392a05a92ecedcf",
        "Emit typed asynchronous receive fallback while preserving existing receive semantics",
    ),
}


REVIEWED_NATIVE_BOUNDARY_UPDATES = {
    "crates/dlm_core/src/native/runtime.c": (
        REVIEWED_SIMD_UPDATES["crates/dlm_core/src/native/runtime.c"][0],
        "9d517d6e9cdb381fc87badbce8611fd21c971cba09941cefecbce4a8911d9ee3",
        "Use a private MinGW x64 non-SEH save point for explicit DLM cleanup",
    ),
    "crates/dlm_core/src/native/emit.rs": (
        REVIEWED_ASYNC_CLOSE_UPDATES["crates/dlm_core/src/native/emit.rs"][0],
        "721e12ac73589a2bc038da91c07df4f26b14348e3733d0a8e3d2b5ba60ee1635",
        "Use the native save point at executable, export and ownership boundaries",
    ),
    "crates/dlm_core/src/native/window.c": (
        REVIEWED_REALTIME_UPDATES["crates/dlm_core/src/native/window.c"][0],
        "d5d1411b5b4a6b46c47bb97349aa2bc0c2647a6370a8004277f26923057aed0e",
        "Use the native save point in the Win32 callback",
    ),
}


REVIEWED_ASYNC_CFG_UPDATES = {
    "crates/dlm_core/src/native/mod.rs": (
        REVIEWED_SIMD_UPDATES["crates/dlm_core/src/native/mod.rs"][0],
        "f9ed1e4eee5dbd7f698dc55be5f9e8313a50c1750f8f86d85f68e0122180a452",
        "Expose verified native async continuations in MIR output without changing public MIR fields or the network ABI.",
    ),
    "crates/dlm_core/src/native/check.rs": (
        REVIEWED_ASYNC_CLOSE_UPDATES["crates/dlm_core/src/native/check.rs"][0],
        "e807f06389bd45b07796e70c4d81a5828f09f98bfad8910ea448823c555d750b",
        "Check typed async control flow during native checking using the existing reference compatibility rules.",
    ),
    "crates/dlm_core/src/native/build.rs": (
        REVIEWED_SIMD_UPDATES["crates/dlm_core/src/native/build.rs"][0],
        "c388434dc42a0d8f394c1e71f733b26c16374a4f1498291da832befed3018a81",
        "Pass the verified plan from the existing code generation trust boundary to the native emitter.",
    ),
    "crates/dlm_core/src/native/emit.rs": (
        REVIEWED_NATIVE_BOUNDARY_UPDATES["crates/dlm_core/src/native/emit.rs"][0],
        "bfe375917c999619d0d7d9be39c54a50eee239035357d9b67710c6388d78c5e5",
        "Use indexed callable declarations, shared async graphs and owned diagnostics when joining tasks. Network signatures are unchanged.",
    ),
    "crates/dlm_core/src/native/vm.rs": (
        REVIEWED_SIMD_UPDATES["crates/dlm_core/src/native/vm.rs"][0],
        "8c029e80af878bfa0a23f219a2c2eb009ba28368b34c9294811d4ec733629d42",
        "Share immutable checked declarations and async graphs across interpreter tasks, resources and parallel workers.",
    ),
    "crates/dlm_core/src/runtime.rs": (
        REVIEWED_NATIVE_S2_UPDATES["crates/dlm_core/src/runtime.rs"][0],
        "918d20abf8281d8cf961cf8850c2fccff0b1bbbfb2cc6c75921e6df5363c11e8",
        "Keep structured async source diagnostics in full and partial native program runs. No network API changes.",
    ),
}


REVIEWED_RESOLVED_GENERICS_UPDATES = {
    "crates/dlm_core/src/generics.rs": (
        REVIEWED_MATH_UPDATES["crates/dlm_core/src/generics.rs"][0],
        "b38ab7c808ff4980f1d1a330510819783efd1e3eb46bb2bd2fc468f5c7eea291",
        "Deduplicate generic dependencies by requesting theory and memoize record visibility per template owner. Keep expansion limits and instance spelling unchanged.",
    ),
}


REVIEWED_SYNC_CFG_UPDATES = {
    "crates/dlm_core/src/native/bridge.rs": (
        "f4942f886cbcbd3d89d6f9a8cf994bd9c7ca8f5ec364bae1f06ae3838429d0cd",
        "a946864041f688f6f29a3f6731d39b99eb67498b149f84dbd0475542b7874d22",
        "Resolve pure ordinary targets once and check array shape before scalar narrowing in both execution paths.",
    ),
    "crates/dlm_core/src/native/check.rs": (
        REVIEWED_ASYNC_CFG_UPDATES["crates/dlm_core/src/native/check.rs"][0],
        "5f69898fbfbbd873d5f328be47e01aaf5c01a97c8f017cb9da653d99754e4bdd",
        "Forward the already checked ordinary module into the verified execution plan.",
    ),
    "crates/dlm_core/src/native/emit.rs": (
        REVIEWED_ASYNC_CFG_UPDATES["crates/dlm_core/src/native/emit.rs"][0],
        "f3dc6946ac8695590897d77a5c484b53503bfd80d3c0aa34a3727992e87cdf98",
        "Emit typed synchronous regions with the existing scoped cleanup, loop vectorization and ABI wrappers.",
    ),
    "crates/dlm_core/src/native/runtime.c": (
        REVIEWED_NATIVE_BOUNDARY_UPDATES["crates/dlm_core/src/native/runtime.c"][0],
        "f150be50d37cc9fa29547b5432ae51efef846663b62f3a01c146d43f68f6bda2",
        "Keep the current source location in the private failure boundary. Preserve exported error strings and ABI.",
    ),
    "crates/dlm_core/src/native/vm.rs": (
        REVIEWED_ASYNC_CFG_UPDATES["crates/dlm_core/src/native/vm.rs"][0],
        "5f05c8ce886e7da2bed15787897c92637829c4b18ec675bc3b98b68686e05466",
        "Execute synchronous functions on verified control flow while retaining local cells and reverse destruction.",
    ),
    "crates/dlm_core/src/runtime.rs": (
        REVIEWED_ASYNC_CFG_UPDATES["crates/dlm_core/src/runtime.rs"][0],
        "717b72fdeef4e01b2ace8cd6b2a580c13453fcdf3e40b0f3fea8af963baa21ec",
        "Reuse the checked plan and per-VM pure interpreter on the runtime stack for repeated bridge calls.",
    ),
}


REVIEWED_LITERAL_UPDATES = {
    "crates/dlm_core/src/native/mod.rs": (
        REVIEWED_ASYNC_CFG_UPDATES["crates/dlm_core/src/native/mod.rs"][0],
        "64ad5f67779cac34aedb620ed5c32ace7306d60b40761f01588cc3207be10dc7",
    ),
    "crates/dlm_core/src/native/check.rs": (
        REVIEWED_SYNC_CFG_UPDATES["crates/dlm_core/src/native/check.rs"][0],
        "035dd52e010b4d1bc8bac0487822ef77546f4a99059bc162577efa8ae0ded898",
    ),
    "crates/dlm_core/src/native/emit.rs": (
        REVIEWED_SYNC_CFG_UPDATES["crates/dlm_core/src/native/emit.rs"][0],
        "db7fbe8533f32525503540772c960c0930fe1d2f9bad9753f972742a2c452c55",
    ),
    "crates/dlm_core/src/native/vm.rs": (
        REVIEWED_SYNC_CFG_UPDATES["crates/dlm_core/src/native/vm.rs"][0],
        "c464c887d3a80c70ceed812a1557749367cc31f514a8a3e2ee168d20d6b45496",
    ),
}


REVIEWED_VM_SLOT_UPDATES = {
    "crates/dlm_core/src/native/vm.rs": (
        REVIEWED_LITERAL_UPDATES["crates/dlm_core/src/native/vm.rs"][0],
        "e51979091442484d8f8d13b6b0633f4cb09aa32b56ca4d8f9ff48b711c0059da",
        "Use declaration indices and the checked graph's local slots without changing network operations or the C ABI.",
    ),
}


REVIEWED_FRAME_SAFETY_UPDATES = {
    "crates/dlm_core/src/native/check.rs": (
        REVIEWED_LITERAL_UPDATES["crates/dlm_core/src/native/check.rs"][0],
        "5a285ae9dde024953c31075ecaf8f4d41d2edf6bd40431028825a1ef582777ff",
        "Apply the same integer literal rules to buffer sizes and slice loans. Keep Send restrictions separate from frame storage.",
    ),
    "crates/dlm_core/src/native/emit.rs": (
        REVIEWED_LITERAL_UPDATES["crates/dlm_core/src/native/emit.rs"][0],
        "7cb16fdf250969f75ed800aa5dc3da85317cfe9e39c612e552fd2356141394da",
        "Emit zero-prefixed decimal literals in base ten and sequence operands without cloning subtrees.",
    ),
    "crates/dlm_core/src/native/vm.rs": (
        REVIEWED_VM_SLOT_UPDATES["crates/dlm_core/src/native/vm.rs"][0],
        "7daeabb26a3d88928aa85446eed55f9cf1ab832d127fa7a49bfbcfdcda7b44ac",
        "Match C aggregate copies, move semantics, element alignment and buffer initialization and disposal.",
    ),
}


REVIEWED_GROUPED_SIMD_UPDATES = {
    "crates/dlm_core/src/native/build.rs": (
        REVIEWED_ASYNC_CFG_UPDATES["crates/dlm_core/src/native/build.rs"][0],
        "9adcdf9e109a2d164d6a0fec797e789d95bd258c0f697a8a048085e2d5e89b0f",
        "Forward the optional SIMD report through the same verified native build path.",
    ),
    "crates/dlm_core/src/native/emit.rs": (
        REVIEWED_FRAME_SAFETY_UPDATES["crates/dlm_core/src/native/emit.rs"][0],
        "01234ed94a79950f1cbcbc5ed4d5804796ee3930f2db32cbe5ffca61189f38e5",
        "Emit guarded groups of pointwise float assignments with the original scalar region as fallback.",
    ),
}


REVIEWED_BATCH_UPDATES = {
    "crates/dlm_core/src/native/check.rs": (
        REVIEWED_FRAME_SAFETY_UPDATES["crates/dlm_core/src/native/check.rs"][0],
        "b8bfb9eadcbd2bce4a67f2a3ed940c9d1734022e14d52e8bbac89b1c4265ad67",
        "Check reserve, map-into, DAG and scatter signatures and reject overlapping named reborrows.",
    ),
    "crates/dlm_core/src/native/emit.rs": (
        REVIEWED_GROUPED_SIMD_UPDATES["crates/dlm_core/src/native/emit.rs"][0],
        "4cb82deb3e83f65331cd379240131c7298b5f4817d53457aba30511f80be849b",
        "Emit aligned reserve, SIMD packs and parallel helpers. Include the Vulkan stream only for dlm.gpu.v1.",
    ),
    "crates/dlm_core/src/native/vm.rs": (
        REVIEWED_FRAME_SAFETY_UPDATES["crates/dlm_core/src/native/vm.rs"][0],
        "b980b1a4b46be1d4bd1337c2cf076473598ad3c442f665f04904ba94c1d304ac",
        "Evaluate reserve and capture checked output buffers and CSR edges for the VM parallel operations.",
    ),
}


REVIEWED_MODULE_GRAPH_UPDATES = {
    "crates/dlm_core/src/program.rs": (
        "d343feaeb3cece5dd85e0570d1dc158b1fbacf5bcf0ba8c46c9b8ee2aa3bb06e",
        "ea86d502d8d46cf005fbd6490e783056c6bb6362866a1f23bb84fd0051faf77f",
        "Resolve up to 1024 modules iteratively with dependency order, file IDs and network ABI preserved.",
    ),
}


# The ordering is deliberate: historical reasons remain stable, including
# entries whose successor is also explicitly reviewed.
REVIEWED_UPDATE_GROUPS = (
    (REVIEWED_SOURCE_UPDATES, None),
    (REVIEWED_NATIVE_S2_UPDATES, None),
    (REVIEWED_WINDOWS_SEH_UPDATES, None),
    (REVIEWED_MATH_UPDATES, "v0.151.0 Riemann theorem binding, math dispatch and math compute integration"),
    (REVIEWED_CPU_VULKAN_UPDATES, "v0.152.0 CPU kernel and Vulkan hardware compute integration"),
    (REVIEWED_QUIC_UPDATES, None),
    (REVIEWED_REALTIME_UPDATES, None),
    (REVIEWED_SIMD_UPDATES, None),
    (REVIEWED_ARRAY_UPDATES, None),
    (REVIEWED_ASYNC_CLOSE_UPDATES, None),
    (REVIEWED_NATIVE_BOUNDARY_UPDATES, None),
    (REVIEWED_ASYNC_CFG_UPDATES, None),
    (REVIEWED_RESOLVED_GENERICS_UPDATES, None),
    (REVIEWED_SYNC_CFG_UPDATES, None),
    (REVIEWED_LITERAL_UPDATES, "Borrow native numeric literals without separators and share separator handling across checking, emission and execution."),
    (REVIEWED_VM_SLOT_UPDATES, None),
    (REVIEWED_FRAME_SAFETY_UPDATES, None),
    (REVIEWED_GROUPED_SIMD_UPDATES, None),
    (REVIEWED_BATCH_UPDATES, None),
    (REVIEWED_MODULE_GRAPH_UPDATES, None),
)


def reviewed_source_update(relative, expected, current_digest):
    for updates, reason in REVIEWED_UPDATE_GROUPS:
        update = updates.get(relative)
        if not update:
            continue
        baselines, approved = update[:2]
        if isinstance(baselines, str):
            baselines = (baselines,)
        if expected in baselines and current_digest == approved:
            return {"path": relative, "baseline_sha256": expected, "current_sha256": approved,
                    "reason": reason if reason is not None else update[2]}
    return None


def digest(data):
    return hashlib.sha256(data).hexdigest()


def c_functions(source):
    pattern = re.compile(r"^([A-Za-z_]\w*(?:\s*\*)?)\s*(dlm_net_\w+)\s*\(([^{};]*)\)\s*\{", re.MULTILINE)
    result = {}
    for match in pattern.finditer(source):
        start = match.end() - 1
        depth, position, state = 1, start + 1, "code"
        while depth and position < len(source):
            char = source[position]
            pair = source[position:position + 2]
            if state in ('"', "'"):
                if char == "\\":
                    position += 2
                    continue
                if char == state:
                    state = "code"
            elif state == "line":
                if char == "\n":
                    state = "code"
            elif state == "comment":
                if pair == "*/":
                    state = "code"
                    position += 2
                    continue
            elif pair in ("//", "/*"):
                state = "line" if pair == "//" else "comment"
                position += 2
                continue
            elif char in ('"', "'"):
                state = char
            elif char == "{":
                depth += 1
            elif char == "}":
                depth -= 1
            position += 1
        if depth:
            raise ValueError("unterminated C function " + match.group(2))
        declaration = " ".join((match.group(1) + " " + match.group(2) + "(" + match.group(3) + ")").split())
        name = match.group(2)
        if name in result:
            raise ValueError("duplicate network C function " + name)
        result[name] = {"declaration": declaration, "body_sha256": digest(source[start:position].encode("utf-8"))}
    return result


def inside(root, relative):
    path = (root / relative).resolve()
    try:
        path.relative_to(root.resolve())
    except ValueError:
        raise ValueError("snapshot path escapes root: " + relative)
    return path


def check(root, snapshot):
    data = json.loads(snapshot.read_text(encoding="utf-8"))
    if data.get("format") != "DLM-DLN-COMPAT-v1" or not data.get("protected_files") or not data.get("network_c_abi"):
        raise ValueError("invalid or empty DLN compatibility snapshot")
    failures = []
    reviewed = []
    for relative, expected in data["protected_files"].items():
        path = inside(root, relative)
        if not path.is_file():
            failures.append("missing protected file: " + relative)
        else:
            original_bytes = path.read_bytes()
            current_digest = digest(original_bytes)
            if current_digest == expected:
                continue
            update = reviewed_source_update(relative, expected, current_digest)
            if update:
                reviewed.append(update)
                continue
            normalized = original_bytes
            if relative == "crates/dlm_core/src/native/emit.rs":
                bridge = b'    if m.unit.functions.iter().any(|f| f.library.as_deref() == Some("dlm.nodes.v1")) {\n        out.push_str(include_str!("nodes.c"));\n    }\n'
                extended = b'    if m.unit.functions.iter().any(|f| matches!(f.library.as_deref(),Some("dlm.net.v1" | "dlm.nodes.v1"))) {\n'
                original = b'    if m.unit.functions.iter().any(|f| f.library.as_deref() == Some("dlm.net.v1")) {\n'
                if normalized.count(bridge) == 1 and normalized.count(extended) == 1:
                    normalized = normalized.replace(bridge, b"", 1).replace(extended, original, 1)
            candidates = [original_bytes, normalized]
            if relative == "crates/dlm_core/src/native/emit.rs":
                prefix = b'    if m.unit.functions.iter().any(|f| f.library.as_deref() == Some("dlm.edge.v1")) {\n        out.push_str(include_str!("edge_headers.h"));\n    }\n'
                suffix = b'    if m.unit.functions.iter().any(|f| f.library.as_deref() == Some("dlm.edge.v1")) {\n        if !m.unit.functions.iter().any(|f| matches!(f.library.as_deref(),Some("dlm.net.v1" | "dlm.nodes.v1"))) { out.push_str(include_str!("network.c")); }\n        if !m.unit.functions.iter().any(|f| f.library.as_deref() == Some("dlm.nodes.v1")) { out.push_str(include_str!("nodes.c")); }\n        out.push_str(include_str!("adaptive.c"));\n        out.push_str(include_str!("tun.c"));\n    }\n'
                for candidate in list(candidates):
                    if candidate.count(prefix) == 1 and candidate.count(suffix) == 1:
                        candidates.append(candidate.replace(prefix, b"", 1).replace(suffix, b"", 1))
            if not any(digest(candidate) == expected for candidate in candidates):
                failures.append("changed protected compiler/stdlib file: " + relative)
    source = inside(root, data["network_c_source"]).read_text(encoding="utf-8")
    actual = c_functions(source)
    for name, expected in data["network_c_abi"].items():
        if name not in actual:
            failures.append("removed network C symbol: " + name)
        elif actual[name] != expected:
            failures.append("changed old network C declaration/body: " + name)
    return {
        "format": "DLM-DLN-COMPAT-RESULT-v1",
        "baseline": data["baseline_version"],
        "status": "failed" if failures else "passed",
        "reviewed_source_updates": reviewed,
        "protected_files": len(data["protected_files"]),
        "preserved_c_symbols": len(data["network_c_abi"]),
        "additional_c_symbols": len(set(actual) - set(data["network_c_abi"])),
        "failures": failures,
    }


def main():
    root = Path(__file__).resolve().parents[1]
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--root", type=Path, default=root)
    parser.add_argument("--snapshot", type=Path, default=root / "docs/DLN_BASELINE_0.134.0.json")
    args = parser.parse_args()
    try:
        result = check(args.root, args.snapshot)
    except (OSError, ValueError, KeyError, TypeError) as error:
        result = {"status": "failed", "failures": [str(error)]}
    print(json.dumps(result, ensure_ascii=False, indent=2))
    return 0 if result["status"] == "passed" else 1


if __name__ == "__main__":
    sys.exit(main())
