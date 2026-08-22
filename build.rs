//! Embed the Windows exe icon (also works when cross-compiling from
//! macOS/Linux with `cargo xwin`).
//!
//! Windows has no .app bundle: the icon must become a PE resource. We compile
//! a one-line `.rc` with `rc.exe` (Windows) or `llvm-rc` (rc.exe-compatible,
//! `brew install llvm` for cross-builds) and pass the `.res` to the linker.
//! Native builds and missing tools are warnings, never build failures.

use std::env;
use std::path::PathBuf;
use std::process::Command;

fn main() {
    println!("cargo::rerun-if-changed=assets/icons/windows/icon.ico");

    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    let icon = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").unwrap())
        .join("assets/icons/windows/icon.ico");
    if !icon.exists() {
        println!("cargo:warning=assets/icons/windows/icon.ico missing; exe will have no icon");
        return;
    }
    let Some(rc) = find_rc_tool() else {
        println!(
            "cargo:warning=no rc.exe/llvm-rc found; exe will have no icon \
             (install llvm or point RC_EXE at a resource compiler)"
        );
        return;
    };

    let dir = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let rc_src = dir.join("icon.rc");
    let res = dir.join("icon.res");
    // rc.exe wants backslash-free absolute paths; forward slashes work.
    let escaped = icon.to_string_lossy().replace('\\', "/");
    std::fs::write(&rc_src, format!("1 ICON \"{escaped}\"\n")).expect("write icon.rc");

    // llvm-rc parses args with an rc.exe-style option table (case-insensitive,
    // `/` is an option prefix), so an absolute input path like `/Users/...` would
    // be swallowed as an option. `--` keeps it a plain positional input.
    let status = Command::new(&rc)
        .arg("-fo")
        .arg(&res)
        .arg("--")
        .arg(&rc_src)
        .status()
        .expect("run resource compiler");
    if !status.success() {
        panic!("resource compiler failed: {}", rc.display());
    }
    println!("cargo::rustc-link-arg={}", res.display());
}

fn find_rc_tool() -> Option<PathBuf> {
    if let Some(p) = env::var_os("RC_EXE") {
        return Some(PathBuf::from(p));
    }
    let names: &[&str] = if cfg!(target_os = "windows") {
        &["rc.exe"]
    } else {
        &["llvm-rc"]
    };
    if let Some(path) = env::var_os("PATH") {
        for dir in env::split_paths(&path) {
            for name in names {
                let p = dir.join(name);
                if p.exists() {
                    return Some(p);
                }
            }
        }
    }
    // Homebrew keg paths (llvm is keg-only on macOS).
    ["/opt/homebrew/opt/llvm/bin/llvm-rc", "/usr/local/opt/llvm/bin/llvm-rc"]
        .iter()
        .map(PathBuf::from)
        .find(|p| p.exists())
}
