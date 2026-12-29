use dcc_cua_protocol::user_policy::{
    PolicyDecision, PolicyEnforcementMode, PolicyRequest, UserPolicyConfig, UserPolicyEngine,
};
use rstest::rstest;
use std::{
    fs,
    process::Command,
    time::{SystemTime, UNIX_EPOCH},
};

const CHILD: &str = "DCC_CUA_TEST_POLICY_ENV_CHILD";
const CUA: &str = "DCC_CUA_POLICY_ENFORCEMENT";
const DCC_MCP: &str = "DCC_MCP_POLICY_ENFORCEMENT";
const CUEMESH: &str = "CUEMESH_POLICY_ENFORCEMENT";

#[rstest]
fn read_policy_in_isolated_child() {
    let Some(expected) = std::env::var_os(CHILD) else {
        return;
    };
    let expected = expected.into_string().unwrap();
    let (mode, decision) = expected.split_once(':').unwrap();
    let mode = PolicyEnforcementMode::parse(mode).unwrap();
    let decision: PolicyDecision = serde_json::from_str(&format!("\"{decision}\"")).unwrap();
    let request = PolicyRequest {
        category: "approval_fixture".into(),
        action: "click".into(),
        ..Default::default()
    };
    let default = UserPolicyEngine::from_default_location().unwrap();
    assert_eq!(default.config().enforcement, mode);
    assert_eq!(default.evaluate(&request, 0).decision, decision);
    let explicit_path = UserPolicyConfig::default_policy_path().unwrap();
    let explicit = UserPolicyEngine::from_json_file(&explicit_path).unwrap();
    assert_eq!(explicit.config(), default.config());
    assert_eq!(
        explicit.evaluate(&request, 0),
        default.evaluate(&request, 0)
    );
}

#[rstest]
fn policy_environment_is_owned_by_cua() {
    let dir = std::env::temp_dir().join(format!(
        "dcc-cua-policy-env-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir(&dir).unwrap();
    let cases = [
        (
            "default ask",
            None,
            Some("disabled"),
            None,
            None,
            "enforce:ask",
        ),
        (
            "foreign dcc-mcp disable",
            Some("enforce"),
            Some("disabled"),
            None,
            None,
            "enforce:deny",
        ),
        (
            "foreign cuemesh audit",
            Some("enforce"),
            None,
            Some("audit_only"),
            None,
            "enforce:deny",
        ),
        (
            "foreign cannot enhance",
            Some("audit_only"),
            Some("enforce"),
            Some("enforce"),
            None,
            "audit_only:allow",
        ),
        (
            "explicit cua enforce",
            Some("audit_only"),
            Some("disabled"),
            Some("disabled"),
            Some("enforce"),
            "enforce:deny",
        ),
        (
            "explicit cua audit",
            Some("enforce"),
            Some("enforce"),
            None,
            Some("audit_only"),
            "audit_only:allow",
        ),
        (
            "explicit cua disable",
            Some("enforce"),
            None,
            Some("enforce"),
            Some("disabled"),
            "disabled:allow",
        ),
        (
            "unknown cua value keeps file",
            Some("enforce"),
            Some("disabled"),
            Some("audit_only"),
            Some("not-a-mode"),
            "enforce:deny",
        ),
    ];
    let mut failures = Vec::new();
    for (name, file_mode, dcc_mcp, cuemesh, cua, expected) in cases {
        let path = dir.join("policy.json");
        if let Some(file_mode) = file_mode {
            let config = UserPolicyConfig {
                enforcement: PolicyEnforcementMode::parse(file_mode).unwrap(),
                default_decision: PolicyDecision::Deny,
                ..Default::default()
            };
            fs::write(&path, serde_json::to_vec(&config).unwrap()).unwrap();
        } else if path.exists() {
            fs::remove_file(&path).unwrap();
        }
        let mut command = Command::new(std::env::current_exe().unwrap());
        command
            .args(["--exact", "read_policy_in_isolated_child", "--nocapture"])
            .env("DCC_CUA_HOME", &dir)
            .env(CHILD, expected)
            .env_remove(CUA)
            .env_remove(DCC_MCP)
            .env_remove(CUEMESH)
            .env("OTHER_CONSUMER_POLICY_ENFORCEMENT", "disabled");
        for (key, value) in [(CUA, cua), (DCC_MCP, dcc_mcp), (CUEMESH, cuemesh)] {
            if let Some(value) = value {
                command.env(key, value);
            }
        }
        let output = command.output().unwrap();
        if !output.status.success() {
            failures.push(format!(
                "{name}: {}\n{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            ));
        }
    }
    // No recursive cleanup: only the test's own policy file and directory.
    let path = dir.join("policy.json");
    if path.exists() {
        fs::remove_file(path).unwrap();
    }
    fs::remove_dir(&dir).unwrap();
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
