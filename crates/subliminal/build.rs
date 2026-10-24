// Embeds the app icon and version info into the Windows executable.
fn main() {
    println!("cargo:rerun-if-changed=../../assets/icons/subliminal.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let mut res = winresource::WindowsResource::new();
    res.set_icon("../../assets/icons/subliminal.ico");
    res.set("ProductName", "Subliminal");
    res.set("FileDescription", "Subliminal text editor");
    res.set("LegalCopyright", "Subliminal contributors (MIT OR Apache-2.0)");
    if let Err(e) = res.compile() {
        // Cross builds often lack windres; Zig's bundled resource compiler works instead.
        if !compile_with_zig_rc() {
            println!("cargo:warning=could not embed the Windows icon: {e}");
        }
    }
}

fn compile_with_zig_rc() -> bool {
    let (Ok(out_dir), Ok(manifest)) = (std::env::var("OUT_DIR"), std::env::var("CARGO_MANIFEST_DIR")) else {
        return false;
    };
    let icon = std::path::Path::new(&manifest).join("../../assets/icons/subliminal.ico");
    let rc = std::path::Path::new(&out_dir).join("subliminal.rc");
    let res = std::path::Path::new(&out_dir).join("subliminal.res");
    let icon = icon.canonicalize().unwrap_or(icon);
    let escaped = icon.display().to_string().replace('\\', "\\\\");
    if std::fs::write(&rc, format!("1 ICON \"{escaped}\"\n")).is_err() {
        return false;
    }
    let ok = std::process::Command::new("zig")
        .args(["rc", "/fo"])
        .arg(&res)
        .arg("--")
        .arg(&rc)
        .status()
        .is_ok_and(|s| s.success());
    if ok {
        println!("cargo:rustc-link-arg-bins={}", res.display());
    }
    ok
}
