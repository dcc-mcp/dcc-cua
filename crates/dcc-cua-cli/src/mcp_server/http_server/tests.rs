use std::sync::Arc;

use rstest::rstest;
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

use super::{
    HttpServerState, LATEST_PROTOCOL_VERSION, MAX_HEADER_LINES, MAX_HTTP_SESSIONS,
    McpDiscoveryRecord, McpHttpConfig, McpHttpServerGuard, SESSION_IDLE_TTL,
    SESSIONLESS_TASK_SESSION_ID, is_allowed_loopback_host, is_allowed_loopback_origin,
    should_evict_idle_session,
};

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

fn header_value(head: &str, name: &str) -> Option<String> {
    head.lines().find_map(|line| {
        let (k, v) = line.split_once(':')?;
        k.eq_ignore_ascii_case(name).then(|| v.trim().to_owned())
    })
}

async fn start_test_server() -> (McpHttpServerGuard, std::net::SocketAddr, tempfile::TempDir) {
    let dir = tempfile::tempdir().expect("tempdir");
    let discovery_path = dir.path().join("cua-mcp.json");
    let config = McpHttpConfig {
        bind_addr: "127.0.0.1:0".to_owned(),
        host_endpoint: "test-host-endpoint".to_owned(),
        discovery_path: Some(discovery_path),
    };
    let guard = McpHttpServerGuard::start(config)
        .await
        .expect("start mcp http server");
    let addr = guard.local_addr();
    (guard, addr, dir)
}

