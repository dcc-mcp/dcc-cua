//! Keep a component-manager installation coherent on self-update.
//! A portable binary has no receipt and keeps its original small update scope.
use super::{BundleChanges, companion_binary_names, sha256_file, sku};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io::{self, Read};
use std::path::Path;

pub(super) const NAME: &str = ".dcc-cua-install-receipt.json";
const FILES: [&str; 5] = [
    "LICENSE",
    "THIRD_PARTY_LICENSES.md",
    "README.md",
    "README.zh-CN.md",
    ".mcp.json",
];
const DIRS: [&str; 5] = [
    "assets",
    "skills",
    "plugins",
    ".claude-plugin",
    ".codex-plugin",
];

pub(super) fn package_file(name: &str) -> bool {
    FILES.contains(&name)
        || name
            .split_once('/')
            .is_some_and(|(dir, _)| DIRS.contains(&dir))
}

#[derive(Deserialize, Serialize)]
struct Inventory {
    schema_version: u32,
    name: String,
    version: String,
    directories: BTreeSet<String>,
    files: Vec<Entry>,
}

#[derive(Deserialize, Serialize)]
struct Entry {
    path: String,
    sha256: String,
}

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

fn read(root: &Path) -> io::Result<Option<Inventory>> {
    let path = root.join(NAME);
    if !sku::existing_file(&path)? {
        return Ok(None);
    }
    let inv: Inventory = serde_json::from_reader(File::open(path)?.take(1024 * 1024))?;
    if inv.schema_version != 1
        || inv.name != "dcc-cua"
        || inv.files.len() > 4096
        || inv.files.iter().any(|e| {
            !sku::canonical_path(&e.path)
                || e.sha256.len() != 64
                || !e.sha256.bytes().all(|b| b.is_ascii_hexdigit())
        })
    {
        return Err(invalid("invalid dcc-cua managed installation receipt"));
    }
    Ok(Some(inv))
}

fn collect(
    staged: &Path,
    folder: &Path,
    files: &mut Vec<Entry>,
    directories: &mut BTreeSet<String>,
) -> io::Result<()> {
    for item in fs::read_dir(folder)? {
        let entry = item?;
        let path = entry.path();
        let relative = path
            .strip_prefix(staged)
            .map_err(io::Error::other)?
            .to_str()
            .ok_or_else(|| invalid("non-Unicode release path"))?
            .replace('\\', "/");
        let metadata = fs::symlink_metadata(&path)?;
        if sku::linked(&metadata) || !sku::canonical_path(&relative) {
            return Err(invalid("unsafe staged component"));
        }
        if metadata.is_dir() {
            directories.insert(relative);
            collect(staged, &path, files, directories)?;
        } else if metadata.is_file() {
            files.push(Entry {
                path: relative,
                sha256: sha256_file(&path)?,
            });
        } else {
            return Err(invalid("non-regular staged component"));
        }
    }
    Ok(())
}

pub(super) fn plan(
    root: &Path,
    staged: &Path,
    executable: &str,
    version: &str,
    changes: &mut BundleChanges,
) -> io::Result<()> {
    let Some(previous) = read(root)? else {
        return Ok(());
    };
    let mut next = Inventory {
        schema_version: 1,
        name: "dcc-cua".into(),
        version: version.into(),
        directories: BTreeSet::new(),
        files: Vec::new(),
    };
    collect(staged, staged, &mut next.files, &mut next.directories)?;
    next.files.sort_unstable_by(|a, b| a.path.cmp(&b.path));
    let required = FILES
        .iter()
        .chain(companion_binary_names())
        .copied()
        .chain([executable, "assets/agent-skills/dcc-cua/SKILL.md"]);
    if required
        .into_iter()
        .any(|path| !next.files.iter().any(|f| f.path == path))
        || DIRS.iter().any(|dir| !next.directories.contains(*dir))
    {
        return Err(invalid(
            "managed update requires a complete component archive",
        ));
    }
    let previous: BTreeMap<_, _> = previous
        .files
        .into_iter()
        .map(|item| (item.path, item.sha256))
        .collect();
    for file in &next.files {
        if file.path == executable || companion_binary_names().contains(&file.path.as_str()) {
            continue;
        }
        if !package_file(&file.path) {
            return Err(invalid("unexpected staged resource"));
        }
        let relative = Path::new(&file.path);
        let parent = relative
            .parent()
            .ok_or_else(|| invalid("missing resource parent"))?;
        changes
            .directories
            .extend(sku::missing_directories(root, parent)?);
        let destination = root.join(relative);
        if sku::existing_file(&destination)? {
            let existing = sha256_file(&destination)?;
            if existing == file.sha256 {
                continue;
            }
            if previous.get(&file.path) != Some(&existing) {
                return Err(invalid(
                    "managed update refused to overwrite an unowned or modified resource",
                ));
            }
        }
        changes.replacements.push(relative.into());
    }
    // Removed, unrecognized or edited local files never become deletion targets.
    // Only the signed-off release file set is claimed by the new receipt.
    changes.directories.sort_unstable();
    changes.directories.dedup();
    fs::write(staged.join(NAME), serde_json::to_vec_pretty(&next)?)?;
    changes.replacements.push(NAME.into());
    Ok(())
}
