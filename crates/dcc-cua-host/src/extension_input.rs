use std::io::Read;
use std::path::{Component, Path};
use std::time::{Duration, Instant};

use crate::action_confirmation::{
    ActionConfirmationOutcome, ConfirmationBinding, ConfirmationWindowIdentity,
    TrustedActionConfirmationRequest,
};
use crate::task_authorization::authorize_window_confirmation;
use crate::{HostError, HostSession};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

pub(crate) const MAX_EXTENSION_UPLOAD_FILES: usize = 32;
pub(crate) const MAX_EXTENSION_UPLOAD_FILE_BYTES: u64 = 128 * 1024 * 1024;
pub(crate) const MAX_EXTENSION_UPLOAD_TOTAL_BYTES: u64 = 256 * 1024 * 1024;
const MAX_UPLOAD_PATH_CHARS: usize = 4096;
const MAX_UPLOAD_FILE_NAME_CHARS: usize = 255;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct ValidatedExtensionUploadFile {
    pub canonical_path: String,
    pub name: String,
    pub mime_type: String,
    pub size: u64,
    pub sha256: String,
}

impl ValidatedExtensionUploadFile {
    pub(super) fn descriptor_json(&self) -> Value {
        json!({
            "name": self.name,
            "mime_type": self.mime_type,
            "size": self.size,
            "sha256": self.sha256,
        })
    }

    pub(super) fn relay_json(&self) -> Value {
        json!({
            "path": self.canonical_path,
            "name": self.name,
            "mime_type": self.mime_type,
            "size": self.size,
            "sha256": self.sha256,
        })
    }
}

pub(super) struct ExtensionObservation {
    pub provider_id: String,
    pub origin: String,
    pub snapshot: Value,
    pub observed_at: Instant,
}

impl ExtensionObservation {
    pub(super) fn new(provider_id: &str, origin: &str, snapshot: Value) -> Result<Self, HostError> {
        let refs = snapshot["refs"]
            .as_array()
            .ok_or_else(|| HostError::Protocol("extension snapshot omitted refs".into()))?;
        if refs.len() > 300
            || snapshot["document"]["origin"].as_str() != Some(origin)
            || snapshot["snapshot_id"]
                .as_str()
                .is_none_or(|id| id.is_empty() || id.len() > 128)
            || snapshot["document"]["id"]
                .as_str()
                .is_none_or(|id| id.is_empty())
        {
            return Err(HostError::Protocol(
                "invalid extension snapshot identity".into(),
            ));
        }
        let mut ids = std::collections::HashSet::new();
        for node in refs {
            let id = node["ref"]
                .as_str()
                .filter(|id| !id.is_empty() && id.len() <= 128)
                .ok_or_else(|| HostError::Protocol("invalid extension ref".into()))?;
            if !ids.insert(id) {
                return Err(HostError::Protocol("duplicate extension ref".into()));
            }
        }
        Ok(Self {
            provider_id: provider_id.into(),
            origin: origin.into(),
            snapshot,
            observed_at: Instant::now(),
        })
    }

