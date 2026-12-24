use std::os::unix::ffi::OsStringExt as _;
use std::path::PathBuf;

use super::*;

fn env(entries: &[(&str, &str)]) -> HashMap<OsString, OsString> {
    entries
        .iter()
        .map(|(name, value)| (OsString::from(name), OsString::from(value)))
        .collect()
}

#[test]
fn attach_message_lists_directory_then_variables_then_empty_line() {
    let message = encode_attach_message(
        Some(Path::new("/tmp/with space/项目")),
        &env(&[("WARP_FOCUS_URL", "warp://session/1?a=b")]),
    );
    assert_eq!(
        message.as_deref(),
        Some("/tmp/with space/项目\nWARP_FOCUS_URL=warp://session/1?a=b\n\n".as_bytes())
    );
}

#[test]
fn attach_message_without_directory_starts_with_empty_line() {
    assert_eq!(
        encode_attach_message(None, &HashMap::new()).as_deref(),
        Some(&b"\n\n"[..])
    );
}

#[test]
fn attach_message_rejects_values_a_terminal_would_alter() {
    let no_env = HashMap::new();
    let too_long = "a".repeat(MAX_ATTACH_LINE + 1);
    let not_utf8 = PathBuf::from(OsString::from_vec(vec![b'/', 0xff]));

    assert!(encode_attach_message(Some(Path::new("/tmp/new\nline")), &no_env).is_none());
    assert!(encode_attach_message(Some(Path::new("/tmp/\u{3}")), &no_env).is_none());
    assert!(encode_attach_message(Some(Path::new(&too_long)), &no_env).is_none());
    assert!(encode_attach_message(Some(&not_utf8), &no_env).is_none());
    assert!(encode_attach_message(None, &env(&[("KEY", "line one\nline two")])).is_none());
    for name in ["", "1KEY", "KEY-NAME", "KEY NAME"] {
        assert!(encode_attach_message(None, &env(&[(name, "value")])).is_none());
    }
}

#[test]
fn hook_is_detected_only_once_complete() {
    assert!(!contains_hook(b"echoed input"));
    assert!(!contains_hook(b"\x1b\\ \x1bP$d7b22"));
    assert!(contains_hook(b"echoed input \x1bP$d7b22\x1b\\"));
}
