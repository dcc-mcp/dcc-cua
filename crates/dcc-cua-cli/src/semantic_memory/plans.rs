//! Opt-in, local L3 hints for successful checked plans. A hint contains no
//! instruction, target identity, application text or execution capability.

use std::fs::{self, File, OpenOptions};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use dcc_cua_core::{MemoryKey, ProcedureMemoryEntry, ProcedureStepTemplate, SemanticMemoryStore};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::cli_args::flag_value;

const FILE_NAME: &str = "verified-plans.json";
const PROFILE: &str = "checked-plan.v2";
const MAX_TTL: u64 = 30 * 24 * 60 * 60;
type Result<T> = std::result::Result<T, &'static str>;

#[derive(Deserialize, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Operation {
    Record,
    Reuse,
}

#[derive(Deserialize, Clone)]
#[serde(deny_unknown_fields)]
pub(crate) struct Hint {
    scope: String,
    choice: String,
    ttl_seconds: u64,
    mode: Operation,
}

fn digest(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|v| v.is_ascii_digit() || (b'a'..=b'f').contains(&v))
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn checked_file(file: &Path) -> Result<()> {
    if !file.is_absolute()
        || file.file_name().and_then(|v| v.to_str()) != Some(FILE_NAME)
        || file
            .components()
            .any(|c| matches!(c, std::path::Component::ParentDir))
    {
        return Err("invalid_plan_store_path");
    }
    for item in file.ancestors() {
        let metadata = match fs::symlink_metadata(item) {
            Ok(m) => m,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(_) => return Err("plan_store_unavailable"),
        };
        if metadata.file_type().is_symlink() || (item == file && !metadata.is_file()) {
            return Err("unsafe_plan_store");
        }
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            if metadata.file_attributes() & 0x400 != 0 {
                return Err("unsafe_plan_store");
            }
        }
        #[cfg(unix)]
        if item == file || Some(item) == file.parent() {
            use std::os::unix::fs::MetadataExt;
            // SAFETY: geteuid has no preconditions.
            if metadata.uid() != unsafe { libc::geteuid() }
                || metadata.mode() & 0o077 != 0
                || (item == file && metadata.nlink() != 1)
            {
                return Err("unsafe_plan_store");
            }
        }
    }
    Ok(())
}

pub(crate) fn path(flags: &[String]) -> Result<PathBuf> {
    let path = if let Some(file) = flag_value(flags, "--memory-file") {
        PathBuf::from(file)
    } else {
        SemanticMemoryStore::default_memory_path()
            .ok_or("unknown_memory_home")?
            .with_file_name(FILE_NAME)
    };
    checked_file(&path)?;
    Ok(path)
}

// Hold no file lock while a model is running or UI input is in progress.
fn exclusive(file: &Path) -> Result<File> {
    checked_file(file)?;
    let mut create = fs::DirBuilder::new();
    create.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        create.mode(0o700);
    }
    create
        .create(file.parent().ok_or("invalid_plan_store_path")?)
        .map_err(|_| "plan_store_unavailable")?;
    checked_file(file)?;
    let mut open = OpenOptions::new();
    open.create(true).write(true).truncate(false);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        open.mode(0o600).custom_flags(libc::O_NOFOLLOW);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        open.custom_flags(windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT);
    }
    let lock = open
        .open(file.with_extension("lock"))
        .map_err(|_| "plan_store_unavailable")?;
    lock.try_lock().map_err(|_| "plan_store_busy")?;
    Ok(lock)
}

fn load(file: &Path) -> Result<SemanticMemoryStore> {
    checked_file(file)?;
    let store = SemanticMemoryStore::load_or_default(file).map_err(|_| "plan_store_unavailable")?;
    if store.schema() != dcc_cua_core::SEMANTIC_MEMORY_SCHEMA_V1
        || !store.workspaces().is_empty()
        || !store.elements().is_empty()
        || store.procedures().iter().any(|(id, row)| {
            row.profile_id != PROFILE
                || !digest(id)
                || id != &row.procedure_id
                || row.description.is_some()
                || row.workspace_tag.is_some()
                || row.steps.len() != 1
                || row.steps[0].step_id != "selection"
                || row.steps[0].action != "prefer_recipe"
                || !row.steps[0].metadata.is_empty()
                || row.steps[0].surface_id.is_some()
                || row.steps[0].semantic_intent.is_some()
                || row.steps[0].expected_state_digest.is_some()
                || !row.steps[0]
                    .selector_signature
                    .as_deref()
                    .is_some_and(digest)
                || !row.expected_final_digest.as_deref().is_some_and(digest)
                || !(1..=MAX_TTL).contains(&row.ttl_secs)
        })
    {
        return Err("invalid_plan_store");
    }
    Ok(store)
}

fn fresh<'a>(
    store: &'a SemanticMemoryStore,
    scope: &str,
    at: u64,
) -> Option<&'a ProcedureMemoryEntry> {
    store
        .query_procedure_at(scope, at)
        .filter(|r| r.updated_at > 0 && r.updated_at <= at && r.hits > 0)
}

