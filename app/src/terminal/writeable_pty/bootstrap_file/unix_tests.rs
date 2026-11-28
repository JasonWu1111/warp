use std::fs;
use std::os::unix::fs::PermissionsExt;

use super::*;

#[test]
fn caches_and_reuses_bootstrap_file_by_content_hash() {
    let dir = tempfile::tempdir().unwrap();
    let contents = b"echo hello warp\n";

    let first = ensure_cached_bootstrap_file(dir.path(), "zsh", contents).unwrap();
    assert!(first.is_file());
    assert_eq!(fs::read(&first).unwrap(), contents);
    assert_eq!(
        fs::metadata(&first).unwrap().permissions().mode() & 0o777,
        0o600
    );

    let second = ensure_cached_bootstrap_file(dir.path(), "zsh", contents).unwrap();
    assert_eq!(first, second);

    let updated = ensure_cached_bootstrap_file(dir.path(), "zsh", b"echo updated\n").unwrap();
    assert_ne!(first, updated);
    assert_eq!(fs::read(&updated).unwrap(), b"echo updated\n");
}

#[test]
fn rejects_cache_paths_with_single_quotes_or_empty_root() {
    assert!(ensure_cached_bootstrap_file(Path::new(""), "zsh", b"echo hi").is_none());

    let dir = tempfile::tempdir().unwrap();
    let quoted_dir = dir.path().join("user's-cache");
    assert!(ensure_cached_bootstrap_file(&quoted_dir, "zsh", b"echo hi").is_none());
}
