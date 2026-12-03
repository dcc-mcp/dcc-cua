use thiserror::Error;

pub const PIPE_PREFIX: &str = r"\\.\pipe\dcc-cua-uia-";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkerLaunchArgs {
    pub authorized_parent_pid: u32,
    pub pipe_name: String,
}

#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum AuthError {
    #[error(
        "missing --authorized-parent-pid; dcc-cua-uia may only be launched by an authorized dcc-cua parent process"
    )]
    MissingParentPid,
    #[error("invalid --authorized-parent-pid value `{0}`: expected a non-zero u32 process id")]
    InvalidParentPid(String),
    #[error("authorized parent pid cannot equal the worker's own pid ({0})")]
    SelfParentPid(u32),
    #[error("duplicate CLI flag `{0}`")]
    DuplicateFlag(String),
    #[error("unexpected CLI argument `{0}`")]
    UnexpectedArg(String),
    #[error("missing value for CLI flag `{0}`")]
    MissingValue(String),
    #[error(
        "invalid pipe name `{0}`: must start with `\\\\.\\pipe\\dcc-cua-uia-` and contain only safe ASCII tokens"
    )]
    InvalidPipeName(String),
    #[error("invalid Windows SID `{0}`")]
    InvalidSid(String),
}

pub fn default_pipe_name(authorized_parent_pid: u32, nonce: &str) -> Result<String, AuthError> {
    if authorized_parent_pid == 0 {
        return Err(AuthError::InvalidParentPid("0".to_owned()));
    }
    let pipe = format!("{PIPE_PREFIX}{authorized_parent_pid}-{nonce}");
    validate_pipe_name(&pipe)?;
    Ok(pipe)
}

pub fn validate_pipe_name(pipe_name: &str) -> Result<(), AuthError> {
    let Some(suffix) = pipe_name.strip_prefix(PIPE_PREFIX) else {
        return Err(AuthError::InvalidPipeName(pipe_name.to_owned()));
    };
    if suffix.is_empty()
        || suffix.len() > 128
        || !suffix
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
    {
        return Err(AuthError::InvalidPipeName(pipe_name.to_owned()));
    }
    Ok(())
}

pub fn parse_worker_args<I, S>(args: I, current_pid: u32) -> Result<WorkerLaunchArgs, AuthError>
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let mut iter = args.into_iter();
    let mut parent_pid: Option<u32> = None;
    let mut pipe_name: Option<String> = None;

    while let Some(raw) = iter.next() {
        let arg = raw.as_ref();
        match arg {
            "--authorized-parent-pid" => {
                if parent_pid.is_some() {
                    return Err(AuthError::DuplicateFlag(arg.to_owned()));
                }
                let value = iter
                    .next()
                    .ok_or_else(|| AuthError::MissingValue(arg.to_owned()))?;
                let parsed = parse_parent_pid(value.as_ref(), current_pid)?;
                parent_pid = Some(parsed);
            }
            "--pipe" => {
                if pipe_name.is_some() {
                    return Err(AuthError::DuplicateFlag(arg.to_owned()));
                }
                let value = iter
                    .next()
                    .ok_or_else(|| AuthError::MissingValue(arg.to_owned()))?;
                validate_pipe_name(value.as_ref())?;
                pipe_name = Some(value.as_ref().to_owned());
            }
            other if other.starts_with("--authorized-parent-pid=") => {
                if parent_pid.is_some() {
                    return Err(AuthError::DuplicateFlag(
                        "--authorized-parent-pid".to_owned(),
                    ));
                }
                let value = &other["--authorized-parent-pid=".len()..];
                let parsed = parse_parent_pid(value, current_pid)?;
                parent_pid = Some(parsed);
            }
            other if other.starts_with("--pipe=") => {
                if pipe_name.is_some() {
                    return Err(AuthError::DuplicateFlag("--pipe".to_owned()));
                }
                let value = &other["--pipe=".len()..];
                validate_pipe_name(value)?;
                pipe_name = Some(value.to_owned());
            }
            other => return Err(AuthError::UnexpectedArg(other.to_owned())),
        }
    }

    let authorized_parent_pid = parent_pid.ok_or(AuthError::MissingParentPid)?;
    let pipe_name = match pipe_name {
        Some(name) => name,
        None => default_pipe_name(authorized_parent_pid, "default")?,
    };

    Ok(WorkerLaunchArgs {
        authorized_parent_pid,
        pipe_name,
    })
}

fn parse_parent_pid(raw: &str, current_pid: u32) -> Result<u32, AuthError> {
    let pid = raw
        .parse::<u32>()
        .ok()
        .filter(|&pid| pid > 0)
        .ok_or_else(|| AuthError::InvalidParentPid(raw.to_owned()))?;
    if pid == current_pid {
        return Err(AuthError::SelfParentPid(pid));
    }
    Ok(pid)
}

/// Validates canonical Windows string SID syntax (`S-1-<authority>-<subauth>...`)
/// so untrusted or malformed SIDs can never inject SDDL tokens.
pub fn validate_windows_sid(sid: &str) -> Result<(), AuthError> {
    let mut parts = sid.split('-');
    if parts.next() != Some("S") {
        return Err(AuthError::InvalidSid(sid.to_owned()));
    }
    let Some(revision) = parts.next() else {
        return Err(AuthError::InvalidSid(sid.to_owned()));
    };
    if revision != "1" {
        return Err(AuthError::InvalidSid(sid.to_owned()));
    }
    let Some(authority) = parts.next() else {
        return Err(AuthError::InvalidSid(sid.to_owned()));
    };
    if authority.is_empty() || !authority.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(AuthError::InvalidSid(sid.to_owned()));
    }
    let mut sub_count = 0usize;
    for sub in parts {
        if sub.is_empty() || !sub.bytes().all(|byte| byte.is_ascii_digit()) {
            return Err(AuthError::InvalidSid(sid.to_owned()));
        }
        sub_count += 1;
    }
    if sub_count == 0 {
        return Err(AuthError::InvalidSid(sid.to_owned()));
    }
    Ok(())
}

/// Builds a current-user-only named pipe SDDL granting full access exclusively
/// to `owner_sid` at Medium integrity (`ME`), so a standard-user `dcc-cua.exe`
/// parent can connect to its UIAccess worker while Low-integrity sandboxed
/// processes (e.g., browser renderers) are blocked from opening or creating
/// pipe instances.
pub fn current_user_pipe_sddl(owner_sid: &str) -> Result<String, AuthError> {
    validate_windows_sid(owner_sid)?;
    Ok(format!("D:P(A;;GA;;;{owner_sid})S:(ML;;NW;;;ME)"))
}

/// Fail-closed peer identity check executed before parsing any bytes from a
/// named-pipe client.
pub fn client_identity_is_authorized(
    client_identity: Option<(u32, &str)>,
    authorized_parent_pid: u32,
    owner_sid: &str,
) -> bool {
    if authorized_parent_pid == 0 || validate_windows_sid(owner_sid).is_err() {
        return false;
    }
    match client_identity {
        Some((client_pid, client_sid)) => {
            client_pid == authorized_parent_pid && client_sid == owner_sid
        }
        None => false,
    }
}
