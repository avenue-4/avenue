//! This exists only in Avenue: the Windows executable carries the AV4 icon (`assets/av4.ico`) as its icon resource,
//! so Explorer, shortcuts and the taskbar's pinned entry show it.
//!
//! The resource is compiled with the Windows SDK's resource compiler (`rc.exe`) for the MSVC toolchain and linked
//! into the `avenue` binaries. Every other target, and an MSVC build where no resource compiler is found, builds
//! without it: the window still gets the icon at runtime (winit's window icon).

use std::path::{Path, PathBuf};
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=assets/av4.ico");
    println!("cargo:rerun-if-env-changed=RC");
    let target_os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    let target_env = std::env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();
    if target_os == "windows" && target_env == "msvc" {
        embed_windows_icon();
    }
}

/// Compiles a one-line resource script naming the icon and links the result into the binaries; does nothing when
/// the resource compiler is missing or fails.
fn embed_windows_icon() {
    let (Some(out_dir), Ok(manifest_dir)) = (std::env::var_os("OUT_DIR"), std::env::var("CARGO_MANIFEST_DIR")) else {
        return;
    };
    let out_dir = PathBuf::from(out_dir);
    let ico = Path::new(&manifest_dir).join("assets").join("av4.ico");
    let rc_script = out_dir.join("avenue-icon.rc");
    let res = out_dir.join("avenue-icon.res");
    // Resource scripts take C string escapes: the path's backslashes are doubled.
    let script = format!("1 ICON \"{}\"\n", ico.display().to_string().replace('\\', "\\\\"));
    if std::fs::write(&rc_script, script).is_err() {
        return;
    }
    let Some(rc) = resource_compiler() else { return };
    let compiled =
        Command::new(rc).arg("/nologo").arg("/fo").arg(&res).arg(&rc_script).status().is_ok_and(|s| s.success());
    if compiled {
        println!("cargo:rustc-link-arg-bins={}", res.display());
    }
}

/// The resource compiler: `RC` when set, `rc.exe` on the `PATH` (a developer prompt), else the newest one in the
/// Windows 10/11 SDK's install folder for the host's architecture.
fn resource_compiler() -> Option<PathBuf> {
    if let Some(rc) = std::env::var_os("RC") {
        return Some(PathBuf::from(rc));
    }
    if Command::new("rc.exe").arg("/?").output().is_ok() {
        return Some(PathBuf::from("rc.exe"));
    }
    let program_files = std::env::var_os("ProgramFiles(x86)").or_else(|| std::env::var_os("ProgramFiles"))?;
    let bin = Path::new(&program_files).join("Windows Kits").join("10").join("bin");
    let arch = if cfg!(target_arch = "aarch64") { "arm64" } else { "x64" };
    let mut versions: Vec<PathBuf> =
        std::fs::read_dir(&bin).ok()?.filter_map(Result::ok).map(|e| e.path().join(arch).join("rc.exe")).collect();
    versions.sort();
    versions.into_iter().rev().find(|p| p.is_file())
}
