//! Opt-in DCC Buddy navigation. This is a closed semantic provider, never a
//! transport for selectors, arbitrary application commands or input replay.
use super::*;
use serde::Deserialize;
use std::os::windows::io::AsRawHandle;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::windows::named_pipe::ClientOptions;
use windows_sys::Win32::System::Pipes::GetNamedPipeServerProcessId;

const BACKEND: &str = "dcc_buddy_in_app";
const TABS: [&str; 6] = [
    "appearance",
    "general",
    "language",
    "window",
    "automations",
    "computer",
];
const LIMIT: u64 = 4096;
const TIMEOUT: Duration = Duration::from_secs(3);

pub(super) struct Channel {
    target: UiaTarget,
    token: Option<String>,
    observed: Option<Page>,
}
#[derive(Deserialize)]
struct Response {
    v: u8,
    id: String,
    pid: u32,
    hwnd: u64,
    ok: bool,
    active: Option<String>,
    revision: Option<String>,
    error: Option<String>,
}
#[derive(Debug)]
struct Page {
    active: String,
    revision: String,
}

fn valid_tab(tab: &str) -> bool {
    TABS.contains(&tab)
}
fn denied(reason: &str) -> UiaError {
    UiaError::PermissionDenied(reason.to_owned())
}
fn invalid_reply() -> UiaError {
    UiaError::WorkerReplyLost(
        "invalid DCC Buddy acknowledgement; verify state before any further action".into(),
    )
}

impl Channel {
    pub(super) fn configured(target: UiaTarget) -> Option<Self> {
        let binding = std::env::var("DCC_BUDDY_CUA_TARGET").ok()?;
        if binding != format!("{}:{}", target.process_id, target.window_handle) {
            return None;
        }
        let token = std::env::var("DCC_BUDDY_CUA_TOKEN")
            .ok()
            .filter(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()));
        Some(Self {
            target,
            token,
            observed: None,
        })
    }

    fn request(&self, destination: Option<(&str, &str)>) -> Result<Page, UiaError> {
        let token = self
            .token
            .as_ref()
            .ok_or_else(|| denied("missing DCC Buddy capability"))?;
        let id = uuid::Uuid::new_v4().to_string();
        let mut msg = json!({"v":1,"id":id,"pid":self.target.process_id,
            "hwnd":self.target.window_handle,"token":token,"op":"state"});
        if let Some((tab, rev)) = destination {
            msg["op"] = json!("navigate");
            msg["tab"] = json!(tab);
            msg["revision"] = json!(rev);
        }
        let mut payload = msg.to_string().into_bytes();
        payload.push(b'\n');
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_io()
            .enable_time()
            .build()
            .map_err(|_| {
                UiaError::BackendUnavailable("DCC Buddy IPC runtime unavailable".into())
            })?;
        let response = rt
            .block_on(async {
                tokio::time::timeout(TIMEOUT, exchange(self.target, &payload)).await
            })
            .map_err(|_| {
                UiaError::WorkerReplyLost("DCC Buddy timed out; verify state, do not replay".into())
            })??;
        verify(response, self.target, &id, destination)
    }

    pub(super) fn snapshot(
        &mut self,
        max_nodes: u32,
        scope: crate::UiaSnapshotScope,
    ) -> Result<(Value, SnapshotState), UiaError> {
        self.observed = None;
        if scope != crate::UiaSnapshotScope::All || max_nodes < 7 {
            return Err(UiaError::InvalidAction(
                "DCC Buddy navigation requires scope all and at least seven nodes".into(),
            ));
        }
        let page = self.request(None)?;
        let result = controls(&page, self.target)?;
        self.observed = Some(page);
        Ok(result)
    }

    pub(super) fn invoke(&mut self, action: &UiaAction, tab: &str) -> Result<Value, UiaError> {
        if action.action != "click"
            || action.delivery_mode.as_deref() != Some("background")
            || action.element_token.is_none()
            || action.text.is_some()
            || action.checked.is_some()
            || action.expected_file_path.is_some()
            || action.expected_filter.is_some()
            || !valid_tab(tab)
        {
            return Err(denied(
                "DCC Buddy requires an authorized background navigation button token",
            ));
        }
        let observed = self
            .observed
            .take()
            .ok_or_else(|| UiaError::StaleSnapshot("observe DCC Buddy before navigating".into()))?;
        let previous = unsafe { GetForegroundWindow() };
        let pointer = physical_cursor_position();
        let start = std::time::Instant::now();
        let page = self.request(Some((tab, &observed.revision)))?;
        let elapsed = start.elapsed().as_micros();
        let current = unsafe { GetForegroundWindow() };
        let acquired = current != previous && current as usize as u64 == self.target.window_handle;
        Ok(
            json!({"backend":BACKEND,"delivery_mode":"background","success":true,
            "action_executed":true,"message":"DCC Buddy confirmed active settings page",
            "active":page.active,"previous":observed.active,"round_trip_us":elapsed,
            "focus_mutation_attempted":false,"foreground_restore_attempted":false,
            "target_foreground_before_restore":acquired,"foreground_changed":previous!=current,
            "cursor_moved":false,"cursor_position_changed":cursor_change(pointer,physical_cursor_position())}),
        )
    }
}

