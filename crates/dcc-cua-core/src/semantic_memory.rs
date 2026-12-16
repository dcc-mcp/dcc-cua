//! Local, privacy-safe CUA Semantic Memory Store (`dcc-cua.semantic_memory.v1`).
//!
//! Provides a three-tier hint cache stored under `$DCC_CUA_HOME/memory/semantic_memory.json`
//! (default `~/.dcc-cua/memory/semantic_memory.json`) with cheap-verify confidence scoring,
//! miss decay, TTL expiration, bounded capacity, atomic persistence, and strict privacy
//! redaction/rejection guards.
//!
//! Security invariant: memory entries are **hints only** and never grant target authorization.

use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use thiserror::Error;
use uuid::Uuid;

pub const SEMANTIC_MEMORY_SCHEMA_V1: &str = "dcc-cua.semantic_memory.v1";

pub const DEFAULT_MAX_WORKSPACE_ENTRIES: usize = 256;
pub const DEFAULT_MAX_ELEMENT_ENTRIES: usize = 1024;
pub const DEFAULT_MAX_PROCEDURE_ENTRIES: usize = 256;
pub const DEFAULT_MAX_FILE_BYTES: usize = 2 * 1024 * 1024;

pub const DEFAULT_WORKSPACE_TTL_SECS: u64 = 7 * 24 * 3600;
pub const DEFAULT_ELEMENT_TTL_SECS: u64 = 14 * 24 * 3600;
pub const DEFAULT_PROCEDURE_TTL_SECS: u64 = 30 * 24 * 3600;
pub const DEFAULT_MAX_CONSECUTIVE_MISSES: u32 = 3;
pub const DEFAULT_MIN_CONFIDENCE_THRESHOLD: f64 = 0.2;

const MAX_FIELD_CHARS: usize = 512;
const MAX_OPAQUE_BLOB_CHARS: usize = 128;

const SENSITIVE_KEY_SUBSTRINGS: &[&str] = &[
    "password",
    "passwd",
    "secret",
    "token",
    "api_key",
    "apikey",
    "private_key",
    "credential",
    "authorization",
    "cookie",
    "session_id",
    "jwt",
    "clipboard",
    "screenshot",
    "image_base64",
    "raw_text",
    "typed_text",
    "text_value",
];

const SENSITIVE_VALUE_PREFIXES: &[&str] = &[
    "data:image/",
    "ivborw0kggo", // PNG base64 header
    "/9j/4aaq",    // JPEG base64 header
    "-----begin ",
    "bearer ",
    "basic ",
    "sk-",
    "ghp_",
    "gho_",
    "github_pat_",
    "xoxb-",
    "xoxp-",
    "aiza",
    "akia",
];

/// Errors returned by [`SemanticMemoryStore`] operations.
#[derive(Debug, Error)]
pub enum SemanticMemoryError {
    #[error("semantic memory privacy violation in `{field}`: {reason}")]
    PrivacyViolation { field: String, reason: String },

    #[error("semantic memory invalid field `{field}`: {reason}")]
    InvalidEntry { field: String, reason: String },

    #[error(
        "semantic memory file exceeds maximum allowed size ({actual_bytes} > {max_bytes} bytes)"
    )]
    FileTooLarge {
        actual_bytes: usize,
        max_bytes: usize,
    },

    #[error("semantic memory I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("semantic memory JSON error: {0}")]
    Json(#[from] serde_json::Error),
}

/// Bounds and decay configuration for [`SemanticMemoryStore`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SemanticMemoryLimits {
    pub max_workspace_entries: usize,
    pub max_element_entries: usize,
    pub max_procedure_entries: usize,
    pub max_file_bytes: usize,
    pub max_consecutive_misses: u32,
    pub min_confidence_threshold: f64,
}

impl Default for SemanticMemoryLimits {
    fn default() -> Self {
        Self {
            max_workspace_entries: DEFAULT_MAX_WORKSPACE_ENTRIES,
            max_element_entries: DEFAULT_MAX_ELEMENT_ENTRIES,
            max_procedure_entries: DEFAULT_MAX_PROCEDURE_ENTRIES,
            max_file_bytes: DEFAULT_MAX_FILE_BYTES,
            max_consecutive_misses: DEFAULT_MAX_CONSECUTIVE_MISSES,
            min_confidence_threshold: DEFAULT_MIN_CONFIDENCE_THRESHOLD,
        }
    }
}

/// Non-secret target metadata hint stored in L1 [`WorkspaceMemoryEntry`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceTargetHint {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window_title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window_class: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pid: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window_id: Option<String>,
}

/// L1 Workspace/Target Index entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceMemoryEntry {
    pub workspace_tag: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app_profile: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window_title_pattern: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tab_group: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url_origin: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_target_hint: Option<WorkspaceTargetHint>,
    pub updated_at: u64,
    #[serde(default)]
    pub hits: u32,
    #[serde(default)]
    pub misses: u32,
    #[serde(default)]
    pub consecutive_misses: u32,
    #[serde(default = "default_workspace_ttl_secs")]
    pub ttl_secs: u64,
}

fn default_workspace_ttl_secs() -> u64 {
    DEFAULT_WORKSPACE_TTL_SECS
}

impl WorkspaceMemoryEntry {
    #[must_use]
    pub fn new(workspace_tag: impl Into<String>, now_unix: u64) -> Self {
        Self {
            workspace_tag: workspace_tag.into(),
            app_profile: None,
            window_title_pattern: None,
            tab_group: None,
            url_origin: None,
            last_target_hint: None,
            updated_at: now_unix,
            hits: 0,
            misses: 0,
            consecutive_misses: 0,
            ttl_secs: DEFAULT_WORKSPACE_TTL_SECS,
        }
    }

    #[must_use]
    pub fn is_expired(&self, now_unix: u64) -> bool {
        is_entry_expired(self.updated_at, self.ttl_secs, now_unix)
    }

    #[must_use]
    pub fn confidence(&self) -> f64 {
        compute_confidence(self.hits, self.misses, self.consecutive_misses)
    }
}

/// Candidate window/target passed to [`SemanticMemoryStore::rank_candidates`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceCandidate {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app_profile: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window_title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tab_group: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url_origin: Option<String>,
}

