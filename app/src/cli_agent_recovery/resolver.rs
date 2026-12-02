use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use chrono::Utc;
use diesel::connection::SimpleConnection;
use diesel::prelude::*;
use diesel::sql_types::{BigInt, Nullable, Text};
use serde::Deserialize;

use super::types::{RecoverableAgent, is_plausible_session_id};

const MAX_RECENT_FALLBACK_AGE_SECS: i64 = 10 * 60;

#[derive(Debug, Clone)]
pub struct ResolveSessionRequest {
    pub agent: RecoverableAgent,
    pub hook_session_id: Option<String>,
    pub running_command: Option<String>,
    pub shell_pid: Option<u32>,
    pub cwd: Option<String>,
}

/// Checks whether an OS process with the given PID currently exists.
pub fn is_process_alive(pid: u32) -> bool {
    if pid == 0 {
        return false;
    }
    #[cfg(unix)]
    {
        // SAFETY: `kill(pid, 0)` performs a liveness/permission check without delivering a signal.
        let rc = unsafe { libc::kill(pid as libc::pid_t, 0) };
        if rc == 0 {
            return true;
        }
        std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
    }
    #[cfg(not(unix))]
    {
        let mut system = sysinfo::System::new();
        let target = sysinfo::Pid::from_u32(pid);
        system.refresh_processes_specifics(
            sysinfo::ProcessesToUpdate::Some(&[target]),
            true,
            sysinfo::ProcessRefreshKind::nothing(),
        );
        system.process(target).is_some()
    }
}

/// Resolves the active session/conversation/thread ID for a running CLI agent using four
/// progressively broader layers:
/// 1. Hook-reported `session_id` (OSC 777 / plugin context)
/// 2. Explicit `--resume` / `resume <id>` flag parsed from the launch command line
/// 3. Direct descendant PID / open-file inspection of the pane's PTY process tree
/// 4. Bounded recent `cwd`-matched fallback in the agent's local metadata store
pub fn resolve_session_id(req: &ResolveSessionRequest) -> Option<String> {
    if let Some(id) = req
        .hook_session_id
        .as_deref()
        .map(str::trim)
        .filter(|s| is_plausible_session_id(s))
    {
        return Some(id.to_owned());
    }

    if let Some(cmd) = req.running_command.as_deref()
        && let Some(id) = req.agent.extract_session_id_from_command(cmd)
    {
        return Some(id);
    }

    let child_pids = req.shell_pid.map(descendant_pids).unwrap_or_default();

    if let Some(id) = resolve_via_descendant_pids(req.agent, &child_pids) {
        return Some(id);
    }

    if let Some(cwd) = req.cwd.as_deref() {
        return resolve_via_cwd_fallback(req.agent, cwd);
    }

    None
}

fn resolve_via_descendant_pids(agent: RecoverableAgent, pids: &[u32]) -> Option<String> {
    if pids.is_empty() {
        return None;
    }

    match agent {
        RecoverableAgent::Claude => {
            let sessions_dir = claude_config_dir()?.join("sessions");
            find_claude_session_id_by_pids(&sessions_dir, pids)
        }
        RecoverableAgent::Trae => {
            let locks_dir = home_dir()?
                .join(".trae")
                .join("cli")
                .join("thread-writer-locks");
            find_trae_session_id_by_pids(&locks_dir, pids)
        }
        RecoverableAgent::Antigravity => {
            for &pid in pids {
                for path in open_vnode_paths(pid) {
                    if let Some(id) = extract_agy_session_id_from_path(&path) {
                        return Some(id);
                    }
                }
            }
            None
        }
        RecoverableAgent::Codex => {
            for &pid in pids {
                for path in open_vnode_paths(pid) {
                    if let Some(id) = extract_codex_session_id_from_path(&path) {
                        return Some(id);
                    }
                }
            }
            None
        }
    }
}

