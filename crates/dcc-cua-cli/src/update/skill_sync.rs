//! Refresh the router Skill that agents already load from their Skill directories.

use std::collections::BTreeSet;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

use super::{
    BundleChanges, FileTransaction, UpdateResult, replace_companion_binary, sha256_file, sku,
};

use super::sku::SKILL_PREFIX;
const SKILL_NAME: &str = "dcc-cua";
const SKILL_DOCUMENT: &str = "SKILL.md";
const INVENTORY: &str = ".dcc-cua-skill-files.json";
const INVENTORY_LIMIT: u64 = 1024 * 1024;

fn installed_inventory(path: &Path) -> io::Result<Option<Vec<sku::SkillFile>>> {
    if !sku::existing_file(path)? {
        return Ok(None);
    }
    let mut data = Vec::new();
    File::open(path)?
        .take(INVENTORY_LIMIT)
        .read_to_end(&mut data)?;
    let files: Vec<sku::SkillFile> = serde_json::from_slice(&data)?;
    if files.iter().any(|file| {
        let path = file.path.to_string_lossy().replace('\\', "/");
        !file.path.is_relative()
            || !sku::canonical_path(&path)
            || file.sha256.len() != 64
            || !file.sha256.bytes().all(|byte| byte.is_ascii_hexdigit())
    }) {
        return Err(io::Error::other("invalid dcc-cua Skill inventory"));
    }
    Ok(Some(files))
}
const OFFICIAL_HOMEPAGE: &str = "https://github.com/dcc-mcp/dcc-mcp-agent-plugins/blob/main/plugins/dcc-mcp/skills/dcc-cua/SKILL.md";
const AGENT_CONFIG_DIRS: &[&str] = &[
    ".agents",
    ".codex",
    ".claude",
    ".cursor",
    ".codebuddy",
    ".workbuddy",
    ".gemini",
    ".github",
    ".copilot",
    ".cline",
    ".codeium/windsurf",
    ".opencode",
    ".roo",
    ".kiro",
    ".openhands",
    ".continue",
    ".openclaw",
];

#[derive(Default)]
pub(super) struct Report {
    version: Option<String>,
    refreshed: usize,
    unchanged: usize,
    failures: Vec<(PathBuf, String)>,
}

impl Report {
    pub(super) fn version(&self) -> Option<&str> {
        self.version.as_deref()
    }

    pub(super) fn refreshed(&self) -> usize {
        self.refreshed
    }

    pub(super) fn unchanged(&self) -> usize {
        self.unchanged
    }

    pub(super) fn report(self) -> UpdateResult<()> {
        if let Some(version) = self.version
            && self.refreshed + self.unchanged > 0
        {
            stdoutln!(
                "Installed dcc-cua Skill v{version}: {} refreshed, {} already current or newer.",
                self.refreshed,
                self.unchanged,
            );
        }
        if self.failures.is_empty() {
            return Ok(());
        }
        for (path, error) in self.failures {
            let _ = writeln!(
                io::stderr().lock(),
                "dcc-cua: Skill refresh failed for {}: {error}",
                path.display()
            );
        }
        Err(
            "the runtime was installed, but an installed dcc-cua Skill could not be refreshed"
                .into(),
        )
    }
}

pub(super) fn refresh_installed(extracted: &Path, files: &[sku::SkillFile]) -> Report {
    let home = crate::cua_config::user_home_dir();
    let cwd = std::env::current_dir().ok();
    let mut roots = skill_roots(home.as_deref(), cwd.as_deref());
    for variable in ["CODEX_HOME", "CLAUDE_CONFIG_DIR"] {
        if let Some(path) = configured_directory(variable) {
            roots.push(path.join("skills"));
        }
    }
    if let Some(config) =
        configured_directory("XDG_CONFIG_HOME").or_else(|| home.map(|path| path.join(".config")))
    {
        roots.extend([config.join("opencode/skills"), config.join("agents/skills")]);
    }
    refresh(extracted, files, roots)
}