/// Hint-only ranked candidate output. `authorization_granted` is always `false`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RankedWorkspaceCandidate {
    pub index: usize,
    pub candidate: WorkspaceCandidate,
    pub score: f64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub matched_signals: Vec<String>,
    /// Always `false` — semantic memory provides ordering hints only and never grants authorization.
    pub authorization_granted: bool,
}

/// Known target UI/platform quirks remembered in L2.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KnownTargetQuirk {
    QmlSetValueNoop,
    NoInvokePattern,
    SubtreeBoundsMismatch,
    OpensExternalWindow,
    Custom(String),
}

/// Normalized `[0.0, 1.0]` element bounds relative to the target window.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct RelativeBoundsRatio {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl RelativeBoundsRatio {
    #[must_use]
    pub fn is_valid(&self) -> bool {
        self.x.is_finite()
            && self.y.is_finite()
            && self.width.is_finite()
            && self.height.is_finite()
            && (0.0..=1.0).contains(&self.x)
            && (0.0..=1.0).contains(&self.y)
            && (0.0..=1.0).contains(&self.width)
            && (0.0..=1.0).contains(&self.height)
    }
}

/// L2 Element & Quirk Cache entry keyed by `(profile_id, surface_id, semantic_intent)`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ElementQuirkMemoryEntry {
    pub profile_id: String,
    pub surface_id: String,
    pub semantic_intent: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preferred_route: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selector_signature: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relative_bounds_ratio: Option<RelativeBoundsRatio>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub known_quirks: Vec<KnownTargetQuirk>,
    pub updated_at: u64,
    #[serde(default)]
    pub hits: u32,
    #[serde(default)]
    pub misses: u32,
    #[serde(default)]
    pub consecutive_misses: u32,
    #[serde(default = "default_element_ttl_secs")]
    pub ttl_secs: u64,
}

fn default_element_ttl_secs() -> u64 {
    DEFAULT_ELEMENT_TTL_SECS
}

impl ElementQuirkMemoryEntry {
    #[must_use]
    pub fn new(
        profile_id: impl Into<String>,
        surface_id: impl Into<String>,
        semantic_intent: impl Into<String>,
        now_unix: u64,
    ) -> Self {
        Self {
            profile_id: profile_id.into(),
            surface_id: surface_id.into(),
            semantic_intent: semantic_intent.into(),
            preferred_route: None,
            selector_signature: None,
            relative_bounds_ratio: None,
            known_quirks: Vec::new(),
            updated_at: now_unix,
            hits: 0,
            misses: 0,
            consecutive_misses: 0,
            ttl_secs: DEFAULT_ELEMENT_TTL_SECS,
        }
    }

    #[must_use]
    pub fn composite_key(&self) -> String {
        element_composite_key(&self.profile_id, &self.surface_id, &self.semantic_intent)
    }

    #[must_use]
    pub fn is_expired(&self, now_unix: u64) -> bool {
        is_entry_expired(self.updated_at, self.ttl_secs, now_unix)
    }

    #[must_use]
    pub fn confidence(&self) -> f64 {
        compute_confidence(self.hits, self.misses, self.consecutive_misses)
    }
}

/// Reusable non-secret step template for L3 [`ProcedureMemoryEntry`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProcedureStepTemplate {
    pub step_id: String,
    pub action: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub surface_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub semantic_intent: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selector_signature: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_state_digest: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub metadata: BTreeMap<String, String>,
}

/// L3 Verified Procedure Snippet entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProcedureMemoryEntry {
    pub procedure_id: String,
    pub profile_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace_tag: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default)]
    pub steps: Vec<ProcedureStepTemplate>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_final_digest: Option<String>,
    pub updated_at: u64,
    #[serde(default)]
    pub hits: u32,
    #[serde(default)]
    pub misses: u32,
    #[serde(default)]
    pub consecutive_misses: u32,
    #[serde(default = "default_procedure_ttl_secs")]
    pub ttl_secs: u64,
}

fn default_procedure_ttl_secs() -> u64 {
    DEFAULT_PROCEDURE_TTL_SECS
}

impl ProcedureMemoryEntry {
    #[must_use]
    pub fn new(
        procedure_id: impl Into<String>,
        profile_id: impl Into<String>,
        now_unix: u64,
    ) -> Self {
        Self {
            procedure_id: procedure_id.into(),
            profile_id: profile_id.into(),
            workspace_tag: None,
            description: None,
            steps: Vec::new(),
            expected_final_digest: None,
            updated_at: now_unix,
            hits: 0,
            misses: 0,
            consecutive_misses: 0,
            ttl_secs: DEFAULT_PROCEDURE_TTL_SECS,
        }
    }

    #[must_use]
    pub fn is_expired(&self, now_unix: u64) -> bool {
        is_entry_expired(self.updated_at, self.ttl_secs, now_unix)
    }

    #[must_use]
    pub fn confidence(&self) -> f64 {
        compute_confidence(self.hits, self.misses, self.consecutive_misses)
    }
}

/// Unified key for verify outcome updates and explicit invalidation across L1/L2/L3.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "tier", rename_all = "snake_case")]
pub enum MemoryKey {
    Workspace {
        workspace_tag: String,
    },
    Element {
        profile_id: String,
        surface_id: String,
        semantic_intent: String,
    },
    Procedure {
        procedure_id: String,
    },
}

/// Result of recording a cheap-verify hit or miss.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "effect", rename_all = "snake_case")]
pub enum VerifyOutcomeEffect {
    Boosted {
        confidence: f64,
        hits: u32,
        misses: u32,
    },
    Decayed {
        confidence: f64,
        hits: u32,
        misses: u32,
        consecutive_misses: u32,
    },
    Evicted {
        reason: String,
    },
    NotFound,
}

/// Report of expired entries removed by [`SemanticMemoryStore::evict_expired`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct EvictionReport {
    pub workspaces_evicted: usize,
    pub elements_evicted: usize,
    pub procedures_evicted: usize,
}

impl EvictionReport {
    #[must_use]
    pub fn total(&self) -> usize {
        self.workspaces_evicted + self.elements_evicted + self.procedures_evicted
    }
}

/// Summary snapshot of store metadata and tier counts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SemanticMemorySummary {
    pub schema: String,
    pub path: PathBuf,
    pub workspace_count: usize,
    pub element_count: usize,
    pub procedure_count: usize,
}