fn forget(store: &mut SemanticMemoryStore, id: &str) -> bool {
    store.invalidate(&MemoryKey::Procedure {
        procedure_id: id.to_owned(),
    })
}

impl Hint {
    pub(crate) fn valid(&self) -> bool {
        digest(&self.scope) && digest(&self.choice) && (1..=MAX_TTL).contains(&self.ttl_seconds)
    }

    fn matches(&self, row: &ProcedureMemoryEntry, proof: &str) -> bool {
        row.ttl_secs == self.ttl_seconds
            && row.expected_final_digest.as_deref() == Some(proof)
            && row.steps[0].selector_signature.as_deref() == Some(&self.choice)
    }

    /// The caller still needs a new Host grant and live element tokens.
    pub(crate) fn preflight(&self, file: &Path, proof: &str) -> Result<()> {
        if !self.valid() || !digest(proof) {
            return Err("invalid_plan_hint");
        }
        let store = load(file)?;
        if self.mode == Operation::Reuse
            && !fresh(&store, &self.scope, now()).is_some_and(|e| self.matches(e, proof))
        {
            return Err("plan_memory_miss");
        }
        Ok(())
    }

    pub(crate) fn finish(&self, file: &Path, proof: &str, result: &Value) -> Result<&'static str> {
        if !self.valid() || !digest(proof) {
            return Err("invalid_plan_hint");
        }
        let success = result["ok"] == true
            && result["reason"].is_null()
            && result["steps_total"] == result["actions_requested"]
            && result["cleanup_complete"] == true
            && result["steps_total"]
                .as_u64()
                .is_some_and(|n| (1..=64).contains(&n))
            && result["steps_total"] == result["steps_confirmed"]
            && result["unconfirmed_action"] == false;
        let stale = matches!(
            result["reason"].as_str(),
            Some(
                "anchor_missing"
                    | "precondition_missing"
                    | "document_changed"
                    | "control_missing"
                    | "ambiguous_control"
                    | "unavailable_control"
                    | "control_not_actionable"
            )
        );
        if !(success || (self.mode == Operation::Reuse && stale)) {
            return Ok("not_saved");
        }
        let _guard = exclusive(file)?;
        let mut store = load(file)?;
        let at = now();
        if at == 0 {
            return Err("clock_unavailable");
        }
        let status = if self.mode == Operation::Reuse {
            let mut entry = fresh(&store, &self.scope, at)
                .filter(|row| self.matches(row, proof))
                .cloned()
                .ok_or("plan_memory_changed")?;
            if success {
                // A cache hit must not silently extend the user's expiry.
                entry.hits = entry.hits.saturating_add(1);
                store
                    .upsert_procedure(entry)
                    .map_err(|_| "invalid_plan_hint")?;
                "hit"
            } else {
                forget(&mut store, &self.scope);
                "invalidated"
            }
        } else {
            let mut entry = ProcedureMemoryEntry::new(&self.scope, PROFILE, at);
            entry.expected_final_digest = Some(proof.to_owned());
            entry.ttl_secs = self.ttl_seconds;
            entry.hits = 1;
            entry.steps.push(ProcedureStepTemplate {
                step_id: "selection".into(),
                action: "prefer_recipe".into(),
                selector_signature: Some(self.choice.clone()),
                surface_id: None,
                semantic_intent: None,
                expected_state_digest: None,
                metadata: Default::default(),
            });
            store.evict_expired(at);
            store
                .upsert_procedure(entry)
                .map_err(|_| "invalid_plan_hint")?;
            "recorded"
        };
        store.save().map_err(|_| "plan_store_write_failed")?;
        Ok(status)
    }
}

pub(super) fn manage(command: &str, flags: &[String]) -> Result<Value> {
    let file = path(flags)?;
    let at = now();
    if command == "plan-list" {
        let store = load(&file)?;
        let items=store.procedures().values().map(|r|json!({
            "scope":r.procedure_id,"verified_uses":r.hits,"expires_unix_s":r.updated_at.saturating_add(r.ttl_secs),
            "usable":fresh(&store,&r.procedure_id,at).is_some()
        })).collect::<Vec<_>>();
        return Ok(json!({"authorization_granted":false,"plans":items}));
    }
    let scope = flag_value(flags, "--procedure-id")
        .filter(|id| digest(id))
        .ok_or("expected_scope_digest")?;
    if command == "plan-forget" {
        let _guard = exclusive(&file)?;
        let mut store = load(&file)?;
        let removed = forget(&mut store, &scope);
        if removed {
            store.save().map_err(|_| "plan_store_write_failed")?;
        }
        return Ok(json!({"authorization_granted":false,"forgotten":removed}));
    }
    let store = load(&file)?;
    let entry = fresh(&store, &scope, at);
    Ok(
        json!({"authorization_granted":false,"scope":scope,"found":entry.is_some(),
         "choice":entry.and_then(|e|e.steps[0].selector_signature.as_ref()),
         "verified_uses":entry.map(|e|e.hits),"expires_unix_s":entry.map(|e|e.updated_at.saturating_add(e.ttl_secs))}),
    )
}
