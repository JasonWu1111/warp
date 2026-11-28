use std::cmp::Ordering;
use std::collections::HashSet;
use std::path::{Path, PathBuf};

use fuzzy_match::FuzzyMatchResult;
use warp_util::path::{CleanPathResult, LineAndColumnArg};

use crate::search::files::model::FileSearchModel;

pub const MAX_INDEXED_FILES: usize = 100_000;
pub const MAX_DISPLAY_RESULTS: usize = 200;
const OPENED_FILE_SCORE_BOOST: i64 = 100;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IndexedFile {
    pub root: PathBuf,
    pub full_path: PathBuf,
    pub relative_path: String,
    pub display_path: String,
}

impl IndexedFile {
    pub fn new(root: PathBuf, relative_path: String, multi_root: bool) -> Self {
        let full_path = root.join(&relative_path);
        let display_path = if multi_root {
            let root_name = root
                .file_name()
                .and_then(|name| name.to_str())
                .filter(|name| !name.is_empty())
                .unwrap_or("");
            if root_name.is_empty() {
                relative_path.clone()
            } else {
                format!("{root_name}/{relative_path}")
            }
        } else {
            relative_path.clone()
        };

        Self {
            root,
            full_path,
            relative_path,
            display_path,
        }
    }
}

#[derive(Clone, Debug)]
pub struct MatchedFile {
    pub full_path: PathBuf,
    pub display_path: String,
    pub match_result: FuzzyMatchResult,
    pub line_and_column_arg: Option<LineAndColumnArg>,
}

/// Filters and ranks indexed files against `raw_query`.
///
/// When `raw_query` is empty, recently opened files are shown first followed by
/// alphabetical order. When non-empty, files are fuzzy-matched by filename/path
/// using [`FileSearchModel::fuzzy_match_path`], with optional `:line[:col]`
/// suffix parsing.
pub fn filter_and_rank_files(
    files: &[IndexedFile],
    raw_query: &str,
    opened_files: &HashSet<PathBuf>,
    max_results: usize,
) -> Vec<MatchedFile> {
    if files.is_empty() || max_results == 0 {
        return Vec::new();
    }

    let trimmed = raw_query.trim();
    if trimmed.is_empty() {
        let mut ordered: Vec<(bool, &IndexedFile)> = files
            .iter()
            .map(|file| (opened_files.contains(&file.full_path), file))
            .collect();
        ordered.sort_by(|(a_open, a_file), (b_open, b_file)| {
            b_open
                .cmp(a_open)
                .then_with(|| a_file.display_path.cmp(&b_file.display_path))
        });

        return ordered
            .into_iter()
            .take(max_results)
            .map(|(_, file)| MatchedFile {
                full_path: file.full_path.clone(),
                display_path: file.display_path.clone(),
                match_result: FuzzyMatchResult {
                    score: 0,
                    matched_indices: Vec::new(),
                },
                line_and_column_arg: None,
            })
            .collect();
    }

    if FileSearchModel::should_skip_overly_broad_query(trimmed) {
        return Vec::new();
    }

    let query_without_trailing_colon = trimmed.strip_suffix(':').unwrap_or(trimmed);
    let parsed = CleanPathResult::with_line_and_column_number(query_without_trailing_colon);
    let query_path = parsed.path;
    let line_and_column_arg = parsed.line_and_column_num;

    let mut matches: Vec<MatchedFile> = files
        .iter()
        .filter_map(|file| {
            let mut match_result =
                FileSearchModel::fuzzy_match_path(&file.display_path, &query_path)?;
            if opened_files.contains(&file.full_path) {
                match_result.score += OPENED_FILE_SCORE_BOOST;
            }
            Some(MatchedFile {
                full_path: file.full_path.clone(),
                display_path: file.display_path.clone(),
                match_result,
                line_and_column_arg,
            })
        })
        .collect();

    matches.sort_by(|a, b| {
        b.match_result
            .score
            .cmp(&a.match_result.score)
            .then_with(|| a.display_path.len().cmp(&b.display_path.len()))
            .then_with(|| a.display_path.cmp(&b.display_path))
    });
    matches.truncate(max_results);
    matches
}

/// Deduplicates local roots by common ancestor so nested terminal directories
/// do not produce duplicate file entries.
pub fn dedup_local_roots(roots: &[PathBuf]) -> Vec<PathBuf> {
    let mut deduped = warp_util::path::group_roots_by_common_ancestor(roots).roots;
    deduped.sort_by(|a, b| {
        let a_str = a.to_string_lossy();
        let b_str = b.to_string_lossy();
        match a_str.cmp(&b_str) {
            Ordering::Equal => Path::cmp(a, b),
            other => other,
        }
    });
    deduped
}

#[cfg(test)]
#[path = "model_tests.rs"]
mod tests;