/// On-disk JSON envelope for [`SemanticMemoryStore`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct SemanticMemoryDocument {
    #[serde(default = "default_schema")]
    schema: String,
    #[serde(default)]
    workspaces: BTreeMap<String, WorkspaceMemoryEntry>,
    #[serde(default)]
    elements: BTreeMap<String, ElementQuirkMemoryEntry>,
    #[serde(default)]
    procedures: BTreeMap<String, ProcedureMemoryEntry>,
}

fn default_schema() -> String {
    SEMANTIC_MEMORY_SCHEMA_V1.to_owned()
}

impl Default for SemanticMemoryDocument {
    fn default() -> Self {
        Self {
            schema: SEMANTIC_MEMORY_SCHEMA_V1.to_owned(),
            workspaces: BTreeMap::new(),
            elements: BTreeMap::new(),
            procedures: BTreeMap::new(),
        }
    }
}

/// Local, privacy-safe three-tier semantic memory store with cheap-verify self-healing.
#[derive(Debug, Clone)]
pub struct SemanticMemoryStore {
    path: PathBuf,
    limits: SemanticMemoryLimits,
    document: SemanticMemoryDocument,
}

impl SemanticMemoryStore {
    /// Resolve default memory path (`$DCC_CUA_HOME/memory/semantic_memory.json` or
    /// `~/.dcc-cua/memory/semantic_memory.json`), matching `UserPolicyConfig::default_policy_path`.
    #[must_use]
    pub fn default_memory_path() -> Option<PathBuf> {
        let dcc_cua_home = std::env::var("DCC_CUA_HOME").ok();
        let userprofile = std::env::var("USERPROFILE").ok();
        let home = std::env::var("HOME").ok();
        Self::resolve_default_memory_path(
            dcc_cua_home.as_deref(),
            userprofile.as_deref(),
            home.as_deref(),
        )
    }

    /// Resolve the default memory path from explicit environment values.
    #[must_use]
    pub fn resolve_default_memory_path(
        dcc_cua_home: Option<&str>,
        userprofile: Option<&str>,
        home: Option<&str>,
    ) -> Option<PathBuf> {
        if let Some(dir) = dcc_cua_home.filter(|v| !v.trim().is_empty()) {
            return Some(
                PathBuf::from(dir)
                    .join("memory")
                    .join("semantic_memory.json"),
            );
        }
        #[cfg(windows)]
        let user_home = userprofile
            .filter(|v| !v.trim().is_empty())
            .or_else(|| home.filter(|v| !v.trim().is_empty()))?;
        #[cfg(not(windows))]
        let user_home = home
            .filter(|v| !v.trim().is_empty())
            .or_else(|| userprofile.filter(|v| !v.trim().is_empty()))?;
        Some(
            PathBuf::from(user_home)
                .join(".dcc-cua")
                .join("memory")
                .join("semantic_memory.json"),
        )
    }