#[rstest]
#[tokio::test]
async fn host_mcp_http_serves_health_initialize_tools_list_and_cleans_discovery() {
    let (guard, addr, dir) = start_test_server().await;
    let discovery_path = dir.path().join("cua-mcp.json");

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
    let session_id = header_value(&head, "mcp-session-id").expect("Mcp-Session-Id header");
    assert_eq!(
        header_value(&head, "mcp-protocol-version").as_deref(),
        Some("2025-03-26")
    );
    let init_resp: Value = serde_json::from_str(&body).expect("init json");
    assert_eq!(init_resp["id"], 1);
    assert_eq!(init_resp["result"]["protocolVersion"], "2025-03-26");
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
    assert_eq!(
        header_value(&head, "mcp-protocol-version").as_deref(),
        Some("2025-03-26")
    );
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

#[rstest]
#[tokio::test]
async fn host_mcp_http_rejects_cross_origin_and_forged_host_headers() {
    let (_guard, addr, _dir) = start_test_server().await;
    let init_body = serde_json::to_string(&json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "initialize",
        "params": {"protocolVersion": "2025-11-25"}
    }))
    .unwrap();

    // Establish a legitimate session first (no Origin header).
    let (head, _) = send_raw_http(
        addr,
        &format!(
            "POST /mcp HTTP/1.1\r\nHost: {addr}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{init_body}",
            init_body.len()
        ),
    )
    .await;
    assert!(head.starts_with("HTTP/1.1 200 OK"), "head={head}");
    let session_id = header_value(&head, "mcp-session-id").expect("session id");

    // Cross-origin and forged Host requests must fail with 403 before session lookup / RPC.
    for req in [
        format!(
            "POST /mcp HTTP/1.1\r\nHost: {addr}\r\nOrigin: https://evil.example\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{init_body}",
            init_body.len()
        ),
        format!(
            "POST /mcp HTTP/1.1\r\nHost: evil.example\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{init_body}",
            init_body.len()
        ),
        format!(
            "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{init_body}",
            addr.port().wrapping_add(1),
            init_body.len()
        ),
        format!(
            "DELETE /mcp HTTP/1.1\r\nHost: {addr}\r\nOrigin: https://evil.example\r\nMcp-Session-Id: {session_id}\r\nConnection: close\r\n\r\n"
        ),
        format!(
            "DELETE /mcp HTTP/1.1\r\nHost: evil.example\r\nMcp-Session-Id: {session_id}\r\nConnection: close\r\n\r\n"
        ),
        format!(
            "OPTIONS /mcp HTTP/1.1\r\nHost: {addr}\r\nOrigin: https://evil.example\r\nConnection: close\r\n\r\n"
        ),
        "OPTIONS /mcp HTTP/1.1\r\nHost: evil.example\r\nConnection: close\r\n\r\n".to_owned(),
        "GET /health HTTP/1.1\r\nHost: evil.example\r\nConnection: close\r\n\r\n".to_owned(),
    ] {
        let (head, _) = send_raw_http(addr, &req).await;
        assert!(
            head.starts_with("HTTP/1.1 403 Forbidden"),
            "expected 403 for req={req:?}, got head={head:?}"
        );
        assert!(header_value(&head, "mcp-session-id").is_none());
    }

    // Rejected non-loopback Origin/Host values must also reject spoofed prefixes/userinfo/schemes.
    for bad_origin in [
        "null",
        "https://127.0.0.1",
        "http://127.0.0.1.evil.example",
        "http://localhost@evil.example",
        "http://127.0.0.1:8080/path",
    ] {
        let (head, _) = send_raw_http(
            addr,
            &format!(
                "POST /mcp HTTP/1.1\r\nHost: {addr}\r\nOrigin: {bad_origin}\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{{}}"
            ),
        )
        .await;
        assert!(
            head.starts_with("HTTP/1.1 403 Forbidden"),
            "expected 403 for Origin={bad_origin}, got head={head:?}"
        );
    }

    // Explicit loopback Origin succeeds and existing session remained intact after rejected DELETEs.
    let ping_body =
        serde_json::to_string(&json!({"jsonrpc": "2.0", "id": 2, "method": "ping"})).unwrap();
    for good_origin in [
        format!("http://127.0.0.1:{}", addr.port()),
        "http://localhost:3000".to_owned(),
        format!("http://[::1]:{}", addr.port()),
    ] {
        let (head, body) = send_raw_http(
            addr,
            &format!(
                "POST /mcp HTTP/1.1\r\nHost: {addr}\r\nOrigin: {good_origin}\r\nMcp-Session-Id: {session_id}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{ping_body}",
                ping_body.len()
            ),
        )
        .await;
        assert!(
            head.starts_with("HTTP/1.1 200 OK"),
            "expected 200 for Origin={good_origin}, got head={head:?}"
        );
        assert_eq!(
            header_value(&head, "mcp-session-id").as_deref(),
            Some(session_id.as_str())
        );
        assert_eq!(
            header_value(&head, "mcp-protocol-version").as_deref(),
            Some("2025-11-25")
        );
        let resp: Value = serde_json::from_str(&body).expect("ping json");
        assert_eq!(resp["id"], 2);
    }

    // Legitimate DELETE succeeds and echoes the session's protocol version.
    let (head, _) = send_raw_http(
        addr,
        &format!(
            "DELETE /mcp HTTP/1.1\r\nHost: localhost:{}\r\nOrigin: http://127.0.0.1:{}\r\nMcp-Session-Id: {session_id}\r\nConnection: close\r\n\r\n",
            addr.port(),
            addr.port()
        ),
    )
    .await;
    assert!(head.starts_with("HTTP/1.1 204 No Content"), "head={head}");
    assert_eq!(
        header_value(&head, "mcp-protocol-version").as_deref(),
        Some("2025-11-25")
    );
}

