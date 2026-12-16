use super::*;
use rstest::rstest;

const SOURCE_SKILL: &[u8] = include_bytes!("../../../../../assets/agent-skills/dcc-cua/SKILL.md");
const SOURCE_SCRIPT: &[u8] =
    include_bytes!("../../../../../assets/agent-skills/dcc-cua/scripts/shared_skill_links.py");

fn create_skill(root: &Path, version: &str, homepage: &str) {
    fs::create_dir_all(root).unwrap();
    fs::write(root.join(SKILL_DOCUMENT), format!(
        "---\nname: dcc-cua\nmetadata:\n  dcc-mcp:\n    version: \"{version}\"\n  openclaw:\n    homepage: {homepage}\n---\nOld copy\n"
    )).unwrap();
}

#[rstest]
fn refreshes_installed_router_copies_only_and_is_idempotent() {
    let fixture = tempfile::tempdir().unwrap();
    let extracted = fixture.path().join("extracted");
    let binary = format!("dcc-cua{}", std::env::consts::EXE_SUFFIX);
    let archive = fixture.path().join("release");
    let doc_path = format!("{SKILL_PREFIX}/{SKILL_DOCUMENT}");
    let script = "scripts/shared_skill_links.py";
    let script_path = format!("{SKILL_PREFIX}/{script}");
    crate::update::tests::write_archive(
        &archive,
        &[
            (&binary, b"updated runtime"),
            (&doc_path, SOURCE_SKILL),
            (&script_path, SOURCE_SCRIPT),
        ],
    );
    let files = sku::stage(&archive, &extracted, &binary, false).unwrap();
    let version = official_version(&extracted.join(SKILL_PREFIX))
        .unwrap()
        .unwrap();
    let install = fixture.path().join("install");
    fs::create_dir(&install).unwrap();
    let executable = install.join(&binary);
    fs::write(&executable, b"old runtime").unwrap();
    crate::update::tests::install_single_with(&executable, &extracted, |source| {
        fs::rename(source, &executable)
    })
    .unwrap();
    assert_eq!(fs::read(executable).unwrap(), b"updated runtime");

    let home = fixture.path().join("home");
    let shared = home.join(".agents/skills/dcc-cua");
    let newer = home.join(".claude/skills/dcc-cua");
    let unrelated = home.join(".cursor/skills/dcc-cua");
    let empty = home.join(".gemini/skills");
    let project = fixture.path().join("project");
    let child = project.join("src/member");
    let project_skill = project.join(".codebuddy/skills/dcc-cua");
    create_skill(&shared, "0.1.0", OFFICIAL_HOMEPAGE);
    create_skill(&project_skill, "0.1.0", OFFICIAL_HOMEPAGE);
    create_skill(&newer, "999.0.0", OFFICIAL_HOMEPAGE);
    create_skill(&unrelated, "0.1.0", "https://example.invalid/local-skill");
    fs::write(shared.join("local.md"), b"local content").unwrap();
    let retired = shared.join("retired.md");
    let edited = shared.join("edited.md");
    fs::write(&retired, b"old official content").unwrap();
    fs::write(&edited, b"old official content").unwrap();
    let managed = [
        sku::SkillFile {
            path: "retired.md".into(),
            sha256: sha256_file(&retired).unwrap(),
        },
        sku::SkillFile {
            path: "edited.md".into(),
            sha256: sha256_file(&edited).unwrap(),
        },
    ];
    fs::write(
        shared.parent().unwrap().join(INVENTORY),
        serde_json::to_vec(&managed).unwrap(),
    )
    .unwrap();
    fs::write(&edited, b"local edits").unwrap();

    fs::create_dir_all(&empty).unwrap();
    fs::create_dir_all(&child).unwrap();
    fs::write(project.join(".git"), b"gitdir: fixture").unwrap();
    let mut roots = skill_roots(Some(&home), Some(&child));
    roots.push(shared.parent().unwrap().to_path_buf());
    let alias = home.join(".codex/skills/dcc-cua");
    fs::create_dir_all(alias.parent().unwrap()).unwrap();
    #[cfg(unix)]
    let linked = std::os::unix::fs::symlink(&shared, &alias).is_ok();
    #[cfg(windows)]
    let linked = std::os::windows::fs::symlink_dir(&shared, &alias).is_ok();

    let report = refresh(&extracted, &files, roots.clone());
    assert!(report.failures.is_empty(), "{:?}", report.failures);
    assert_eq!(report.version.as_deref(), Some(version.as_str()));
    assert_eq!(report.refreshed, 2);
    assert_eq!(report.unchanged, 1);
    for directory in [&shared, &project_skill] {
        assert_eq!(
            fs::read(directory.join(SKILL_DOCUMENT)).unwrap(),
            SOURCE_SKILL
        );
        assert_eq!(fs::read(directory.join(script)).unwrap(), SOURCE_SCRIPT);
    }
    assert_eq!(
        official_version(&newer).unwrap().as_deref(),
        Some("999.0.0")
    );
    assert_eq!(official_version(&unrelated).unwrap(), None);
    assert!(!empty.join(SKILL_NAME).exists());
    assert_eq!(fs::read(shared.join("local.md")).unwrap(), b"local content");
    assert!(!shared.join(".dcc-cua-update.lock").exists());
    assert!(!retired.exists());
    assert_eq!(fs::read(edited).unwrap(), b"local edits");

    if linked {
        assert!(sku::linked(&fs::symlink_metadata(&alias).unwrap()));
        assert_eq!(fs::read(alias.join(SKILL_DOCUMENT)).unwrap(), SOURCE_SKILL);
    }

    let repeated = refresh(&extracted, &files, roots);
    assert!(repeated.failures.is_empty(), "{:?}", repeated.failures);
    assert_eq!(repeated.refreshed, 0);
    assert_eq!(repeated.unchanged, 3);
}

