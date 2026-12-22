//! Build script shared by `bootstick-gui` and `bootstick-agent`: embeds `app.manifest` and,
//! in GNU builds (used for the releases), the program icon.
//!
//! Without the `supportedOS` entry Windows treats the programs as possibly outdated and may show
//! the "Program Compatibility Assistant" dialog after a short run (e.g. the agent's notice).

use std::path::{Path, PathBuf};
use std::process::Command;
use std::{env, fs};

fn main() {
    let manifest =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/manifests/app.manifest");
    let icon = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/icons/bootstick.ico");
    println!("cargo:rerun-if-changed={}", manifest.display());
    println!("cargo:rerun-if-changed={}", icon.display());
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let out = PathBuf::from(env::var_os("OUT_DIR").expect("OUT_DIR is set by Cargo"));
    let local = out.join("app.manifest");
    fs::copy(&manifest, &local).expect("assets/manifests/app.manifest must be readable");

    if env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        println!("cargo:rustc-link-arg-bins=/MANIFEST:EMBED");
        println!(
            "cargo:rustc-link-arg-bins=/MANIFESTINPUT:{}",
            local.display()
        );
        return;
    }

    // GNU: gcc links MinGW's own `default-manifest.o` automatically and `ld` cannot merge two
    // manifests. Compiling ours under that name and putting OUT_DIR first in gcc's search path
    // (`-B`) replaces it. Resource 1 = CREATEPROCESS_MANIFEST, type 24 = RT_MANIFEST. Relative
    // file names avoid windres' problems with spaces in paths.
    fs::copy(&icon, out.join("app.ico")).expect("assets/icons/bootstick.ico must be readable");
    fs::write(
        out.join("app.rc"),
        "1 24 \"app.manifest\"\n1 ICON \"app.ico\"\n",
    )
    .expect("OUT_DIR must be writable");
    let compiled = Command::new("windres")
        .args(["app.rc", "-O", "coff", "-o", "default-manifest.o"])
        .current_dir(&out)
        .status()
        .is_ok_and(|s| s.success());
    if compiled {
        println!("cargo:rustc-link-arg-bins=-B{}", out.display());
    } else {
        println!("cargo:warning=windres failed or is missing; building without app.manifest");
    }
}
