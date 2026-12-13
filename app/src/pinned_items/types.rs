use std::path::Path;

use chrono::Utc;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// Encodes a terminal pane's raw session UUID bytes into a stable lowercase hex key.
pub fn encode_pane_uuid(uuid: &[u8]) -> String {
    let mut hex = String::with_capacity(uuid.len() * 2);
    for byte in uuid {
        use std::fmt::Write;
        let _ = write!(&mut hex, "{byte:02x}");
    }
    hex
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum PinnedItemKind {
    Text {
        content: String,
    },
    Url {
        url: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        label: Option<String>,
    },
    FilePath {
        path: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        line: Option<usize>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        column: Option<usize>,
    },
}

impl PinnedItemKind {
    /// Returns a cleaned item kind, or `None` if the underlying content is blank.
    pub fn normalized(self) -> Option<Self> {
        match self {
            Self::Text { content } => {
                if content.trim().is_empty() {
                    None
                } else {
                    Some(Self::Text { content })
                }
            }
            Self::Url { url, label } => {
                let url = url.trim().to_string();
                if url.is_empty() {
                    return None;
                }
                let label = label
                    .map(|l| collapse_whitespace(&l))
                    .filter(|l| !l.is_empty() && l != &url);
                Some(Self::Url { url, label })
            }
            Self::FilePath { path, line, column } => {
                let path = path.trim().to_string();
                if path.is_empty() {
                    None
                } else {
                    Some(Self::FilePath { path, line, column })
                }
            }
        }
    }

    pub fn is_link(&self) -> bool {
        matches!(self, Self::Url { .. } | Self::FilePath { .. })
    }

    pub fn kind_badge(&self) -> &'static str {
        match self {
            Self::Text { .. } => "Text",
            Self::Url { .. } => "Link",
            Self::FilePath { .. } => "File",
        }
    }

    /// Compact single-line label rendered inside a chip in the pinned bar.
    pub fn display_label(&self) -> String {
        match self {
            Self::Text { content } => {
                let first_line = content
                    .lines()
                    .map(str::trim)
                    .find(|line| !line.is_empty())
                    .unwrap_or_else(|| content.trim());
                collapse_whitespace(first_line)
            }
            Self::Url { url, label } => {
                if let Some(label) = label {
                    return label.clone();
                }
                let stripped = url
                    .strip_prefix("https://")
                    .or_else(|| url.strip_prefix("http://"))
                    .unwrap_or(url);
                stripped.trim_end_matches('/').to_string()
            }
            Self::FilePath { path, line, column } => {
                let compact_path = compact_file_path_label(path);
                append_line_col(&compact_path, *line, *column)
            }
        }
    }

    /// Exact string copied to the clipboard when copying this pinned item.
    pub fn copy_text(&self) -> String {
        match self {
            Self::Text { content } => content.clone(),
            Self::Url { url, .. } => url.clone(),
            Self::FilePath { path, .. } => path.clone(),
        }
    }

    /// Full untruncated body shown in hover previews and expanded rows.
    pub fn preview_body(&self) -> String {
        match self {
            Self::Text { content } => content.clone(),
            Self::Url { url, .. } => url.clone(),
            Self::FilePath { path, line, column } => append_line_col(path, *line, *column),
        }
    }

    /// Number of non-trivial lines for multi-line text snippets.
    pub fn text_line_count(&self) -> usize {
        match self {
            Self::Text { content } => content.lines().count().max(1),
            Self::Url { .. } | Self::FilePath { .. } => 1,
        }
    }

    /// Whether the item contains multi-line or long text that benefits from expanding in place.
    pub fn is_multiline_or_long(&self) -> bool {
        match self {
            Self::Text { content } => content.contains('\n') || content.chars().count() > 60,
            Self::Url { url, .. } => url.chars().count() > 60,
            Self::FilePath { path, .. } => path.chars().count() > 60,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PinnedItem {
    pub id: String,
    pub kind: PinnedItemKind,
    pub pinned_at_secs: i64,
}

impl PinnedItem {
    pub fn new(kind: PinnedItemKind) -> Self {
        Self {
            id: Uuid::new_v4().to_string(),
            kind,
            pinned_at_secs: Utc::now().timestamp(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PinInsertResult {
    Pinned(PinnedItem),
    AlreadyPinned(String),
    Empty,
}

fn collapse_whitespace(input: &str) -> String {
    input.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn compact_file_path_label(path: &str) -> String {
    let p = Path::new(path);
    let Some(file_name) = p.file_name().and_then(|n| n.to_str()) else {
        return path.to_string();
    };
    if let Some(parent_name) = p
        .parent()
        .and_then(Path::file_name)
        .and_then(|n| n.to_str())
        .filter(|name| !name.is_empty())
    {
        format!("{parent_name}/{file_name}")
    } else {
        file_name.to_string()
    }
}

fn append_line_col(base: &str, line: Option<usize>, column: Option<usize>) -> String {
    match (line, column) {
        (Some(l), Some(c)) => format!("{base}:{l}:{c}"),
        (Some(l), None) => format!("{base}:{l}"),
        _ => base.to_string(),
    }
}

#[cfg(test)]
#[path = "types_tests.rs"]
mod tests;