    /// Create an empty store bound to `path`.
    #[must_use]
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self {
            path: path.into(),
            limits: SemanticMemoryLimits::default(),
            document: SemanticMemoryDocument::default(),
        }
    }

    /// Override capacity/decay limits (useful for tests or constrained environments).
    #[must_use]
    pub fn with_limits(mut self, limits: SemanticMemoryLimits) -> Self {
        self.limits = limits;
        self
    }

    /// Load an existing semantic memory file or return an empty default store if absent.
    pub fn load_or_default(path: impl Into<PathBuf>) -> Result<Self, SemanticMemoryError> {
        Self::load_or_default_with_limits(path, SemanticMemoryLimits::default())
    }

    /// Load with explicit limits.
    pub fn load_or_default_with_limits(
        path: impl Into<PathBuf>,
        limits: SemanticMemoryLimits,
    ) -> Result<Self, SemanticMemoryError> {
        let path = path.into();
        match fs::metadata(&path) {
            Ok(meta) => {
                let actual_bytes = meta.len() as usize;
                if actual_bytes > limits.max_file_bytes {
                    return Err(SemanticMemoryError::FileTooLarge {
                        actual_bytes,
                        max_bytes: limits.max_file_bytes,
                    });
                }
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                return Ok(Self {
                    path,
                    limits,
                    document: SemanticMemoryDocument::default(),
                });
            }
            Err(err) => return Err(SemanticMemoryError::Io(err)),
        }

        let raw = fs::read_to_string(&path)?;
        let document: SemanticMemoryDocument = serde_json::from_str(&raw)?;
        let store = Self {
            path,
            limits,
            document,
        };
        store.validate_document()?;
        Ok(store)
    }

    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    #[must_use]
    pub fn limits(&self) -> &SemanticMemoryLimits {
        &self.limits
    }

    #[must_use]
    pub fn schema(&self) -> &str {
        &self.document.schema
    }

    #[must_use]
    pub fn summary(&self) -> SemanticMemorySummary {
        SemanticMemorySummary {
            schema: self.document.schema.clone(),
            path: self.path.clone(),
            workspace_count: self.document.workspaces.len(),
            element_count: self.document.elements.len(),
            procedure_count: self.document.procedures.len(),
        }
    }

    #[must_use]
    pub fn workspaces(&self) -> &BTreeMap<String, WorkspaceMemoryEntry> {
        &self.document.workspaces
    }

    #[must_use]
    pub fn elements(&self) -> &BTreeMap<String, ElementQuirkMemoryEntry> {
        &self.document.elements
    }

    #[must_use]
    pub fn procedures(&self) -> &BTreeMap<String, ProcedureMemoryEntry> {
        &self.document.procedures
    }

    /// Persist the store atomically after enforcing privacy guards and size bounds.
    pub fn save(&self) -> Result<(), SemanticMemoryError> {
        self.validate_document()?;
        let payload = serde_json::to_vec_pretty(&self.document)?;
        if payload.len() > self.limits.max_file_bytes {
            return Err(SemanticMemoryError::FileTooLarge {
                actual_bytes: payload.len(),
                max_bytes: self.limits.max_file_bytes,
            });
        }
        atomic_write_bytes(&self.path, &payload)?;
        Ok(())
    }

    /// Insert or update an L1 workspace entry after validating privacy rules and enforcing bounds.
    pub fn upsert_workspace(
        &mut self,
        entry: WorkspaceMemoryEntry,
    ) -> Result<(), SemanticMemoryError> {
        validate_workspace_entry(&entry)?;
        self.document
            .workspaces
            .insert(entry.workspace_tag.clone(), entry);
        self.enforce_workspace_bound();
        Ok(())
    }

    /// Query a non-expired L1 workspace entry using current wall-clock time.
    #[must_use]
    pub fn query_workspace(&self, tag: &str) -> Option<&WorkspaceMemoryEntry> {
        self.query_workspace_at(tag, current_unix_secs())
    }

    /// Query a non-expired L1 workspace entry at an explicit Unix timestamp.
    #[must_use]
    pub fn query_workspace_at(&self, tag: &str, now_unix: u64) -> Option<&WorkspaceMemoryEntry> {
        self.document
            .workspaces
            .get(tag)
            .filter(|entry| !entry.is_expired(now_unix))
    }

    /// Rank candidate targets for `tag` as **hints only** (never grants authorization).
    #[must_use]
    pub fn rank_candidates(
        &self,
        tag: &str,
        candidates: &[WorkspaceCandidate],
    ) -> Vec<RankedWorkspaceCandidate> {
        self.rank_candidates_at(tag, candidates, current_unix_secs())
    }

    /// Deterministic variant of [`Self::rank_candidates`] at an explicit Unix timestamp.
    #[must_use]
    pub fn rank_candidates_at(
        &self,
        tag: &str,
        candidates: &[WorkspaceCandidate],
        now_unix: u64,
    ) -> Vec<RankedWorkspaceCandidate> {
        let Some(memory) = self.query_workspace_at(tag, now_unix) else {
            return candidates
                .iter()
                .enumerate()
                .map(|(index, candidate)| RankedWorkspaceCandidate {
                    index,
                    candidate: candidate.clone(),
                    score: 0.0,
                    matched_signals: Vec::new(),
                    authorization_granted: false,
                })
                .collect();
        };

        let confidence = memory.confidence();
        let mut ranked: Vec<RankedWorkspaceCandidate> = candidates
            .iter()
            .enumerate()
            .map(|(index, candidate)| {
                let (raw_score, matched_signals) =
                    score_candidate_against_workspace(memory, candidate);
                RankedWorkspaceCandidate {
                    index,
                    candidate: candidate.clone(),
                    score: raw_score * confidence,
                    matched_signals,
                    authorization_granted: false,
                }
            })
            .collect();

        ranked.sort_by(|left, right| {
            right
                .score
                .total_cmp(&left.score)
                .then_with(|| left.index.cmp(&right.index))
        });
        ranked
    }

    /// Cheap-verify a remembered workspace target against live window candidates.
    ///
    /// Uses only the hint signals already stored in L1 (no full-tree observation and
    /// no authorization grant). A hit or miss is recorded through
    /// [`Self::record_verify_outcome`], so confidence decays and stale entries are
    /// evicted automatically. The returned verdict tells the caller whether a
    /// full observation and permission check is still required (`Mismatched`,
    /// `NoEntry`, or `Expired`).
    pub fn cheap_verify_workspace(
        &mut self,
        tag: &str,
        candidates: &[WorkspaceCandidate],
    ) -> CheapVerifyVerdict {
        self.cheap_verify_workspace_at(tag, candidates, current_unix_secs())
    }

    /// Deterministic variant of [`Self::cheap_verify_workspace`] at `now_unix`.
    pub fn cheap_verify_workspace_at(
        &mut self,
        tag: &str,
        candidates: &[WorkspaceCandidate],
        now_unix: u64,
    ) -> CheapVerifyVerdict {
        let Some(memory) = self.query_workspace_at(tag, now_unix) else {
            if self.document.workspaces.contains_key(tag) {
                // Present but expired: evict it so repeated calls stay bounded.
                self.document.workspaces.remove(tag);
                return CheapVerifyVerdict::Expired;
            }
            return CheapVerifyVerdict::NoEntry;
        };

        let matched = candidates
            .iter()
            .enumerate()
            .find(|(_, candidate)| {
                let (score, _) = score_candidate_against_workspace(memory, candidate);
                score > 0.0
            })
            .map(|(index, _)| index);

        let key = MemoryKey::Workspace {
            workspace_tag: tag.to_owned(),
        };
        let effect = self.record_verify_outcome_at(&key, matched.is_some(), now_unix);
        if matches!(effect, VerifyOutcomeEffect::Evicted { .. }) {
            return CheapVerifyVerdict::Mismatched;
        }
        matched.map_or(CheapVerifyVerdict::Mismatched, |index| {
            CheapVerifyVerdict::Matched {
                matched_candidate_index: index,
            }
        })
    }

    /// Insert or update an L2 element/quirk entry after validating privacy rules and bounds.
    pub fn upsert_element_hint(
        &mut self,
        entry: ElementQuirkMemoryEntry,
    ) -> Result<(), SemanticMemoryError> {
        validate_element_entry(&entry)?;
        let key = entry.composite_key();
        self.document.elements.insert(key, entry);
        self.enforce_element_bound();
        Ok(())
    }

    /// Query a non-expired L2 element hint using current wall-clock time.
    #[must_use]
    pub fn query_element_hint(
        &self,
        profile_id: &str,
        surface_id: &str,
        intent: &str,
    ) -> Option<&ElementQuirkMemoryEntry> {
        self.query_element_hint_at(profile_id, surface_id, intent, current_unix_secs())
    }

    /// Deterministic variant of [`Self::query_element_hint`] at an explicit Unix timestamp.
    #[must_use]
    pub fn query_element_hint_at(
        &self,
        profile_id: &str,
        surface_id: &str,
        intent: &str,
        now_unix: u64,
    ) -> Option<&ElementQuirkMemoryEntry> {
        let key = element_composite_key(profile_id, surface_id, intent);
        self.document
            .elements
            .get(&key)
            .filter(|entry| !entry.is_expired(now_unix))
    }

    /// Insert or update an L3 procedure snippet after validating privacy rules and bounds.
    pub fn upsert_procedure(
        &mut self,
        entry: ProcedureMemoryEntry,
    ) -> Result<(), SemanticMemoryError> {
        validate_procedure_entry(&entry)?;
        self.document
            .procedures
            .insert(entry.procedure_id.clone(), entry);
        self.enforce_procedure_bound();
        Ok(())
    }

    /// Query a non-expired L3 procedure snippet by ID.
    #[must_use]
    pub fn query_procedure(&self, procedure_id: &str) -> Option<&ProcedureMemoryEntry> {
        self.query_procedure_at(procedure_id, current_unix_secs())
    }

    /// Deterministic variant of [`Self::query_procedure`].
    #[must_use]
    pub fn query_procedure_at(
        &self,
        procedure_id: &str,
        now_unix: u64,
    ) -> Option<&ProcedureMemoryEntry> {
        self.document
            .procedures
            .get(procedure_id)
            .filter(|entry| !entry.is_expired(now_unix))
    }

    /// List non-expired L3 procedures associated with a `workspace_tag`, ordered by confidence desc.
    #[must_use]
    pub fn query_procedures_for_workspace(
        &self,
        workspace_tag: &str,
    ) -> Vec<&ProcedureMemoryEntry> {
        self.query_procedures_for_workspace_at(workspace_tag, current_unix_secs())
    }

    /// Deterministic variant of [`Self::query_procedures_for_workspace`].
    #[must_use]
    pub fn query_procedures_for_workspace_at(
        &self,
        workspace_tag: &str,
        now_unix: u64,
    ) -> Vec<&ProcedureMemoryEntry> {
        let mut matches: Vec<&ProcedureMemoryEntry> = self
            .document
            .procedures
            .values()
            .filter(|entry| {
                !entry.is_expired(now_unix) && entry.workspace_tag.as_deref() == Some(workspace_tag)
            })
            .collect();
        matches.sort_by(|left, right| {
            right
                .confidence()
                .total_cmp(&left.confidence())
                .then_with(|| left.procedure_id.cmp(&right.procedure_id))
        });
        matches
    }

    /// Record a cheap-verify outcome: boosts confidence on hit, decays/evicts on repeated misses or expiry.
    pub fn record_verify_outcome(&mut self, key: &MemoryKey, matched: bool) -> VerifyOutcomeEffect {
        self.record_verify_outcome_at(key, matched, current_unix_secs())
    }

    /// Deterministic variant of [`Self::record_verify_outcome`] at an explicit Unix timestamp.
    pub fn record_verify_outcome_at(
        &mut self,
        key: &MemoryKey,
        matched: bool,
        now_unix: u64,
    ) -> VerifyOutcomeEffect {
        let max_misses = self.limits.max_consecutive_misses;
        let min_conf = self.limits.min_confidence_threshold;

        match key {
            MemoryKey::Workspace { workspace_tag } => {
                let Some(entry) = self.document.workspaces.get_mut(workspace_tag) else {
                    return VerifyOutcomeEffect::NotFound;
                };
                if entry.is_expired(now_unix) {
                    self.document.workspaces.remove(workspace_tag);
                    return VerifyOutcomeEffect::Evicted {
                        reason: "ttl_expired".to_owned(),
                    };
                }
                let effect = apply_verify_outcome(
                    &mut entry.hits,
                    &mut entry.misses,
                    &mut entry.consecutive_misses,
                    &mut entry.updated_at,
                    matched,
                    now_unix,
                    max_misses,
                    min_conf,
                );
                if matches!(effect, VerifyOutcomeEffect::Evicted { .. }) {
                    self.document.workspaces.remove(workspace_tag);
                }
                effect
            }
            MemoryKey::Element {
                profile_id,
                surface_id,
                semantic_intent,
            } => {
                let composite = element_composite_key(profile_id, surface_id, semantic_intent);
                let Some(entry) = self.document.elements.get_mut(&composite) else {
                    return VerifyOutcomeEffect::NotFound;
                };
                if entry.is_expired(now_unix) {
                    self.document.elements.remove(&composite);
                    return VerifyOutcomeEffect::Evicted {
                        reason: "ttl_expired".to_owned(),
                    };
                }
                let effect = apply_verify_outcome(
                    &mut entry.hits,
                    &mut entry.misses,
                    &mut entry.consecutive_misses,
                    &mut entry.updated_at,
                    matched,
                    now_unix,
                    max_misses,
                    min_conf,
                );
                if matches!(effect, VerifyOutcomeEffect::Evicted { .. }) {
                    self.document.elements.remove(&composite);
                }
                effect
            }
            MemoryKey::Procedure { procedure_id } => {
                let Some(entry) = self.document.procedures.get_mut(procedure_id) else {
                    return VerifyOutcomeEffect::NotFound;
                };
                if entry.is_expired(now_unix) {
                    self.document.procedures.remove(procedure_id);
                    return VerifyOutcomeEffect::Evicted {
                        reason: "ttl_expired".to_owned(),
                    };
                }
                let effect = apply_verify_outcome(
                    &mut entry.hits,
                    &mut entry.misses,
                    &mut entry.consecutive_misses,
                    &mut entry.updated_at,
                    matched,
                    now_unix,
                    max_misses,
                    min_conf,
                );
                if matches!(effect, VerifyOutcomeEffect::Evicted { .. }) {
                    self.document.procedures.remove(procedure_id);
                }
                effect
            }
        }
    }

    /// Explicitly invalidate and remove one entry across L1/L2/L3.
    pub fn invalidate(&mut self, key: &MemoryKey) -> bool {
        match key {
            MemoryKey::Workspace { workspace_tag } => {
                self.document.workspaces.remove(workspace_tag).is_some()
            }
            MemoryKey::Element {
                profile_id,
                surface_id,
                semantic_intent,
            } => self
                .document
                .elements
                .remove(&element_composite_key(
                    profile_id,
                    surface_id,
                    semantic_intent,
                ))
                .is_some(),
            MemoryKey::Procedure { procedure_id } => {
                self.document.procedures.remove(procedure_id).is_some()
            }
        }
    }

    /// Evict all expired entries across L1/L2/L3 at `now_unix`.
    pub fn evict_expired(&mut self, now_unix: u64) -> EvictionReport {
        let ws_before = self.document.workspaces.len();
        self.document
            .workspaces
            .retain(|_, entry| !entry.is_expired(now_unix));
        let el_before = self.document.elements.len();
        self.document
            .elements
            .retain(|_, entry| !entry.is_expired(now_unix));
        let proc_before = self.document.procedures.len();
        self.document
            .procedures
            .retain(|_, entry| !entry.is_expired(now_unix));
        EvictionReport {
            workspaces_evicted: ws_before - self.document.workspaces.len(),
            elements_evicted: el_before - self.document.elements.len(),
            procedures_evicted: proc_before - self.document.procedures.len(),
        }
    }

    /// Clear all entries across all tiers.
    pub fn clear(&mut self) {
        self.document.workspaces.clear();
        self.document.elements.clear();
        self.document.procedures.clear();
    }

    /// Clear a single workspace tag and any L3 procedures bound to it.
    pub fn clear_workspace(&mut self, tag: &str) -> bool {
        let removed_ws = self.document.workspaces.remove(tag).is_some();
        let before_procs = self.document.procedures.len();
        self.document
            .procedures
            .retain(|_, entry| entry.workspace_tag.as_deref() != Some(tag));
        removed_ws || self.document.procedures.len() < before_procs
    }

    fn validate_document(&self) -> Result<(), SemanticMemoryError> {
        // Map keys are persisted fields too: validate them explicitly so sensitive
        // text cannot survive in a key and be re-serialized by `save()` or shown
        // verbatim by `memory list`.
        for (key, entry) in &self.document.workspaces {
            validate_map_key("workspaces.key", key)?;
            validate_workspace_entry(entry)?;
        }
        for (key, entry) in &self.document.elements {
            validate_map_key("elements.key", key)?;
            validate_element_entry(entry)?;
        }
        for (key, entry) in &self.document.procedures {
            validate_map_key("procedures.key", key)?;
            validate_procedure_entry(entry)?;
        }
        Ok(())
    }

    fn enforce_workspace_bound(&mut self) {
        while self.document.workspaces.len() > self.limits.max_workspace_entries {
            let victim = self
                .document
                .workspaces
                .iter()
                .min_by(|(lk, lv), (rk, rv)| {
                    lv.confidence()
                        .total_cmp(&rv.confidence())
                        .then_with(|| lv.updated_at.cmp(&rv.updated_at))
                        .then_with(|| lk.cmp(rk))
                })
                .map(|(k, _)| k.clone());
            if let Some(key) = victim {
                self.document.workspaces.remove(&key);
            } else {
                break;
            }
        }
    }

    fn enforce_element_bound(&mut self) {
        while self.document.elements.len() > self.limits.max_element_entries {
            let victim = self
                .document
                .elements
                .iter()
                .min_by(|(lk, lv), (rk, rv)| {
                    lv.confidence()
                        .total_cmp(&rv.confidence())
                        .then_with(|| lv.updated_at.cmp(&rv.updated_at))
                        .then_with(|| lk.cmp(rk))
                })
                .map(|(k, _)| k.clone());
            if let Some(key) = victim {
                self.document.elements.remove(&key);
            } else {
                break;
            }
        }
    }

    fn enforce_procedure_bound(&mut self) {
        while self.document.procedures.len() > self.limits.max_procedure_entries {
            let victim = self
                .document
                .procedures
                .iter()
                .min_by(|(lk, lv), (rk, rv)| {
                    lv.confidence()
                        .total_cmp(&rv.confidence())
                        .then_with(|| lv.updated_at.cmp(&rv.updated_at))
                        .then_with(|| lk.cmp(rk))
                })
                .map(|(k, _)| k.clone());
            if let Some(key) = victim {
                self.document.procedures.remove(&key);
            } else {
                break;
            }
        }
    }
}