#[rstest]
#[tokio::test]
async fn host_mcp_http_rejects_duplicate_and_invalid_transport_headers() {
    let (_guard, addr, _dir) = start_test_server().await;
    let body =
        serde_json::to_string(&json!({"jsonrpc": "2.0", "id": 1, "method": "ping"})).unwrap();
    let len = body.len();

    for req in [
        // Duplicate Mcp-Session-Id
        format!(
            "POST /mcp HTTP/1.1\r\nHost: {addr}\r\nMcp-Session-Id: s1\r\nMcp-Session-Id: s2\r\nContent-Length: {len}\r\nConnection: close\r\n\r\n{body}"
        ),
        // Duplicate MCP-Protocol-Version
        format!(
            "POST /mcp HTTP/1.1\r\nHost: {addr}\r\nMCP-Protocol-Version: 2025-03-26\r\nMCP-Protocol-Version: 2025-11-25\r\nContent-Length: {len}\r\nConnection: close\r\n\r\n{body}"
        ),
        // Duplicate Content-Length
        format!(
            "POST /mcp HTTP/1.1\r\nHost: {addr}\r\nContent-Length: {len}\r\nContent-Length: {len}\r\nConnection: close\r\n\r\n{body}"
        ),
        // Duplicate Host
        format!(
            "POST /mcp HTTP/1.1\r\nHost: {addr}\r\nHost: {addr}\r\nContent-Length: {len}\r\nConnection: close\r\n\r\n{body}"
        ),
        // Duplicate Origin
        format!(
            "POST /mcp HTTP/1.1\r\nHost: {addr}\r\nOrigin: http://127.0.0.1\r\nOrigin: http://localhost\r\nContent-Length: {len}\r\nConnection: close\r\n\r\n{body}"
        ),
        // Malformed Content-Length values
        format!(
            "POST /mcp HTTP/1.1\r\nHost: {addr}\r\nContent-Length: abc\r\nConnection: close\r\n\r\n"
        ),
        format!(
            "POST /mcp HTTP/1.1\r\nHost: {addr}\r\nContent-Length: +2\r\nConnection: close\r\n\r\n{{}}"
        ),
        format!(
            "POST /mcp HTTP/1.1\r\nHost: {addr}\r\nContent-Length: -1\r\nConnection: close\r\n\r\n"
        ),
        // Unsupported / empty MCP-Protocol-Version
        format!(
            "POST /mcp HTTP/1.1\r\nHost: {addr}\r\nMCP-Protocol-Version: 2099-01-01\r\nContent-Length: {len}\r\nConnection: close\r\n\r\n{body}"
        ),
        format!(
            "POST /mcp HTTP/1.1\r\nHost: {addr}\r\nMCP-Protocol-Version: \r\nContent-Length: {len}\r\nConnection: close\r\n\r\n{body}"
        ),
    ] {
        let (head, _) = send_raw_http(addr, &req).await;
        assert!(
            head.starts_with("HTTP/1.1 400 Bad Request"),
            "expected 400 for req={req:?}, got head={head:?}"
        );
    }

    // Valid MCP-Protocol-Version header is accepted and echoed.
    let (head, resp_body) = send_raw_http(
        addr,
        &format!(
            "POST /mcp HTTP/1.1\r\nHost: {addr}\r\nMCP-Protocol-Version: 2025-11-25\r\nContent-Type: application/json\r\nContent-Length: {len}\r\nConnection: close\r\n\r\n{body}"
        ),
    )
    .await;
    assert!(head.starts_with("HTTP/1.1 200 OK"), "head={head}");
    assert_eq!(
        header_value(&head, "mcp-protocol-version").as_deref(),
        Some("2025-11-25")
    );
    let resp: Value = serde_json::from_str(&resp_body).expect("ping json");
    assert_eq!(resp["id"], 1);
}

