use dcc_cua_browser::cdp::{CdpSemanticProvider, discover_targets, extract_semantic_refs};
use dcc_cua_core::{ComputerUseError, ComputerUseErrorCode};
use rstest::rstest;
use serde_json::json;
use std::time::Duration;

#[rstest]
fn extract_semantic_refs_prunes_ignored_and_protects_passwords() {
    let nodes = vec![
        json!({ "ignored": true, "backendDOMNodeId": 1, "role": { "value": "button" }, "name": { "value": "Hidden" } }),
        json!({
            "ignored": false,
            "backendDOMNodeId": 10,
            "role": { "value": "button" },
            "name": { "value": "  Run   Build  " }
        }),
        json!({
            "ignored": false,
            "backendDOMNodeId": 11,
            "role": { "value": "textbox" },
            "name": { "value": "Account Secret" },
            "value": { "value": "do-not-expose" },
            "properties": [{ "name": "protected", "value": { "value": true } }]
        }),
        json!({
            "ignored": false,
            "backendDOMNodeId": 12,
            "role": { "value": "button" },
            "name": { "value": "Disabled" },
            "properties": [{ "name": "disabled", "value": { "value": true } }]
        }),
    ];

    let (refs, complete) = extract_semantic_refs(&nodes, 1, 10);
    assert!(complete);
    assert_eq!(refs.len(), 2);
    assert_eq!(refs[0].name, "Run Build");
    assert_eq!(refs[0].r#ref, "c1:1");
    assert!(!refs[0].sensitive);
    assert_eq!(refs[1].name, "Account Secret");
    assert!(refs[1].sensitive);
}

#[rstest]
#[tokio::test]
async fn discover_targets_rejects_non_loopback_hosts() {
    let err = discover_targets("192.168.1.10", 9222).await.unwrap_err();
    assert_eq!(err.code, ComputerUseErrorCode::BrowserRefused);
}

#[rstest]
#[tokio::test]
async fn live_headless_chromium_cdp_snapshot_click_and_type() {
    if std::env::var_os("CI").is_some() {
        // Live headless browser E2E requires a local Chrome/Edge binary with
        // loopback debugging allowed; skip on hosted CI runners without it.
        return;
    }
    let chrome_candidates = [
        r"C:\Program Files\Google\Chrome\Application\chrome.exe",
        r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe",
    ];
    let Some(browser_bin) = chrome_candidates
        .iter()
        .find(|p| std::path::Path::new(p).exists())
    else {
        return;
    };

    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind ephemeral port");
    let port = listener.local_addr().expect("local addr").port();
    drop(listener);

    let user_data = tempfile::tempdir().expect("temp profile dir");
    let html = r#"data:text/html,<title>CDP Live Test</title>
        <button id='go' onclick="document.getElementById('out').textContent='CLICKED'">Launch</button>
        <input id='scene' aria-label='Scene Path' />
        <input id='pwd' type='password' aria-label='API Password' />
        <div id='out'>IDLE</div>"#;

    let mut child = std::process::Command::new(browser_bin)
        .arg("--headless=new")
        .arg("--disable-gpu")
        .arg("--no-first-run")
        .arg("--no-default-browser-check")
        .arg("--remote-debugging-address=127.0.0.1")
        .arg(format!("--remote-debugging-port={port}"))
        .arg(format!("--user-data-dir={}", user_data.path().display()))
        .arg(html)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .expect("launch headless browser");

    let mut targets = Vec::new();
    for _ in 0..40 {
        if let Ok(found) = discover_targets("127.0.0.1", port).await {
            if !found.is_empty() {
                targets = found;
                break;
            }
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }

    let result = async {
        assert!(!targets.is_empty(), "expected at least one CDP page target");
        let ws_url = targets[0]
            .ws_debugger_url
            .as_deref()
            .expect("wsDebuggerUrl");
        let mut provider = CdpSemanticProvider::connect(ws_url).await?;

        let mut snap = provider.snapshot(100).await?;
        for _ in 0..10 {
            if snap.refs.len() >= 3 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
            snap = provider.snapshot(100).await?;
        }

        let btn = snap
            .refs
            .iter()
            .find(|r| r.role == "button" && r.name == "Launch")
            .expect("Launch button ref");
        let click_res = provider.click(&snap.snapshot_id, &btn.r#ref).await?;
        assert_eq!(click_res["is_trusted"], json!(true));
        let out = provider
            .evaluate_string("document.getElementById('out').textContent")
            .await?;
        assert_eq!(out, "CLICKED");

        let snap2 = provider.snapshot(100).await?;
        let scene = snap2
            .refs
            .iter()
            .find(|r| r.name == "Scene Path")
            .expect("Scene Path textbox");
        provider
            .type_text(&snap2.snapshot_id, &scene.r#ref, "shot_020.usd")
            .await?;
        let val = provider
            .evaluate_string("document.getElementById('scene').value")
            .await?;
        assert_eq!(val, "shot_020.usd");

        let snap3 = provider.snapshot(100).await?;
        let pwd = snap3
            .refs
            .iter()
            .find(|r| r.name == "API Password")
            .expect("API Password textbox");
        assert!(pwd.sensitive);
        let pwd_err = provider
            .type_text(&snap3.snapshot_id, &pwd.r#ref, "secret")
            .await
            .unwrap_err();
        assert_eq!(pwd_err.code, ComputerUseErrorCode::BrowserRefused);

        Ok::<(), ComputerUseError>(())
    }
    .await;

    let _ = child.kill();
    let _ = child.wait();
    result.expect("live CDP E2E test should pass");
}
