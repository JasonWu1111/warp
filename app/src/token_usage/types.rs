use chrono::{DateTime, Local, NaiveDate};
use pathfinder_color::ColorU;
use serde::{Deserialize, Serialize};
use thousands::Separable;
use warp_core::ui::Icon;

use crate::ai::blocklist::CLAUDE_ORANGE;
use crate::terminal::cli_agent::CLIAgent;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TokenUsageProvider {
    ClaudeCode,
    Antigravity,
    Codex,
    TraeCli,
}

impl TokenUsageProvider {
    pub const ALL: [Self; 4] = [
        Self::ClaudeCode,
        Self::Antigravity,
        Self::Codex,
        Self::TraeCli,
    ];

    pub fn display_name(self) -> &'static str {
        match self {
            Self::ClaudeCode => "Claude Code",
            Self::Antigravity => "Antigravity",
            Self::Codex => "Codex",
            Self::TraeCli => "TRAE CLI",
        }
    }

    pub fn cli_agent(self) -> CLIAgent {
        match self {
            Self::ClaudeCode => CLIAgent::Claude,
            Self::Antigravity => CLIAgent::Antigravity,
            Self::Codex => CLIAgent::Codex,
            Self::TraeCli => CLIAgent::Trae,
        }
    }

    pub fn icon(self) -> Option<Icon> {
        self.cli_agent().icon()
    }

    pub fn accent_color(self) -> ColorU {
        match self {
            Self::ClaudeCode => CLAUDE_ORANGE,
            Self::Antigravity => ColorU::new(66, 133, 244, 255),
            Self::Codex => ColorU::new(16, 163, 127, 255),
            Self::TraeCli => ColorU::new(50, 240, 140, 255),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TokenUsageRange {
    #[default]
    Today,
    Last7Days,
    Last30Days,
}

impl TokenUsageRange {
    pub const ALL: [Self; 3] = [Self::Today, Self::Last7Days, Self::Last30Days];

    pub fn label(self) -> &'static str {
        match self {
            Self::Today => "Today",
            Self::Last7Days => "7D",
            Self::Last30Days => "30D",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TokenDisplayMode {
    #[default]
    Total,
    Effective,
}

impl TokenDisplayMode {
    pub const ALL: [Self; 2] = [Self::Total, Self::Effective];

    pub fn label(self) -> &'static str {
        match self {
            Self::Total => "Total",
            Self::Effective => "Effective",
        }
    }
}

/// Normalized 5-channel token counts shared across all CLI agent providers.
///
/// `input_uncached`, `cache_read`, `cache_write`, and `output` are mutually exclusive so
/// `total()` never double-counts cache channels. `cache_write_1h` is a subset of `cache_write`,
/// and `reasoning` is a subset of `output`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TokenCounters {
    #[serde(default)]
    pub input_uncached: u64,
    #[serde(default)]
    pub cache_read: u64,
    #[serde(default)]
    pub cache_write: u64,
    #[serde(default)]
    pub cache_write_1h: u64,
    #[serde(default)]
    pub output: u64,
    #[serde(default)]
    pub reasoning: u64,
}

impl TokenCounters {
    pub fn total(self) -> u64 {
        self.input_uncached
            .saturating_add(self.cache_read)
            .saturating_add(self.cache_write)
            .saturating_add(self.output)
    }

    pub fn effective(self) -> u64 {
        self.input_uncached.saturating_add(self.output)
    }

    pub fn total_input(self) -> u64 {
        self.input_uncached
            .saturating_add(self.cache_read)
            .saturating_add(self.cache_write)
    }

    pub fn display_value(self, mode: TokenDisplayMode) -> u64 {
        match mode {
            TokenDisplayMode::Total => self.total(),
            TokenDisplayMode::Effective => self.effective(),
        }
    }

    pub fn cache_hit_ratio(self) -> Option<f64> {
        let total_input = self.total_input();
        if total_input == 0 {
            return None;
        }
        Some(self.cache_read as f64 / total_input as f64)
    }

    pub fn is_empty(self) -> bool {
        self.total() == 0
    }

    pub fn add_assign(&mut self, other: Self) {
        self.input_uncached = self.input_uncached.saturating_add(other.input_uncached);
        self.cache_read = self.cache_read.saturating_add(other.cache_read);
        self.cache_write = self.cache_write.saturating_add(other.cache_write);
        self.cache_write_1h = self.cache_write_1h.saturating_add(other.cache_write_1h);
        self.output = self.output.saturating_add(other.output);
        self.reasoning = self.reasoning.saturating_add(other.reasoning);
    }

    pub fn max_per_channel(self, other: Self) -> Self {
        Self {
            input_uncached: self.input_uncached.max(other.input_uncached),
            cache_read: self.cache_read.max(other.cache_read),
            cache_write: self.cache_write.max(other.cache_write),
            cache_write_1h: self.cache_write_1h.max(other.cache_write_1h),
            output: self.output.max(other.output),
            reasoning: self.reasoning.max(other.reasoning),
        }
    }

    pub fn saturating_sub(self, other: Self) -> Self {
        Self {
            input_uncached: self.input_uncached.saturating_sub(other.input_uncached),
            cache_read: self.cache_read.saturating_sub(other.cache_read),
            cache_write: self.cache_write.saturating_sub(other.cache_write),
            cache_write_1h: self.cache_write_1h.saturating_sub(other.cache_write_1h),
            output: self.output.saturating_sub(other.output),
            reasoning: self.reasoning.saturating_sub(other.reasoning),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelUsageEntry {
    pub model: String,
    pub counters: TokenCounters,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderUsageBreakdown {
    pub provider: TokenUsageProvider,
    pub totals: TokenCounters,
    pub models: Vec<ModelUsageEntry>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RangeUsageSummary {
    pub totals: TokenCounters,
    pub providers: Vec<ProviderUsageBreakdown>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TokenUsageSnapshot {
    pub today: RangeUsageSummary,
    pub last_7_days: RangeUsageSummary,
    pub last_30_days: RangeUsageSummary,
    pub last_updated: Option<DateTime<Local>>,
    pub has_loaded: bool,
    pub is_scanning: bool,
    pub scan_error: Option<String>,
}

impl TokenUsageSnapshot {
    pub fn for_range(&self, range: TokenUsageRange) -> &RangeUsageSummary {
        match range {
            TokenUsageRange::Today => &self.today,
            TokenUsageRange::Last7Days => &self.last_7_days,
            TokenUsageRange::Last30Days => &self.last_30_days,
        }
    }
}

/// Converts a UTC timestamp in milliseconds to a local calendar date.
pub fn local_date_from_timestamp_ms(timestamp_ms: i64) -> Option<NaiveDate> {
    DateTime::from_timestamp_millis(timestamp_ms).map(|dt| dt.with_timezone(&Local).date_naive())
}

/// Parses an RFC 3339 timestamp string to milliseconds since the Unix epoch.
pub fn parse_rfc3339_ms(raw: &str) -> Option<i64> {
    DateTime::parse_from_rfc3339(raw)
        .ok()
        .map(|dt| dt.timestamp_millis())
}

/// Formats a token count concisely for toolbar pills and summary rows (e.g. `2.4M`, `18.3K`).
pub fn format_compact_tokens(tokens: u64) -> String {
    if tokens >= 1_000_000_000 {
        format_scaled(tokens as f64 / 1_000_000_000.0, "B")
    } else if tokens >= 1_000_000 {
        format_scaled(tokens as f64 / 1_000_000.0, "M")
    } else if tokens >= 1_000 {
        format_scaled(tokens as f64 / 1_000.0, "K")
    } else {
        tokens.to_string()
    }
}

fn format_scaled(value: f64, suffix: &str) -> String {
    if value >= 100.0 {
        format!("{value:.0}{suffix}")
    } else if value >= 10.0 {
        format!("{value:.1}{suffix}")
    } else {
        let formatted = format!("{value:.2}");
        let trimmed = formatted.trim_end_matches('0').trim_end_matches('.');
        format!("{trimmed}{suffix}")
    }
}

pub fn format_exact_tokens(tokens: u64) -> String {
    tokens.separate_with_commas()
}

pub fn format_percent(ratio: f64) -> String {
    format!("{:.1}%", (ratio * 100.0).clamp(0.0, 100.0))
}

#[cfg(test)]
#[path = "types_tests.rs"]
mod tests;
