use rstest::rstest;
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

use super::{McpDiscoveryRecord, McpHttpConfig, McpHttpServerGuard};

async fn send_raw_http(addr: std::net::SocketAddr, request: &str) -> (String, String) {
    let mut stream = TcpStream::connect(addr).await.expect("connect to mcp http");
    stream
        .write_all(request.as_bytes())
        .await
        .expect("write request");
    let mut response = String::new();
    stream
        .read_to_string(&mut response)
        .await
        .expect("read response");
    let (head, body) = response
        .split_once("\r\n\r\n")
        .expect("http response delimiter");
    (head.to_owned(), body.to_owned())
}

#[rstest]
#[tokio::test]
async fn host_mcp_http_serves_health_initialize_tools_list_and_cleans_discovery() {
    let dir = tempfile::tempdir().expect("tempdir");
    let discovery_path = dir.path().join("cua-mcp.json");
    let config = McpHttpConfig {
        bind_addr: "127.0.0.1:0".to_owned(),
        host_endpoint: "test-host-endpoint".to_owned(),
        discovery_path: Some(discovery_path.clone()),
    };
    let guard = McpHttpServerGuard::start(config)
        .await
        .expect("start mcp http server");
    let addr = guard.local_addr();

    // 1. Discovery file is written with live port and matching URL.
    let raw_disc = std::fs::read_to_string(&discovery_path).expect("read discovery");
    let disc: McpDiscoveryRecord = serde_json::from_str(&raw_disc).expect("parse discovery");
    assert_eq!(disc.service, "dcc-cua");
    assert_eq!(disc.port, addr.port());
    assert_eq!(disc.url, format!("http://{addr}/mcp"));

    // 2. GET /health returns 200 OK.
    let (head, body) = send_raw_http(
        addr,
        &format!("GET /health HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n"),
    )
    .await;
    assert!(head.starts_with("HTTP/1.1 200 OK"), "head={head}");
    let health: Value = serde_json::from_str(&body).expect("health json");
    assert_eq!(health["status"], "ok");
    assert_eq!(health["service"], "dcc-cua");

    // 3. POST /mcp initialize returns JSON-RPC result + Mcp-Session-Id header.
    let init_body = serde_json::to_string(&json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "initialize",
        "params": {
            "protocolVersion": "2025-03-26",
            "capabilities": {},
            "clientInfo": {"name": "test-client", "version": "1.0.0"}
        }
    }))
    .unwrap();
    let (head, body) = send_raw_http(
        addr,
        &format!(
            "POST /mcp HTTP/1.1\r\nHost: {addr}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{init_body}",
            init_body.len()
        ),
    )
    .await;
    assert!(head.starts_with("HTTP/1.1 200 OK"), "head={head}");
    let session_id = head
        .lines()
        .find_map(|line| {
            let (k, v) = line.split_once(':')?;
            k.eq_ignore_ascii_case("mcp-session-id")
                .then(|| v.trim().to_owned())
        })
        .expect("Mcp-Session-Id header");
    let init_resp: Value = serde_json::from_str(&body).expect("init json");
    assert_eq!(init_resp["id"], 1);
    assert!(init_resp["result"]["serverInfo"]["name"].is_string());

    // 4. POST /mcp tools/list reuses session and returns tool catalog.
    let list_body = serde_json::to_string(&json!({
        "jsonrpc": "2.0",
        "id": 2,
        "method": "tools/list",
        "params": {}
    }))
    .unwrap();
    let (head, body) = send_raw_http(
        addr,
        &format!(
            "POST /mcp HTTP/1.1\r\nHost: {addr}\r\nContent-Type: application/json\r\nMcp-Session-Id: {session_id}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{list_body}",
            list_body.len()
        ),
    )
    .await;
    assert!(head.starts_with("HTTP/1.1 200 OK"), "head={head}");
    let list_resp: Value = serde_json::from_str(&body).expect("tools/list json");
    assert!(
        list_resp["result"]["tools"]
            .as_array()
            .is_some_and(|t| !t.is_empty()),
        "expected non-empty tools list, got {list_resp}"
    );

    // 5. Dropping the guard cleans up the discovery file.
    drop(guard);
    assert!(!discovery_path.exists());
}
