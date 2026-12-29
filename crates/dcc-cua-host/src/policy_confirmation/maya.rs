//! Exact, content-bound Maya approvals. Preserve the operator's other policy
//! fields, including extensions from newer clients, when storing a choice.
use super::*;
use crate::maya_plugin::{MayaPluginPin, TITLE};
use dcc_cua_protocol::user_policy::{
    PolicyEnforcementMode, USER_POLICY_SCHEMA_V1, UserPolicyConfig,
};
use serde_json::{Value, json};
use std::{fs, io::Write, path::Path};
use uuid::Uuid;

type Error = TrustedActionConfirmationHostError;
fn invalid(reason: &str) -> Error {
    Error {
        reason: reason.to_owned(),
    }
}

struct Preferences {
    document: Value,
    pins: Vec<MayaPluginPin>,
    denied: bool,
}

impl Preferences {
    fn load(path: &Path) -> Result<Self, Error> {
        let document: Value = match fs::read(path) {
            Ok(raw) => serde_json::from_slice(&raw).map_err(|_| invalid("invalid CUA policy"))?,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                json!({"schema": USER_POLICY_SCHEMA_V1})
            }
            Err(_) => return Err(invalid("cannot read CUA policy")),
        };
        let mut config: UserPolicyConfig = serde_json::from_value(document.clone())
            .map_err(|_| invalid("invalid CUA policy fields"))?;
        if config.schema != USER_POLICY_SCHEMA_V1 {
            return Err(invalid("unsupported CUA policy schema"));
        }
        // Never let audit-only, disabled, or another product's environment
        // elevate trust. Honor explicit denials under both policy spellings.
        config.enforcement = PolicyEnforcementMode::Enforce;
        let engine = UserPolicyEngine::new(config);
        let denied = [
            ("plugin_trust", "click"),
            ("external_effect", "click"),
            ("external_effect", "maya_load_pinned_plugin"),
        ]
        .iter()
        .any(|&(category, action)| {
            engine
                .evaluate_now(&PolicyRequest {
                    app: Some("maya.exe".into()),
                    title: Some(TITLE.into()),
                    category: category.into(),
                    action: action.into(),
                    ..Default::default()
                })
                .raw_decision
                == PolicyDecision::Deny
        });
        let pins: Vec<MayaPluginPin> = match document.get("maya_plugin_load") {
            None | Some(Value::Null) => vec![],
            Some(value) => {
                let list = if value.is_array() {
                    value.clone()
                } else {
                    json!([value])
                };
                serde_json::from_value(list).map_err(|_| invalid("invalid Maya plug-in policy"))?
            }
        };
        if pins.iter().any(|pin| !pin.valid()) {
            return Err(invalid("invalid Maya plug-in identity"));
        }
        Ok(Self {
            document,
            pins,
            denied,
        })
    }

    fn remember(path: &Path, pin: MayaPluginPin) -> Result<(), Error> {
        let parent = path
            .parent()
            .ok_or_else(|| invalid("missing CUA policy directory"))?;
        fs::create_dir_all(parent).map_err(|_| invalid("cannot create CUA policy directory"))?;
        let lock = fs::File::options()
            .write(true)
            .create(true)
            .truncate(false)
            .open(parent.join(".dcc-cua-maya-policy.lock"))
            .map_err(|_| invalid("cannot open CUA policy lock"))?;
        lock.try_lock().map_err(|_| invalid("CUA policy is busy"))?;
        // Reload under the lock, after the user made the choice.
        let mut current = Self::load(path)?;
        if current.denied || !pin.valid() {
            return Err(invalid("Maya permission changed during confirmation"));
        }
        current.pins.retain(|p| !p.same_location(&pin));
        current.pins.push(pin);
        current.document["maya_plugin_load"] = if current.pins.len() == 1 {
            json!(current.pins[0])
        } else {
            json!(current.pins)
        };
        let temp = parent.join(format!(".dcc-cua-policy-{}.tmp", Uuid::new_v4()));
        let mut file = fs::File::options()
            .write(true)
            .create_new(true)
            .open(&temp)
            .map_err(|_| invalid("cannot stage CUA preference"))?;
        let result = (|| -> std::io::Result<()> {
            serde_json::to_writer_pretty(&mut file, &current.document)?;
            file.write_all(b"\n")?;
            file.sync_all()?;
            drop(file);
            fs::rename(&temp, path)
        })();
        if result.is_err() {
            let _ = fs::remove_file(temp);
            return Err(invalid("cannot replace CUA policy"));
        }
        Ok(())
    }
}

impl PolicyBackedConfirmationHost {
    pub(super) async fn confirm_maya_plugin(
        &self,
        request: TrustedActionConfirmationRequest,
    ) -> Result<TrustedActionConfirmationDecision, Error> {
        let path = self
            .policy_path
            .clone()
            .or_else(UserPolicyConfig::default_policy_path)
            .ok_or_else(|| invalid("cannot resolve CUA policy"))?;
        let preferences = Preferences::load(&path)?;
        let digest = request.request_digest.clone();
        let answer = |action| {
            Ok(TrustedActionConfirmationDecision {
                request_digest: digest.clone(),
                action,
            })
        };
        use TrustedActionConfirmationAction as Choice;
        if preferences.denied {
            return answer(Choice::Deny);
        }
        if request.action["action"] != "click"
            || request.action["input_kind"] != "semantic"
            || request.action["confirmation_kind"] != "maya_plugin_trust"
            || request.target_process_id.is_none()
            || request.target_window_handle.is_none()
            || request.accessibility_state_id.is_none()
        {
            return Err(invalid("verified native Maya warning required"));
        }
        let pin: MayaPluginPin = serde_json::from_value(request.action["maya_plugin_pin"].clone())
            .map_err(|_| invalid("missing verified Maya plug-in identity"))?;
        if !pin.valid() {
            return Err(invalid("invalid Maya plug-in identity"));
        }
        if preferences.pins.iter().any(|saved| saved.matches(&pin)) {
            return answer(Choice::Allow);
        }
        let fallback = self.fallback.as_deref().ok_or_else(|| {
            invalid("ask the user whether to allow once, remember this exact file, or deny")
        })?;
        let decision = fallback.confirm(request).await?;
        if decision.request_digest != digest {
            return Err(invalid(
                "Maya decision did not match the current confirmation",
            ));
        }
        match decision.action {
            Choice::AllowAndSave => {
                Preferences::remember(&path, pin)?;
                answer(Choice::Allow)
            }
            Choice::Allow | Choice::AllowOnce if Preferences::load(&path)?.denied => {
                answer(Choice::Deny)
            }
            _ => Ok(decision),
        }
    }
}
