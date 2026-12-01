use std::fs;

use diesel::connection::SimpleConnection;
use diesel::prelude::*;
use diesel::sql_types::{BigInt, Binary};
use tempfile::tempdir;

use super::*;

fn encode_varint(mut v: u64, out: &mut Vec<u8>) {
    loop {
        let mut byte = (v & 0x7f) as u8;
        v >>= 7;
        if v != 0 {
            byte |= 0x80;
        }
        out.push(byte);
        if v == 0 {
            break;
        }
    }
}

fn encode_varint_field(field: u32, v: u64, out: &mut Vec<u8>) {
    encode_varint(u64::from(field) << 3, out);
    encode_varint(v, out);
}

fn encode_bytes_field(field: u32, data: &[u8], out: &mut Vec<u8>) {
    encode_varint((u64::from(field) << 3) | 2, out);
    encode_varint(data.len() as u64, out);
    out.extend_from_slice(data);
}

#[test]
fn agy_reads_sqlite_protobuf_and_dedupes_step_and_generation() {
    let dir = tempdir().unwrap();
    let db_path = dir.path().join("conv-1.db");
    let mut conn = SqliteConnection::establish(db_path.to_str().unwrap()).unwrap();
    conn.batch_execute(
        "CREATE TABLE gen_metadata (idx INTEGER PRIMARY KEY, data BLOB);
         CREATE TABLE steps (idx INTEGER PRIMARY KEY, metadata BLOB);",
    )
    .unwrap();

    // Build shared usage proto: model_id=1532, uncached=1000, output=300, cache_write=200,
    // cache_read=5000, reasoning=120, dedupe_id="req-42".
    let mut usage_proto = Vec::new();
    encode_varint_field(1, 1532, &mut usage_proto);
    encode_varint_field(2, 1000, &mut usage_proto);
    encode_varint_field(3, 300, &mut usage_proto);
    encode_varint_field(4, 200, &mut usage_proto);
    encode_varint_field(5, 5000, &mut usage_proto);
    encode_varint_field(9, 120, &mut usage_proto);
    encode_bytes_field(11, b"req-42", &mut usage_proto);

    // Timestamp proto: 2026-12-01T10:00:00Z = 1796119200s.
    let mut ts_proto = Vec::new();
    encode_varint_field(1, 1_796_119_200, &mut ts_proto);

    // Generation inner: field 3=model_id, field 4=usage, field 9={field 4=ts}, field 19="gemini-4-neon-high".
    let mut ts_wrap = Vec::new();
    encode_bytes_field(4, &ts_proto, &mut ts_wrap);
    let mut gen_inner = Vec::new();
    encode_varint_field(3, 1532, &mut gen_inner);
    encode_bytes_field(4, &usage_proto, &mut gen_inner);
    encode_bytes_field(9, &ts_wrap, &mut gen_inner);
    encode_bytes_field(19, b"gemini-4-neon-high", &mut gen_inner);
    let mut gen_outer = Vec::new();
    encode_bytes_field(1, &gen_inner, &mut gen_outer);

    // Step metadata carrying the exact same req-42 usage: must deduplicate to 1 record.
    let mut step_model = Vec::new();
    encode_varint_field(1, 1532, &mut step_model);
    let mut step_proto = Vec::new();
    encode_bytes_field(8, &ts_proto, &mut step_proto);
    encode_bytes_field(9, &usage_proto, &mut step_proto);
    encode_bytes_field(24, &step_model, &mut step_proto);

    diesel::sql_query("INSERT INTO gen_metadata (idx, data) VALUES (?, ?)")
        .bind::<BigInt, _>(1)
        .bind::<Binary, _>(&gen_outer)
        .execute(&mut conn)
        .unwrap();
    diesel::sql_query("INSERT INTO steps (idx, metadata) VALUES (?, ?)")
        .bind::<BigInt, _>(1)
        .bind::<Binary, _>(&step_proto)
        .execute(&mut conn)
        .unwrap();
    drop(conn);

    let buckets = read_agy_conversation_db(&db_path, 1_796_119_200_000)
        .unwrap()
        .unwrap();
    assert_eq!(buckets.len(), 1);
    assert_eq!(buckets[0].model, "gemini-4-neon-high");
    assert_eq!(buckets[0].counters.input_uncached, 1000);
    assert_eq!(buckets[0].counters.cache_read, 5000);
    assert_eq!(buckets[0].counters.cache_write, 200);
    assert_eq!(buckets[0].counters.output, 300);
    assert_eq!(buckets[0].counters.reasoning, 120);
    assert_eq!(buckets[0].counters.total(), 6500);
}

#[test]
fn agy_transcript_fallback_counts_uncached_plus_cache_read() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("transcript.jsonl");
    let content = concat!(
        r#"{"step_index":2,"type":"PLANNER_RESPONSE","created_at":"2026-12-01T11:23:22Z","model":"gemini-4-neon-high","input_tokens":27371,"cache_read_tokens":0,"output_tokens":1071}"#,
        "\n",
        r#"{"step_index":7,"type":"PLANNER_RESPONSE","created_at":"2026-12-01T11:24:00Z","model":"gemini-4-neon-high","input_tokens":10782,"cache_read_tokens":27372,"output_tokens":815}"#,
        "\n"
    );
    fs::write(&path, content).unwrap();

    let entry = scan_agy_transcript_file(&path, "fp1".to_owned(), None).unwrap();
    assert_eq!(entry.daily_buckets.len(), 1);
    let c = entry.daily_buckets[0].counters;
    assert_eq!(c.input_uncached, 38_153);
    assert_eq!(c.cache_read, 27_372);
    assert_eq!(c.output, 1_886);
    assert_eq!(c.total(), 67_411);
}
