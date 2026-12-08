#!/usr/bin/env python3
"""Verify immutable release sources, workflow artifacts, and provenance."""

from __future__ import annotations

import argparse
import hashlib
import json
import re
import shutil
import stat
import tarfile
import tempfile
import zipfile
from pathlib import Path, PurePosixPath

try:
    from scripts.path_safety import is_regular_unlinked_file
except ModuleNotFoundError:  # Direct execution from the scripts directory.
    from path_safety import is_regular_unlinked_file

try:
    from scripts.verify_release_assets import (
        RELEASE_TARGETS,
        expected_asset_names,
        verify_release_assets,
    )
except ModuleNotFoundError:  # Direct execution from the scripts directory.
    from verify_release_assets import (
        RELEASE_TARGETS,
        expected_asset_names,
        verify_release_assets,
    )

PROVENANCE_NAME = "dcc-cua-release-provenance-v1.json"
EXPECTED_BUILD_ARTIFACTS = (
    "dcc-cua-native-windows-x86_64",
    "dcc-cua-native-linux-x86_64",
    "dcc-cua-native-macos-aarch64",
    "dcc-cua-native-macos-x86_64",
)

_SHA_PATTERN = re.compile(r"^[0-9a-f]{40}$")
_DIGEST_PATTERN = re.compile(r"^[0-9a-f]{64}$")
_VERSION_PATTERN = re.compile(r"^\d+\.\d+\.\d+$")
_WINDOWS_DRIVE_PATH_PATTERN = re.compile(r"^[A-Za-z]:")
_SIGNING_FACT = {"status": "not_performed", "verification": "sha256_only"}
MAX_ARCHIVE_ENTRIES = 20_000
MAX_FILE_BYTES = 256 * 1024 * 1024
MAX_TOTAL_BYTES = 1024 * 1024 * 1024
MAX_COMPRESSION_RATIO = 1_000
_RELEASE_COMPONENTS = (
    (".", "v"),
    ("browser-extension/chrome", "dcc-cua-browser-extension-v"),
)
_NATIVE_DOCUMENTATION_MEMBERS = (
    "README.md",
    "README.zh-CN.md",
    "skills/cua-cli/SKILL.md",
    "skills/dcc-model-quality/SKILL.md",
    "skills/dcc-model-quality/references/host-tools.md",
    "skills/dcc-model-quality/scripts/check_obj.py",
)


def _require_sha(value: str, name: str) -> None:
    if _SHA_PATTERN.fullmatch(value) is None:
        raise ValueError(f"{name} must be a lowercase 40-character commit SHA")


def _normalize_digest(value: object) -> str:
    if not isinstance(value, str):
        raise TypeError("artifact digest must be a SHA-256 string")
    digest = value.removeprefix("sha256:").lower()
    if _DIGEST_PATTERN.fullmatch(digest) is None:
        raise ValueError("artifact digest must be a SHA-256 string")
    return digest


def changed_release_tags(before: object, after: object) -> tuple[str, ...]:
    """Return newly versioned component tags from one release-manifest change."""
    expected_keys = {key for key, _ in _RELEASE_COMPONENTS}
    if (
        not isinstance(before, dict)
        or not isinstance(after, dict)
        or set(before) != expected_keys
        or set(after) != expected_keys
    ):
        raise ValueError(
            "release manifest must contain exactly the reviewed components"
        )

    tags = []
    for key, prefix in _RELEASE_COMPONENTS:
        old_version = before.get(key)
        new_version = after.get(key)
        if (
            not isinstance(old_version, str)
            or not isinstance(new_version, str)
            or _VERSION_PATTERN.fullmatch(old_version) is None
            or _VERSION_PATTERN.fullmatch(new_version) is None
        ):
            raise ValueError("release manifest versions must use stable semver")
        if old_version == new_version:
            continue
        old_parts = tuple(int(part) for part in old_version.split("."))
        new_parts = tuple(int(part) for part in new_version.split("."))
        if new_parts <= old_parts:
            raise ValueError("release manifest version must increase")
        tags.append(f"{prefix}{new_version}")
    return tuple(tags)


