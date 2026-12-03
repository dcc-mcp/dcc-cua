fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        configure_windows_linker();
    }
}

fn configure_windows_linker() {
    println!("cargo:rerun-if-changed=windows.manifest");
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        let manifest = std::path::PathBuf::from(
            std::env::var_os("CARGO_MANIFEST_DIR").expect("Cargo manifest directory"),
        )
        .join("windows.manifest");
        println!("cargo:rustc-link-arg-bin=dcc-cua-uia=/MANIFEST:EMBED");
        println!("cargo:rustc-link-arg-bin=dcc-cua-uia=/MANIFESTUAC:NO");
        println!(
            "cargo:rustc-link-arg-bin=dcc-cua-uia=/MANIFESTINPUT:{}",
            manifest.display()
        );
    }
    let argument = match std::env::var("CARGO_CFG_TARGET_ENV").as_deref() {
        Ok("msvc") => "/STACK:8388608",
        Ok("gnu") => "-Wl,--stack,8388608",
        _ => return,
    };
    println!("cargo:rustc-link-arg-bin=dcc-cua-uia={argument}");
}