    pub(super) fn action(
        &self,
        provider: &str,
        origin: &str,
        method: &str,
        params: &Value,
    ) -> Result<Value, HostError> {
        if self.provider_id != provider
            || self.origin != origin
            || self.observed_at.elapsed() > Duration::from_secs(30)
            || params["snapshot_id"] != self.snapshot["snapshot_id"]
        {
            return Err(HostError::Protocol(
                "stale extension observation; take a fresh snapshot".into(),
            ));
        }
        if method == "navigate" {
            let object = params
                .as_object()
                .filter(|object| object.len() == 2)
                .ok_or_else(|| {
                    HostError::Protocol("navigation accepts only snapshot_id and url".into())
                })?;
            let target = object
                .get("url")
                .and_then(Value::as_str)
                .filter(|value| !value.is_empty() && value.len() <= 2048)
                .ok_or_else(|| HostError::Protocol("navigation requires a bounded URL".into()))?;
            let url = url::Url::parse(target)
                .map_err(|_| HostError::Protocol("navigation requires an absolute URL".into()))?;
            if !matches!(url.scheme(), "http" | "https")
                || !url.username().is_empty()
                || url.password().is_some()
                || url.origin().ascii_serialization() != origin
            {
                return Err(HostError::Protocol(
                    "navigation must remain in the exact allowed origin without credentials".into(),
                ));
            }
            return Ok(
                json!({"action":"browser_extension_navigate","input_kind":"browser",
                "authorization_category":"external_effect","browser_origin":origin,
                "snapshot_id":params["snapshot_id"],"provider_id":provider,
                "target_url_sha256":format!("{:x}",Sha256::digest(target.as_bytes()))}),
            );
        }
        let node = self.snapshot["refs"]
            .as_array()
            .and_then(|refs| refs.iter().find(|node| node["ref"] == params["ref"]))
            .ok_or_else(|| {
                HostError::Protocol("extension ref was not observed by this task".into())
            })?;
        if !node["actions"]
            .as_array()
            .is_some_and(|actions| actions.iter().any(|action| action == method))
            || !matches!(
                node["visibility"].as_str(),
                Some("in_viewport" | "offscreen")
            )
            || node["states"]["disabled"] != false
        {
            return Err(HostError::Protocol(
                "extension control is not actionable".into(),
            ));
        }
        if method == "type"
            && (node["states"]["sensitive"] != false
                || params["replace"] != true
                || params["text"]
                    .as_str()
                    .is_none_or(|text| text.chars().count() > 4096))
        {
            return Err(HostError::Protocol(
                "extension typing requires an explicitly non-sensitive control and bounded text"
                    .into(),
            ));
        }
        Ok(
            json!({"action":method,"input_kind":"semantic","authorization_category":if method == "click" { "external_effect" } else { "content_change" },"ref":params["ref"],"snapshot_id":params["snapshot_id"],"provider_id":provider,"browser_origin":origin,"text_sha256":params["text"].as_str().map(|text|format!("{:x}",Sha256::digest(text.as_bytes())))}),
        )
    }

    pub(super) async fn prepare_set_input_files(
        &self,
        provider: &str,
        origin: &str,
        params: &Value,
    ) -> Result<(Value, Vec<ValidatedExtensionUploadFile>), HostError> {
        if self.provider_id != provider
            || self.origin != origin
            || self.observed_at.elapsed() > Duration::from_secs(30)
            || params["snapshot_id"] != self.snapshot["snapshot_id"]
        {
            return Err(HostError::Protocol(
                "stale extension observation; take a fresh snapshot".into(),
            ));
        }
        let object = params
            .as_object()
            .filter(|object| {
                object.len() == 3
                    && object.contains_key("snapshot_id")
                    && object.contains_key("ref")
                    && object.contains_key("files")
            })
            .ok_or_else(|| {
                HostError::Protocol(
                    "extension set_input_files accepts only snapshot_id, ref, and files".into(),
                )
            })?;
        let ref_id = object
            .get("ref")
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty() && value.len() <= 128)
            .ok_or_else(|| {
                HostError::Protocol("extension set_input_files requires a bounded ref".into())
            })?;
        let node = self.snapshot["refs"]
            .as_array()
            .and_then(|refs| refs.iter().find(|node| node["ref"] == ref_id))
            .ok_or_else(|| {
                HostError::Protocol("extension ref was not observed by this task".into())
            })?;
        if !node["actions"]
            .as_array()
            .is_some_and(|actions| actions.iter().any(|action| action == "set_input_files"))
            || !matches!(
                node["visibility"].as_str(),
                Some("in_viewport" | "offscreen" | "hidden_file_input")
            )
            || node["states"]["disabled"] != false
            || node["states"]["sensitive"] == true
        {
            return Err(HostError::Protocol(
                "extension control is not an actionable file input".into(),
            ));
        }
        let raw_files = object
            .get("files")
            .and_then(Value::as_array)
            .filter(|files| !files.is_empty() && files.len() <= MAX_EXTENSION_UPLOAD_FILES)
            .ok_or_else(|| {
                HostError::Protocol(format!(
                    "extension set_input_files requires between 1 and {MAX_EXTENSION_UPLOAD_FILES} files"
                ))
            })?
            .iter()
            .map(|item| {
                item.as_str()
                    .filter(|path| !path.is_empty() && path.len() <= MAX_UPLOAD_PATH_CHARS)
                    .map(str::to_owned)
                    .ok_or_else(|| {
                        HostError::Protocol("each upload file path must be a bounded string".into())
                    })
            })
            .collect::<Result<Vec<_>, _>>()?;
        if raw_files.len() > 1 && node["states"]["multiple"] == false {
            return Err(HostError::Protocol(
                "file input does not accept multiple files".into(),
            ));
        }
        let validated =
            tokio::task::spawn_blocking(move || validate_extension_upload_files(&raw_files))
                .await
                .map_err(|_| {
                    HostError::Protocol("upload file validation worker failed".into())
                })??;
        let total_bytes: u64 = validated.iter().map(|file| file.size).sum();
        let digests: Vec<&str> = validated.iter().map(|file| file.sha256.as_str()).collect();
        let action = json!({
            "action": "browser_extension_set_input_files",
            "input_kind": "browser",
            "authorization_category": "external_effect",
            "browser_origin": origin,
            "snapshot_id": params["snapshot_id"],
            "ref": ref_id,
            "provider_id": provider,
            "file_count": validated.len(),
            "total_bytes": total_bytes,
            "files_sha256": digests,
        });
        Ok((action, validated))
    }
}

