use std::sync::Arc;

use serde::{Deserialize, Serialize};
use warpui::{AppContext, ModelContext, ViewHandle, WindowId};

use crate::mobile_remote_control::MobileRemoteControlModel;
use crate::pane_group::{PaneGroup, PaneId};
use crate::terminal::TerminalView;
use crate::terminal::cli_agent::CLIAgent;
use crate::terminal::cli_agent_sessions::{BlockedSource, CLIAgentSession, CLIAgentSessionStatus};
use crate::workspace::Workspace;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TerminalInputMode {
    ShellPrompt,
    Interactive,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoteCliAgentInfo {
    pub name: String,
    pub status: String,
    pub is_blocked: bool,
    pub message: Option<String>,
}

impl RemoteCliAgentInfo {
    pub fn from_session(session: &CLIAgentSession) -> Self {
        let name = cli_agent_display_name(session.agent).to_owned();
        let (status, is_blocked, message) = match &session.status {
            CLIAgentSessionStatus::InProgress => ("in_progress", false, None),
            CLIAgentSessionStatus::Success => ("success", false, None),
            CLIAgentSessionStatus::Cancelled => ("cancelled", false, None),
            CLIAgentSessionStatus::Failed { message, .. } => ("failed", false, message.clone()),
            CLIAgentSessionStatus::Blocked { message, source } => {
                let fallback = match source {
                    BlockedSource::PermissionRequest => "Waiting for approval",
                    BlockedSource::QuestionAsked => "Waiting for answer",
                    BlockedSource::NeedsInput => "Needs input",
                };
                (
                    "blocked",
                    true,
                    Some(
                        message
                            .clone()
                            .filter(|msg| !msg.trim().is_empty())
                            .unwrap_or_else(|| fallback.to_owned()),
                    ),
                )
            }
        };
        Self {
            name,
            status: status.to_owned(),
            is_blocked,
            message,
        }
    }
}

pub(crate) struct TerminalViewSnapshotData {
    pub title: String,
    pub cwd: Option<String>,
    pub git_branch: Option<String>,
    pub cols: usize,
    pub rows: usize,
    pub is_alt_screen: bool,
    pub mode: TerminalInputMode,
    pub cli_agent: Option<RemoteCliAgentInfo>,
    pub ansi: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RemotePaneInfo {
    pub pane_id: String,
    pub window_index: usize,
    pub tab_index: usize,
    pub pane_index: usize,
    pub title: String,
    pub cwd: Option<String>,
    pub git_branch: Option<String>,
    pub is_active: bool,
    pub cols: usize,
    pub rows: usize,
    pub is_alt_screen: bool,
    pub mode: TerminalInputMode,
    pub cli_agent: Option<RemoteCliAgentInfo>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RemoteTerminalSnapshot {
    pub pane: RemotePaneInfo,
    pub ansi: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum RemoteInputPayload {
    Raw { data: String },
    Command { text: String },
}

pub type PtyReadReceiver = async_broadcast::Receiver<Arc<Vec<u8>>>;
pub type SnapshotSubscription = (RemoteTerminalSnapshot, Option<PtyReadReceiver>);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BridgeError {
    PaneNotFound,
    NoWorkspace,
}

pub fn list_panes(ctx: &mut ModelContext<MobileRemoteControlModel>) -> Vec<RemotePaneInfo> {
    let entries = collect_terminal_panes(ctx);
    entries
        .into_iter()
        .map(|entry| {
            let data = entry.terminal_view.read(ctx, |view, app| {
                view.remote_control_terminal_state(false, app)
            });
            build_pane_info(&entry, &data)
        })
        .collect()
}

pub fn snapshot_and_subscribe(
    pane_id: &str,
    ctx: &mut ModelContext<MobileRemoteControlModel>,
) -> Result<SnapshotSubscription, BridgeError> {
    let entry = find_terminal_pane(pane_id, ctx).ok_or(BridgeError::PaneNotFound)?;
    // Activate PTY subscription before snapshotting so bytes arriving during snapshotting
    // are buffered rather than dropped.
    let rx = entry
        .terminal_view
        .read(ctx, |view, _| view.remote_control_subscribe_pty_reads());
    let data = entry.terminal_view.read(ctx, |view, app| {
        view.remote_control_terminal_state(true, app)
    });
    let pane = build_pane_info(&entry, &data);
    Ok((
        RemoteTerminalSnapshot {
            pane,
            ansi: data.ansi,
        },
        rx,
    ))
}

pub fn snapshot_only(
    pane_id: &str,
    ctx: &mut ModelContext<MobileRemoteControlModel>,
) -> Result<RemoteTerminalSnapshot, BridgeError> {
    let entry = find_terminal_pane(pane_id, ctx).ok_or(BridgeError::PaneNotFound)?;
    let data = entry.terminal_view.read(ctx, |view, app| {
        view.remote_control_terminal_state(true, app)
    });
    let pane = build_pane_info(&entry, &data);
    Ok(RemoteTerminalSnapshot {
        pane,
        ansi: data.ansi,
    })
}

pub fn send_input(
    pane_id: &str,
    payload: RemoteInputPayload,
    ctx: &mut ModelContext<MobileRemoteControlModel>,
) -> Result<(), BridgeError> {
    let entry = find_terminal_pane(pane_id, ctx).ok_or(BridgeError::PaneNotFound)?;
    entry.terminal_view.update(ctx, |view, ctx| match payload {
        RemoteInputPayload::Raw { data } => {
            view.write_viewer_bytes_to_pty(data.into_bytes(), ctx);
        }
        RemoteInputPayload::Command { text } => {
            view.remote_control_send_command(&text, ctx);
        }
    });
    Ok(())
}

pub fn create_new_tab(
    reference_pane_id: Option<&str>,
    ctx: &mut ModelContext<MobileRemoteControlModel>,
) -> Result<RemotePaneInfo, BridgeError> {
    let workspace =
        find_target_workspace(reference_pane_id, ctx).ok_or(BridgeError::NoWorkspace)?;
    let new_pane_id = workspace.update(ctx, |ws, ctx| {
        ws.add_terminal_tab(true, ctx);
        ws.active_tab_pane_group().as_ref(ctx).focused_pane_id(ctx)
    });
    let pane_id_str = new_pane_id.to_string();
    let entry = find_terminal_pane(&pane_id_str, ctx).ok_or(BridgeError::PaneNotFound)?;
    let data = entry.terminal_view.read(ctx, |view, app| {
        view.remote_control_terminal_state(false, app)
    });
    Ok(build_pane_info(&entry, &data))
}

struct TerminalPaneEntry {
    workspace: ViewHandle<Workspace>,
    window_index: usize,
    tab_index: usize,
    pane_index: usize,
    pane_id: PaneId,
    is_active: bool,
    terminal_view: ViewHandle<TerminalView>,
}

fn build_pane_info(entry: &TerminalPaneEntry, data: &TerminalViewSnapshotData) -> RemotePaneInfo {
    let title = if !data.title.trim().is_empty() {
        data.title.clone()
    } else if let Some(cwd) = &data.cwd {
        cwd.rsplit('/').next().unwrap_or(cwd).to_owned()
    } else {
        format!("Tab {}", entry.tab_index + 1)
    };
    RemotePaneInfo {
        pane_id: entry.pane_id.to_string(),
        window_index: entry.window_index,
        tab_index: entry.tab_index,
        pane_index: entry.pane_index,
        title,
        cwd: data.cwd.clone(),
        git_branch: data.git_branch.clone(),
        is_active: entry.is_active,
        cols: data.cols,
        rows: data.rows,
        is_alt_screen: data.is_alt_screen,
        mode: data.mode,
        cli_agent: data.cli_agent.clone(),
    }
}

fn find_target_workspace(
    reference_pane_id: Option<&str>,
    ctx: &AppContext,
) -> Option<ViewHandle<Workspace>> {
    if let Some(pane_id) = reference_pane_id.filter(|id| !id.is_empty())
        && let Some(entry) = find_terminal_pane(pane_id, ctx)
    {
        return Some(entry.workspace);
    }

    let mut window_ids: Vec<WindowId> = ctx.window_ids().collect();
    window_ids.sort_by_key(ToString::to_string);
    for window_id in window_ids {
        if let Some(workspace) = ctx
            .views_of_type::<Workspace>(window_id)
            .and_then(|workspaces| workspaces.first().cloned())
        {
            return Some(workspace);
        }
    }
    None
}

fn find_terminal_pane(pane_id: &str, ctx: &AppContext) -> Option<TerminalPaneEntry> {
    collect_terminal_panes(ctx)
        .into_iter()
        .find(|entry| entry.pane_id.to_string() == pane_id)
}

fn collect_terminal_panes(ctx: &AppContext) -> Vec<TerminalPaneEntry> {
    let mut window_ids: Vec<WindowId> = ctx.window_ids().collect();
    window_ids.sort_by_key(ToString::to_string);

    let mut result = Vec::new();
    for (window_index, window_id) in window_ids.into_iter().enumerate() {
        let Some(workspaces) = ctx.views_of_type::<Workspace>(window_id) else {
            continue;
        };
        let Some(workspace) = workspaces.first().cloned() else {
            continue;
        };
        let (active_tab_index, tabs): (usize, Vec<ViewHandle<PaneGroup>>) = workspace
            .read(ctx, |ws, _| {
                (ws.active_tab_index(), ws.tab_views().cloned().collect())
            });
        for (tab_index, pane_group) in tabs.into_iter().enumerate() {
            let (focused_pane_id, pane_ids) = pane_group.read(ctx, |pg, ctx| {
                (pg.focused_pane_id(ctx), pg.visible_pane_ids())
            });
            for (pane_index, pane_id) in pane_ids.into_iter().enumerate() {
                let terminal_view =
                    pane_group.read(ctx, |pg, ctx| pg.terminal_view_from_pane_id(pane_id, ctx));
                if let Some(terminal_view) = terminal_view {
                    result.push(TerminalPaneEntry {
                        workspace: workspace.clone(),
                        window_index,
                        tab_index,
                        pane_index,
                        pane_id,
                        is_active: tab_index == active_tab_index && pane_id == focused_pane_id,
                        terminal_view,
                    });
                }
            }
        }
    }
    result
}

pub(crate) fn normalize_crlf(input: &str) -> String {
    let mut out = String::with_capacity(input.len() + 32);
    let mut prev_cr = false;
    for ch in input.chars() {
        if ch == '\n' && !prev_cr {
            out.push('\r');
        }
        out.push(ch);
        prev_cr = ch == '\r';
    }
    out
}

pub(crate) fn truncate_utf8_tail(input: &str, max_bytes: usize) -> String {
    if input.len() <= max_bytes {
        return input.to_owned();
    }
    let mut start = input.len() - max_bytes;
    while start < input.len() && !input.is_char_boundary(start) {
        start += 1;
    }
    input[start..].to_owned()
}

fn cli_agent_display_name(agent: CLIAgent) -> &'static str {
    match agent {
        CLIAgent::Claude => "Claude Code",
        CLIAgent::Gemini => "Gemini CLI",
        CLIAgent::Codex => "Codex",
        CLIAgent::Amp => "Amp",
        CLIAgent::Droid => "Droid",
        CLIAgent::OpenCode => "OpenCode",
        CLIAgent::Copilot => "Copilot",
        CLIAgent::Pi => "Pi",
        CLIAgent::OhMyPi => "OhMyPi",
        CLIAgent::Auggie => "Auggie",
        CLIAgent::CursorCli => "Cursor CLI",
        CLIAgent::Goose => "Goose",
        CLIAgent::Hermes => "Hermes",
        CLIAgent::Vibe => "Vibe",
        CLIAgent::Antigravity => "Antigravity",
        CLIAgent::Grok => "Grok",
        CLIAgent::Kiro => "Kiro",
        CLIAgent::Muse => "Muse",
        CLIAgent::Trae => "TRAE CLI",
        CLIAgent::WarpTui => "Warp TUI",
        CLIAgent::Unknown => "CLI Agent",
    }
}
