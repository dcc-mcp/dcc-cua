//! One atomically replaced recovery archive for the previous native release.

use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use zip::write::SimpleFileOptions;

use super::{bounded_executable, companion_binary_names, sha256_file, sku};

const ARCHIVE_NAME: &str = ".dcc-cua-previous.zip";
const METADATA_NAME: &str = "dcc-cua-backup.json";

#[derive(Clone, Copy)]
pub(super) struct ReleaseVersions<'a> {
    pub(super) running: &'a str,
    pub(super) target: &'a str,
}

#[derive(Deserialize, Serialize)]
struct ArchiveMetadata {
    product: String,
    schema: u32,
    previous_version: String,
    installed_version: String,
    installed_sha256: String,
}

pub(super) struct PreviousRelease {
    staged: PathBuf,
    destination: PathBuf,
}

impl PreviousRelease {
    pub(super) fn prepare(
        install_root: &Path,
        backup_root: &Path,
        executable_name: &str,
        replacement: &Path,
        versions: ReleaseVersions<'_>,
    ) -> io::Result<Option<Self>> {
        let destination = install_root.join(ARCHIVE_NAME);
        let tracked = read_metadata(&destination)?;
        let executable = install_root.join(executable_name);
        let mut current = versions.running;
        if let Some(tracked) = tracked.as_ref()
            && tracked.installed_version != current
            && sha256_file(&executable)? == tracked.installed_sha256
        {
            current = &tracked.installed_version;
        }
        if newer(versions.target, current)? {
            return Err(io::Error::other(
                "a newer dcc-cua release is already installed",
            ));
        }
        if !newer(current, versions.target)? {
            return Ok(None);
        }
        let staged = backup_root.join(ARCHIVE_NAME);
        let mut zip = zip::ZipWriter::new(File::create_new(&staged)?);
        add_file(&mut zip, &backup_root.join("current"), executable_name)?;
        for &name in companion_binary_names() {
            let path = install_root.join(name);
            if sku::existing_file(&path)? {
                add_file(&mut zip, &path, name)?;
            }
        }
        let metadata = ArchiveMetadata {
            product: "dcc-cua".into(),
            schema: 1,
            previous_version: current.into(),
            installed_version: versions.target.into(),
            installed_sha256: sha256_file(replacement)?,
        };
        zip.start_file(METADATA_NAME, SimpleFileOptions::default())?;
        zip.write_all(&serde_json::to_vec(&metadata)?)?;
        zip.finish()?.sync_all()?;
        Ok(Some(Self {
            staged,
            destination,
        }))
    }

    pub(super) fn publish(self) -> io::Result<()> {
        fs::rename(self.staged, self.destination)
    }
}

fn newer(current: &str, candidate: &str) -> io::Result<bool> {
    self_update::version::bump_is_greater(current, candidate).map_err(io::Error::other)
}

fn read_metadata(path: &Path) -> io::Result<Option<ArchiveMetadata>> {
    if !sku::existing_file(path)? {
        return Ok(None);
    }
    let mut archive = zip::ZipArchive::new(File::open(path)?)?;
    let mut data = Vec::new();
    archive
        .by_name(METADATA_NAME)?
        .take(4096)
        .read_to_end(&mut data)?;
    let metadata: ArchiveMetadata = serde_json::from_slice(&data)?;
    if metadata.product != "dcc-cua" || metadata.schema != 1 {
        return Err(io::Error::other("unrecognized dcc-cua recovery archive"));
    }
    Ok(Some(metadata))
}

fn add_file(zip: &mut zip::ZipWriter<File>, path: &Path, name: &str) -> io::Result<()> {
    bounded_executable(path)?;
    let options = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    #[cfg(unix)]
    let options = {
        use std::os::unix::fs::PermissionsExt;
        options.unix_permissions(fs::metadata(path)?.permissions().mode())
    };
    zip.start_file(name, options)?;
    io::copy(&mut File::open(path)?, zip)?;
    Ok(())
}

#[cfg(test)]
mod tests;