#[rstest]
#[tokio::test]
async fn host_mcp_http_rejects_excessive_header_lines_and_invalid_session_id() {
    let (_guard, addr, _dir) = start_test_server().await;
    let init_body = serde_json::to_string(&json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "initialize",
        "params": {"protocolVersion": "2025-11-25"}
    }))
    .unwrap();
    let ping_body =
        serde_json::to_string(&json!({"jsonrpc": "2.0", "id": 2, "method": "ping"})).unwrap();

    // Establish an active session first.
    let (head, _) = send_raw_http(
        addr,
        &format!(
            "POST /mcp HTTP/1.1\r\nHost: {addr}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{init_body}",
            init_body.len()
        ),
    )
    .await;
    assert!(head.starts_with("HTTP/1.1 200 OK"), "head={head}");
    let session_id = header_value(&head, "mcp-session-id").expect("session id");

    let mut pad_headers = String::new();
    for i in 0..MAX_HEADER_LINES {
        pad_headers.push_str(&format!("X-Pad-{i:02}: 1\r\n"));
    }

    // Overflowing header lines cannot push Origin, Host, or duplicate headers past validation.
    for req in [
        format!(
            "DELETE /mcp HTTP/1.1\r\n{pad_headers}Origin: https://evil.example\r\nMcp-Session-Id: {session_id}\r\nConnection: close\r\n\r\n"
        ),
        format!(
            "POST /mcp HTTP/1.1\r\n{pad_headers}Host: evil.example\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{ping_body}",
            ping_body.len()
        ),
        format!("GET /health HTTP/1.1\r\n{pad_headers}X-Overflow: 1\r\nConnection: close\r\n\r\n"),
    ] {
        let (head, _) = send_raw_http(addr, &req).await;
        assert!(
            head.starts_with("HTTP/1.1 431 Request Header Fields Too Large"),
            "expected 431 for oversized headers, got head={head:?}"
        );
    }

    // Exactly MAX_HEADER_LINES valid headers still succeed.
    let mut exact_headers = format!(
        "Host: {addr}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nMcp-Session-Id: {session_id}\r\n",
        ping_body.len()
    );
    for i in 0..(MAX_HEADER_LINES - 4) {
        exact_headers.push_str(&format!("X-Exact-{i:02}: 1\r\n"));
    }
    let (head, _) = send_raw_http(
        addr,
        &format!("POST /mcp HTTP/1.1\r\n{exact_headers}\r\n{ping_body}"),
    )
    .await;
    assert!(head.starts_with("HTTP/1.1 200 OK"), "head={head}");
    assert_eq!(
        header_value(&head, "mcp-session-id").as_deref(),
        Some(session_id.as_str())
    );

    // Invalid Mcp-Session-Id containing control or whitespace characters is rejected with 400.
    for bad_sid in ["bad\rid", "bad id", "bad\tid"] {
        let (head, _) = send_raw_http(
            addr,
            &format!(
                "POST /mcp HTTP/1.1\r\nHost: {addr}\r\nMcp-Session-Id: {bad_sid}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{ping_body}",
                ping_body.len()
            ),
        )
        .await;
        assert!(
            head.starts_with("HTTP/1.1 400 Bad Request"),
            "expected 400 for Mcp-Session-Id={bad_sid:?}, got head={head:?}"
        );
    }

    // Original session stayed intact after rejected DELETEs.
    let (head, body) = send_raw_http(
        addr,
        &format!(
            "POST /mcp HTTP/1.1\r\nHost: {addr}\r\nMcp-Session-Id: {session_id}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{ping_body}",
            ping_body.len()
        ),
    )
    .await;
    assert!(head.starts_with("HTTP/1.1 200 OK"), "head={head}");
    assert_eq!(
        header_value(&head, "mcp-protocol-version").as_deref(),
        Some("2025-11-25")
    );
    let resp: Value = serde_json::from_str(&body).expect("ping json");
    assert_eq!(resp["id"], 2);
}

#[rstest]
#[tokio::test]
async fn host_mcp_http_rejects_non_loopback_bind_and_accepts_loopback_hosts() {
    let dir = tempfile::tempdir().expect("tempdir");
    let discovery_path = dir.path().join("cua-mcp.json");
    let err = McpHttpServerGuard::start(McpHttpConfig {
        bind_addr: "0.0.0.0:0".to_owned(),
        host_endpoint: "test-host-endpoint".to_owned(),
        discovery_path: Some(discovery_path.clone()),
    })
    .await
    .err()
    .expect("non-loopback bind must be rejected");
    assert!(
        err.to_string().contains("loopback"),
        "unexpected error: {err}"
    );
    assert!(!discovery_path.exists());

    for host in [
        "127.0.0.1:8080",
        "127.0.0.2:8080",
        "127.255.255.254:8080",
        "localhost:8080",
        "LOCALHOST:8080",
        "[::1]:8080",
        "127.0.0.2",
        "[::1]",
    ] {
        assert!(
            is_allowed_loopback_host(host, 8080),
            "expected loopback host to be allowed: {host}"
        );
    }
    for bad_host in [
        "127.0.0.2:9090",
        "0.0.0.0:8080",
        "192.168.1.10:8080",
        "[::]:8080",
        "[::ffff:127.0.0.1]:8080",
        "127.0.0.1.evil.example:8080",
    ] {
        assert!(
            !is_allowed_loopback_host(bad_host, 8080),
            "expected host to be rejected: {bad_host}"
        );
    }
    assert!(is_allowed_loopback_origin("http://127.0.0.2:3000"));
    assert!(!is_allowed_loopback_origin("http://0.0.0.0:3000"));
    assert!(!is_allowed_loopback_origin(
        "http://[::ffff:127.0.0.1]:3000"
    ));
}

