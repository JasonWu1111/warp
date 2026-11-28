use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use super::*;

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(prefix: &str) -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let id = COUNTER.fetch_add(1, Ordering::Relaxed);
        let path =
            std::env::temp_dir().join(format!("warp_ripgrep_{prefix}_{}_{id}", std::process::id()));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
        Self { path }
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

#[test]
fn collects_files_respecting_gitignore_and_skipping_dot_git() {
    let dir = TempDir::new("gitignore");
    let root = dir.path();

    fs::create_dir_all(root.join(".git")).unwrap();
    fs::write(root.join(".git/HEAD"), "ref: refs/heads/main\n").unwrap();
    fs::write(root.join(".gitignore"), "ignored_dir/\n*.log\n").unwrap();
    fs::create_dir_all(root.join("ignored_dir")).unwrap();
    fs::write(root.join("ignored_dir/secret.txt"), "skip").unwrap();
    fs::write(root.join("debug.log"), "skip").unwrap();
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(root.join("src/lib.rs"), "pub fn hi() {}").unwrap();
    fs::write(root.join(".env"), "FOO=bar").unwrap();

    let (files, truncated) = collect_local_files(&[root.to_path_buf()], 100);
    assert!(!truncated);

    let mut rels: Vec<String> = files.into_iter().map(|f| f.relative_path).collect();
    rels.sort();
    assert_eq!(rels, vec![".env", ".gitignore", "src/lib.rs"]);
}

#[test]
fn respects_max_files_cap() {
    let dir = TempDir::new("cap");
    let root = dir.path();
    for i in 0..10 {
        fs::write(root.join(format!("file_{i}.txt")), "hi").unwrap();
    }

    let (files, truncated) = collect_local_files(&[root.to_path_buf()], 4);
    assert_eq!(files.len(), 4);
    assert!(truncated);
}