fn resolve_via_cwd_fallback(agent: RecoverableAgent, cwd: &str) -> Option<String> {
    let now_secs = Utc::now().timestamp();
    match agent {
        RecoverableAgent::Claude => {
            let sessions_dir = claude_config_dir()?.join("sessions");
            find_claude_session_id_by_cwd(&sessions_dir, cwd, is_process_alive)
        }
        RecoverableAgent::Codex => {
            let db_path = codex_home_dir()?.join("state_5.sqlite");
            find_sqlite_thread_id_by_cwd(&db_path, cwd, now_secs, MAX_RECENT_FALLBACK_AGE_SECS)
        }
        RecoverableAgent::Trae => {
            let db_path = home_dir()?.join(".trae").join("cli").join("state_5.sqlite");
            find_sqlite_thread_id_by_cwd(&db_path, cwd, now_secs, MAX_RECENT_FALLBACK_AGE_SECS)
        }
        RecoverableAgent::Antigravity => {
            let db_path = home_dir()?
                .join(".gemini")
                .join("antigravity-cli")
                .join("conversation_summaries.db");
            find_agy_session_id_by_cwd(&db_path, cwd, now_secs, MAX_RECENT_FALLBACK_AGE_SECS)
        }
    }
}

fn home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .or_else(dirs::home_dir)
}

fn claude_config_dir() -> Option<PathBuf> {
    if let Some(raw) = std::env::var_os("CLAUDE_CONFIG_DIR")
        && !raw.is_empty()
    {
        return Some(PathBuf::from(raw));
    }
    Some(home_dir()?.join(".claude"))
}

fn codex_home_dir() -> Option<PathBuf> {
    if let Some(raw) = std::env::var_os("CODEX_HOME")
        && !raw.is_empty()
    {
        return Some(PathBuf::from(raw));
    }
    Some(home_dir()?.join(".codex"))
}

fn normalize_dir(path: &str) -> String {
    let trimmed = path.trim();
    if trimmed == "/" {
        return "/".to_owned();
    }
    trimmed.trim_end_matches('/').to_owned()
}

#[derive(Deserialize)]
struct ClaudeSessionFile {
    #[serde(default)]
    pid: Option<u32>,
    #[serde(rename = "sessionId", default)]
    session_id: Option<String>,
    #[serde(default)]
    cwd: Option<String>,
    #[serde(rename = "startedAt", default)]
    started_at: Option<i64>,
}

pub(crate) fn find_claude_session_id_by_pids(sessions_dir: &Path, pids: &[u32]) -> Option<String> {
    for &pid in pids {
        let path = sessions_dir.join(format!("{pid}.json"));
        let Ok(raw) = fs::read_to_string(&path) else {
            continue;
        };
        let Ok(parsed) = serde_json::from_str::<ClaudeSessionFile>(&raw) else {
            continue;
        };
        if let Some(id) = parsed
            .session_id
            .as_deref()
            .map(str::trim)
            .filter(|s| is_plausible_session_id(s))
        {
            return Some(id.to_owned());
        }
    }
    None
}

pub(crate) fn find_claude_session_id_by_cwd(
    sessions_dir: &Path,
    cwd: &str,
    is_alive: impl Fn(u32) -> bool,
) -> Option<String> {
    let target_cwd = normalize_dir(cwd);
    let entries = fs::read_dir(sessions_dir).ok()?;
    let mut best: Option<(i64, String)> = None;

    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("json") {
            continue;
        }
        let Ok(raw) = fs::read_to_string(&path) else {
            continue;
        };
        let Ok(parsed) = serde_json::from_str::<ClaudeSessionFile>(&raw) else {
            continue;
        };
        let Some(pid) = parsed.pid else {
            continue;
        };
        if !is_alive(pid) {
            continue;
        }
        let Some(entry_cwd) = parsed.cwd.as_deref() else {
            continue;
        };
        if normalize_dir(entry_cwd) != target_cwd {
            continue;
        }
        let Some(id) = parsed
            .session_id
            .as_deref()
            .map(str::trim)
            .filter(|s| is_plausible_session_id(s))
        else {
            continue;
        };
        let started_at = parsed.started_at.unwrap_or(0);
        if best.as_ref().is_none_or(|(ts, _)| started_at > *ts) {
            best = Some((started_at, id.to_owned()));
        }
    }

    best.map(|(_, id)| id)
}

#[derive(Deserialize)]
struct TraeLockOwner {
    #[serde(default)]
    pid: Option<u32>,
}

