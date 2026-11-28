use std::collections::HashSet;
use std::path::PathBuf;

use super::*;

fn sample_files(multi_root: bool) -> Vec<IndexedFile> {
    let root = PathBuf::from("/workspace/warp");
    vec![
        IndexedFile::new(root.clone(), "src/main.rs".to_string(), multi_root),
        IndexedFile::new(
            root.clone(),
            "app/src/workspace/view/left_panel.rs".to_string(),
            multi_root,
        ),
        IndexedFile::new(
            root.clone(),
            "app/src/workspace/view/global_search/view.rs".to_string(),
            multi_root,
        ),
        IndexedFile::new(root, "Cargo.toml".to_string(), multi_root),
    ]
}

#[test]
fn prioritizes_filename_matches_and_parses_line_column() {
    let files = sample_files(false);
    let opened = HashSet::new();

    let results = filter_and_rank_files(&files, "left_panel:42:7", &opened, 50);
    assert_eq!(results.len(), 1);
    assert_eq!(
        results[0].display_path,
        "app/src/workspace/view/left_panel.rs"
    );
    let line_col = results[0].line_and_column_arg.expect("expected line:col");
    assert_eq!(line_col.line_num, 42);
    assert_eq!(line_col.column_num, Some(7));
}

#[test]
fn empty_query_ranks_opened_files_first() {
    let files = sample_files(false);
    let mut opened = HashSet::new();
    opened.insert(PathBuf::from("/workspace/warp/src/main.rs"));

    let results = filter_and_rank_files(&files, "", &opened, 50);
    assert_eq!(results.len(), 4);
    assert_eq!(results[0].display_path, "src/main.rs");
}

#[test]
fn multi_root_prefixes_root_directory_name() {
    let files = sample_files(true);
    assert_eq!(files[0].display_path, "warp/src/main.rs");

    let results = filter_and_rank_files(&files, "warp main", &HashSet::new(), 50);
    assert_eq!(results.len(), 1);
    assert_eq!(
        results[0].full_path,
        PathBuf::from("/workspace/warp/src/main.rs")
    );
}

#[test]
fn skips_overly_broad_wildcards() {
    let files = sample_files(false);
    assert!(filter_and_rank_files(&files, "*", &HashSet::new(), 50).is_empty());
    assert!(filter_and_rank_files(&files, "**", &HashSet::new(), 50).is_empty());
}
