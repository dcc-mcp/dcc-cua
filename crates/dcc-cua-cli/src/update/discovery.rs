//! Read only enough release metadata to select a complete runtime.
use super::{
    OWNER, RELEASE_DISCOVERY_TIMEOUT, REPOSITORY, Release, ReleaseAsset, Request, UpdateFailure,
    github_token, is_stable_release_version, latest_release_assets,
};
use serde::Deserialize;

const PAGE_SIZE: usize = 10;
const MAX_PAGE_BYTES: usize = 4 * 1024 * 1024;

#[derive(Deserialize)]
struct Entry {
    tag_name: String,
    draft: bool,
    prerelease: bool,
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    name: String,
    browser_download_url: String,
}

impl Entry {
    fn stable(self, prefix: &str) -> Option<Release> {
        let version = self.tag_name.strip_prefix(prefix)?;
        if self.draft || self.prerelease || !is_stable_release_version(version) {
            return None;
        }
        Some(Release {
            version: version.to_owned(),
            name: self.tag_name,
            assets: self
                .assets
                .into_iter()
                .map(|item| ReleaseAsset {
                    name: item.name,
                    download_url: item.browser_download_url,
                })
                .collect(),
        })
    }
}

fn network(_: reqwest::Error) -> UpdateFailure {
    UpdateFailure::new(Request::ReleaseApi, None)
}

fn invalid() -> UpdateFailure {
    UpdateFailure::invalid_response(Request::ReleaseApi)
}

pub(super) async fn fetch(target: &str) -> Result<Vec<Release>, UpdateFailure> {
    fetch_component("v", |releases| {
        latest_release_assets(releases, target).is_some()
    })
    .await
}

/// Match the component tag before parsing its version. A prefixed extension
/// tag is not a CLI version, even when both ship on the same releases page.
pub(crate) async fn fetch_component(
    prefix: &str,
    complete: impl Fn(&[Release]) -> bool,
) -> Result<Vec<Release>, UpdateFailure> {
    let endpoint = format!("https://api.github.com/repos/{OWNER}/{REPOSITORY}/releases");
    let client = reqwest::Client::builder()
        .user_agent(concat!("dcc-cua/", env!("CARGO_PKG_VERSION")))
        .redirect(reqwest::redirect::Policy::none())
        .timeout(RELEASE_DISCOVERY_TIMEOUT)
        .build()
        .map_err(network)?;
    let mut request = client.get(endpoint);
    if let Some(token) = github_token() {
        request = request.bearer_auth(token);
    }
    bounded(request, prefix, complete, RELEASE_DISCOVERY_TIMEOUT).await
}

async fn bounded(
    request: reqwest::RequestBuilder,
    prefix: &str,
    complete: impl Fn(&[Release]) -> bool,
    budget: std::time::Duration,
) -> Result<Vec<Release>, UpdateFailure> {
    tokio::time::timeout(budget, pages(request, prefix, complete))
        .await
        .map_err(|_| UpdateFailure::new(Request::ReleaseApi, None))?
}

async fn pages(
    request: reqwest::RequestBuilder,
    prefix: &str,
    complete: impl Fn(&[Release]) -> bool,
) -> Result<Vec<Release>, UpdateFailure> {
    let (client, template) = request.build_split();
    let template = template.map_err(network)?;
    // Construct every page on the original origin. Never forward credentials
    // to a redirect or to a URL supplied in a Link response header.
    for page in 1..=10 {
        let mut current = template.try_clone().ok_or_else(invalid)?;
        current
            .url_mut()
            .set_query(Some(&format!("per_page={PAGE_SIZE}&page={page}")));
        let mut response = client.execute(current).await.map_err(network)?;
        if !response.status().is_success() {
            return Err(UpdateFailure::new(
                Request::ReleaseApi,
                Some(response.status().as_u16()),
            ));
        }
        let mut bytes = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(network)? {
            if chunk.len() > MAX_PAGE_BYTES - bytes.len() {
                return Err(invalid());
            }
            bytes.extend_from_slice(&chunk);
        }
        let entries: Vec<Entry> = serde_json::from_slice(&bytes).map_err(|_| invalid())?;
        let count = entries.len();
        let releases: Vec<_> = entries
            .into_iter()
            .filter_map(|entry| entry.stable(prefix))
            .collect();
        if complete(&releases) {
            return Ok(releases);
        }
        if count < PAGE_SIZE {
            return Ok(Vec::new());
        }
    }
    Err(invalid())
}

#[cfg(test)]
mod tests;
