fn main() {
    link_clang_runtime();
    tauri_build::build();

    // Linux only: link the glibc/libstdc++ compatibility shim that satisfies
    // symbols referenced by pyke's prebuilt ONNX Runtime (see glibc_compat.c
    // for the full rationale). Native libs emitted by this build script are
    // linked after dependency rlibs, so the shim resolves the ort_sys
    // references. No-op on glibc >= 2.38 systems.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("linux") {
        cc::Build::new()
            .file("glibc_compat.c")
            .compile("glibc_compat");
    }
}

fn link_clang_runtime() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("macos") {
        return;
    }
    let runtime = std::process::Command::new("cc")
        .arg("--print-file-name=libclang_rt.osx.a")
        .output()
        .ok()
        .filter(|out| out.status.success())
        .and_then(|out| String::from_utf8(out.stdout).ok())
        .map(|printed| std::path::PathBuf::from(printed.trim()))
        .filter(|path| path.is_absolute() && path.is_file());
    match runtime {
        Some(path) => println!("cargo:rustc-link-arg-bins={}", path.display()),
        None => println!(
            "cargo:warning=libclang_rt.osx.a was not found; macOS arm64 may fail with ___isPlatformVersionAtLeast undefined"
        ),
    }
}
