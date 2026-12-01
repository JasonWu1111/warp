use super::*;

#[test]
fn counters_separate_total_and_effective() {
    let counters = TokenCounters {
        input_uncached: 1_200,
        cache_read: 8_000,
        cache_write: 800,
        cache_write_1h: 800,
        output: 500,
        reasoning: 150,
    };

    assert_eq!(counters.total(), 10_500);
    assert_eq!(counters.effective(), 1_700);
    assert_eq!(counters.total_input(), 10_000);
    assert_eq!(counters.display_value(TokenDisplayMode::Total), 10_500);
    assert_eq!(counters.display_value(TokenDisplayMode::Effective), 1_700);
    assert!((counters.cache_hit_ratio().unwrap() - 0.8).abs() < 1e-9);
}

#[test]
fn format_compact_tokens_scales_cleanly() {
    assert_eq!(format_compact_tokens(0), "0");
    assert_eq!(format_compact_tokens(999), "999");
    assert_eq!(format_compact_tokens(1_000), "1K");
    assert_eq!(format_compact_tokens(1_250), "1.25K");
    assert_eq!(format_compact_tokens(18_340), "18.3K");
    assert_eq!(format_compact_tokens(250_000), "250K");
    assert_eq!(format_compact_tokens(2_400_000), "2.4M");
    assert_eq!(format_compact_tokens(1_500_000_000), "1.5B");
}

#[test]
fn format_exact_and_percent() {
    assert_eq!(format_exact_tokens(2_431_820), "2,431,820");
    assert_eq!(format_percent(0.8423), "84.2%");
}
