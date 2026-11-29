use rstest::rstest;

use super::{parse_pairs, resolve_profile_request};

#[rstest]
fn duplicate_pair_is_rejected() {
    let error =
        parse_pairs(&["app=excel".into(), "app=powerpoint".into()], "identity").unwrap_err();
    assert!(error.to_string().contains("duplicate"));
}

#[rstest]
fn portable_pairs_are_parsed_by_the_cli_adapter() {
    let pairs = parse_pairs(
        &["document=sha256:ABC".into(), "kind=Workbook".into()],
        "identity",
    )
    .expect("portable pairs");
    assert_eq!(pairs["document"], "sha256:ABC");
    assert_eq!(pairs["kind"], "Workbook");
}

#[rstest]
fn builtin_alias_uses_the_canonical_id_and_default_knowledge_root() {
    for alias in ["unreal", "unreal-engine", "UNREAL"] {
        let (id, root) =
            resolve_profile_request(&["--id".into(), alias.into()]).expect("alias request");
        let (canonical_id, canonical_root) =
            resolve_profile_request(&["--id".into(), "ue".into()]).expect("canonical request");
        assert_eq!(id, canonical_id, "alias {alias}");
        assert_eq!(root, canonical_root, "alias {alias}");
    }
    let (id, root) = resolve_profile_request(&["--id".into(), "the-bazaar".into()])
        .expect("custom profile request");
    assert_eq!(id, "the-bazaar");
    assert!(root.ends_with("the-bazaar"));
}

#[rstest]
fn explicit_knowledge_root_is_preserved_for_a_builtin_alias() {
    let (_, root) = resolve_profile_request(&[
        "--id".into(),
        "unreal".into(),
        "--knowledge-root".into(),
        "explicit/unreal".into(),
    ])
    .expect("explicit root request");
    assert_eq!(root, std::path::PathBuf::from("explicit/unreal"));
}
