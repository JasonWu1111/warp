use std::fs;

use tempfile::tempdir;

use super::*;

#[test]
fn codex_computes_checkpoint_deltas_and_avoids_double_counting_cache() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("rollout.jsonl");
    let content = concat!(
        r#"{"timestamp":"2026-12-01T10:00:00Z","type":"session_meta","payload":{"id":"t1"}}"#,
        "\n",
        r#"{"timestamp":"2026-12-01T10:00:01Z","type":"turn_context","payload":{"model":"gpt-5.4"}}"#,
        "\n",
        r#"{"timestamp":"2026-12-01T10:00:05Z","type":"event_msg","payload":{"type":"token_count","info":{"total_token_usage":{"input_tokens":1000,"cached_input_tokens":400,"cache_write_input_tokens":100,"output_tokens":200,"reasoning_output_tokens":50,"total_tokens":1200},"last_token_usage":{"input_tokens":1000,"cached_input_tokens":400,"cache_write_input_tokens":100,"output_tokens":200,"reasoning_output_tokens":50,"total_tokens":1200}}}}"#,
        "\n",
        // Duplicate checkpoint must be ignored.
        r#"{"timestamp":"2026-12-01T10:00:06Z","type":"event_msg","payload":{"type":"token_count","info":{"total_token_usage":{"input_tokens":1000,"cached_input_tokens":400,"cache_write_input_tokens":100,"output_tokens":200,"reasoning_output_tokens":50,"total_tokens":1200},"last_token_usage":{"input_tokens":1000,"cached_input_tokens":400,"cache_write_input_tokens":100,"output_tokens":200,"reasoning_output_tokens":50,"total_tokens":1200}}}}"#,
        "\n",
        r#"{"timestamp":"2026-12-01T10:00:20Z","type":"event_msg","payload":{"type":"token_count","info":{"total_token_usage":{"input_tokens":2500,"cached_input_tokens":1400,"cache_write_input_tokens":100,"output_tokens":350,"reasoning_output_tokens":100,"total_tokens":2850},"last_token_usage":{"input_tokens":1500,"cached_input_tokens":1000,"cache_write_input_tokens":0,"output_tokens":150,"reasoning_output_tokens":50,"total_tokens":1650}}}}"#,
        "\n"
    );
    fs::write(&path, content).unwrap();

    let entry =
        scan_rollout_file(TokenUsageProvider::Codex, &path, "fp1".to_owned(), None).unwrap();
    assert_eq!(entry.daily_buckets.len(), 1);
    let c = entry.daily_buckets[0].counters;
    assert_eq!(entry.daily_buckets[0].model, "gpt-5.4");
    assert_eq!(c.input_uncached, 1000);
    assert_eq!(c.cache_read, 1400);
    assert_eq!(c.cache_write, 100);
    assert_eq!(c.output, 350);
    assert_eq!(c.reasoning, 100);
    assert_eq!(c.total(), 2850);
}

#[test]
fn trae_prefers_token_usage_record_and_ignores_token_count() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("rollout-trae.jsonl");
    let content = concat!(
        r#"{"timestamp":"2026-12-01T10:00:00Z","type":"session_meta","payload":{"id":"t1"}}"#,
        "\n",
        r#"{"timestamp":"2026-12-01T10:00:05Z","type":"token_usage_record","payload":{"model_identity":{"model":"GPT-6.1-Sol"},"response_id":"resp_1","usage":{"input_tokens":27179,"cache_creation_input_tokens":27176,"cached_input_tokens":0,"output_tokens":94,"reasoning_output_tokens":0,"total_tokens":27273}}}"#,
        "\n",
        // Matching token_count must NOT double count.
        r#"{"timestamp":"2026-12-01T10:00:06Z","type":"event_msg","payload":{"type":"token_count","info":{"total_token_usage":{"input_tokens":27179,"cache_creation_input_tokens":27176,"cached_input_tokens":0,"output_tokens":94,"reasoning_output_tokens":0,"total_tokens":27273},"last_token_usage":{"input_tokens":27179,"cache_creation_input_tokens":27176,"cached_input_tokens":0,"output_tokens":94,"reasoning_output_tokens":0,"total_tokens":27273}}}}"#,
        "\n",
        r#"{"timestamp":"2026-12-01T10:00:20Z","type":"token_usage_record","payload":{"model_identity":{"model":"GPT-6.1-Sol"},"response_id":"resp_2","usage":{"input_tokens":27398,"cache_creation_input_tokens":219,"cached_input_tokens":27176,"output_tokens":39,"reasoning_output_tokens":0,"total_tokens":27437}}}"#,
        "\n"
    );
    fs::write(&path, content).unwrap();

    let entry =
        scan_rollout_file(TokenUsageProvider::TraeCli, &path, "fp1".to_owned(), None).unwrap();
    assert_eq!(entry.daily_buckets.len(), 1);
    let c = entry.daily_buckets[0].counters;
    assert_eq!(entry.daily_buckets[0].model, "GPT-6.1-Sol");
    assert_eq!(c.input_uncached, 6);
    assert_eq!(c.cache_read, 27176);
    assert_eq!(c.cache_write, 27395);
    assert_eq!(c.output, 133);
    assert_eq!(c.total(), 54710);
}

#[test]
fn codex_suppresses_forked_ancestor_history_burst() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("fork.jsonl");
    let content = concat!(
        r#"{"timestamp":"2026-12-01T10:00:00.000Z","type":"session_meta","payload":{"id":"child","forked_from_id":"parent"}}"#,
        "\n",
        r#"{"timestamp":"2026-12-01T10:00:00.010Z","type":"turn_context","payload":{"model":"gpt-5.4"}}"#,
        "\n",
        // Copied burst 20ms after fork meta -> suppressed, establishes baseline.
        r#"{"timestamp":"2026-12-01T10:00:00.020Z","type":"event_msg","payload":{"type":"token_count","info":{"total_token_usage":{"input_tokens":5000,"cached_input_tokens":4000,"output_tokens":500,"total_tokens":5500},"last_token_usage":{"input_tokens":5000,"cached_input_tokens":4000,"output_tokens":500,"total_tokens":5500}}}}"#,
        "\n",
        // Real child turn 8s later -> only delta (1000 in, 100 out) counted.
        r#"{"timestamp":"2026-12-01T10:00:08.000Z","type":"event_msg","payload":{"type":"token_count","info":{"total_token_usage":{"input_tokens":6000,"cached_input_tokens":4800,"output_tokens":600,"total_tokens":6600},"last_token_usage":{"input_tokens":1000,"cached_input_tokens":800,"output_tokens":100,"total_tokens":1100}}}}"#,
        "\n"
    );
    fs::write(&path, content).unwrap();

    let entry =
        scan_rollout_file(TokenUsageProvider::Codex, &path, "fp1".to_owned(), None).unwrap();
    assert_eq!(entry.daily_buckets.len(), 1);
    let c = entry.daily_buckets[0].counters;
    assert_eq!(c.input_uncached, 200);
    assert_eq!(c.cache_read, 800);
    assert_eq!(c.output, 100);
    assert_eq!(c.total(), 1100);
}