pub(crate) fn find_trae_session_id_by_pids(locks_dir: &Path, pids: &[u32]) -> Option<String> {
    let pid_set: HashSet<u32> = pids.iter().copied().collect();
    let entries = fs::read_dir(locks_dir).ok()?;
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(file_name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        let Some(thread_id) = file_name.strip_suffix(".owner.json") else {
            continue;
        };
        if !is_plausible_session_id(thread_id) {
            continue;
        }
        let Ok(raw) = fs::read_to_string(&path) else {
            continue;
        };
        let Ok(owner) = serde_json::from_str::<TraeLockOwner>(&raw) else {
            continue;
        };
        if owner.pid.is_some_and(|pid| pid_set.contains(&pid)) {
            return Some(thread_id.to_owned());
        }
    }
    None
}

/// Extracts an Antigravity conversation ID from an open vnode path such as
/// `.../antigravity-cli/presence/<conv_id>.lock` or `.../conversations/<conv_id>.db`.
pub(crate) fn extract_agy_session_id_from_path(path: &str) -> Option<String> {
    let p = Path::new(path);
    let parent_name = p.parent()?.file_name()?.to_str()?;
    let file_name = p.file_name()?.to_str()?;

    let candidate = match parent_name {
        "presence" => file_name.strip_suffix(".lock")?,
        "conversations" => file_name
            .strip_suffix(".db")
            .or_else(|| file_name.strip_suffix(".pb"))?,
        _ => return None,
    };

    if is_plausible_session_id(candidate) && candidate.len() >= 8 {
        Some(candidate.to_owned())
    } else {
        None
    }
}

/// Extracts the trailing UUID from a Codex rollout file path such as
/// `.../sessions/2026/04/20/rollout-2026-04-20T12-34-56-019d8f4b-1a2b-7c3d-8e4f-5a6b7c8d9e0f.jsonl`.
pub(crate) fn extract_codex_session_id_from_path(path: &str) -> Option<String> {
    let file_name = Path::new(path).file_name()?.to_str()?;
    let stem = file_name.strip_prefix("rollout-")?.strip_suffix(".jsonl")?;
    if stem.len() < 36 {
        return None;
    }
    let tail = &stem[stem.len() - 36..];
    if is_uuid_v_like(tail) {
        Some(tail.to_owned())
    } else {
        None
    }
}

fn is_uuid_v_like(s: &str) -> bool {
    let bytes = s.as_bytes();
    if bytes.len() != 36 {
        return false;
    }
    for (idx, &b) in bytes.iter().enumerate() {
        if matches!(idx, 8 | 13 | 18 | 23) {
            if b != b'-' {
                return false;
            }
        } else if !b.is_ascii_hexdigit() {
            return false;
        }
    }
    true
}

fn sqlite_readonly_uri(path: &Path) -> String {
    let raw = path.to_string_lossy();
    let mut escaped = String::with_capacity(raw.len() + 16);
    escaped.push_str("file:");
    for ch in raw.chars() {
        match ch {
            '?' => escaped.push_str("%3F"),
            '#' => escaped.push_str("%23"),
            _ => escaped.push(ch),
        }
    }
    escaped.push_str("?mode=ro");
    escaped
}

fn normalize_unix_secs(ts: i64) -> i64 {
    if ts.abs() >= 1_000_000_000_000 {
        ts / 1_000
    } else {
        ts
    }
}

#[derive(QueryableByName)]
struct ThreadRow {
    #[diesel(sql_type = Text)]
    id: String,
    #[diesel(sql_type = Nullable<BigInt>)]
    updated_at: Option<i64>,
}

