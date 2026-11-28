use std::fs;
use std::io::Write;
use std::os::unix::ffi::OsStringExt;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use tempfile::NamedTempFile;
use warp_core::paths;

use crate::terminal::bootstrap;
use crate::terminal::shell::ShellType;

/// Represents a temporary file used for bootstrap.
pub struct TempBootstrapFile {
    temp_file: NamedTempFile,
}

impl TempBootstrapFile {
    pub fn new<C>(builder: tempfile::Builder, contents: C) -> std::io::Result<Self>
    where
        C: AsRef<[u8]>,
    {
        let mut file = builder.tempfile()?;
        file.write_all(contents.as_ref())?;
        file.flush()?;
        Ok(Self { temp_file: file })
    }

    pub fn path_as_bytes(&self) -> Option<Vec<u8>> {
        Some(
            self.temp_file
                .path()
                .to_path_buf()
                .into_os_string()
                .into_vec(),
        )
    }
}

impl TryFrom<NamedTempFile> for TempBootstrapFile {
    type Error = tempfile::PersistError;

    fn try_from(temp_file: NamedTempFile) -> Result<Self, Self::Error> {
        Ok(Self { temp_file })
    }
}

fn fnv1a_64(bytes: &[u8]) -> u64 {
    const OFFSET_BASIS: u64 = 0xcbf2_9ce4_8422_2325;
    const PRIME: u64 = 0x0000_0100_0000_01b3;
    let mut hash = OFFSET_BASIS;
    for &byte in bytes {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(PRIME);
    }
    hash
}

fn ensure_cached_bootstrap_file(
    cache_root: &Path,
    shell_name: &str,
    contents: &[u8],
) -> Option<PathBuf> {
    if cache_root.as_os_str().is_empty() {
        return None;
    }

    let bootstrap_dir = cache_root.join("bootstrap");
    let hash = fnv1a_64(contents);
    let target_path = bootstrap_dir.join(format!("{shell_name}-{hash:016x}.sh"));
    // `source_bootstrap_script` wraps the path in single quotes; fall back to
    // PTY write if the user's cache directory path contains a literal `'`.
    if target_path.as_os_str().as_encoded_bytes().contains(&b'\'') {
        return None;
    }

    if target_path.is_file() {
        return Some(target_path);
    }

    if let Err(err) = fs::create_dir_all(&bootstrap_dir) {
        log::warn!("Unable to create bootstrap cache directory: {err:#}");
        return None;
    }
    let _ = fs::set_permissions(&bootstrap_dir, fs::Permissions::from_mode(0o700));

    let mut temp_file = match tempfile::Builder::new()
        .prefix(&format!(".{shell_name}-{hash:016x}-"))
        .suffix(".tmp")
        .tempfile_in(&bootstrap_dir)
    {
        Ok(file) => file,
        Err(err) => {
            log::warn!("Unable to create temp cached bootstrap file: {err:#}");
            return None;
        }
    };

    if let Err(err) = temp_file
        .write_all(contents)
        .and_then(|()| temp_file.flush())
    {
        log::warn!("Unable to write cached bootstrap file: {err:#}");
        return None;
    }
    let _ = fs::set_permissions(temp_file.path(), fs::Permissions::from_mode(0o600));

    match temp_file.persist(&target_path) {
        Ok(_) => Some(target_path),
        Err(err) if target_path.is_file() => {
            log::debug!("Cached bootstrap file created concurrently: {err:#}");
            Some(target_path)
        }
        Err(err) => {
            log::warn!("Unable to persist cached bootstrap file: {err:#}");
            None
        }
    }
}

/// Returns the path to a content-hashed cached bootstrap file on Unix for local Zsh sessions,
/// avoiding writing and echoing the entire ~35 KB bootstrap script over the PTY on every new tab.
pub fn path_to_permanent_bootstrap_file(shell_type: ShellType) -> Option<Vec<u8>> {
    if shell_type != ShellType::Zsh {
        return None;
    }

    let bootstrap_bytes = bootstrap::script_for_shell(shell_type, &crate::ASSETS);
    let cache_root = paths::cache_dir();
    let path = ensure_cached_bootstrap_file(&cache_root, "zsh", &bootstrap_bytes)?;
    Some(path.into_os_string().into_vec())
}

#[cfg(test)]
#[path = "unix_tests.rs"]
mod tests;