#[rstest]
#[tokio::test]
async fn host_mcp_http_stateless_discover_does_not_create_or_evict_sessions() {
    let (_guard, addr, _dir) = start_test_server().await;
    let init_body = serde_json::to_string(&json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "initialize",
        "params": {"protocolVersion": "2025-11-25"}
    }))
    .unwrap();
    let (head, _) = send_raw_http(
        addr,
        &format!(
            "POST /mcp HTTP/1.1\r\nHost: {addr}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{init_body}",
            init_body.len()
        ),
    )
    .await;
    assert!(head.starts_with("HTTP/1.1 200 OK"), "head={head}");
    let session_id = header_value(&head, "mcp-session-id").expect("session id");

    // Repeated stateless server/discover probes (exceeding MAX_HTTP_SESSIONS) must not
    // allocate sessions, emit Mcp-Session-Id, or evict the active session.
    for i in 0..(MAX_HTTP_SESSIONS + 8) {
        let discover_body = serde_json::to_string(&json!({
            "jsonrpc": "2.0",
            "id": i,
            "method": "server/discover",
            "params": {}
        }))
        .unwrap();
        let (head, body) = send_raw_http(
            addr,
            &format!(
                "POST /mcp HTTP/1.1\r\nHost: {addr}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{discover_body}",
                discover_body.len()
            ),
        )
        .await;
        assert!(head.starts_with("HTTP/1.1 200 OK"), "head={head}");
        assert!(
            header_value(&head, "mcp-session-id").is_none(),
            "stateless server/discover must not emit Mcp-Session-Id, head={head}"
        );
        assert_eq!(
            header_value(&head, "mcp-protocol-version").as_deref(),
            Some(LATEST_PROTOCOL_VERSION)
        );
        let resp: Value = serde_json::from_str(&body).expect("discover json");
        assert_eq!(resp["id"], i);
        assert!(resp["result"]["supportedProtocolVersions"].is_array());
    }

    // Batch of pure server/discover calls without session ID is also stateless.
    let batch_body = serde_json::to_string(&json!([
        {"jsonrpc": "2.0", "id": "a", "method": "server/discover", "params": {}},
        {"jsonrpc": "2.0", "id": "b", "method": "server/discover"}
    ]))
    .unwrap();
    let (head, body) = send_raw_http(
        addr,
        &format!(
            "POST /mcp HTTP/1.1\r\nHost: {addr}\r\nMCP-Protocol-Version: 2025-11-25\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{batch_body}",
            batch_body.len()
        ),
    )
    .await;
    assert!(head.starts_with("HTTP/1.1 200 OK"), "head={head}");
    assert!(header_value(&head, "mcp-session-id").is_none());
    assert_eq!(
        header_value(&head, "mcp-protocol-version").as_deref(),
        Some("2025-11-25")
    );
    let batch_resp: Value = serde_json::from_str(&body).expect("batch json");
    assert_eq!(batch_resp.as_array().map(Vec::len), Some(2));
    assert_eq!(batch_resp[0]["id"], "a");
    assert_eq!(batch_resp[1]["id"], "b");

    // Existing session is still alive with its negotiated protocol version.
    let ping_body =
        serde_json::to_string(&json!({"jsonrpc": "2.0", "id": 99, "method": "ping"})).unwrap();
    let (head, body) = send_raw_http(
        addr,
        &format!(
            "POST /mcp HTTP/1.1\r\nHost: {addr}\r\nMcp-Session-Id: {session_id}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{ping_body}",
            ping_body.len()
        ),
    )
    .await;
    assert!(head.starts_with("HTTP/1.1 200 OK"), "head={head}");
    assert_eq!(
        header_value(&head, "mcp-session-id").as_deref(),
        Some(session_id.as_str())
    );
    assert_eq!(
        header_value(&head, "mcp-protocol-version").as_deref(),
        Some("2025-11-25")
    );
    let resp: Value = serde_json::from_str(&body).expect("ping json");
    assert_eq!(resp["id"], 99);

    // Calling server/discover with an existing session ID preserves that session.
    let discover_body =
        serde_json::to_string(&json!({"jsonrpc": "2.0", "id": 100, "method": "server/discover"}))
            .unwrap();
    let (head, _) = send_raw_http(
        addr,
        &format!(
            "POST /mcp HTTP/1.1\r\nHost: {addr}\r\nMcp-Session-Id: {session_id}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{discover_body}",
            discover_body.len()
        ),
    )
    .await;
    assert!(head.starts_with("HTTP/1.1 200 OK"), "head={head}");
    assert_eq!(
        header_value(&head, "mcp-session-id").as_deref(),
        Some(session_id.as_str())
    );
    assert_eq!(
        header_value(&head, "mcp-protocol-version").as_deref(),
        Some("2025-11-25")
    );
}

