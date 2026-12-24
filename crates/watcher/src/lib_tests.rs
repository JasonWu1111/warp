use notify_debouncer_full::notify::Event;
use notify_debouncer_full::notify::event::{CreateKind, Flag, RemoveKind};

use super::*;

#[allow(clippy::disallowed_types)]
fn test_instant() -> std::time::Instant {
    std::time::Instant::now()
}

/// APP-5243 / WARP-CLIENT-DEV-XT3: an empty path must never reach the platform watcher, because
/// macOS turns it into a null-`CFError` release that traps and kills the process.
#[test]
fn empty_paths_never_reach_the_platform_watcher() {
    assert!(ensure_watchable_path(Path::new("")).is_err());

    let directory = std::env::temp_dir();
    assert_eq!(ensure_watchable_path(&directory).ok(), Some(directory));
}

#[test]
fn rescan_events_are_propagated() {
    let now = test_instant();
    let dir = std::env::temp_dir();

    let path_rescan = DebouncedEvent::new(
        Event::new(EventKind::Other)
            .set_flag(Flag::Rescan)
            .add_path(dir.clone()),
        now,
    );
    let merged = deduplicate_and_merge_raw_notifier_events(&[path_rescan]).unwrap();
    assert!(merged.rescan.contains(&dir));
    assert!(!merged.rescan_all);

    let global_rescan =
        DebouncedEvent::new(Event::new(EventKind::Other).set_flag(Flag::Rescan), now);
    let merged_global = deduplicate_and_merge_raw_notifier_events(&[global_rescan]).unwrap();
    assert!(merged_global.rescan_all);
    assert!(merged_global.rescan.is_empty());
}

#[test]
fn remove_event_for_existing_path_emits_delete_and_add() {
    let now = test_instant();
    let existing = std::env::temp_dir();

    let events = [
        DebouncedEvent::new(
            Event::new(EventKind::Create(CreateKind::Any)).add_path(existing.clone()),
            now,
        ),
        DebouncedEvent::new(
            Event::new(EventKind::Remove(RemoveKind::Any)).add_path(existing.clone()),
            now,
        ),
    ];
    let merged = deduplicate_and_merge_raw_notifier_events(&events).unwrap();
    assert!(merged.deleted.contains(&existing));
    assert!(merged.added.contains(&existing));
}
