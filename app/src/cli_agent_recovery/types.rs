use chrono::{DateTime, Local};
use serde::{Deserialize, Serialize};
use warp_core::command::ExitCode;

use crate::ai::blocklist::SerializedBlockListItem;
use crate::terminal::CLIAgent;
use crate::terminal::model::block::{BlockId, SerializedBlock};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RecoverableAgent {
    Claude,
    Antigravity,
    Codex,
    Trae,
}

impl RecoverableAgent {
    pub fn from_cli_agent(agent: CLIAgent) -> Option<Self> {
        match agent {
            CLIAgent::Claude => Some(Self::Claude),
            CLIAgent::Antigravity => Some(Self::Antigravity),
            CLIAgent::Codex => Some(Self::Codex),
            CLIAgent::Trae => Some(Self::Trae),
            CLIAgent::Gemini
            | CLIAgent::Amp
            | CLIAgent::Droid
            | CLIAgent::OpenCode
            | CLIAgent::Copilot
            | CLIAgent::Pi
            | CLIAgent::OhMyPi
            | CLIAgent::Auggie
            | CLIAgent::CursorCli
            | CLIAgent::Goose
            | CLIAgent::Hermes
            | CLIAgent::Vibe
            | CLIAgent::Grok
            | CLIAgent::Kiro
            | CLIAgent::Muse
            | CLIAgent::WarpTui
            | CLIAgent::Unknown => None,
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            Self::Claude => "Claude Code",
            Self::Antigravity => "Antigravity",
            Self::Codex => "Codex",
            Self::Trae => "TRAE CLI",
        }
    }

    pub fn resume_command(self, session_id: Option<&str>) -> String {
        let trimmed = session_id.map(str::trim).filter(|s| !s.is_empty());
        match (self, trimmed) {
            (Self::Claude, Some(id)) => format!("claude --resume {id}"),
            (Self::Claude, None) => "claude --continue".to_owned(),
            (Self::Antigravity, Some(id)) => format!("agy --resume {id}"),
            (Self::Antigravity, None) => "agy --continue".to_owned(),
            (Self::Codex, Some(id)) => format!("codex resume {id}"),
            (Self::Codex, None) => "codex resume --last".to_owned(),
            (Self::Trae, Some(id)) => format!("traecli resume {id}"),
            (Self::Trae, None) => "traecli resume --last".to_owned(),
        }
    }

    /// Extracts an explicit session or conversation ID from an agent launch command line.
    pub fn extract_session_id_from_command(self, command: &str) -> Option<String> {
        let tokens: Vec<&str> = command
            .split_whitespace()
            .map(|t| t.trim_matches(['"', '\'']))
            .collect();
        match self {
            Self::Claude | Self::Antigravity => {
                for idx in 0..tokens.len() {
                    let tok = tokens[idx];
                    for prefix in ["--resume=", "--conversation="] {
                        if let Some(val) = tok.strip_prefix(prefix)
                            && is_plausible_session_id(val)
                        {
                            return Some(val.to_owned());
                        }
                    }
                    if matches!(tok, "--resume" | "-r" | "--conversation")
                        && let Some(&next) = tokens.get(idx + 1)
                        && is_plausible_session_id(next)
                    {
                        return Some(next.to_owned());
                    }
                }
                None
            }
            Self::Codex | Self::Trae => {
                let resume_idx = tokens.iter().position(|&t| t == "resume")?;
                for &tok in &tokens[resume_idx + 1..] {
                    if tok.starts_with('-') {
                        continue;
                    }
                    if is_plausible_session_id(tok) {
                        return Some(tok.to_owned());
                    }
                    break;
                }
                None
            }
        }
    }
}

pub fn is_plausible_session_id(value: &str) -> bool {
    !value.is_empty()
        && !value.starts_with('-')
        && value.len() <= 128
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InterruptedAgentSession {
    pub pane_uuid_hex: String,
    pub owner_warp_pid: u32,
    pub agent: RecoverableAgent,
    #[serde(default)]
    pub session_id: Option<String>,
    pub resume_command: String,
    #[serde(default)]
    pub cwd: Option<String>,
    #[serde(default)]
    pub summary: Option<String>,
    pub started_at_secs: i64,
    pub updated_at_secs: i64,
}

pub fn encode_pane_uuid(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{byte:02x}");
    }
    out
}

/// Builds a synthetic completed block injected at the end of a restored terminal pane so the
/// interrupted session's resume command stays permanently visible, copyable, and re-runnable.
pub fn build_recovery_serialized_block(
    session: &InterruptedAgentSession,
) -> SerializedBlockListItem {
    let ts = DateTime::from_timestamp(session.updated_at_secs, 0)
        .map(|dt| dt.with_timezone(&Local))
        .unwrap_or_else(Local::now);

    let mut lines = Vec::new();
    let header = match session
        .summary
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(summary) => format!(
            "\x1b[33;1mInterrupted {} session before WarpX restart\x1b[0m \x1b[2m· {summary}\x1b[0m",
            session.agent.display_name()
        ),
        None => format!(
            "\x1b[33;1mInterrupted {} session before WarpX restart\x1b[0m",
            session.agent.display_name()
        ),
    };
    lines.push(header);

    if let Some(id) = session.session_id.as_deref() {
        lines.push(format!("\x1b[2mSession ID:\x1b[0m {id}"));
    }
    if let Some(cwd) = session.cwd.as_deref() {
        lines.push(format!("\x1b[2mDirectory:\x1b[0m  {cwd}"));
    }
    lines.push(
        "\x1b[2mResume command pre-filled below — press Enter to continue, or re-run this block.\x1b[0m"
            .to_owned(),
    );

    let stylized_output = lines.join("\r\n").into_bytes();

    SerializedBlockListItem::Command {
        block: Box::new(SerializedBlock {
            id: BlockId::default(),
            stylized_command: session.resume_command.as_bytes().to_vec(),
            stylized_output,
            pwd: session.cwd.clone(),
            exit_code: ExitCode::default(),
            did_execute: true,
            start_ts: Some(ts),
            completed_ts: Some(ts),
            is_local: Some(true),
            ..SerializedBlock::default()
        }),
    }
}

#[cfg(test)]
#[path = "types_tests.rs"]
mod tests;