/// Outcome of a cheap workspace verification against live, hint-only signals.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "verdict", rename_all = "snake_case")]
pub enum CheapVerifyVerdict {
    /// No stored entry for the tag: no cheap shortcut is possible.
    NoEntry,
    /// The remembered target matched at least one live candidate.
    Matched { matched_candidate_index: usize },
    /// The stored entry matched nothing live: fall back to full observation.
    Mismatched,
    /// The stored entry was expired and evicted during verification.
    Expired,
}

/// Canonical composite key for L2 element entries.
#[must_use]
pub fn element_composite_key(profile_id: &str, surface_id: &str, semantic_intent: &str) -> String {
    format!("{profile_id}::{surface_id}::{semantic_intent}")
}

/// Returns `true` if a field/metadata key name refers to secrets, credentials, raw text, or screenshots.
#[must_use]
pub fn is_sensitive_field_name(field_name: &str) -> bool {
    let lower = field_name.trim().to_ascii_lowercase();
    if matches!(
        lower.as_str(),
        "text" | "value" | "input" | "body" | "content"
    ) {
        return true;
    }
    SENSITIVE_KEY_SUBSTRINGS
        .iter()
        .any(|needle| lower.contains(needle))
}

/// Scrub sensitive tokens/patterns from a diagnostic string without failing.
#[must_use]
pub fn scrub_sensitive_text(input: &str) -> String {
    if contains_sensitive_value(input).is_some() {
        "[REDACTED]".to_owned()
    } else {
        input.to_owned()
    }
}