fn configured_directory(variable: &str) -> Option<PathBuf> {
    std::env::var_os(variable)
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
}

fn skill_roots(home: Option<&Path>, cwd: Option<&Path>) -> Vec<PathBuf> {
    let mut roots = Vec::new();
    let mut add = |base: &Path| {
        roots.extend(
            AGENT_CONFIG_DIRS
                .iter()
                .map(|agent| base.join(agent).join("skills")),
        );
    };
    if let Some(home) = home {
        add(home);
    }
    if let Some(cwd) = cwd {
        let project = cwd
            .ancestors()
            .find(|directory| directory.join(".git").exists())
            .unwrap_or(cwd);
        for directory in cwd.ancestors() {
            roots.extend(
                AGENT_CONFIG_DIRS
                    .iter()
                    .map(|agent| directory.join(agent).join("skills"))
                    .filter(|skills_dir| !skills_dir.join(SKILL_NAME).join(".git").exists()),
            );
            if directory == project {
                break;
            }
        }
    }
    roots
}

fn refresh(extracted: &Path, files: &[sku::SkillFile], roots: Vec<PathBuf>) -> Report {
    let mut report = Report::default();
    let source = extracted.join(SKILL_PREFIX);
    if files.is_empty() {
        // Older releases did not include the router Skill.
        return report;
    }
    let version = match official_version(&source) {
        Ok(Some(version)) => version,
        Ok(None) => {
            report.failures.push((
                source,
                "bundled Skill is missing its official identity".into(),
            ));
            return report;
        }
        Err(error) => {
            report.failures.push((source, error.to_string()));
            return report;
        }
    };

    let mut physical_dirs = BTreeSet::new();
    for root in roots {
        let directory = root.join(SKILL_NAME);
        match fs::symlink_metadata(&directory) {
            // Agent aliases stay linked. The shared install is found separately
            // under its own user, project, or configured Skill root.
            Ok(metadata)
                if metadata.is_dir()
                    && !sku::linked(&metadata)
                    && !directory.join(".git").exists() =>
            {
                match directory.canonicalize() {
                    Ok(directory) => {
                        physical_dirs.insert(directory);
                    }
                    Err(error) => report.failures.push((directory, error.to_string())),
                }
            }
            Ok(_) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => report.failures.push((directory, error.to_string())),
        }
    }

    for directory in physical_dirs {
        match refresh_one(&directory, &source, &version, files) {
            Ok(Some(true)) => report.refreshed += 1,
            Ok(Some(false)) => report.unchanged += 1,
            Ok(None) => {}
            Err(error) => report.failures.push((directory, error.to_string())),
        }
    }
    report.version = Some(version);
    report
}

fn official_version(directory: &Path) -> io::Result<Option<String>> {
    let document = directory.join(SKILL_DOCUMENT);
    if !sku::existing_file(&document)? {
        return Ok(None);
    }
    let mut text = String::new();
    File::open(document)?
        .take(128 * 1024)
        .read_to_string(&mut text)?;
    let mut lines = text.trim_start_matches('\u{feff}').lines();
    if lines.next() != Some("---") {
        return Ok(None);
    }
    let frontmatter: Vec<_> = lines.by_ref().take_while(|line| *line != "---").collect();

    let mut top_name = None;
    let mut top_homepage = None;
    let mut openclaw_homepage = None;
    let mut dcc_mcp_version = None;
    let mut section_stack: Vec<(usize, &str)> = Vec::new();
    let mut block_scalar_indent: Option<usize> = None;

    for line in &frontmatter {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let indent = line.len() - line.trim_start_matches(' ').len();
        if let Some(scalar_indent) = block_scalar_indent {
            if indent > scalar_indent {
                continue;
            }
            block_scalar_indent = None;
        }
        while section_stack
            .last()
            .is_some_and(|&(section_indent, _)| indent <= section_indent)
        {
            section_stack.pop();
        }
        let Some((key, rest)) = trimmed.split_once(':') else {
            continue;
        };
        let key = key.trim();
        let value = rest.trim();
        if value.is_empty() || value.starts_with('#') {
            section_stack.push((indent, key));
            continue;
        }
        if value.starts_with('|') || value.starts_with('>') {
            block_scalar_indent = Some(indent);
            continue;
        }
        let unquoted = value.trim_matches(['\'', '"']);
        let path: Vec<&str> = section_stack.iter().map(|&(_, name)| name).collect();
        match (path.as_slice(), key) {
            ([], "name") => top_name = Some(unquoted),
            ([], "homepage") => top_homepage = Some(unquoted),
            (["metadata", "openclaw"], "homepage") => openclaw_homepage = Some(unquoted),
            (["metadata", "dcc-mcp"], "version") => dcc_mcp_version = Some(unquoted),
            _ => {}
        }
    }

    if top_name != Some(SKILL_NAME) || openclaw_homepage.or(top_homepage) != Some(OFFICIAL_HOMEPAGE)
    {
        return Ok(None);
    }
    let version =
        dcc_mcp_version.ok_or_else(|| io::Error::other("official Skill has no version"))?;
    self_update::version::bump_is_greater(version, version).map_err(io::Error::other)?;
    Ok(Some(version.to_owned()))
}

