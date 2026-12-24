// Copyright (c) 2026 Syluxium Industries
// SPDX-License-Identifier: MPL-2.0

use std::path::{Path, PathBuf};

fn find_runtime(dir: &Path, depth: u32) -> Option<PathBuf> {
    if dir.join("libcef.so").is_file() || dir.join("libcef.dll").is_file() {
        return Some(dir.to_path_buf());
    }
    if depth == 0 {
        return None;
    }
    std::fs::read_dir(dir).ok()?.flatten().filter(|entry| entry.path().is_dir()).find_map(|entry| find_runtime(&entry.path(), depth - 1))
}

fn main() {
    println!("cargo::rerun-if-changed=src/compat/glibc.c");
    println!("cargo::rerun-if-changed=Cargo.toml");
    println!("cargo::rustc-env=MIMIR_VERSION={}", std::env::var("CARGO_PKG_VERSION").unwrap_or_default().replace('-', "."));
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("linux") && std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("gnu") {
        cc::Build::new().file("src/compat/glibc.c").cargo_metadata(false).compile("mimir_glibc_compat");
        if let Some(out) = std::env::var_os("OUT_DIR") {
            println!("cargo::rustc-link-search=native={}", PathBuf::from(out).display());
        }
        println!("cargo::rustc-link-arg-bins=-Wl,--whole-archive");
        println!("cargo::rustc-link-arg-bins=-lmimir_glibc_compat");
        println!("cargo::rustc-link-arg-bins=-Wl,--no-whole-archive");
        println!("cargo::rustc-link-arg-bins=-Wl,--wrap=asinf,--wrap=acosf,--wrap=atan2f,--wrap=coshf,--wrap=sinhf,--wrap=acoshf,--wrap=atanhf");
        println!("cargo::rustc-link-arg-bins=-Wl,--export-dynamic-symbol=mallinfo");
    }
    println!("cargo::rerun-if-env-changed=CEF_PATH");
    println!("cargo::rerun-if-changed=build.rs");
    let Some(base) = std::env::var_os("CEF_PATH").map(PathBuf::from) else {
        return;
    };
    if let Some(runtime) = find_runtime(&base, 3) {
        println!("cargo::rustc-env=MIMIR_CEF_RUNTIME={}", runtime.display());
        if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("linux") {
            println!("cargo::rustc-link-arg-bins=-Wl,-rpath,$ORIGIN");
            println!("cargo::rustc-link-arg-bins=-Wl,-rpath,{}", runtime.display());
        }
    }
}
