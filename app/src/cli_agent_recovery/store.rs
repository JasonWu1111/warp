use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use chrono::Utc;
use serde::{Deserialize, Serialize};

use super::types::InterruptedAgentSession;

const STORE_VERSION: u32 = 1;
const STORE_FILENAME: &str = "interrupted_agent_sessions.json";
const MAX_STALE_AGE_SECS: i64 = 14 * 24 * 60 * 60;

#[derive(Debug, Clone, Serialize, Deserialize)]
struct RecoveryStoreFile {
    version: u32,
    #[serde(default)]
    sessions: BTreeMap<String, InterruptedAgentSession>,
}

impl Default for RecoveryStoreFile {
    fn default() -> Self {
        Self {
            version: STORE_VERSION,
            sessions: BTreeMap::new(),
        }
    }
}

pub fn store_file_path() -> Option<PathBuf> {
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .or_else(dirs::home_dir)?;
    Some(home.join(".warp-oss").join(STORE_FILENAME))
}

fn read_store(path: &Path) -> RecoveryStoreFile {
    let Ok(raw) = fs::read_to_string(path) else {
        return RecoveryStoreFile::default();
    };
    match serde_json::from_str::<RecoveryStoreFile>(&raw) {
        Ok(store) if store.version == STORE_VERSION => store,
        _ => RecoveryStoreFile::default(),
    }
}

fn write_store_atomically(path: &Path, store: &RecoveryStoreFile) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .with_context(|| format!("Failed to create recovery dir {}", parent.display()))?;
    }
    let payload = serde_json::to_vec(store).context("Failed to serialize recovery store")?;
    let tmp_path = path.with_extension(format!("json.tmp.{}", std::process::id()));
    fs::write(&tmp_path, payload)
        .with_context(|| format!("Failed to write temp recovery store {}", tmp_path.display()))?;
    fs::rename(&tmp_path, path)
        .with_context(|| format!("Failed to replace recovery store {}", path.display()))?;
    Ok(())
}

/// Loads sessions left behind by Warp processes that are no longer alive (e.g. after upgrade,
/// quit, or crash), ignoring sessions owned by other currently running Warp instances.
pub fn load_interrupted_sessions(
    path: &Path,
    current_pid: u32,
    is_pid_alive: impl Fn(u32) -> bool,
) -> BTreeMap<String, InterruptedAgentSession> {
    let now_secs = Utc::now().timestamp();
    let store = read_store(path);
    store
        .sessions
        .into_iter()
        .filter(|(_, session)| {
            session.owner_warp_pid != current_pid
                && now_secs.saturating_sub(session.updated_at_secs) <= MAX_STALE_AGE_SECS
                && !is_pid_alive(session.owner_warp_pid)
        })
        .collect()
}

/// Persists this process's live agent sessions while preserving entries owned by other running
/// Warp processes and unconsumed recovery entries that haven't expired yet.
pub fn sync_process_sessions(
    path: &Path,
    current_pid: u32,
    live_for_this_process: &BTreeMap<String, InterruptedAgentSession>,
    consumed_pane_uuids: &[String],
    is_pid_alive: impl Fn(u32) -> bool,
) -> Result<()> {
    let now_secs = Utc::now().timestamp();
    let mut store = read_store(path);

    // Drop stale expired records, consumed records, and previous records owned by this process.
    store.sessions.retain(|pane_uuid, session| {
        if consumed_pane_uuids.iter().any(|c| c == pane_uuid) {
            return false;
        }
        if session.owner_warp_pid == current_pid {
            return false;
        }
        if now_secs.saturating_sub(session.updated_at_secs) > MAX_STALE_AGE_SECS {
            return false;
        }
        // Keep entries from other live Warp instances as well as unconsumed dead-process entries
        // until the pane restores them or they expire.
        let _ = is_pid_alive(session.owner_warp_pid);
        true
    });

    for (pane_uuid, session) in live_for_this_process {
        store.sessions.insert(pane_uuid.clone(), session.clone());
    }

    write_store_atomically(path, &store)
}

/// Removes a single consumed recovery entry from disk after its tab has restored it.
pub fn remove_consumed_session(path: &Path, pane_uuid_hex: &str) -> Result<()> {
    let mut store = read_store(path);
    if store.sessions.remove(pane_uuid_hex).is_some() {
        write_store_atomically(path, &store)?;
    }
    Ok(())
}

#[cfg(test)]
#[path = "store_tests.rs"]
mod tests;