pub(super) fn validate_extension_upload_files(
    paths: &[String],
) -> Result<Vec<ValidatedExtensionUploadFile>, HostError> {
    if paths.is_empty() || paths.len() > MAX_EXTENSION_UPLOAD_FILES {
        return Err(HostError::Protocol(format!(
            "extension upload requires between 1 and {MAX_EXTENSION_UPLOAD_FILES} files"
        )));
    }
    let mut total_bytes: u64 = 0;
    let mut validated = Vec::with_capacity(paths.len());
    for raw in paths {
        if raw.is_empty() || raw.len() > MAX_UPLOAD_PATH_CHARS || raw.chars().any(char::is_control)
        {
            return Err(HostError::Protocol(
                "extension upload path is invalid".into(),
            ));
        }
        let path = Path::new(raw);
        if !path.is_absolute()
            || path
                .components()
                .any(|component| matches!(component, Component::ParentDir))
        {
            return Err(HostError::Protocol(
                "extension upload paths must be absolute without parent traversal".into(),
            ));
        }
        let metadata = std::fs::symlink_metadata(path).map_err(|_| {
            HostError::Protocol("extension upload paths must name existing regular files".into())
        })?;
        if metadata.file_type().is_symlink() || !metadata.is_file() {
            return Err(HostError::Protocol(
                "extension upload paths must name regular files directly, not links or directories"
                    .into(),
            ));
        }
        let mut file = std::fs::File::open(path).map_err(|_| {
            HostError::Protocol("extension upload file could not be opened for verification".into())
        })?;
        let opened_meta = file.metadata().map_err(|_| {
            HostError::Protocol("extension upload file metadata could not be inspected".into())
        })?;
        if !opened_meta.is_file() {
            return Err(HostError::Protocol(
                "extension upload paths must name regular files directly, not links or directories"
                    .into(),
            ));
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            if opened_meta.dev() != metadata.dev() || opened_meta.ino() != metadata.ino() {
                return Err(HostError::Protocol(
                    "extension upload file changed identity between inspection and open".into(),
                ));
            }
        }
        let size = opened_meta.len();
        if size > MAX_EXTENSION_UPLOAD_FILE_BYTES {
            return Err(HostError::Protocol(format!(
                "extension upload file exceeds {MAX_EXTENSION_UPLOAD_FILE_BYTES} bytes"
            )));
        }
        total_bytes = total_bytes.saturating_add(size);
        if total_bytes > MAX_EXTENSION_UPLOAD_TOTAL_BYTES {
            return Err(HostError::Protocol(format!(
                "extension upload total size exceeds {MAX_EXTENSION_UPLOAD_TOTAL_BYTES} bytes"
            )));
        }
        let canonical = std::fs::canonicalize(path).map_err(|_| {
            HostError::Protocol("extension upload path could not be canonicalized".into())
        })?;
        let name = canonical
            .file_name()
            .and_then(|value| value.to_str())
            .filter(|value| {
                !value.is_empty()
                    && value.len() <= MAX_UPLOAD_FILE_NAME_CHARS
                    && *value != "."
                    && *value != ".."
                    && !value.contains('/')
                    && !value.contains('\\')
                    && !value.chars().any(char::is_control)
            })
            .ok_or_else(|| {
                HostError::Protocol(
                    "extension upload file name is not a safe UTF-8 basename".into(),
                )
            })?
            .to_owned();
        let mut hasher = Sha256::new();
        let mut buffer = [0_u8; 64 * 1024];
        let mut read_total: u64 = 0;
        loop {
            let count = file.read(&mut buffer).map_err(|_| {
                HostError::Protocol("extension upload file could not be read".into())
            })?;
            if count == 0 {
                break;
            }
            read_total = read_total.saturating_add(count as u64);
            if read_total > MAX_EXTENSION_UPLOAD_FILE_BYTES {
                return Err(HostError::Protocol(
                    "extension upload file grew beyond the bounded size limit".into(),
                ));
            }
            hasher.update(&buffer[..count]);
        }
        if read_total != size {
            return Err(HostError::Protocol(
                "extension upload file changed size during verification".into(),
            ));
        }
        let sha256 = format!("{:x}", hasher.finalize());
        let mime_type = guess_upload_mime_type(&name).to_owned();
        validated.push(ValidatedExtensionUploadFile {
            canonical_path: canonical.to_string_lossy().into_owned(),
            name,
            mime_type,
            size,
            sha256,
        });
    }
    Ok(validated)
}

