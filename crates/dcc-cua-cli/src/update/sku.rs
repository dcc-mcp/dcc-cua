//! Stage the runtime files and router Skill from a verified release archive.

use std::collections::HashSet;
use std::fs::{self, File, Metadata};
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use super::{MAX_BINARY_BYTES, UpdateResult, companion_binary_names, sha256_file};

pub(super) const SKILL_PREFIX: &str = "assets/agent-skills/dcc-cua";
const MAX_UNPACKED_BYTES: u64 = 512 * 1024 * 1024;
const MAX_ENTRIES: usize = 4096;

#[derive(serde::Deserialize, serde::Serialize, PartialEq, Eq)]
pub(super) struct SkillFile {
    pub(super) path: PathBuf,
    pub(super) sha256: String,
}

pub(super) fn stage(
    archive: &Path,
    root: &Path,
    executable: &str,
    managed: bool,
) -> UpdateResult<Vec<SkillFile>> {
    let mut stage = Stage {
        root,
        executable,
        managed,
        seen: HashSet::new(),
        bytes: 0,
        skill_files: Vec::new(),
    };
    unpack(archive, &mut stage)?;
    Ok(stage.skill_files)
}

struct Stage<'a> {
    root: &'a Path,
    executable: &'a str,
    managed: bool,
    seen: HashSet<String>,
    bytes: u64,
    skill_files: Vec<SkillFile>,
}

impl Stage<'_> {
    fn add(
        &mut self,
        name: &str,
        directory: bool,
        size: u64,
        reader: impl Read,
    ) -> io::Result<Option<PathBuf>> {
        if directory {
            return Ok(None);
        }

        let skill_path = name
            .strip_prefix(SKILL_PREFIX)
            .and_then(|path| path.strip_prefix('/'));
        let runtime_file = name == self.executable || companion_binary_names().contains(&name);
        if skill_path.is_none()
            && !runtime_file
            && !(self.managed && super::receipt::package_file(name))
        {
            return Ok(None);
        }
        let key = if cfg!(windows) {
            name.to_ascii_lowercase()
        } else {
            name.to_owned()
        };
        if !canonical_path(name)
            || self.seen.len() >= MAX_ENTRIES
            || !self.seen.insert(key)
            || size > MAX_BINARY_BYTES
        {
            return Err(io::Error::other(format!(
                "invalid release archive entry {name:?}"
            )));
        }
        self.bytes += size;
        if self.bytes > MAX_UNPACKED_BYTES {
            return Err(io::Error::other(
                "staged release files exceed the 512 MiB limit",
            ));
        }

        let destination = self.root.join(name);
        fs::create_dir_all(destination.parent().expect("staged release file parent"))?;
        let mut output = File::create_new(&destination)?;
        if io::copy(&mut reader.take(size + 1), &mut output)? != size {
            return Err(io::Error::other("release entry size mismatch"));
        }
        if let Some(path) = skill_path {
            self.skill_files.push(SkillFile {
                path: path.into(),
                sha256: sha256_file(&destination)?,
            });
        }
        Ok(Some(destination))
    }
}

#[cfg(windows)]
fn unpack(path: &Path, stage: &mut Stage<'_>) -> UpdateResult<()> {
    let mut zip = zip::ZipArchive::new(File::open(path)?)?;
    for index in 0..zip.len() {
        let entry = zip.by_index(index)?;
        if entry.is_symlink() || entry.enclosed_name().is_none() {
            return Err("release ZIP contains an unsafe entry".into());
        }
        let name = entry.name()?.into_owned();
        stage.add(&name, entry.is_dir(), entry.size(), entry)?;
    }
    Ok(())
}

#[cfg(not(windows))]
fn unpack(path: &Path, stage: &mut Stage<'_>) -> UpdateResult<()> {
    let source = flate2::read::GzDecoder::new(File::open(path)?);
    for entry in tar::Archive::new(source).entries()? {
        let entry = entry?;
        let kind = entry.header().entry_type();
        if !kind.is_file() && !kind.is_dir() {
            return Err("release tarball contains an unsafe entry".into());
        }
        let name = std::str::from_utf8(&entry.path_bytes())?.to_owned();
        let size = entry.size();
        let mode = entry.header().mode()?;
        let destination = stage.add(&name, kind.is_dir(), size, entry)?;
        #[cfg(unix)]
        if let Some(destination) = destination {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(destination, fs::Permissions::from_mode(mode & 0o777))?;
        }
    }
    Ok(())
}

pub(super) fn canonical_path(name: &str) -> bool {
    name.split('/').all(|part| {
        !part.is_empty()
            && !part.ends_with(['.', ' '])
            && !part.chars().any(|c| {
                c.is_control() || matches!(c, '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|')
            })
    })
}

pub(super) fn linked(metadata: &Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        metadata.file_attributes() & 0x400 != 0 // FILE_ATTRIBUTE_REPARSE_POINT
    }
    #[cfg(not(windows))]
    metadata.file_type().is_symlink()
}

pub(super) fn existing_file(path: &Path) -> io::Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.is_file() && !linked(&metadata) => Ok(true),
        Ok(_) => Err(io::Error::other(
            "release destination is not a regular file",
        )),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error),
    }
}

// Check every existing ancestor before installing or retiring a managed path.
pub(super) fn missing_directories(root: &Path, relative: &Path) -> io::Result<Vec<PathBuf>> {
    let mut missing = Vec::new();
    let mut current = root.to_path_buf();
    for component in relative.components() {
        current.push(component);
        match fs::symlink_metadata(&current) {
            Ok(metadata) if metadata.is_dir() && !linked(&metadata) => {}
            Ok(_) => {
                return Err(io::Error::other(
                    "release path has a linked or non-directory parent",
                ));
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => missing.push(current.clone()),
            Err(error) => return Err(error),
        }
    }
    Ok(missing)
}

#[cfg(test)]
mod tests;
