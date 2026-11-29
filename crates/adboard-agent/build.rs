//! Embeds the ADBoard icon (assets/ADBoard.ico, from docs/brand) in the Windows
//! executable, so Explorer, the taskbar and shortcuts show the logo.
//!
//! Only for Windows GNU targets (the MinGW pack built by `make package-windows`):
//! the icon resource is compiled with windres and linked into the binaries. Any
//! other target is untouched. If windres is missing the build still succeeds,
//! with a warning, and the exe has the default icon.

use std::{env, path::PathBuf, process::Command};

fn main() {
    println!("cargo:rerun-if-changed=assets/ADBoard.ico");
    println!("cargo:rerun-if-env-changed=WINDRES");

    let os = env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    let target_env = env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();
    if os != "windows" || target_env != "gnu" {
        return;
    }

    let manifest = PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let out = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR"));
    let ico = manifest.join("assets").join("ADBoard.ico");
    // windres reads the path as a C string: forward slashes work on every host.
    let ico_path = ico.to_string_lossy().replace('\\', "/");
    let rc = out.join("adboard.rc");
    std::fs::write(&rc, format!("1 ICON \"{ico_path}\"\n")).expect("write adboard.rc");
    let obj = out.join("adboard-icon.o");

    let windres = env::var("WINDRES").unwrap_or_else(|_| {
        if env::var("HOST").ok() == env::var("TARGET").ok() {
            "windres".to_string()
        } else {
            "x86_64-w64-mingw32-windres".to_string()
        }
    });
    let status = Command::new(&windres)
        .arg("--input")
        .arg(&rc)
        .arg("--output-format=coff")
        .arg("--output")
        .arg(&obj)
        .status();
    match status {
        Ok(s) if s.success() => {
            println!("cargo:rustc-link-arg-bins={}", obj.display());
        }
        Ok(s) => println!("cargo:warning=windres failed ({s}); ADBoard.exe keeps the default icon"),
        Err(e) => println!("cargo:warning={windres} not found ({e}); ADBoard.exe keeps the default icon"),
    }
}
