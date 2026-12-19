//! Local decision telemetry. No authority is recovered from this directory.
use super::{ConnectionDiagnostics, registry, unix_time_millis};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, VecDeque},
    fs,
    path::{Path, PathBuf},
};

#[cfg(test)]
mod tests;

const DAY_MS: u64 = 86_400_000;
const RETENTION_DAYS: u64 = 30;
const MAX_FILES: usize = 4096;
const SCHEMA: &str = "dcc-cua.decisions.v1";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Hint {
    Program,
    SingleStep,
    FallbackMissingRecipe,
    FallbackUnsupported,
    FallbackAmbiguous,
    FallbackReview,
}
impl Hint {
    pub(crate) fn fallback(self) -> bool {
        !matches!(self, Self::Program | Self::SingleStep)
    }
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Traffic {
    #[default]
    User,
    Benchmark,
}
impl Traffic {
    pub(crate) fn current() -> Self {
        if std::env::var("DCC_CUA_TRAFFIC").as_deref() == Ok("benchmark") {
            Self::Benchmark
        } else {
            Self::User
        }
    }
}
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Route {
    #[default]
    NoAction,
    Single,
    CheckedScript,
    StaticScript,
    ProgramWithReadback,
    Batch,
    Fallback,
    UnattributedMulti,
}
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Status {
    #[default]
    Closed,
    Interrupted,
    StartFailed,
    Disconnected,
    CleanupFailed,
    Failed,
    NoReadback,
    QueueTimeout,
    SameConnection,
    PreviousStopped,
    QueueUnavailable,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Event {
    pub origin: String,
    pub hint: Option<Hint>,
    pub route: Route,
    pub session: Option<String>,
    pub parent: Option<String>,
    pub traffic: Traffic,
    pub ended_ms: u64,
    pub elapsed_ms: u64,
    pub exclusive: bool,
    pub contended: bool,
    pub queue_us: u64,
    pub actions: u32,
    pub batches: u32,
    pub observations: u32,
    pub readbacks: u32,
    pub continuations: u32,
    pub errors: u32,
    pub planned_steps: Option<u32>,
    pub confirmed_steps: Option<u32>,
    pub status: Status,
}

// One category per task. A successful mutation RPC does not establish its
// effect, and a readback alone does not verify the application goal.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
enum ExecutionEvidence {
    BlockedBeforeStart,
    StartFailed,
    NoActionRecorded,
    RpcAcceptedAwaitingReadback,
    RpcAcceptedWithReadback,
    CheckedPlanCompleted,
    OutcomeUnknown,
}

impl Event {
    fn checked_plan_completed(&self) -> bool {
        let Some(steps) = self.planned_steps else {
            return false;
        };
        self.route == Route::CheckedScript
            && self.origin == "checked_v2"
            && steps > 0
            && self.confirmed_steps == Some(steps)
            && self.actions >= steps
            && self.readbacks >= steps
    }

    fn execution_evidence(&self) -> ExecutionEvidence {
        use ExecutionEvidence::*;
        match self.status {
            Status::QueueTimeout
            | Status::SameConnection
            | Status::PreviousStopped
            | Status::QueueUnavailable => BlockedBeforeStart,
            Status::StartFailed => StartFailed,
            // Earlier readbacks may precede the final pending action.
            Status::NoReadback if self.actions > 0 => RpcAcceptedAwaitingReadback,
            Status::Closed if self.checked_plan_completed() => CheckedPlanCompleted,
            Status::Closed if self.actions > 0 && self.readbacks > 0 => RpcAcceptedWithReadback,
            Status::Closed if self.actions == 0 && self.errors == 0 => NoActionRecorded,
            _ => OutcomeUnknown,
        }
    }
}

pub(crate) fn session_tag(value: &str) -> String {
    let hash =
        Sha256::digest([b"dcc-cua:decision-session:v1:".as_slice(), value.as_bytes()].concat());
    format!("{hash:x}")[..20].to_owned()
}
fn is_hex(v: &str, n: usize) -> bool {
    v.len() == n && v.bytes().all(|b| b.is_ascii_hexdigit())
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Counters {
    input: u64,
    output: u64,
    cached: Option<u64>,
    reported_calls: u64,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Report {
    schema: String,
    version: String,
    revision: Option<String>,
    updated_ms: u64,
    discarded: u64,
    model: Option<Counters>,
    images: u64,
    output_bytes: u64,
    rows: VecDeque<Event>,
}

impl Report {
    fn valid(&self) -> bool {
        self.schema == SCHEMA
            && self.version.len() <= 32
            && self
                .version
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b".-+".contains(&b))
            && self.revision.as_deref().is_none_or(|v| is_hex(v, 40))
            && self.rows.len() <= 64
            && self.rows.iter().all(|row| {
                matches!(
                    row.origin.as_str(),
                    "mcp" | "task_jsonl" | "script_v1" | "checked_v2"
                ) && row.session.as_deref().is_none_or(|s| is_hex(s, 20))
                    && row.parent.as_deref().is_none_or(|s| is_hex(s, 20))
            })
    }
}

fn root(dir: Option<PathBuf>) -> Option<PathBuf> {
    dir.or_else(registry::default_directory)
        .map(|path| path.join("decisions"))
}
fn enabled() -> bool {
    !matches!(std::env::var("DCC_CUA_HISTORY").as_deref(), Ok("0" | "off"))
}

impl ConnectionDiagnostics {
    pub(crate) fn save_decisions(&self, rows: &VecDeque<Event>, discarded: u64, metrics: &Value) {
        if !enabled() || rows.is_empty() {
            return;
        }
        let Some(path) = self.directory.as_ref().map(|p| p.join("decisions")) else {
            return;
        };
        let model = &metrics["model_tokens"];
        let reported = (model["available"] == true).then(|| Counters {
            input: model["reported_input_tokens_total"]
                .as_u64()
                .unwrap_or_default(),
            output: model["reported_output_tokens_total"]
                .as_u64()
                .unwrap_or_default(),
            reported_calls: model["reported_model_calls_total"]
                .as_u64()
                .unwrap_or_default(),
            cached: (model["cache_reported_calls"].as_u64().unwrap_or(0) > 0)
                .then(|| model["cached_input_tokens_total"].as_u64())
                .flatten(),
        });
        let record = Report {
            schema: SCHEMA.to_owned(),
            version: self.record.runtime.runtime_version.clone(),
            revision: self.record.runtime.source_revision.clone(),
            updated_ms: unix_time_millis(),
            discarded,
            model: reported,
            images: metrics["transport"]["output_native_images_total"]
                .as_u64()
                .unwrap_or(0),
            output_bytes: metrics["transport"]["output_bytes_total"]
                .as_u64()
                .unwrap_or(0),
            rows: rows.clone(),
        };
        if !record.valid() {
            return;
        }
        // One atomic, replacement-safe file per connection. Counter updates
        // after stop_task replace this snapshot rather than counting it twice.
        if registry::publish_private(&path, &self.record.connection_id, &record).is_ok() {
            maintain(&path);
        }
    }
}

// Every CLI process shares this maintenance stamp. Normal task completion
// checks one metadata entry instead of enumerating prior sessions.
fn maintain(dir: &Path) {
    let now = unix_time_millis();
    let marker = dir.join(".decision-retention");
    if let Ok(meta) = fs::symlink_metadata(&marker) {
        if registry::validate_record_metadata(&meta).is_err() || meta.len() != 0 {
            return;
        }
        if meta
            .modified()
            .ok()
            .and_then(|m| m.elapsed().ok())
            .is_none_or(|age| age.as_secs() < 3600)
        {
            return;
        }
        if fs::remove_file(&marker).is_err() {
            return;
        }
    }
    let mut create = fs::OpenOptions::new();
    create.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        create.mode(0o600);
    }
    if create.open(marker).is_err() {
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut records = Vec::new();
    for e in entries.take(MAX_FILES + 512).flatten() {
        if registry::valid_record_name(&e.file_name()).is_none() {
            continue;
        }
        let Ok(meta) = fs::symlink_metadata(e.path()) else {
            continue;
        };
        if registry::validate_record_metadata(&meta).is_err() {
            continue;
        }
        let Some(stamp) = meta
            .modified()
            .ok()
            .and_then(|d| d.duration_since(std::time::UNIX_EPOCH).ok())
        else {
            continue;
        };
        records.push((stamp.as_millis() as u64, e.path()));
    }
    records.sort_unstable_by_key(|r| std::cmp::Reverse(r.0));
    for (index, (stamp, path)) in records.into_iter().enumerate() {
        if (stamp < now.saturating_sub(RETENTION_DAYS * DAY_MS) || index >= MAX_FILES)
            && registry::read_private(&path)
                .ok()
                .and_then(|b| serde_json::from_slice::<Report>(&b).ok())
                .is_some_and(|r| r.valid())
        {
            let _ = fs::remove_file(path);
        }
    }
}

fn enum_key(value: impl Serialize) -> String {
    serde_json::to_value(value)
        .ok()
        .and_then(|s| s.as_str().map(str::to_owned))
        .unwrap_or_default()
}
fn ratio(a: u64, b: u64) -> Option<f64> {
    (b > 0).then(|| a as f64 / b as f64)
}

struct Query {
    days: u64,
    recent: usize,
    traffic: Option<Traffic>,
    session: Option<String>,
}
impl Query {
    fn parse(flags: &[String]) -> Result<Self, String> {
        let mut query = Self {
            days: 7,
            recent: 10,
            traffic: Some(Traffic::User),
            session: None,
        };
        let mut args = flags.iter();
        while let Some(key) = args.next() {
            if key == "--current" {
                let raw = std::env::var("DCC_MCP_AGENT_SESSION_ID")
                    .or_else(|_| std::env::var("CODEX_THREAD_ID"))
                    .map_err(|_| "no current session available")?;
                query.session = Some(session_tag(&raw));
                continue;
            }
            if key == "--json" {
                continue;
            }
            let (key, value) = if let Some(pair) = key.split_once('=') {
                pair
            } else {
                (
                    key.as_str(),
                    args.next().ok_or("missing history flag value")?.as_str(),
                )
            };
            match key {
                "--days" => {
                    query.days = value
                        .parse::<u64>()
                        .ok()
                        .filter(|v| (1..=RETENTION_DAYS).contains(v))
                        .ok_or("expected --days 1..30")?
                }
                "--recent" => {
                    query.recent = value
                        .parse::<usize>()
                        .ok()
                        .filter(|v| *v <= 100)
                        .ok_or("expected --recent 0..100")?
                }
                "--traffic" => {
                    query.traffic = match value {
                        "user" => Some(Traffic::User),
                        "benchmark" => Some(Traffic::Benchmark),
                        "all" => None,
                        _ => return Err("expected --traffic user, benchmark or all".into()),
                    }
                }
                "--session-tag" if is_hex(value, 20) => {
                    query.session = Some(value.to_ascii_lowercase())
                }
                "--diagnostics-dir" => {}
                _ => return Err("unsupported history option".into()),
            }
        }
        Ok(query)
    }
    fn matches(&self, row: &Event, now: u64) -> bool {
        row.ended_ms <= now
            && row.ended_ms >= now.saturating_sub(self.days * DAY_MS)
            && self.traffic.is_none_or(|t| row.traffic == t)
            && self.session.as_deref().is_none_or(|s| {
                row.session.as_deref() == Some(s) || row.parent.as_deref() == Some(s)
            })
    }
}

#[derive(Default)]
struct RouteStats {
    actions: u64,
    observations: u64,
    readbacks: u64,
    continuations: u64,
    errors: u64,
    elapsed_ms: Vec<u64>,
}

impl RouteStats {
    fn add(&mut self, row: &Event) {
        self.actions += u64::from(row.actions);
        self.observations += u64::from(row.observations);
        self.readbacks += u64::from(row.readbacks);
        self.continuations += u64::from(row.continuations);
        self.errors += u64::from(row.errors);
        self.elapsed_ms.push(row.elapsed_ms);
    }
    fn finish(mut self) -> Value {
        self.elapsed_ms.sort_unstable();
        let n = self.elapsed_ms.len();
        let p50 = if !n.is_multiple_of(2) {
            self.elapsed_ms[n / 2] as f64
        } else {
            (self.elapsed_ms[n / 2 - 1] as f64 + self.elapsed_ms[n / 2] as f64) / 2.0
        };
        json!({"tasks":n,"actions":self.actions,"observations":self.observations,"readbacks":self.readbacks,
            "continuations":self.continuations,"errors":self.errors,"observations_per_action":ratio(self.observations,self.actions),
            "elapsed_p50_ms":p50,"elapsed_p95_ms":self.elapsed_ms[(n*95).div_ceil(100)-1]})
    }
}

#[derive(Default)]
struct Summary {
    tasks: u64,
    known: u64,
    loops: u64,
    candidates: u64,
    unattributed: u64,
    waits: u64,
    wait_us: u64,
    versions: BTreeMap<String, u64>,
    routes: BTreeMap<String, u64>,
    profiles: BTreeMap<String, RouteStats>,
    unattributed_loops: u64,
    classified_connections: u64,
    known_cache_calls: u64,
    cached_tokens: u64,
    reasons: BTreeMap<String, u64>,
    outcomes: BTreeMap<String, u64>,
    execution_evidence: BTreeMap<ExecutionEvidence, u64>,
    origins: BTreeMap<String, u64>,
    latest: Vec<(u64, Value)>,
    truncated: bool,
    invalid: u64,
    connections: u64,
    with_usage: u64,
    metered: Counters,
    images: u64,
    bytes: u64,
}

impl Summary {
    fn include(&mut self, report: Report, query: &Query, now: u64) {
        let all = report.rows.iter().all(|r| query.matches(r, now));
        if !report.rows.iter().any(|r| query.matches(r, now)) {
            return;
        }
        self.truncated |= report.discarded > 0;
        self.connections += 1;
        // Usage and wire counters belong to a whole connection. Never
        // attribute shared, filtered or truncated metrics to a single task.
        if all && report.discarded == 0 {
            self.classified_connections += 1;
            self.images = self.images.saturating_add(report.images);
            self.bytes = self.bytes.saturating_add(report.output_bytes);
            if let Some(metric) = report.model {
                self.with_usage += 1;
                if let Some(cached) = metric.cached {
                    self.known_cache_calls += 1;
                    self.cached_tokens = self.cached_tokens.saturating_add(cached);
                }
                self.metered.input = self.metered.input.saturating_add(metric.input);
                self.metered.output = self.metered.output.saturating_add(metric.output);
                self.metered.reported_calls = self
                    .metered
                    .reported_calls
                    .saturating_add(metric.reported_calls);
            }
        }
        for row in report.rows.into_iter().filter(|r| query.matches(r, now)) {
            self.tasks += 1;
            *self.versions.entry(report.version.clone()).or_default() += 1;
            *self.routes.entry(enum_key(row.route)).or_default() += 1;
            self.profiles
                .entry(enum_key(row.route))
                .or_default()
                .add(&row);
            *self.origins.entry(row.origin.clone()).or_default() += 1;
            *self.outcomes.entry(enum_key(row.status)).or_default() += 1;
            let evidence = row.execution_evidence();
            *self.execution_evidence.entry(evidence).or_default() += 1;
            if row.contended {
                self.waits += 1;
                self.wait_us = self.wait_us.saturating_add(row.queue_us);
            }
            let fallback = row.hint.is_some_and(Hint::fallback);
            let checked =
                row.route == Route::CheckedScript && row.planned_steps.unwrap_or_default() > 1;
            let program = row.hint == Some(Hint::Program);
            let excluded = matches!(
                row.status,
                Status::QueueTimeout
                    | Status::SameConnection
                    | Status::PreviousStopped
                    | Status::QueueUnavailable
                    | Status::StartFailed
            );
            if !excluded && (checked || program || fallback || row.actions >= 2) {
                self.candidates += 1;
                if checked || program || fallback {
                    self.known += 1;
                } else {
                    self.unattributed += 1;
                    if row.continuations > 0 {
                        self.unattributed_loops += 1;
                    }
                }
                if let Some(hint) = row.hint.filter(|h| h.fallback()) {
                    *self.reasons.entry(enum_key(hint)).or_default() += 1;
                }
                if row.continuations > 0
                    && row.status == Status::Closed
                    && ((checked && row.planned_steps == row.confirmed_steps)
                        || row.route == Route::ProgramWithReadback)
                {
                    self.loops += 1;
                }
            }
            if query.recent > 0 {
                let pos = self.latest.partition_point(|(ts, _)| *ts >= row.ended_ms);
                if pos < query.recent {
                    let item = json!({
                        "version": report.version, "revision": report.revision,
                        "execution_evidence": evidence, "event": row
                    });
                    self.latest.insert(pos, (row.ended_ms, item));
                    self.latest.truncate(query.recent);
                }
            }
        }
    }

    fn finish(self, query: &Query, available: bool) -> Value {
        let by_route = self
            .profiles
            .into_iter()
            .map(|(k, v)| (k, v.finish()))
            .collect::<BTreeMap<_, _>>();
        json!({"schema":"dcc-cua.history.v1","by_route":by_route,"available":available,"logging_enabled":enabled(),
            "days":query.days,"traffic":query.traffic.map_or_else(||"all".to_owned(),enum_key),"session_tag":query.session,
            "partial":self.truncated||self.invalid>0,"invalid_records":self.invalid,"tasks":self.tasks,"connections":self.connections,
            "runtimes":self.versions,"routes":self.routes,"origins":self.origins,"outcomes":self.outcomes,
            "execution_evidence":self.execution_evidence,
            "code_first":{"candidates":self.candidates,"classified":self.known,"unclassified":self.unattributed,"unclassified_with_readback_loop":self.unattributed_loops,
               "observed_programs":self.loops,"classified_hit_rate":ratio(self.loops,self.known),
               "classification_coverage":ratio(self.known,self.candidates),
               "observed_share":ratio(self.loops,self.candidates),"fallback_reasons":self.reasons},
            "queue":{"contended":self.waits,"contended_acquire_us":self.wait_us},
            "complete_connections":{"count":self.classified_connections,"native_images":self.images,"output_bytes":self.bytes,
                "with_reported_usage":self.with_usage,"reported_tokens":(self.with_usage>0).then(||json!({
                 "input":self.metered.input,"output":self.metered.output,"calls":self.metered.reported_calls,
                 "cached_input":(self.known_cache_calls>0).then_some(self.cached_tokens),
                 "connections_with_cache_counts":self.known_cache_calls}))},
            "recent":self.latest.into_iter().map(|(_,item)|item).collect::<Vec<_>>()})
    }
}

pub(crate) fn query(flags: &[String], location: Option<PathBuf>) -> Result<Value, String> {
    let query = Query::parse(flags)?;
    let mut summary = Summary::default();
    let now = unix_time_millis();
    let Some(path) = root(location) else {
        return Ok(summary.finish(&query, false));
    };
    if registry::validate_directory(&path).is_err() {
        return Ok(summary.finish(&query, false));
    }
    let entries = fs::read_dir(path).map_err(|_| "cannot read local decision history")?;
    for (i, entry) in entries.enumerate() {
        if i >= MAX_FILES + 512 {
            summary.truncated = true;
            break;
        }
        let Ok(entry) = entry else {
            summary.invalid += 1;
            continue;
        };
        if registry::valid_record_name(&entry.file_name()).is_none() {
            continue;
        }
        let record = registry::read_private(&entry.path())
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Report>(&bytes).ok())
            .filter(Report::valid);
        if let Some(record) = record {
            summary.include(record, &query, now)
        } else {
            summary.invalid += 1;
        }
    }
    Ok(summary.finish(&query, true))
}