def verify_release_source(
    *, head_sha: str, tag_sha: str, release_target: str, expected_sha: str
) -> None:
    for name, value in (
        ("head SHA", head_sha),
        ("tag SHA", tag_sha),
        ("release target", release_target),
        ("expected SHA", expected_sha),
    ):
        _require_sha(value, name)
    if {head_sha, tag_sha, release_target} != {expected_sha}:
        raise ValueError(
            "HEAD, peeled tag, and release target must bind one exact release source"
        )


def verify_workflow_artifact(
    metadata: object,
    *,
    expected_id: int,
    expected_digest: str,
    expected_name: str,
    expected_run_id: int,
    expected_head_sha: str,
) -> None:
    _require_sha(expected_head_sha, "expected artifact head SHA")
    if not isinstance(metadata, dict):
        raise TypeError("artifact metadata must be an object")
    if not isinstance(expected_id, int) or expected_id <= 0:
        raise ValueError("expected artifact ID must be positive")
    if metadata.get("id") != expected_id:
        raise ValueError("artifact ID does not match the immutable workflow output")
    if metadata.get("name") != expected_name:
        raise ValueError("artifact name does not match the immutable workflow output")
    if metadata.get("expired") is not False:
        raise ValueError("workflow artifact is expired or has unknown expiry state")
    if _normalize_digest(metadata.get("digest")) != _normalize_digest(expected_digest):
        raise ValueError("artifact digest does not match the immutable workflow output")
    workflow_run = metadata.get("workflow_run")
    if not isinstance(workflow_run, dict):
        raise TypeError("artifact metadata has no owning workflow run")
    if workflow_run.get("id") != expected_run_id:
        raise ValueError("artifact belongs to a different workflow run")
    if workflow_run.get("head_sha") != expected_head_sha:
        raise ValueError("artifact belongs to a different source commit")


