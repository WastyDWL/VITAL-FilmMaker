use std::{
    env, fs,
    path::{Path, PathBuf},
    process::Command,
};
fn main() {
    println!("cargo:rerun-if-changed=assets/vital.ico");
    println!("cargo:rerun-if-changed=assets/vital.rc");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("vital.res");
    let root = Path::new(r"C:\Program Files (x86)\Windows Kits\10\bin");
    let mut candidates: Vec<PathBuf> = fs::read_dir(root)
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .map(|d| d.path().join("x64").join("rc.exe"))
        .filter(|p| p.is_file())
        .collect();
    candidates.sort();
    let rc = env::var_os("RC")
        .map(PathBuf::from)
        .or_else(|| candidates.pop())
        .unwrap_or_else(|| PathBuf::from("rc.exe"));
    let status = Command::new(rc)
        .arg("/nologo")
        .arg("/fo")
        .arg(&out)
        .arg("assets/vital.rc")
        .status()
        .expect("Windows resource compiler (rc.exe)");
    assert!(status.success(), "Could not embed Vital Filmmaker icon");
    println!("cargo:rustc-link-arg-bins={}", out.display());
}