#[rstest]
#[tokio::test]
async fn host_mcp_http_unsupported_version_returns_jsonrpc_error() {
    let (_guard, addr, _dir) = start_test_server().await;
    let body =
        serde_json::to_string(&json!({"jsonrpc": "2.0", "id": 7, "method": "ping"})).unwrap();
    let req = format!(
        "POST /mcp HTTP/1.1\r\nHost: {addr}\r\nMCP-Protocol-Version: 2099-01-01\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let (head, resp_body) = send_raw_http(addr, &req).await;
    assert!(head.starts_with("HTTP/1.1 400 Bad Request"), "head={head}");
    let resp: Value = serde_json::from_str(&resp_body).expect("error json");
    assert_eq!(resp["jsonrpc"], "2.0");
    assert_eq!(resp["error"]["code"], -32022);
    assert_eq!(resp["error"]["message"], "Unsupported protocol version");
    let supported = resp["error"]["data"]["supported"]
        .as_array()
        .expect("supported array");
    assert!(supported.contains(&json!(LATEST_PROTOCOL_VERSION)));
    assert_eq!(resp["error"]["data"]["requested"], "2099-01-01");
}

#[rstest]
#[tokio::test]
async fn host_mcp_http_rejects_header_body_protocol_version_mismatch() {
    let (_guard, addr, _dir) = start_test_server().await;

    // Header says 2026-07-28 but body metadata says 2025-11-25 -> -32020,
    // even on the stateless server/discover fast path.
    let mismatch_body = serde_json::to_string(&json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "server/discover",
        "params": {"_meta": {"io.modelcontextprotocol/protocolVersion": "2025-11-25"}}
    }))
    .unwrap();
    let req = format!(
        "POST /mcp HTTP/1.1\r\nHost: {addr}\r\nMCP-Protocol-Version: 2026-07-28\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{mismatch_body}",
        mismatch_body.len()
    );
    let (head, resp_body) = send_raw_http(addr, &req).await;
    assert!(head.starts_with("HTTP/1.1 400 Bad Request"), "head={head}");
    let resp: Value = serde_json::from_str(&resp_body).expect("error json");
    assert_eq!(resp["error"]["code"], -32020);

    // Matching header and body metadata still succeeds.
    let matching_body = serde_json::to_string(&json!({
        "jsonrpc": "2.0",
        "id": 2,
        "method": "server/discover",
        "params": {"_meta": {"io.modelcontextprotocol/protocolVersion": "2026-07-28"}}
    }))
    .unwrap();
    let req = format!(
        "POST /mcp HTTP/1.1\r\nHost: {addr}\r\nMCP-Protocol-Version: 2026-07-28\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{matching_body}",
        matching_body.len()
    );
    let (head, resp_body) = send_raw_http(addr, &req).await;
    assert!(head.starts_with("HTTP/1.1 200 OK"), "head={head}");
    let resp: Value = serde_json::from_str(&resp_body).expect("discover json");
    assert_eq!(resp["id"], 2);
    assert!(resp["result"]["supportedVersions"].is_array());
}