#[rstest]
fn equal_version_and_git_managed_skill_dirs_are_skipped_and_metadata_is_scoped() {
    let fixture = tempfile::tempdir().unwrap();
    let extracted = fixture.path().join("extracted");
    let binary = format!("dcc-cua{}", std::env::consts::EXE_SUFFIX);
    let archive = fixture.path().join("release");
    let doc_path = format!("{SKILL_PREFIX}/{SKILL_DOCUMENT}");
    crate::update::tests::write_archive(&archive, &[(&binary, b"bin"), (&doc_path, SOURCE_SKILL)]);
    let files = sku::stage(&archive, &extracted, &binary, false).unwrap();
    let bundled_version = official_version(&extracted.join(SKILL_PREFIX))
        .unwrap()
        .unwrap();

    // 1. official_version ignores stray top-level or other-section version keys.
    let nested = fixture.path().join("nested");
    fs::create_dir_all(&nested).unwrap();
    fs::write(
        nested.join(SKILL_DOCUMENT),
        format!(
            "---\nname: dcc-cua\nversion: \"99.0.0\"\ndescription: >-\n  version: \"88.0.0\"\nmetadata:\n  other:\n    version: \"77.0.0\"\n  dcc-mcp:\n    version: \"0.1.0\"\n  openclaw:\n    homepage: {OFFICIAL_HOMEPAGE}\n---\nbody\n"
        ),
    )
    .unwrap();
    assert_eq!(official_version(&nested).unwrap().as_deref(), Some("0.1.0"));

    let missing_dcc_mcp_version = fixture.path().join("missing-ver");
    fs::create_dir_all(&missing_dcc_mcp_version).unwrap();
    fs::write(
        missing_dcc_mcp_version.join(SKILL_DOCUMENT),
        format!(
            "---\nname: dcc-cua\nversion: \"99.0.0\"\nmetadata:\n  openclaw:\n    homepage: {OFFICIAL_HOMEPAGE}\n---\nbody\n"
        ),
    )
    .unwrap();
    assert!(official_version(&missing_dcc_mcp_version).is_err());

    // 2. Equal version is skipped even if the body differs from the bundled Skill.
    let equal_dir = fixture.path().join("home/.agents/skills/dcc-cua");
    create_skill(&equal_dir, &bundled_version, OFFICIAL_HOMEPAGE);
    let before = fs::read(equal_dir.join(SKILL_DOCUMENT)).unwrap();

    // 3. Project-ancestor skill dir containing .git is skipped by skill_roots and refresh.
    let project = fixture.path().join("project");
    let child = project.join("sub");
    fs::create_dir_all(&child).unwrap();
    fs::create_dir_all(project.join(".git")).unwrap();
    let git_skill = project.join(".agents/skills/dcc-cua");
    create_skill(&git_skill, "0.1.0", OFFICIAL_HOMEPAGE);
    fs::create_dir_all(git_skill.join(".git")).unwrap();

    let roots = skill_roots(Some(&fixture.path().join("home")), Some(&child));
    assert!(!roots.contains(&project.join(".agents/skills")));
    assert!(roots.contains(&project.join(".codebuddy/skills")));

    let report = refresh(
        &extracted,
        &files,
        vec![
            equal_dir.parent().unwrap().to_path_buf(),
            git_skill.parent().unwrap().to_path_buf(),
        ],
    );
    assert!(report.failures.is_empty(), "{:?}", report.failures);
    assert_eq!(report.refreshed, 0);
    assert_eq!(report.unchanged, 1);
    assert_eq!(fs::read(equal_dir.join(SKILL_DOCUMENT)).unwrap(), before);
    assert_eq!(
        official_version(&git_skill).unwrap().as_deref(),
        Some("0.1.0")
    );
}