fn current_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn is_entry_expired(updated_at: u64, ttl_secs: u64, now_unix: u64) -> bool {
    if ttl_secs == 0 {
        return true;
    }
    now_unix.saturating_sub(updated_at) >= ttl_secs
}

fn compute_confidence(hits: u32, misses: u32, consecutive_misses: u32) -> f64 {
    let base = (f64::from(hits) + 1.0) / (f64::from(hits) + f64::from(misses) + 2.0);
    let penalty = 0.75_f64.powi(consecutive_misses.min(16) as i32);
    (base * penalty).clamp(0.0, 1.0)
}

#[allow(clippy::too_many_arguments)]
fn apply_verify_outcome(
    hits: &mut u32,
    misses: &mut u32,
    consecutive_misses: &mut u32,
    updated_at: &mut u64,
    matched: bool,
    now_unix: u64,
    max_consecutive_misses: u32,
    min_confidence_threshold: f64,
) -> VerifyOutcomeEffect {
    *updated_at = now_unix;
    if matched {
        *hits = hits.saturating_add(1);
        *consecutive_misses = 0;
        let confidence = compute_confidence(*hits, *misses, *consecutive_misses);
        VerifyOutcomeEffect::Boosted {
            confidence,
            hits: *hits,
            misses: *misses,
        }
    } else {
        *misses = misses.saturating_add(1);
        *consecutive_misses = consecutive_misses.saturating_add(1);
        let confidence = compute_confidence(*hits, *misses, *consecutive_misses);
        if *consecutive_misses >= max_consecutive_misses || confidence < min_confidence_threshold {
            VerifyOutcomeEffect::Evicted {
                reason: if *consecutive_misses >= max_consecutive_misses {
                    "repeated_verify_misses".to_owned()
                } else {
                    "confidence_below_threshold".to_owned()
                },
            }
        } else {
            VerifyOutcomeEffect::Decayed {
                confidence,
                hits: *hits,
                misses: *misses,
                consecutive_misses: *consecutive_misses,
            }
        }
    }
}