async fn exchange(target: UiaTarget, payload: &[u8]) -> Result<Response, UiaError> {
    let path = format!(
        r"\\.\pipe\dcc-buddy-cua-v1-{}-{}",
        target.process_id, target.window_handle
    );
    let mut pipe = ClientOptions::new()
        .open(path)
        .map_err(|_| UiaError::BackendUnavailable("bound DCC Buddy channel unavailable".into()))?;
    let mut server = 0;
    // SAFETY: this pipe handle stays owned for the entire request.
    if unsafe { GetNamedPipeServerProcessId(pipe.as_raw_handle(), &mut server) } == 0
        || server != target.process_id
    {
        return Err(denied("DCC Buddy server does not own the bound process"));
    }
    crate::capture_identity::validate_exact_window_owner(server, target.window_handle)
        .map_err(|_| denied("DCC Buddy window binding changed"))?;
    pipe.write_all(payload).await.map_err(|_| invalid_reply())?;
    let mut bytes = Vec::new();
    BufReader::new(pipe.take(LIMIT + 1))
        .read_until(b'\n', &mut bytes)
        .await
        .map_err(|_| invalid_reply())?;
    if bytes.len() as u64 > LIMIT || !bytes.ends_with(b"\n") {
        return Err(invalid_reply());
    }
    serde_json::from_slice(&bytes).map_err(|_| invalid_reply())
}

fn verify(
    reply: Response,
    target: UiaTarget,
    id: &str,
    request: Option<(&str, &str)>,
) -> Result<Page, UiaError> {
    if reply.v != 1
        || reply.id != id
        || reply.pid != target.process_id
        || reply.hwnd != target.window_handle
    {
        return Err(invalid_reply());
    }
    if !reply.ok {
        return match reply.error.as_deref() {
            Some("stale_revision" | "stale") => {
                Err(UiaError::StaleSnapshot("DCC Buddy page changed".into()))
            }
            Some("timeout" | "outcome_unknown") => Err(invalid_reply()),
            _ => Err(denied(
                "DCC Buddy declined the request; observe before continuing",
            )),
        };
    }
    let active = reply.active.ok_or_else(invalid_reply)?;
    let revision = reply.revision.ok_or_else(invalid_reply)?;
    if revision.trim().is_empty()
        || revision.len() > 128
        || (!valid_tab(&active) && active != "outside")
        || request.is_some_and(|(t, _)| t != active)
    {
        return Err(invalid_reply());
    }
    Ok(Page { active, revision })
}

fn controls(page: &Page, target: UiaTarget) -> Result<(Value, SnapshotState), UiaError> {
    let children = TABS.map(|tab| {
        json!({"runtime_id":format!("settings:{tab}"),"name":tab,
        "automation_id":tab,"control_type":"ControlType.Button","enabled":true,
        "invoke_pattern_available":true,"is_password":false,"selected":page.active==tab,
        "policy_tier":"task_grant","policy_category":"ordinary","process_id":target.process_id})
    });
    let raw = json!({"root":{"control_type":"ControlType.Window","runtime_id":"settings",
        "name":"DCC Buddy","enabled":true,"process_id":target.process_id,
        "native_window_handle":target.window_handle,"children":children}});
    let (mut view, state) = normalize(&raw)?;
    view["backend"] = json!(BACKEND);
    view["active"] = json!(page.active);
    if let Some(elements) = view["elements"].as_array_mut() {
        for e in elements {
            e["backend"] = json!(BACKEND);
        }
    }
    Ok((view, state))
}

#[cfg(test)]
mod tests {
    use super::*;
    const TARGET: UiaTarget = UiaTarget {
        process_id: 31,
        window_handle: 70,
    };
    fn ack() -> Response {
        Response {
            v: 1,
            id: "one".into(),
            pid: 31,
            hwnd: 70,
            ok: true,
            active: Some("computer".into()),
            revision: Some("rev2".into()),
            error: None,
        }
    }

    #[test]
    fn validates_reply_request_window_and_destination() {
        assert!(verify(ack(), TARGET, "one", Some(("computer", "rev1"))).is_ok());
        assert!(verify(ack(), TARGET, "two", None).is_err());
        assert!(verify(Response { hwnd: 71, ..ack() }, TARGET, "one", None).is_err());
        assert!(verify(Response { pid: 12, ..ack() }, TARGET, "one", None).is_err());
        assert!(verify(ack(), TARGET, "one", Some(("window", "rev1"))).is_err());
        assert!(
            verify(
                Response {
                    active: Some("debug".into()),
                    ..ack()
                },
                TARGET,
                "one",
                None
            )
            .is_err()
        );
        assert!(matches!(
            verify(
                Response {
                    ok: false,
                    error: Some("stale_revision".into()),
                    ..ack()
                },
                TARGET,
                "one",
                None
            ),
            Err(UiaError::StaleSnapshot(_))
        ));
    }

    #[test]
    fn only_closed_navigation_buttons_are_projected() {
        let (view, state) = controls(
            &Page {
                active: "appearance".into(),
                revision: "private-revision".into(),
            },
            TARGET,
        )
        .unwrap();
        assert_eq!(state.fences.len(), 7);
        assert_eq!(view["backend"], BACKEND);
        assert!(!view.to_string().contains("private-revision"));
        let entries = view["elements"].as_array().unwrap();
        assert_eq!(entries.iter().filter(|e| e["selected"] == true).count(), 1);
        for item in &entries[1..] {
            assert_eq!(item["role"], "Button");
            assert!(valid_tab(item["automation_id"].as_str().unwrap()));
            assert_eq!(item["policy_tier"], "task_grant");
        }
    }
}