#[rstest]
#[tokio::test]
async fn host_mcp_http_rejects_non_string_body_protocol_version() {
    let (_guard, addr, _dir) = start_test_server().await;

    // The metadata field is present but not a string; it is neither absent
    // nor a valid version, so it must be rejected as -32020.
    let body = serde_json::to_string(&json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "server/discover",
        "params": {"_meta": {"io.modelcontextprotocol/protocolVersion": 42}}
    }))
    .unwrap();
    let req = format!(
        "POST /mcp HTTP/1.1\r\nHost: {addr}\r\nMCP-Protocol-Version: 2026-07-28\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let (head, resp_body) = send_raw_http(addr, &req).await;
    assert!(head.starts_with("HTTP/1.1 400 Bad Request"), "head={head}");
    let resp: Value = serde_json::from_str(&resp_body).expect("error json");
    assert_eq!(resp["error"]["code"], -32020);

    // Genuinely absent metadata still succeeds (legacy optional-metadata path).
    let body = serde_json::to_string(&json!({
        "jsonrpc": "2.0",
        "id": 2,
        "method": "server/discover",
        "params": {}
    }))
    .unwrap();
    let req = format!(
        "POST /mcp HTTP/1.1\r\nHost: {addr}\r\nMCP-Protocol-Version: 2026-07-28\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let (head, _) = send_raw_http(addr, &req).await;
    assert!(head.starts_with("HTTP/1.1 200 OK"), "head={head}");
}

#[rstest]
#[tokio::test]
async fn host_mcp_http_rejects_client_supplied_shared_session_key() {
    let (_guard, addr, _dir) = start_test_server().await;
    let body = serde_json::to_string(&json!({
        "jsonrpc": "2.0", "id": 1, "method": "ping", "params": {}
    }))
    .unwrap();

    // A client must not be able to claim the internal shared session key.
    let req = format!(
        "POST /mcp HTTP/1.1\r\nHost: {addr}\r\nMcp-Session-Id: {SESSIONLESS_TASK_SESSION_ID}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let (head, _) = send_raw_http(addr, &req).await;
    assert!(head.starts_with("HTTP/1.1 400 Bad Request"), "head={head}");
}

#[rstest]
#[tokio::test]
async fn modern_sessionless_requests_share_one_internal_session() {
    let addr: std::net::SocketAddr = "127.0.0.1:0".parse().unwrap();
    let state = HttpServerState::new("test-host-endpoint".to_owned(), addr);

    // Two modern sessionless requests (no explicit id, shared=true) resolve to
    // the exact same server instance and never echo an id to the client.
    let (echo_a, server_a) = state.get_or_create_session(None, true).await.unwrap();
    let (echo_b, server_b) = state.get_or_create_session(None, true).await.unwrap();
    assert!(
        echo_a.is_none() && echo_b.is_none(),
        "shared session id must not be echoed"
    );
    assert!(
        Arc::ptr_eq(&server_a, &server_b),
        "modern sessionless requests must share one server instance"
    );

    // The shared slot is marked so callers can protect it from eviction/delete.
    let sessions = state.sessions.lock().await;
    let slot = sessions
        .get(SESSIONLESS_TASK_SESSION_ID)
        .expect("shared slot");
    assert!(slot.shared, "shared slot must be marked internal");
}

#[rstest]
#[tokio::test]
async fn legacy_no_id_requests_get_isolated_sessions() {
    let addr: std::net::SocketAddr = "127.0.0.1:0".parse().unwrap();
    let state = HttpServerState::new("test-host-endpoint".to_owned(), addr);

    // Legacy no-id requests (shared=false) get distinct UUIDs that are echoed
    // to the client, preserving the original per-request isolation.
    let (echo_a, server_a) = state.get_or_create_session(None, false).await.unwrap();
    let (echo_b, server_b) = state.get_or_create_session(None, false).await.unwrap();
    let id_a = echo_a.expect("legacy session id a");
    let id_b = echo_b.expect("legacy session id b");
    assert_ne!(id_a, id_b, "legacy no-id sessions must be isolated");

    // Both are distinct from the internal shared key and from each other's
    // server instance.
    assert_ne!(id_a, SESSIONLESS_TASK_SESSION_ID);
    assert_ne!(id_b, SESSIONLESS_TASK_SESSION_ID);
    assert!(
        !Arc::ptr_eq(&server_a, &server_b),
        "legacy servers must be isolated"
    );
}

#[rstest]
#[tokio::test]
async fn internal_shared_session_cannot_be_deleted_by_client() {
    let addr: std::net::SocketAddr = "127.0.0.1:0".parse().unwrap();
    let state = HttpServerState::new("test-host-endpoint".to_owned(), addr);

    // Establish the shared session.
    let (echo, server) = state.get_or_create_session(None, true).await.unwrap();
    assert!(echo.is_none());

    // A client guessing the internal key cannot delete the shared session.
    assert!(
        state
            .delete_session(SESSIONLESS_TASK_SESSION_ID)
            .await
            .is_none()
    );

    // The shared server instance is still present and unchanged.
    let (_, server_after) = state.get_or_create_session(None, true).await.unwrap();
    assert!(
        Arc::ptr_eq(&server, &server_after),
        "shared session must survive a delete attempt on the internal key"
    );
}

#[rstest]
fn shared_session_active_proposals_exempt_from_idle_eviction() {
    // A normal idle session is evicted at the TTL boundary.
    assert!(should_evict_idle_session(false, false, SESSION_IDLE_TTL));
    // An idle shared session with no active tasks is evicted.
    assert!(should_evict_idle_session(true, false, SESSION_IDLE_TTL));
    // An idle shared session WITH active tasks is retained past the TTL.
    assert!(!should_evict_idle_session(true, true, SESSION_IDLE_TTL));
    // Sessions below the TTL are never evicted regardless of flags.
    assert!(!should_evict_idle_session(true, true, SESSION_IDLE_TTL / 2));
    assert!(!should_evict_idle_session(
        false,
        false,
        SESSION_IDLE_TTL / 2
    ));
}

#[rstest]
#[tokio::test]
async fn host_mcp_http_rejects_null_body_protocol_version() {
    let (_guard, addr, _dir) = start_test_server().await;

    // An explicit null is present-but-malformed metadata, not absent metadata:
    // it must be rejected with HeaderMismatch (-32020), not treated as legacy.
    let body = serde_json::to_string(&json!({
        "jsonrpc": "2.0",
        "id": 5,
        "method": "server/discover",
        "params": {"_meta": {"io.modelcontextprotocol/protocolVersion": null}}
    }))
    .unwrap();
    let req = format!(
        "POST /mcp HTTP/1.1\r\nHost: {addr}\r\nMCP-Protocol-Version: 2026-07-28\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let (head, resp_body) = send_raw_http(addr, &req).await;
    assert!(head.starts_with("HTTP/1.1 400 Bad Request"), "head={head}");
    let resp: Value = serde_json::from_str(&resp_body).expect("error json");
    assert_eq!(resp["error"]["code"], -32020);
}

#[rstest]
#[tokio::test]
async fn host_mcp_http_modern_request_result_type_survives_stale_legacy_initialize() {
    let (_guard, addr, _dir) = start_test_server().await;

    // Sessionless modern initialize negotiates a legacy version on the shared
    // session, caching negotiated_protocol_version = 2025-11-25.
    let init_body = serde_json::to_string(&json!({
        "jsonrpc": "2.0", "id": 1, "method": "initialize",
        "params": {"protocolVersion": "2025-11-25"}
    }))
    .unwrap();
    let req = format!(
        "POST /mcp HTTP/1.1\r\nHost: {addr}\r\nMCP-Protocol-Version: 2026-07-28\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{init_body}",
        init_body.len()
    );
    let (head, _) = send_raw_http(addr, &req).await;
    assert!(head.starts_with("HTTP/1.1 200 OK"), "head={head}");

    // A following sessionless modern tools/list carries the 2026-07-28 header.
    // The per-request version must win over the stale cached legacy version so
    // the result still carries resultType=complete.
    let list_body = serde_json::to_string(&json!({
        "jsonrpc": "2.0", "id": 2, "method": "tools/list", "params": {}
    }))
    .unwrap();
    let req = format!(
        "POST /mcp HTTP/1.1\r\nHost: {addr}\r\nMCP-Protocol-Version: 2026-07-28\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{list_body}",
        list_body.len()
    );
    let (head, resp_body) = send_raw_http(addr, &req).await;
    assert!(head.starts_with("HTTP/1.1 200 OK"), "head={head}");
    let resp: Value = serde_json::from_str(&resp_body).expect("tools/list json");
    assert_eq!(
        resp["result"]["resultType"], "complete",
        "per-request 2026-07-28 must win over a stale cached legacy version"
    );
}