fn refresh_one(
    directory: &Path,
    source: &Path,
    version: &str,
    files: &[sku::SkillFile],
) -> io::Result<Option<bool>> {
    if official_version(directory)?.is_none() {
        return Ok(None);
    }
    let parent = directory
        .parent()
        .ok_or_else(|| io::Error::other("installed Skill has no parent directory"))?;
    let _lock = super::lock_installation(parent)?;
    let Some(installed_version) = official_version(directory)? else {
        return Ok(None);
    };
    if !self_update::version::bump_is_greater(&installed_version, version)
        .map_err(io::Error::other)?
    {
        return Ok(Some(false));
    }

    let mut changes = BundleChanges::default();
    for file in files {
        let relative = &file.path;
        let parent = relative.parent().expect("canonical Skill file path");
        changes
            .directories
            .extend(sku::missing_directories(directory, parent)?);
        let destination = directory.join(relative);
        if !sku::existing_file(&destination)? || sha256_file(&destination)? != file.sha256 {
            changes.replacements.push(relative.to_path_buf());
        }
    }
    let inventory = parent.join(INVENTORY);
    let previous = installed_inventory(&inventory)?;
    for file in previous.iter().flatten() {
        if files.iter().any(|current| current.path == file.path) {
            continue;
        }
        let relative_parent = file.path.parent().expect("canonical Skill file path");
        let destination = directory.join(&file.path);
        if sku::missing_directories(directory, relative_parent)?.is_empty()
            && sku::existing_file(&destination)?
            && sha256_file(&destination)? == file.sha256
        {
            changes.retirements.push(file.path.clone());
        }
    }
    let refreshed = !changes.replacements.is_empty() || !changes.retirements.is_empty();
    if !refreshed && previous.as_deref() == Some(files) {
        return Ok(Some(false));
    }
    changes.directories.sort_unstable();
    changes.directories.dedup();
    // Publish the entry point after its packaged scripts and references.
    changes
        .replacements
        .sort_by_key(|path| path == Path::new(SKILL_DOCUMENT));
    let backup = self_update::TempDir::new_in(directory)?;
    let next_inventory = backup.path().join(INVENTORY);
    fs::write(&next_inventory, serde_json::to_vec(files)?)?;
    let mut transaction = FileTransaction::prepare(directory, backup.path(), &changes)?;
    let result = transaction
        .apply(source, &changes, replace_companion_binary)
        .and_then(|()| fs::rename(next_inventory, inventory));
    if let Err(error) = result {
        if !transaction.rollback() {
            let retained = backup.keep();
            return Err(io::Error::other(format!(
                "{error}; recovery files retained in {}",
                retained.display()
            )));
        }
        return Err(error);
    }
    Ok(Some(refreshed))
}

#[cfg(test)]
mod tests;