fn guess_upload_mime_type(file_name: &str) -> &'static str {
    let ext = Path::new(file_name)
        .extension()
        .and_then(|value| value.to_str())
        .map(|value| value.to_ascii_lowercase());
    match ext.as_deref() {
        Some("mp4" | "m4v") => "video/mp4",
        Some("mov") => "video/quicktime",
        Some("webm") => "video/webm",
        Some("mkv") => "video/x-matroska",
        Some("avi") => "video/x-msvideo",
        Some("png") => "image/png",
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("gif") => "image/gif",
        Some("webp") => "image/webp",
        Some("svg") => "image/svg+xml",
        Some("avif") => "image/avif",
        Some("bmp") => "image/bmp",
        Some("tif" | "tiff") => "image/tiff",
        Some("wav") => "audio/wav",
        Some("mp3") => "audio/mpeg",
        Some("flac") => "audio/flac",
        Some("ogg") => "audio/ogg",
        Some("m4a") => "audio/mp4",
        Some("pdf") => "application/pdf",
        Some("json") => "application/json",
        Some("txt" | "md" | "log") => "text/plain",
        Some("csv") => "text/csv",
        Some("html" | "htm") => "text/html",
        Some("xml") => "application/xml",
        Some("zip") => "application/zip",
        Some("glb") => "model/gltf-binary",
        Some("gltf") => "model/gltf+json",
        Some("obj") => "model/obj",
        Some("usdz") => "model/vnd.usdz+zip",
        _ => "application/octet-stream",
    }
}

pub(super) async fn authorize(
    host: &HostSession,
    services: &crate::HostSecurityServices,
    session_id: &str,
    action: Value,
    snapshot_id: &str,
) -> Result<(), HostError> {
    let confirmation = TrustedActionConfirmationRequest::for_bound_window_action_value(
        ConfirmationBinding::window(
            session_id,
            &host.task_grant_id,
            &host.capability,
            ConfirmationWindowIdentity {
                process_id: host.target_process_id,
                window_handle: host.target_window_handle,
            },
            snapshot_id,
            None,
        ),
        "browser_extension_input",
        action,
    )?;
    let outcome = authorize_window_confirmation(services, host, confirmation).await;
    if outcome == ActionConfirmationOutcome::Allowed {
        return Ok(());
    }
    let refusal = crate::request_contract::action_confirmation_refusal(outcome).0;
    Err(HostError::Protocol(
        refusal["error"]
            .as_str()
            .unwrap_or("task_authorization_required")
            .into(),
    ))
}
