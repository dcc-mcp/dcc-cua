use super::*;

// Opt-in only. Inspect the installed product files, never a running process or window.
#[test]
#[ignore = "requires the installed Windows product and a cached certificate chain"]
fn offline_workbench_signers() {
    let installed = PathBuf::from(std::env::var_os("ProgramFiles(x86)").expect("program files"))
        .join("WXWork/WXWork.exe")
        .canonicalize()
        .expect("installed image");
    assert!(installed_root(&installed));
    let (_lock, name) = pin(&installed).expect("main image signer");
    let version = product_version(&name).expect("file version");
    let parent = installed.parent().unwrap();
    for folder in ["compatible_web", "updated_web"] {
        let exe = parent
            .join(&version)
            .join(folder)
            .join("WXWorkWeb.exe")
            .canonicalize()
            .expect("web image");
        assert!(relative_kind(parent, &version, &exe).is_some());
        assert!(pin(&exe).is_some(), "web image signer");
    }
}