def _sha256(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as stream:
        for chunk in iter(lambda: stream.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def _asset_facts(directory: Path, version: str) -> list[dict]:
    facts = []
    for target, extension in RELEASE_TARGETS:
        archive = directory / f"dcc-cua-{version}-{target}.{extension}"
        facts.append(
            {
                "target": target,
                "archive": archive.name,
                "size": archive.stat().st_size,
                "sha256": _sha256(archive),
                "checksum": archive.name + ".sha256",
                "install_manifest": f"dcc-cua-install-manifest-{target}.json",
                "signing": "not_performed",
            }
        )
    return facts


def native_build_artifact_facts(
    metadata: object, *, workflow_run_id: int, source_sha: str
) -> list[dict]:
    if not isinstance(metadata, dict) or not isinstance(
        metadata.get("artifacts"), list
    ):
        raise TypeError("workflow artifact listing must contain an artifacts list")
    artifacts = metadata["artifacts"]
    if metadata.get("total_count") != len(artifacts):
        raise ValueError("workflow artifact total does not match its listing")
    by_name = {}
    for artifact in artifacts:
        if not isinstance(artifact, dict) or not isinstance(artifact.get("name"), str):
            raise TypeError("workflow artifact entry is malformed")
        if artifact["name"] in by_name:
            raise ValueError("workflow artifact names must be unique")
        by_name[artifact["name"]] = artifact
    native_names = {name for name in by_name if name.startswith("dcc-cua-native-")}
    if native_names != set(EXPECTED_BUILD_ARTIFACTS):
        raise ValueError("native build artifact set does not match the release matrix")

    facts = []
    for name in EXPECTED_BUILD_ARTIFACTS:
        artifact = by_name[name]
        artifact_id = artifact.get("id")
        if not isinstance(artifact_id, int) or artifact_id <= 0:
            raise ValueError("workflow artifact ID must be positive")
        digest = _normalize_digest(artifact.get("digest"))
        verify_workflow_artifact(
            artifact,
            expected_id=artifact_id,
            expected_digest=digest,
            expected_name=name,
            expected_run_id=workflow_run_id,
            expected_head_sha=source_sha,
        )
        facts.append(
            {
                "name": name,
                "id": artifact_id,
                "sha256": digest,
                "workflow_run_id": workflow_run_id,
                "head_sha": source_sha,
            }
        )
    return facts


def verify_and_extract_artifact(
    archive: Path, expected_digest: str, output_directory: Path
) -> None:
    """Verify exact artifact ZIP transport bytes before extracting any content."""
    normalized_digest = _normalize_digest(expected_digest)
    if _sha256(archive) != normalized_digest:
        raise ValueError(
            "artifact transport digest does not match the reviewed identity"
        )

    try:
        with zipfile.ZipFile(archive) as bundle:
            members = _validated_zip_members(bundle, "artifact archive")

            output_directory.parent.mkdir(parents=True, exist_ok=True)
            with tempfile.TemporaryDirectory(
                prefix="dcc-cua-artifact-", dir=output_directory.parent
            ) as temporary:
                staged = Path(temporary)
                for member in members:
                    relative = PurePosixPath(member.filename.replace("\\", "/"))
                    destination = staged.joinpath(*relative.parts)
                    if member.is_dir():
                        destination.mkdir(parents=True, exist_ok=True)
                        continue
                    destination.parent.mkdir(parents=True, exist_ok=True)
                    with (
                        bundle.open(member) as source,
                        destination.open("wb") as target,
                    ):
                        _copy_bounded_zip_member(source, target, member.file_size)

                staged_paths = sorted(
                    staged.rglob("*"),
                    key=lambda path: (not path.is_dir(), len(path.parts), str(path)),
                )
                for staged_path in staged_paths:
                    relative = staged_path.relative_to(staged)
                    destination = output_directory / relative
                    if staged_path.is_dir():
                        if destination.exists() and not destination.is_dir():
                            raise ValueError("artifact extraction would replace a file")
                    elif destination.exists():
                        raise ValueError(
                            "artifact extraction would replace existing content"
                        )

                output_directory.mkdir(parents=True, exist_ok=True)
                for staged_path in staged_paths:
                    relative = staged_path.relative_to(staged)
                    destination = output_directory / relative
                    if staged_path.is_dir():
                        destination.mkdir(parents=True, exist_ok=True)
                    else:
                        destination.parent.mkdir(parents=True, exist_ok=True)
                        shutil.move(str(staged_path), destination)
    except (OSError, zipfile.BadZipFile) as exc:
        raise ValueError("invalid artifact transport archive") from exc


def _validated_zip_members(
    archive: zipfile.ZipFile, description: str
) -> list[zipfile.ZipInfo]:
    members = archive.infolist()
    if not any(not member.is_dir() for member in members):
        raise ValueError(f"{description} must contain at least one regular file")
    if len(members) > MAX_ARCHIVE_ENTRIES:
        raise ValueError(f"{description} exceeds the entry count limit")
    seen = set()
    total_size = 0
    for member in members:
        raw_name = member.filename.replace("\\", "/")
        relative = PurePosixPath(raw_name)
        if (
            not raw_name
            or any(
                _WINDOWS_DRIVE_PATH_PATTERN.match(part) is not None
                for part in relative.parts
            )
            or relative.is_absolute()
            or any(part in ("", ".", "..") for part in relative.parts)
        ):
            raise ValueError(f"{description} contains an unsafe path")
        identity = relative.as_posix().casefold()
        if identity in seen:
            raise ValueError(f"{description} contains duplicate paths")
        seen.add(identity)
        unix_mode = member.external_attr >> 16
        if stat.S_IFMT(unix_mode) == stat.S_IFLNK:
            raise ValueError(f"{description} contains a symbolic link")
        if member.is_dir():
            continue
        if member.file_size < 0 or member.file_size > MAX_FILE_BYTES:
            raise ValueError(f"{description} member exceeds the per-file size limit")
        total_size += member.file_size
        if total_size > MAX_TOTAL_BYTES:
            raise ValueError(f"{description} exceeds the total size limit")
        if member.file_size > 0 and (
            member.compress_size == 0
            or member.file_size > member.compress_size * MAX_COMPRESSION_RATIO
        ):
            raise ValueError(
                f"{description} member exceeds the compression ratio limit"
            )
    return members


def _copy_bounded_zip_member(source, target, expected_size: int) -> None:
    written = 0
    while True:
        chunk = source.read(min(1024 * 1024, expected_size - written + 1))
        if not chunk:
            break
        written += len(chunk)
        if written > expected_size:
            raise ValueError("ZIP member expanded beyond its declared size")
        if target is not None:
            target.write(chunk)
    if written != expected_size:
        raise ValueError("ZIP member size does not match its declaration")


def extension_archive_names(version: str) -> tuple[str, ...]:
    if _VERSION_PATTERN.fullmatch(version) is None:
        raise ValueError("browser extension version must use stable semver")
    return (
        f"dcc-cua-browser-extension-{version}-chrome.zip",
        f"dcc-cua-browser-extension-{version}-edge.zip",
        f"dcc-cua-browser-extension-{version}-firefox.zip",
        f"dcc-cua-browser-extension-{version}-firefox-sources.zip",
    )


def extension_asset_names(version: str) -> tuple[str, ...]:
    return tuple(
        name
        for archive in extension_archive_names(version)
        for name in (archive, archive + ".sha256")
    )


def _is_regular_unlinked_file(path: Path) -> bool:
    return is_regular_unlinked_file(path)


def _extension_archive_digests(directory: Path, version: str) -> dict[str, str]:
    digests: dict[str, str] = {}
    try:
        for name in extension_archive_names(version):
            path = directory / name
            if not _is_regular_unlinked_file(path):
                raise ValueError("browser extension archive is not a regular file")
            with zipfile.ZipFile(path) as archive:
                members = _validated_zip_members(
                    archive, f"browser extension asset {name}"
                )
                for member in members:
                    if member.is_dir():
                        continue
                    with archive.open(member) as source:
                        _copy_bounded_zip_member(source, None, member.file_size)
            digests[name] = _sha256(path)
    except ValueError:
        raise
    except (OSError, RuntimeError, zipfile.BadZipFile) as exc:
        raise ValueError("browser extension asset set contains an invalid ZIP") from exc
    return digests


def _extension_checksum(name: str, digest: str) -> str:
    return f"{digest}  {name}\n"


def _extension_file_names(directory: Path) -> set[str]:
    try:
        entries = list(directory.iterdir())
    except OSError as exc:
        raise ValueError("browser extension asset directory is unreadable") from exc
    if any(not _is_regular_unlinked_file(path) for path in entries):
        raise ValueError("browser extension asset set has missing or extra entries")
    return {path.name for path in entries}


def write_extension_checksums(directory: Path, version: str) -> None:
    """Complete updater sidecars without replacing existing publication inputs."""
    names = _extension_file_names(directory)
    if (
        not set(extension_archive_names(version)) <= names
        or not names <= set(extension_asset_names(version))
    ):
        raise ValueError("browser extension asset set has missing or extra entries")
    digests = _extension_archive_digests(directory, version)
    missing: list[tuple[Path, str]] = []
    for name, digest in digests.items():
        path = directory / (name + ".sha256")
        expected = _extension_checksum(name, digest)
        if path.name in names:
            if path.read_text(encoding="utf-8") != expected:
                raise ValueError("browser extension checksum does not match archive")
        else:
            missing.append((path, expected))
    for path, expected in missing:
        with path.open("x", encoding="utf-8", newline="\n") as stream:
            stream.write(expected)


def verify_extension_asset_set(directory: Path, version: str) -> None:
    """Validate exact ZIPs and legacy updater sidecars without writes."""
    if _extension_file_names(directory) != set(extension_asset_names(version)):
        raise ValueError("browser extension asset set has missing or extra entries")
    for name, digest in _extension_archive_digests(directory, version).items():
        checksum = directory / (name + ".sha256")
        if checksum.read_text(encoding="utf-8") != _extension_checksum(name, digest):
            raise ValueError("browser extension checksum does not match archive")


def verify_native_archive_documentation(archive_path: Path, source: Path) -> None:
    """Verify shipped native documentation members exactly match reviewed sources."""
    expected = {
        name: (source / Path(name)).read_bytes()
        for name in _NATIVE_DOCUMENTATION_MEMBERS
    }
    actual: dict[str, bytes] = {}
    try:
        if archive_path.name.endswith(".zip"):
            with zipfile.ZipFile(archive_path) as archive:
                for member in _validated_zip_members(
                    archive, f"native release archive {archive_path.name}"
                ):
                    name = PurePosixPath(member.filename).as_posix().removeprefix("./")
                    if name not in expected:
                        continue
                    if member.is_dir() or name in actual:
                        raise ValueError(
                            "native release documentation members are invalid"
                        )
                    with archive.open(member) as stream:
                        actual[name] = stream.read(len(expected[name]) + 1)
        elif archive_path.name.endswith(".tar.gz"):
            with tarfile.open(archive_path, "r:gz") as archive:
                for member in archive.getmembers():
                    name = PurePosixPath(member.name).as_posix().removeprefix("./")
                    if name not in expected:
                        continue
                    if not member.isfile() or name in actual:
                        raise ValueError(
                            "native release documentation members are invalid"
                        )
                    stream = archive.extractfile(member)
                    if stream is None:
                        raise ValueError(
                            "native release documentation members are invalid"
                        )
                    with stream:
                        actual[name] = stream.read(len(expected[name]) + 1)
        else:
            raise ValueError("native release archive format is unsupported")
    except ValueError:
        raise
    except (OSError, RuntimeError, tarfile.TarError, zipfile.BadZipFile) as exc:
        raise ValueError("native release archive is invalid") from exc
    if set(actual) != set(expected):
        raise ValueError("native release documentation members are missing")
    if actual != expected:
        raise ValueError("native release documentation content does not match source")


def _verify_published_assets(
    metadata: object,
    directory: Path,
    *,
    expected_names: tuple[str, ...],
    expected_tag: str,
    expected_target_sha: str,
) -> None:
    _require_sha(expected_target_sha, "expected published release target")
    local_entries = list(directory.iterdir())
    local_names = {
        path.name for path in local_entries if _is_regular_unlinked_file(path)
    }
    if local_names != set(expected_names) or any(
        not _is_regular_unlinked_file(path) for path in local_entries
    ):
        raise ValueError("published release local asset set has missing or extra files")
    if not isinstance(metadata, dict):
        raise TypeError("published release metadata must be an object")
    if metadata.get("tagName") != expected_tag:
        raise ValueError("published release tag does not match")
    if metadata.get("targetCommitish") != expected_target_sha:
        raise ValueError("published release target does not match the source commit")
    assets = metadata.get("assets")
    if not isinstance(assets, list):
        raise TypeError("published release assets must be a list")
    by_name = {}
    for asset in assets:
        if not isinstance(asset, dict) or not isinstance(asset.get("name"), str):
            raise TypeError("published release asset metadata is malformed")
        if asset["name"] in by_name:
            raise ValueError("published release asset names must be unique")
        by_name[asset["name"]] = asset
    if set(by_name) != set(expected_names):
        raise ValueError("published release asset set has missing or extra files")
    for name in expected_names:
        path = directory / name
        if not path.is_file():
            raise ValueError("published release local asset set is incomplete")
        asset = by_name[name]
        if asset.get("state") != "uploaded":
            raise ValueError("published release asset is not terminally uploaded")
        if asset.get("size") != path.stat().st_size:
            raise ValueError("published release asset size does not match")
        if _normalize_digest(asset.get("digest")) != _sha256(path):
            raise ValueError("published release asset digest does not match")


def verify_uploaded_native_release(
    metadata: object,
    directory: Path,
    *,
    version: str,
    tag: str,
    source_sha: str,
    workflow_head_sha: str | None = None,
) -> None:
    verify_release_provenance(
        directory,
        version=version,
        tag=tag,
        source_sha=source_sha,
        release_target_sha=source_sha,
        provenance_path=directory / PROVENANCE_NAME,
        workflow_head_sha=workflow_head_sha,
    )
    _verify_published_assets(
        metadata,
        directory,
        expected_names=(*expected_asset_names(version), PROVENANCE_NAME),
        expected_tag=tag,
        expected_target_sha=source_sha,
    )
def verify_uploaded_extension_release(
    metadata: object,
    directory: Path,
    *,
    version: str,
    tag: str,
    source_sha: str,
) -> None:
    verify_extension_asset_set(directory, version)
    _verify_published_assets(
        metadata,
        directory,
        expected_names=extension_asset_names(version),
        expected_tag=tag,
        expected_target_sha=source_sha,
    )


def verify_published_native_release(
    metadata: object,
    directory: Path,
    *,
    version: str,
    tag: str,
    source_sha: str,
    actual_latest_tag: str,
    workflow_head_sha: str | None = None,
) -> None:
    verify_uploaded_native_release(
        metadata, directory, version=version, tag=tag, source_sha=source_sha,
        workflow_head_sha=workflow_head_sha,
    )
    if actual_latest_tag != tag:
        raise ValueError("native GitHub Release must remain Latest")


def verify_published_extension_release(
    metadata: object,
    directory: Path,
    *,
    version: str,
    tag: str,
    source_sha: str,
    expected_latest_tag: str,
    actual_latest_tag: str,
) -> None:
    verify_uploaded_extension_release(
        metadata, directory, version=version, tag=tag, source_sha=source_sha,
    )
    if actual_latest_tag != expected_latest_tag or actual_latest_tag == tag:
        raise ValueError("browser extension release must not replace native Latest")


def build_release_provenance(
    directory: Path,
    *,
    version: str,
    tag: str,
    source_sha: str,
    release_target_sha: str,
    workflow_run_id: int,
    workflow_artifacts: object,
    workflow_head_sha: str | None = None,
) -> dict:
    if workflow_head_sha is None:
        workflow_head_sha = source_sha
    _require_sha(workflow_head_sha, "workflow head SHA")
    if _VERSION_PATTERN.fullmatch(version) is None or tag != f"v{version}":
        raise ValueError("release tag and version must identify one stable release")
    verify_release_source(
        head_sha=source_sha,
        tag_sha=source_sha,
        release_target=release_target_sha,
        expected_sha=source_sha,
    )
    if not isinstance(workflow_run_id, int) or workflow_run_id <= 0:
        raise ValueError("workflow run ID must be positive")
    verify_release_assets(directory, version)
    return {
        "schema_version": 1,
        "name": "dcc-cua",
        "version": version,
        "tag": tag,
        "source_commit": source_sha,
        "release_target_commit": release_target_sha,
        "workflow_run_id": workflow_run_id,
        "workflow_commit": workflow_head_sha,
        "signing": dict(_SIGNING_FACT),
        "assets": _asset_facts(directory, version),
        "build_artifacts": native_build_artifact_facts(
            workflow_artifacts,
            workflow_run_id=workflow_run_id,
            source_sha=workflow_head_sha,
        ),
    }


def write_release_provenance(path: Path, document: dict) -> None:
    path.write_text(
        json.dumps(document, indent=2, sort_keys=True) + "\n", encoding="utf-8"
    )


def verify_release_provenance(
    directory: Path,
    *,
    version: str,
    tag: str,
    source_sha: str,
    release_target_sha: str,
    provenance_path: Path,
    workflow_head_sha: str | None = None,
) -> None:
    if workflow_head_sha is None:
        workflow_head_sha = source_sha
    _require_sha(workflow_head_sha, "workflow head SHA")
    try:
        document = json.loads(provenance_path.read_text(encoding="utf-8"))
    except (OSError, UnicodeError, ValueError) as exc:
        raise ValueError("invalid release provenance") from exc
    verify_release_assets(directory, version, allowed_extras=(PROVENANCE_NAME,))
    expected_scalars = {
        "schema_version": 1,
        "name": "dcc-cua",
        "version": version,
        "tag": tag,
        "source_commit": source_sha,
        "release_target_commit": release_target_sha,
        "signing": _SIGNING_FACT,
    }
    if not isinstance(document, dict) or any(
        document.get(key) != value for key, value in expected_scalars.items()
    ):
        raise ValueError("release provenance identity or signing fact does not match")
    verify_release_source(
        head_sha=source_sha,
        tag_sha=source_sha,
        release_target=release_target_sha,
        expected_sha=source_sha,
    )
    if document.get("workflow_commit", source_sha) != workflow_head_sha:
        raise ValueError("release provenance workflow commit does not match")
    if document.get("assets") != _asset_facts(directory, version):
        raise ValueError("release provenance asset facts do not match release contents")
    workflow_run_id = document.get("workflow_run_id")
    build_artifacts = document.get("build_artifacts")
    if not isinstance(workflow_run_id, int) or workflow_run_id <= 0:
        raise ValueError("release provenance workflow run is invalid")
    if not isinstance(build_artifacts, list) or len(build_artifacts) != len(
        EXPECTED_BUILD_ARTIFACTS
    ):
        raise ValueError("release provenance build artifact facts are incomplete")
    names = []
    ids = []
    for artifact in build_artifacts:
        if not isinstance(artifact, dict):
            raise TypeError("release provenance build artifact fact is malformed")
        names.append(artifact.get("name"))
        ids.append(artifact.get("id"))
        if artifact.get("workflow_run_id") != workflow_run_id:
            raise ValueError("release provenance build artifact run does not match")
        if artifact.get("head_sha") != workflow_head_sha:
            raise ValueError("release provenance build artifact source does not match")
        if not isinstance(artifact.get("id"), int) or artifact["id"] <= 0:
            raise ValueError("release provenance build artifact ID is invalid")
        _normalize_digest(artifact.get("sha256"))
    if names != list(EXPECTED_BUILD_ARTIFACTS) or len(set(ids)) != len(ids):
        raise ValueError("release provenance build artifact identity does not match")


def _load_json(path: Path) -> object:
    try:
        return json.loads(path.read_text(encoding="utf-8"))
    except (OSError, UnicodeError, ValueError) as exc:
        raise ValueError(f"invalid JSON input: {path.name}") from exc


def main() -> None:
    parser = argparse.ArgumentParser()
    subparsers = parser.add_subparsers(dest="command", required=True)

    source = subparsers.add_parser("verify-source")
    source.add_argument("--head-sha", required=True)
    source.add_argument("--tag-sha", required=True)
    source.add_argument("--release-target", required=True)
    source.add_argument("--expected-sha", required=True)

    changed_tags = subparsers.add_parser("changed-tags")
    changed_tags.add_argument("--before", type=Path, required=True)
    changed_tags.add_argument("--after", type=Path, required=True)

    artifact = subparsers.add_parser("verify-artifact")
    artifact.add_argument("--metadata", type=Path, required=True)
    artifact.add_argument("--expected-id", type=int, required=True)
    artifact.add_argument("--expected-digest", required=True)
    artifact.add_argument("--expected-name", required=True)
    artifact.add_argument("--expected-run-id", type=int, required=True)
    artifact.add_argument("--expected-head-sha", required=True)

    extract = subparsers.add_parser("verify-extract")
    extract.add_argument("--archive", type=Path, required=True)
    extract.add_argument("--expected-digest", required=True)
    extract.add_argument("--output", type=Path, required=True)

    extension_assets = subparsers.add_parser("verify-extension-assets")
    extension_assets.add_argument("--directory", type=Path, required=True)
    extension_assets.add_argument("--version", required=True)

    extension_checksums = subparsers.add_parser("write-extension-checksums")
    extension_checksums.add_argument("--directory", type=Path, required=True)
    extension_checksums.add_argument("--version", required=True)

    native_docs = subparsers.add_parser("verify-native-docs")
    native_docs.add_argument("--archive", type=Path, required=True)
    native_docs.add_argument("--source", type=Path, required=True)

    native_plan = subparsers.add_parser("write-native-plan")
    native_plan.add_argument("--metadata", type=Path, required=True)
    native_plan.add_argument("--expected-run-id", type=int, required=True)
    native_plan.add_argument("--expected-head-sha", required=True)
    native_plan.add_argument("--output", type=Path, required=True)

    provenance = subparsers.add_parser("write-provenance")
    provenance.add_argument("--directory", type=Path, required=True)
    provenance.add_argument("--version", required=True)
    provenance.add_argument("--tag", required=True)
    provenance.add_argument("--source-sha", required=True)
    provenance.add_argument("--release-target-sha", required=True)
    provenance.add_argument("--workflow-run-id", type=int, required=True)
    provenance.add_argument("--workflow-artifacts", type=Path, required=True)
    provenance.add_argument("--output", type=Path, required=True)

    verify = subparsers.add_parser("verify-provenance")
    verify.add_argument("--directory", type=Path, required=True)
    verify.add_argument("--version", required=True)
    verify.add_argument("--tag", required=True)
    verify.add_argument("--source-sha", required=True)
    verify.add_argument("--release-target-sha", required=True)
    verify.add_argument("--provenance", type=Path, required=True)

    published_native = subparsers.add_parser("verify-published-native")
    published_native.add_argument("--metadata", type=Path, required=True)
    published_native.add_argument("--directory", type=Path, required=True)
    published_native.add_argument("--version", required=True)
    published_native.add_argument("--tag", required=True)
    published_native.add_argument("--source-sha", required=True)
    published_native.add_argument("--actual-latest-tag", required=True)

    published_extension = subparsers.add_parser("verify-published-extension")
    published_extension.add_argument("--metadata", type=Path, required=True)
    published_extension.add_argument("--directory", type=Path, required=True)
    published_extension.add_argument("--version", required=True)
    published_extension.add_argument("--tag", required=True)
    published_extension.add_argument("--source-sha", required=True)
    published_extension.add_argument("--expected-latest-tag", required=True)
    published_extension.add_argument("--actual-latest-tag", required=True)

    for command in ("write-provenance", "verify-provenance", "verify-published-native"):
        subparsers.choices[command].add_argument("--workflow-head-sha")

    args = parser.parse_args()
    if args.command == "changed-tags":
        for tag in changed_release_tags(
            _load_json(args.before), _load_json(args.after)
        ):
            print(tag)
    elif args.command == "verify-source":
        verify_release_source(
            head_sha=args.head_sha,
            tag_sha=args.tag_sha,
            release_target=args.release_target,
            expected_sha=args.expected_sha,
        )
    elif args.command == "verify-artifact":
        verify_workflow_artifact(
            _load_json(args.metadata),
            expected_id=args.expected_id,
            expected_digest=args.expected_digest,
            expected_name=args.expected_name,
            expected_run_id=args.expected_run_id,
            expected_head_sha=args.expected_head_sha,
        )
    elif args.command == "verify-extract":
        verify_and_extract_artifact(args.archive, args.expected_digest, args.output)
    elif args.command == "verify-extension-assets":
        verify_extension_asset_set(args.directory, args.version)
    elif args.command == "write-extension-checksums":
        write_extension_checksums(args.directory, args.version)
    elif args.command == "verify-native-docs":
        verify_native_archive_documentation(args.archive, args.source)
    elif args.command == "write-native-plan":
        facts = native_build_artifact_facts(
            _load_json(args.metadata),
            workflow_run_id=args.expected_run_id,
            source_sha=args.expected_head_sha,
        )
        args.output.write_text(
            json.dumps(facts, indent=2, sort_keys=True) + "\n", encoding="utf-8"
        )
    elif args.command == "write-provenance":
        document = build_release_provenance(
            args.directory,
            version=args.version,
            tag=args.tag,
            source_sha=args.source_sha,
            release_target_sha=args.release_target_sha,
            workflow_run_id=args.workflow_run_id,
            workflow_artifacts=_load_json(args.workflow_artifacts),
            workflow_head_sha=args.workflow_head_sha,
        )
        write_release_provenance(args.output, document)
    elif args.command == "verify-provenance":
        verify_release_provenance(
            args.directory,
            version=args.version,
            tag=args.tag,
            source_sha=args.source_sha,
            release_target_sha=args.release_target_sha,
            provenance_path=args.provenance,
            workflow_head_sha=args.workflow_head_sha,
        )
    elif args.command == "verify-published-native":
        verify_published_native_release(
            _load_json(args.metadata),
            args.directory,
            version=args.version,
            tag=args.tag,
            source_sha=args.source_sha,
            actual_latest_tag=args.actual_latest_tag,
            workflow_head_sha=args.workflow_head_sha,
        )
    else:
        verify_published_extension_release(
            _load_json(args.metadata),
            args.directory,
            version=args.version,
            tag=args.tag,
            source_sha=args.source_sha,
            expected_latest_tag=args.expected_latest_tag,
            actual_latest_tag=args.actual_latest_tag,
        )


if __name__ == "__main__":
    main()
