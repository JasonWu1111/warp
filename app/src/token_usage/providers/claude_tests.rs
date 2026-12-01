use std::fs::{self, OpenOptions};
use std::io::Write;

use tempfile::tempdir;

use super::*;

#[test]
fn claude_dedupes_streaming_chunks_and_extracts_advisor_iterations() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("session.jsonl");
    let content = concat!(
        r#"{"type":"assistant","timestamp":"2026-12-01T10:00:00Z","sessionId":"s1","requestId":"r1","message":{"id":"m1","model":"claude-opus-5-5","usage":{"input_tokens":10,"cache_creation_input_tokens":100,"cache_read_input_tokens":500,"output_tokens":20,"cache_creation":{"ephemeral_1h_input_tokens":100}}}}"#,
        "\n",
        r#"{"type":"assistant","timestamp":"2026-12-01T10:00:02Z","sessionId":"s1","requestId":"r1","message":{"id":"m1","model":"claude-opus-5-5","usage":{"input_tokens":10,"cache_creation_input_tokens":100,"cache_read_input_tokens":500,"output_tokens":75,"output_tokens_details":{"thinking_tokens":30},"cache_creation":{"ephemeral_1h_input_tokens":100},"iterations":[{"type":"advisor_message","model":"claude-sonnet-4-6","input_tokens":50,"cache_read_input_tokens":200,"cache_creation_input_tokens":0,"output_tokens":40}]}}}"#,
        "\n",
        r#"{"type":"assistant","timestamp":"2026-12-01T10:01:00Z","sessionId":"s1","isSynthetic":true,"message":{"id":"m2","model":"<synthetic>","usage":{"input_tokens":999,"output_tokens":999}}}"#,
        "\n"
    );
    fs::write(&path, content).unwrap();

    let entry = scan_claude_file(&path, "fp1".to_owned(), None).unwrap();
    assert_eq!(entry.daily_buckets.len(), 2);

    let opus = entry
        .daily_buckets
        .iter()
        .find(|b| b.model == "claude-opus-5-5")
        .unwrap();
    assert_eq!(opus.counters.input_uncached, 10);
    assert_eq!(opus.counters.cache_write, 100);
    assert_eq!(opus.counters.cache_write_1h, 100);
    assert_eq!(opus.counters.cache_read, 500);
    assert_eq!(opus.counters.output, 75);
    assert_eq!(opus.counters.reasoning, 30);
    assert_eq!(opus.counters.total(), 685);

    let advisor = entry
        .daily_buckets
        .iter()
        .find(|b| b.model == "claude-sonnet-4-6")
        .unwrap();
    assert_eq!(advisor.counters.input_uncached, 50);
    assert_eq!(advisor.counters.cache_read, 200);
    assert_eq!(advisor.counters.output, 40);

    // Incremental append updating the same streaming message id should only add the delta.
    let mut file = OpenOptions::new().append(true).open(&path).unwrap();
    writeln!(
        file,
        r#"{{"type":"assistant","timestamp":"2026-12-01T10:00:05Z","sessionId":"s1","requestId":"r1","message":{{"id":"m1","model":"claude-opus-5-5","usage":{{"input_tokens":10,"cache_creation_input_tokens":100,"cache_read_input_tokens":500,"output_tokens":95}}}}}}"#
    )
    .unwrap();

    let updated = scan_claude_file(&path, "fp2".to_owned(), Some(&entry)).unwrap();
    let opus2 = updated
        .daily_buckets
        .iter()
        .find(|b| b.model == "claude-opus-5-5")
        .unwrap();
    assert_eq!(opus2.counters.output, 95);
    assert_eq!(opus2.counters.total(), 705);
}