pub(crate) fn find_sqlite_thread_id_by_cwd(
    db_path: &Path,
    cwd: &str,
    now_secs: i64,
    max_age_secs: i64,
) -> Option<String> {
    if !db_path.exists() {
        return None;
    }
    let uri = sqlite_readonly_uri(db_path);
    let mut conn = SqliteConnection::establish(&uri).ok()?;
    let _ = conn.batch_execute("PRAGMA busy_timeout = 100;");

    let target_cwd = normalize_dir(cwd);
    let rows = diesel::sql_query(
        "SELECT id, updated_at FROM threads WHERE cwd = ? ORDER BY updated_at DESC LIMIT 1",
    )
    .bind::<Text, _>(&target_cwd)
    .load::<ThreadRow>(&mut conn)
    .ok()?;

    let row = rows.into_iter().next()?;
    let updated_secs = normalize_unix_secs(row.updated_at.unwrap_or(0));
    if now_secs.saturating_sub(updated_secs) > max_age_secs {
        return None;
    }
    is_plausible_session_id(&row.id).then_some(row.id)
}

#[derive(QueryableByName)]
struct AgySummaryRow {
    #[diesel(sql_type = Text)]
    id: String,
    #[diesel(sql_type = Nullable<Text>)]
    workspace_uris: Option<String>,
    #[diesel(sql_type = Nullable<BigInt>)]
    last_modified_time: Option<i64>,
}

pub(crate) fn find_agy_session_id_by_cwd(
    db_path: &Path,
    cwd: &str,
    now_secs: i64,
    max_age_secs: i64,
) -> Option<String> {
    if !db_path.exists() {
        return None;
    }
    let uri = sqlite_readonly_uri(db_path);
    let mut conn = SqliteConnection::establish(&uri).ok()?;
    let _ = conn.batch_execute("PRAGMA busy_timeout = 100;");

    let target_cwd = normalize_dir(cwd);
    let rows = diesel::sql_query(
        "SELECT id, workspace_uris, last_modified_time FROM conversation_summaries ORDER BY last_modified_time DESC LIMIT 20",
    )
    .load::<AgySummaryRow>(&mut conn)
    .ok()?;

    for row in rows {
        let updated_secs = normalize_unix_secs(row.last_modified_time.unwrap_or(0));
        if now_secs.saturating_sub(updated_secs) > max_age_secs {
            continue;
        }
        let Some(uris) = row.workspace_uris.as_deref() else {
            continue;
        };
        if uris.contains(&target_cwd) && is_plausible_session_id(&row.id) {
            return Some(row.id);
        }
    }
    None
}

#[cfg(target_os = "macos")]
mod platform_proc {
    use std::collections::{HashSet, VecDeque};
    use std::ffi::CStr;
    use std::mem::size_of;
    use std::ptr;

    const MAX_DESCENDANT_DEPTH: usize = 4;
    const MAX_DESCENDANT_PIDS: usize = 64;
    const MAX_FDS_TO_INSPECT: usize = 512;
    const PROC_PIDFDVNODEPATHINFO: libc::c_int = 2;

    #[repr(C)]
    struct ProcFileInfo {
        fi_openflags: u32,
        fi_status: u32,
        fi_offset: libc::off_t,
        fi_type: i32,
        fi_guardflags: u32,
    }

    #[repr(C)]
    struct VnodeFdInfoWithPath {
        pfi: ProcFileInfo,
        pvip: libc::vnode_info_path,
    }

    unsafe extern "C" {
        fn proc_listchildpids(
            ppid: libc::c_int,
            buffer: *mut libc::c_void,
            buffersize: libc::c_int,
        ) -> libc::c_int;
        fn proc_pidinfo(
            pid: libc::c_int,
            flavor: libc::c_int,
            arg: u64,
            buffer: *mut libc::c_void,
            buffersize: libc::c_int,
        ) -> libc::c_int;
        fn proc_pidfdinfo(
            pid: libc::c_int,
            fd: libc::c_int,
            flavor: libc::c_int,
            buffer: *mut libc::c_void,
            buffersize: libc::c_int,
        ) -> libc::c_int;
    }

    fn direct_child_pids(ppid: u32) -> Vec<u32> {
        let mut buf = vec![0i32; 64];
        let buf_bytes = (buf.len() * size_of::<i32>()) as libc::c_int;
        // SAFETY: `buf` is valid for `buf_bytes` bytes; libproc writes `pid_t` values and returns
        // the number of PIDs written (or -1 on error).
        let count = unsafe {
            proc_listchildpids(
                ppid as libc::c_int,
                buf.as_mut_ptr().cast::<libc::c_void>(),
                buf_bytes,
            )
        };
        if count <= 0 {
            return Vec::new();
        }
        let n = (count as usize).min(buf.len());
        buf[..n]
            .iter()
            .filter_map(|&pid| u32::try_from(pid).ok().filter(|&p| p > 0))
            .collect()
    }

