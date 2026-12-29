use super::*;
use crate::maya_plugin::MayaPluginPin;
use crate::{
    TrustedActionConfirmationAction as Choice, TrustedActionConfirmationDecision,
    TrustedActionConfirmationHost, TrustedActionConfirmationHostError,
};
use async_trait::async_trait;
use rstest::rstest;
use sha2::Digest;
use std::sync::Arc;

struct FixedChoice(Choice);

#[async_trait]
impl TrustedActionConfirmationHost for FixedChoice {
    async fn confirm(
        &self,
        request: TrustedActionConfirmationRequest,
    ) -> Result<TrustedActionConfirmationDecision, TrustedActionConfirmationHostError> {
        Ok(TrustedActionConfirmationDecision {
            action: self.0,
            request_digest: request.request_digest,
        })
    }
}

fn fixture_pin(dir: &std::path::Path) -> MayaPluginPin {
    let maya = dir.join("maya.exe");
    let plugin = dir.join("dcc_mcp_maya_plugin.py");
    std::fs::write(&maya, b"maya").expect("write Maya fixture");
    std::fs::write(&plugin, b"plugin").expect("write plug-in fixture");
    MayaPluginPin {
        maya_executable: maya,
        plugin_file: plugin,
        sha256: format!("{:x}", sha2::Sha256::digest(b"plugin")),
    }
}

fn request(pin: &MayaPluginPin) -> TrustedActionConfirmationRequest {
    let mut req = sample_request("click");
    req.accessibility_state_id = Some("current".into());
    req.action = json!({
        "action":"click", "input_kind":"semantic", "authorization_category":"plugin_trust",
        "confirmation_kind":"maya_plugin_trust", "maya_plugin_pin":pin
    });
    req
}

async fn check(
    path: &std::path::Path,
    pin: &MayaPluginPin,
    choice: Option<Choice>,
) -> ActionConfirmationOutcome {
    let fallback =
        choice.map(|c| Arc::new(FixedChoice(c)) as Arc<dyn TrustedActionConfirmationHost>);
    let host = PolicyBackedConfirmationHost::from_policy_file_strict(path, fallback);
    authorize_action_confirmation(Some(&host), true, request(pin)).await
}

#[rstest]
#[tokio::test]
async fn saved_pin_survives_new_sessions_only_for_the_same_image_path_and_file() {
    let dir = tempfile::tempdir().unwrap();
    let policy = dir.path().join("policy.json");
    let mut pin = fixture_pin(dir.path());
    std::fs::write(
        &policy,
        json!({"schema":"dcc-cua.policy.v1","custom_extension":{"keep":true},
        "rules":[{"id":"existing","match":{"app":"maya.exe"},"decision":"allow"}]})
        .to_string(),
    )
    .unwrap();
    assert_eq!(
        check(&policy, &pin, None).await,
        ActionConfirmationOutcome::Required
    );
    assert_eq!(
        check(&policy, &pin, Some(Choice::AllowAndSave)).await,
        ActionConfirmationOutcome::Allowed
    );
    let saved: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&policy).unwrap()).unwrap();
    assert_eq!(saved["custom_extension"]["keep"], true);
    assert_eq!(saved["rules"][0]["id"], "existing");
    assert_eq!(saved["maya_plugin_load"], json!(pin));
    assert_eq!(
        check(&policy, &pin, None).await,
        ActionConfirmationOutcome::Allowed
    );
    let other = tempfile::tempdir().unwrap();
    let second = fixture_pin(other.path());
    let mut other_host = pin.clone();
    other_host.maya_executable = second.maya_executable.clone();
    assert_eq!(
        check(&policy, &other_host, None).await,
        ActionConfirmationOutcome::Required
    );
    let mut other_plugin = pin.clone();
    other_plugin.plugin_file = second.plugin_file.clone();
    assert_eq!(
        check(&policy, &other_plugin, None).await,
        ActionConfirmationOutcome::Required
    );
    assert_eq!(
        check(&policy, &second, Some(Choice::AllowAndSave)).await,
        ActionConfirmationOutcome::Allowed
    );
    assert_eq!(
        check(&policy, &pin, None).await,
        ActionConfirmationOutcome::Allowed
    );
    let previous = pin.clone();
    pin.sha256 = "a".repeat(64);
    assert_eq!(
        check(&policy, &pin, None).await,
        ActionConfirmationOutcome::Required
    );
    assert_eq!(
        check(&policy, &pin, Some(Choice::AllowAndSave)).await,
        ActionConfirmationOutcome::Allowed
    );
    assert_eq!(
        check(&policy, &previous, None).await,
        ActionConfirmationOutcome::Required
    );
    assert_eq!(
        check(&policy, &second, None).await,
        ActionConfirmationOutcome::Allowed
    );
}

#[rstest]
#[case(Choice::AllowOnce, ActionConfirmationOutcome::Allowed)]
#[case(Choice::Allow, ActionConfirmationOutcome::Allowed)]
#[case(Choice::Deny, ActionConfirmationOutcome::Denied)]
#[case(Choice::Cancel, ActionConfirmationOutcome::Cancelled)]
#[tokio::test]
async fn other_choices_do_not_write(
    #[case] choice: Choice,
    #[case] expected: ActionConfirmationOutcome,
) {
    let dir = tempfile::tempdir().unwrap();
    let policy = dir.path().join("policy.json");
    let pin = fixture_pin(dir.path());
    assert_eq!(check(&policy, &pin, Some(choice)).await, expected);
    assert!(!policy.exists());
    assert_eq!(
        check(&policy, &pin, None).await,
        ActionConfirmationOutcome::Required
    );
}

#[rstest]
#[tokio::test]
async fn generic_permissions_cannot_override_trust_or_a_specific_deny() {
    let dir = tempfile::tempdir().unwrap();
    let policy = dir.path().join("policy.json");
    let pin = fixture_pin(dir.path());
    for mode in ["enforce", "disabled", "audit_only"] {
        std::fs::write(
            &policy,
            json!({"default_decision":"allow","enforcement":mode}).to_string(),
        )
        .unwrap();
        assert_eq!(
            check(&policy, &pin, None).await,
            ActionConfirmationOutcome::Required
        );
        for category in ["external_effect", "plugin_trust"] {
            std::fs::write(&policy,json!({"enforcement":mode,"maya_plugin_load":pin,
                "rules":[{"id":"no","match":{"app":"maya.exe","categories":[category]},"decision":"deny"}]}).to_string()).unwrap();
            assert_eq!(
                check(&policy, &pin, Some(Choice::AllowAndSave)).await,
                ActionConfirmationOutcome::Denied
            );
        }
    }
}

struct StaleChoice;
#[async_trait]
impl TrustedActionConfirmationHost for StaleChoice {
    async fn confirm(
        &self,
        _: TrustedActionConfirmationRequest,
    ) -> Result<TrustedActionConfirmationDecision, TrustedActionConfirmationHostError> {
        Ok(TrustedActionConfirmationDecision {
            action: Choice::AllowAndSave,
            request_digest: "stale".into(),
        })
    }
}

#[rstest]
#[tokio::test]
async fn stale_callback_cannot_persist_trust() {
    let dir = tempfile::tempdir().unwrap();
    let policy = dir.path().join("policy.json");
    let host =
        PolicyBackedConfirmationHost::from_policy_file_strict(&policy, Some(Arc::new(StaleChoice)));
    let outcome =
        authorize_action_confirmation(Some(&host), true, request(&fixture_pin(dir.path()))).await;
    assert_eq!(outcome, ActionConfirmationOutcome::Required);
    assert!(!policy.exists());
}