fn score_candidate_against_workspace(
    memory: &WorkspaceMemoryEntry,
    candidate: &WorkspaceCandidate,
) -> (f64, Vec<String>) {
    let mut score = 0.0_f64;
    let mut signals = Vec::new();

    if let (Some(mem_profile), Some(cand_profile)) = (&memory.app_profile, &candidate.app_profile)
        && mem_profile.eq_ignore_ascii_case(cand_profile)
    {
        score += 3.0;
        signals.push("app_profile".to_owned());
    }

    if let (Some(mem_group), Some(cand_group)) = (&memory.tab_group, &candidate.tab_group)
        && mem_group.eq_ignore_ascii_case(cand_group)
    {
        score += 2.5;
        signals.push("tab_group".to_owned());
    }

    if let (Some(mem_origin), Some(cand_origin)) = (&memory.url_origin, &candidate.url_origin)
        && mem_origin.eq_ignore_ascii_case(cand_origin)
    {
        score += 2.5;
        signals.push("url_origin".to_owned());
    }

    if let (Some(pattern), Some(title)) = (&memory.window_title_pattern, &candidate.window_title)
        && title
            .to_ascii_lowercase()
            .contains(&pattern.to_ascii_lowercase())
    {
        score += 2.0;
        signals.push("window_title_pattern".to_owned());
    }

    if let Some(hint) = &memory.last_target_hint {
        if let (Some(hint_app), Some(cand_app)) = (&hint.app_name, &candidate.app_name)
            && hint_app.eq_ignore_ascii_case(cand_app)
        {
            score += 1.5;
            signals.push("last_target_app".to_owned());
        }
        if let (Some(hint_title), Some(cand_title)) = (&hint.window_title, &candidate.window_title)
            && hint_title.eq_ignore_ascii_case(cand_title)
        {
            score += 1.0;
            signals.push("last_target_title".to_owned());
        }
    }

    (score, signals)
}

/// Validate a map key as a persisted field. Composite element keys encode the
/// three safe components separated by `::`; each component must be safe too.
fn validate_map_key(field: &str, key: &str) -> Result<(), SemanticMemoryError> {
    for part in key.split("::") {
        validate_safe_text(field, part)?;
    }
    Ok(())
}

fn validate_non_empty_safe_field(field: &str, value: &str) -> Result<(), SemanticMemoryError> {
    if value.trim().is_empty() {
        return Err(SemanticMemoryError::InvalidEntry {
            field: field.to_owned(),
            reason: "must not be empty".to_owned(),
        });
    }
    validate_safe_text(field, value)
}

fn validate_optional_safe_field(
    field: &str,
    value: Option<&str>,
) -> Result<(), SemanticMemoryError> {
    if let Some(text) = value {
        validate_safe_text(field, text)?;
    }
    Ok(())
}

fn validate_safe_text(field: &str, value: &str) -> Result<(), SemanticMemoryError> {
    if value.len() > MAX_FIELD_CHARS {
        return Err(SemanticMemoryError::PrivacyViolation {
            field: field.to_owned(),
            reason: format!(
                "value length {} exceeds max safe metadata length {MAX_FIELD_CHARS}",
                value.len()
            ),
        });
    }
    if let Some(reason) = contains_sensitive_value(value) {
        return Err(SemanticMemoryError::PrivacyViolation {
            field: field.to_owned(),
            reason: reason.to_owned(),
        });
    }
    Ok(())
}

fn contains_sensitive_value(value: &str) -> Option<&'static str> {
    let lower = value.to_ascii_lowercase();
    for prefix in SENSITIVE_VALUE_PREFIXES {
        if lower.contains(prefix) {
            return Some("contains sensitive token, credential, or embedded image data");
        }
    }

    // Reject key=value or key: value assignments for sensitive field names.
    for sensitive in [
        "password=",
        "password:",
        "passwd=",
        "passwd:",
        "secret=",
        "secret:",
        "api_key=",
        "api_key:",
        "apikey=",
        "apikey:",
        "access_token=",
        "refresh_token=",
        "auth_token=",
        "authorization:",
        "cookie:",
        "set-cookie:",
    ] {
        if lower.contains(sensitive) {
            return Some("contains inline secret or credential assignment");
        }
    }

    // Reject URL userinfo credentials (e.g. https://user:pass@host).
    if let Some((_, after_scheme)) = value.split_once("://") {
        let authority = after_scheme
            .split(['/', '?', '#'])
            .next()
            .unwrap_or(after_scheme);
        if authority.contains('@') {
            return Some("contains embedded URL credentials");
        }
    }

    // Reject long opaque base64/hex blobs that could be tokens or screenshots.
    for token in value.split_whitespace() {
        if token.len() >= MAX_OPAQUE_BLOB_CHARS
            && token
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'=' | b'_' | b'-'))
        {
            return Some("contains long opaque token or encoded binary blob");
        }
    }

    None
}

fn validate_url_origin(field: &str, origin: &str) -> Result<(), SemanticMemoryError> {
    validate_safe_text(field, origin)?;
    let trimmed = origin.trim();
    let Some((scheme, rest)) = trimmed.split_once("://") else {
        return Err(SemanticMemoryError::InvalidEntry {
            field: field.to_owned(),
            reason: "url_origin must be an origin like https://example.com".to_owned(),
        });
    };
    if !matches!(scheme.to_ascii_lowercase().as_str(), "http" | "https") {
        return Err(SemanticMemoryError::InvalidEntry {
            field: field.to_owned(),
            reason: "url_origin scheme must be http or https".to_owned(),
        });
    }
    if rest.is_empty() || rest.contains(['/', '?', '#', '@']) {
        return Err(SemanticMemoryError::PrivacyViolation {
            field: field.to_owned(),
            reason: "url_origin must not contain path, query string, fragment, or userinfo"
                .to_owned(),
        });
    }
    Ok(())
}