    pub fn descendant_pids(root_pid: u32) -> Vec<u32> {
        let mut result = Vec::new();
        let mut seen = HashSet::new();
        let mut queue = VecDeque::new();
        seen.insert(root_pid);
        queue.push_back((root_pid, 0usize));

        while let Some((pid, depth)) = queue.pop_front() {
            if depth >= MAX_DESCENDANT_DEPTH || result.len() >= MAX_DESCENDANT_PIDS {
                break;
            }
            for child in direct_child_pids(pid) {
                if seen.insert(child) {
                    result.push(child);
                    if result.len() >= MAX_DESCENDANT_PIDS {
                        break;
                    }
                    queue.push_back((child, depth + 1));
                }
            }
        }
        result
    }

    pub fn open_vnode_paths(pid: u32) -> Vec<String> {
        // SAFETY: Passing null buffer queries the required byte size from libproc.
        let required_bytes = unsafe {
            proc_pidinfo(
                pid as libc::c_int,
                libc::PROC_PIDLISTFDS,
                0,
                ptr::null_mut(),
                0,
            )
        };
        if required_bytes <= 0 {
            return Vec::new();
        }
        let fd_size = size_of::<libc::proc_fdinfo>();
        let fd_count = ((required_bytes as usize) / fd_size)
            .saturating_add(16)
            .min(MAX_FDS_TO_INSPECT);
        let mut fds = vec![
            // SAFETY: `proc_fdinfo` is a plain C struct of integer fields.
            unsafe { std::mem::zeroed::<libc::proc_fdinfo>() };
            fd_count
        ];
        let filled_bytes = unsafe {
            proc_pidinfo(
                pid as libc::c_int,
                libc::PROC_PIDLISTFDS,
                0,
                fds.as_mut_ptr().cast::<libc::c_void>(),
                (fds.len() * fd_size) as libc::c_int,
            )
        };
        if filled_bytes <= 0 {
            return Vec::new();
        }
        let actual_count = ((filled_bytes as usize) / fd_size).min(fds.len());
        let mut paths = Vec::new();

        for fd_info in &fds[..actual_count] {
            if fd_info.proc_fdtype != libc::PROX_FDTYPE_VNODE as u32 {
                continue;
            }
            // SAFETY: `VnodeFdInfoWithPath` is a plain C struct; zeroed before kernel writes it.
            let mut vnode_info: VnodeFdInfoWithPath = unsafe { std::mem::zeroed() };
            let rc = unsafe {
                proc_pidfdinfo(
                    pid as libc::c_int,
                    fd_info.proc_fd,
                    PROC_PIDFDVNODEPATHINFO,
                    (&mut vnode_info as *mut VnodeFdInfoWithPath).cast::<libc::c_void>(),
                    size_of::<VnodeFdInfoWithPath>() as libc::c_int,
                )
            };
            if rc <= 0 {
                continue;
            }
            // SAFETY: `vip_path` is a NUL-terminated fixed-size char buffer populated by the kernel.
            let cstr =
                unsafe { CStr::from_ptr(vnode_info.pvip.vip_path.as_ptr().cast::<libc::c_char>()) };
            if let Ok(path) = cstr.to_str()
                && !path.is_empty()
            {
                paths.push(path.to_owned());
            }
        }
        paths
    }
}

#[cfg(not(target_os = "macos"))]
mod platform_proc {
    pub fn descendant_pids(_root_pid: u32) -> Vec<u32> {
        Vec::new()
    }

    pub fn open_vnode_paths(_pid: u32) -> Vec<String> {
        Vec::new()
    }
}

fn descendant_pids(root_pid: u32) -> Vec<u32> {
    platform_proc::descendant_pids(root_pid)
}

fn open_vnode_paths(pid: u32) -> Vec<String> {
    platform_proc::open_vnode_paths(pid)
}

#[cfg(test)]
#[path = "resolver_tests.rs"]
mod tests;
