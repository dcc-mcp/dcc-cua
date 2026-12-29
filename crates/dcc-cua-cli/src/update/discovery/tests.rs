use super::*;
use rstest::rstest;
use serde_json::{Value, json};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

const TARGET: &str = "x86_64-pc-windows-msvc";

#[rstest]
#[tokio::test]
async fn extension_discovery_skips_native_drafts_and_prereleases() {
    let mut extension = release("0.10.1");
    extension["tag_name"] = json!("dcc-cua-browser-extension-v0.10.1");
    let mut draft = extension.clone();
    draft["draft"] = json!(true);
    let mut preview = extension.clone();
    preview["prerelease"] = json!(true);
    let (request, server) =
        serve(vec![json!([release("1.37.0"), draft, preview, extension])]).await;
    let releases = bounded(
        request,
        "dcc-cua-browser-extension-v",
        |items| !items.is_empty(),
        Duration::from_secs(5),
    )
    .await
    .unwrap();
    assert_eq!(releases.len(), 1);
    assert_eq!(releases[0].version, "0.10.1");
    assert_eq!(releases[0].name, "dcc-cua-browser-extension-v0.10.1");
    server.await.unwrap();
}

fn release(version: &str) -> Value {
    let assets = super::super::release_candidate(version, TARGET).assets;
    json!({"tag_name": format!("v{version}"), "draft":false, "prerelease":false,
        "assets":assets.iter().map(|a| json!({"name":a.name,"browser_download_url":a.download_url})).collect::<Vec<_>>()})
}

async fn serve(replies: Vec<Value>) -> (reqwest::RequestBuilder, tokio::task::JoinHandle<()>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/releases", listener.local_addr().unwrap());
    let server = tokio::spawn(async move {
        for (page, entries) in replies.into_iter().enumerate() {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut request = Vec::new();
            while !request.ends_with(b"\r\n\r\n") {
                request.push(socket.read_u8().await.unwrap());
                assert!(request.len() < 4096);
            }
            let expected = format!("GET /releases?per_page=10&page={} ", page + 1);
            assert!(request.starts_with(expected.as_bytes()));
            if entries.is_null() {
                std::future::pending::<()>().await;
            }
            let data = entries.to_string();
            let reply = format!(
                "HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{data}",
                data.len()
            );
            socket.write_all(reply.as_bytes()).await.unwrap();
        }
    });
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    (client.get(url), server)
}

#[rstest]
#[tokio::test]
async fn stops_on_first_complete_page_and_skips_unpublished_or_foreign_assets() {
    let mut draft = release("1.10.0");
    draft["draft"] = json!(true);
    let mut preview = release("1.9.0");
    preview["prerelease"] = json!(true);
    let mut incomplete = release("1.8.0");
    incomplete["assets"].as_array_mut().unwrap().pop();
    let mut wrong = release("1.7.0");
    wrong["assets"][0]["browser_download_url"] = json!("https://example.invalid/file");
    let mut page = vec![draft, preview, incomplete, wrong, release("1.6.0")];
    page.resize(PAGE_SIZE, release("1.5.0"));
    let (request, server) = serve(vec![json!(page)]).await;
    let releases = bounded(
        request,
        "v",
        |items| latest_release_assets(items, TARGET).is_some(),
        Duration::from_secs(5),
    )
    .await
    .unwrap();
    assert_eq!(
        latest_release_assets(&releases, TARGET).unwrap().0.version,
        "1.6.0"
    );
    server.await.unwrap();
}

#[rstest]
#[tokio::test]
async fn continues_past_an_incomplete_page() {
    let mut missing = release("1.8.0");
    missing["assets"] = json!([]);
    let (request, server) = serve(vec![
        json!(vec![missing; PAGE_SIZE]),
        json!([release("1.7.0")]),
    ])
    .await;
    let releases = bounded(
        request,
        "v",
        |items| latest_release_assets(items, TARGET).is_some(),
        Duration::from_secs(5),
    )
    .await
    .unwrap();
    assert_eq!(releases[0].version, "1.7.0");
    server.await.unwrap();
}

#[rstest]
#[tokio::test]
async fn slow_response_obeys_the_shared_discovery_budget() {
    let (request, server) = serve(vec![Value::Null]).await;
    let result = tokio::time::timeout(
        Duration::from_secs(2),
        bounded(
            request,
            "v",
            |items| latest_release_assets(items, TARGET).is_some(),
            Duration::from_millis(100),
        ),
    )
    .await
    .expect("the update check did not return");
    server.abort();
    assert!(result.is_err());
}
