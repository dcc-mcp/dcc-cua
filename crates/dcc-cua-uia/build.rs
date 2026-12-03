fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        configure_windows_linker();
    }
}

fn configure_windows_linker() {
    println!("cargo:rerun-if-changed=windows.manifest");
    println!("cargo:rerun-if-changed=windows.debug.manifest");
    println!("cargo:rerun-if-env-changed=DCC_CUA_EMBED_UIACCESS_MANIFEST");

    let embed_uiaccess = std::env::var("PROFILE").as_deref() == Ok("release")
        || std::env::var("DCC_CUA_EMBED_UIACCESS_MANIFEST").as_deref() == Ok("1");
    let manifest_name = if embed_uiaccess {
        "windows.manifest"
    } else {
        "windows.debug.manifest"
    };

    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        let manifest = std::path::PathBuf::from(
            std::env::var_os("CARGO_MANIFEST_DIR").expect("Cargo manifest directory"),
        )
        .join(manifest_name);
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
