use std::{
    env, fs,
    path::{Path, PathBuf},
    process::Command,
};
fn main() {
    println!("cargo:rerun-if-changed=assets/vital.ico");
    println!("cargo:rerun-if-changed=assets/vital.rc");
    println!("cargo:rerun-if-changed=assets/vital_surface.hlsl");
    println!("cargo:rerun-if-changed=assets/vital_surface_vs.hlsl");
    println!("cargo:rerun-if-changed=assets/vital_shadow_vs.hlsl");
    println!("cargo:rerun-if-changed=assets/vital_shadow_ps.hlsl");
    println!("cargo:rerun-if-changed=assets/vital_post_vs.hlsl");
    println!("cargo:rerun-if-changed=assets/vital_bloom.hlsl");
    println!("cargo:rerun-if-changed=assets/vital_dof_depth.hlsl");
    println!("cargo:rerun-if-changed=assets/vital_dof.hlsl");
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
    let fxc = env::var_os("FXC")
        .map(PathBuf::from)
        .unwrap_or_else(|| rc.with_file_name("fxc.exe"));
    for mode in 0..=8 {
        let shader = out.with_file_name(format!("vital_surface_{mode}.fxo"));
        let def = format!("SURFACE_MODE={mode}");
        let status = Command::new(&fxc)
            .args(["/nologo", "/T", "ps_3_0", "/E", "main", "/O3", "/D"])
            .arg(def)
            .arg("/Fo")
            .arg(shader)
            .arg("assets/vital_surface.hlsl")
            .status()
            .expect("Windows shader compiler (fxc.exe)");
        assert!(
            status.success(),
            "Could not compile Vital surface shader {mode}"
        );
    }
    let vertex = out.with_file_name("vital_surface_vs.fxo");
    let status = Command::new(&fxc)
        .args(["/nologo", "/T", "vs_3_0", "/E", "main", "/O3", "/Fo"])
        .arg(vertex)
        .arg("assets/vital_surface_vs.hlsl")
        .status()
        .expect("Compile Vital vertex shader");
    assert!(status.success(), "Could not compile Vital vertex shader");
    for (name, target) in [("vital_shadow_vs", "vs_3_0"), ("vital_shadow_ps", "ps_3_0")] {
        let status = Command::new(&fxc)
            .args(["/nologo", "/T", target, "/E", "main", "/O3", "/Fo"])
            .arg(out.with_file_name(format!("{name}.fxo")))
            .arg(format!("assets/{name}.hlsl"))
            .status()
            .expect("Compile native shadow pass");
        assert!(status.success(), "Could not compile shadow pass {name}");
    }

    let status = Command::new(&fxc)
        .args(["/nologo", "/T", "vs_3_0", "/E", "main", "/O3", "/Fo"])
        .arg(out.with_file_name("vital_post_vs.fxo"))
        .arg("assets/vital_post_vs.hlsl")
        .status()
        .expect("Compile post vertex shader");
    assert!(status.success());
    for i in 0..=2 {
        let status = Command::new(&fxc)
            .args(["/nologo", "/T", "ps_3_0", "/E", "main", "/O3", "/D"])
            .arg(format!("BLOOM_PASS={i}"))
            .arg("/Fo")
            .arg(out.with_file_name(format!("vital_bloom_{i}.fxo")))
            .arg("assets/vital_bloom.hlsl")
            .status()
            .expect("Compile bloom shader");
        assert!(status.success());
    }
    for name in ["vital_dof_depth", "vital_dof"] {
        let status = Command::new(&fxc)
            .args(["/nologo", "/T", "ps_3_0", "/E", "main", "/O3", "/Fo"])
            .arg(out.with_file_name(format!("{name}.fxo")))
            .arg(format!("assets/{name}.hlsl"))
            .status()
            .expect("Compile cinematic depth-of-field shader");
        assert!(status.success(), "Could not compile DOF shader {name}");
    }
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
