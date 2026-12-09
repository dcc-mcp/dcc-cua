use super::*;
use rstest::rstest;

#[rstest]
fn installed_cli_prefers_agent_name_and_ignores_relative_paths() {
    let root = tempfile::tempdir().unwrap();
    assert!(installed_cli([PathBuf::from("."), root.path().into()]).is_none());
    let executable = env::current_exe().unwrap();
    for name in ["dcc-buddy", "agent-buddy"] {
        let file = root
            .path()
            .join(format!("{name}{}", env::consts::EXE_SUFFIX));
        std::fs::File::create(&file).unwrap();
        std::fs::set_permissions(&file, executable.metadata().unwrap().permissions()).unwrap();
        assert_eq!(installed_cli([root.path().into()]), Some(file));
    }
}