fn validate_workspace_entry(entry: &WorkspaceMemoryEntry) -> Result<(), SemanticMemoryError> {
    validate_non_empty_safe_field("workspace_tag", &entry.workspace_tag)?;
    validate_optional_safe_field("app_profile", entry.app_profile.as_deref())?;
    validate_optional_safe_field(
        "window_title_pattern",
        entry.window_title_pattern.as_deref(),
    )?;
    validate_optional_safe_field("tab_group", entry.tab_group.as_deref())?;
    if let Some(origin) = entry.url_origin.as_deref() {
        validate_url_origin("url_origin", origin)?;
    }
    if let Some(hint) = &entry.last_target_hint {
        validate_optional_safe_field("last_target_hint.app_name", hint.app_name.as_deref())?;
        validate_optional_safe_field(
            "last_target_hint.window_title",
            hint.window_title.as_deref(),
        )?;
        validate_optional_safe_field(
            "last_target_hint.window_class",
            hint.window_class.as_deref(),
        )?;
        validate_optional_safe_field("last_target_hint.window_id", hint.window_id.as_deref())?;
    }
    Ok(())
}

fn validate_element_entry(entry: &ElementQuirkMemoryEntry) -> Result<(), SemanticMemoryError> {
    validate_non_empty_safe_field("profile_id", &entry.profile_id)?;
    validate_non_empty_safe_field("surface_id", &entry.surface_id)?;
    validate_non_empty_safe_field("semantic_intent", &entry.semantic_intent)?;
    validate_optional_safe_field("preferred_route", entry.preferred_route.as_deref())?;
    validate_optional_safe_field("selector_signature", entry.selector_signature.as_deref())?;
    if let Some(ratio) = entry.relative_bounds_ratio
        && !ratio.is_valid()
    {
        return Err(SemanticMemoryError::InvalidEntry {
            field: "relative_bounds_ratio".to_owned(),
            reason: "bounds ratios must be finite values within [0.0, 1.0]".to_owned(),
        });
    }
    for quirk in &entry.known_quirks {
        if let KnownTargetQuirk::Custom(custom) = quirk {
            validate_non_empty_safe_field("known_quirks.custom", custom)?;
        }
    }
    Ok(())
}

fn validate_procedure_entry(entry: &ProcedureMemoryEntry) -> Result<(), SemanticMemoryError> {
    validate_non_empty_safe_field("procedure_id", &entry.procedure_id)?;
    validate_non_empty_safe_field("profile_id", &entry.profile_id)?;
    validate_optional_safe_field("workspace_tag", entry.workspace_tag.as_deref())?;
    validate_optional_safe_field("description", entry.description.as_deref())?;
    validate_optional_safe_field(
        "expected_final_digest",
        entry.expected_final_digest.as_deref(),
    )?;
    for (idx, step) in entry.steps.iter().enumerate() {
        validate_non_empty_safe_field(&format!("steps[{idx}].step_id"), &step.step_id)?;
        validate_non_empty_safe_field(&format!("steps[{idx}].action"), &step.action)?;
        validate_optional_safe_field(
            &format!("steps[{idx}].surface_id"),
            step.surface_id.as_deref(),
        )?;
        validate_optional_safe_field(
            &format!("steps[{idx}].semantic_intent"),
            step.semantic_intent.as_deref(),
        )?;
        validate_optional_safe_field(
            &format!("steps[{idx}].selector_signature"),
            step.selector_signature.as_deref(),
        )?;
        validate_optional_safe_field(
            &format!("steps[{idx}].expected_state_digest"),
            step.expected_state_digest.as_deref(),
        )?;
        for (meta_key, meta_val) in &step.metadata {
            let meta_field = format!("steps[{idx}].metadata.{meta_key}");
            // Screen the key's own content, not just the value: a sensitive name
            // must be rejected even when its paired value is harmless.
            validate_safe_text(&meta_field, meta_key)?;
            if is_sensitive_field_name(meta_key) {
                return Err(SemanticMemoryError::PrivacyViolation {
                    field: meta_field.clone(),
                    reason: "sensitive or raw text metadata key is forbidden in semantic memory"
                        .to_owned(),
                });
            }
            validate_safe_text(&meta_field, meta_val)?;
        }
    }
    Ok(())
}

fn atomic_write_bytes(path: &Path, bytes: &[u8]) -> Result<(), std::io::Error> {
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent)?;

    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("semantic_memory.json");
    let tmp_path = parent.join(format!(
        ".{file_name}.{}.{}.tmp",
        std::process::id(),
        Uuid::new_v4()
    ));

    let mut options = fs::OpenOptions::new();
    options.create_new(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let file = options.open(&tmp_path)?;
    let write_result = (move || -> std::io::Result<()> {
        let mut file = file;
        file.write_all(bytes)?;
        file.write_all(b"\n")?;
        file.sync_all()?;
        Ok(())
    })();

    if let Err(err) = write_result {
        let _ = fs::remove_file(&tmp_path);
        return Err(err);
    }

    match fs::rename(&tmp_path, path) {
        Ok(()) => Ok(()),
        Err(err) => {
            #[cfg(windows)]
            {
                if path.exists() {
                    let backup_path = parent.join(format!(
                        ".{file_name}.{}.{}.bak",
                        std::process::id(),
                        Uuid::new_v4()
                    ));
                    fs::rename(path, &backup_path)?;
                    match fs::rename(&tmp_path, path) {
                        Ok(()) => {
                            let _ = fs::remove_file(&backup_path);
                            return Ok(());
                        }
                        Err(rename_err) => {
                            let _ = fs::rename(&backup_path, path);
                            let _ = fs::remove_file(&tmp_path);
                            return Err(rename_err);
                        }
                    }
                }
            }
            let _ = fs::remove_file(&tmp_path);
            Err(err)
        }
    }
}

#[cfg(test)]
mod tests;
