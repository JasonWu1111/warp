//! Memory-behavior repros for APP-4154 batch 1.C (warpui-platform-nsstring).
//!
//! Covers two kinds of fix in `menus.rs`:
//!
//! 1. Retain → autorelease conversion (line 298, `make_menu_item` standard
//!    action): the key-equivalent NSString used to be `NSString::alloc(nil)
//!    .init_str(...)`, which returns a +1 retained reference. The PR uses
//!    `make_nsstring`, which autoreleases. Covered by
//!    [`make_menu_item_standard_action_memory_behavior`].
//!
//! 2. Local `NSAutoreleasePool` wrapper around `apply_changes` body. The
//!    NSString temporaries produced by `make_nsstring(name)` and inside
//!    `resolve_key_equivalent` used to go into whatever ambient pool AppKit
//!    had set up (or leak if called from a Rust thread with no active pool).
//!    The PR drains them per call. Covered by
//!    [`apply_changes_local_pool_memory_behavior`], which deliberately runs
//!    WITHOUT any outer `NSAutoreleasePool` so the local-pool drain is the
//!    only thing that can release the temporaries.
use cocoa::appkit::NSMenuItem;
use cocoa::base::nil;
use cocoa::foundation::NSAutoreleasePool;
use objc::runtime::Object;
use objc::{msg_send, sel, sel_impl};
use objc2::sel as objc2_sel;
use objc2_app_kit::{NSEventModifierFlags, NSMenuItem as Objc2NSMenuItem};
use warpui_core::actions::StandardAction;
use warpui_core::keymap::Keystroke;
use warpui_core::platform::menu::{
    CustomMenuItem, MenuItem, MenuItemPropertyChanges, NativeEditAction,
};

use super::{
    apply_changes, apply_native_edit_action, is_reserved_native_edit_keystroke, make_menu_item,
    resolve_native_edit_action,
};

/// How many outer pool cycles for the retain → autorelease test.
const MENU_ITEM_OUTER: usize = 40;
/// Inner iterations per outer cycle. Each one allocates one NSMenuItem plus
/// (on master) one retained NSString for the key equivalent.
const MENU_ITEM_INNER: usize = 10_000;

/// Driver for the local-pool wrapper test. `apply_changes` creates a handful
/// of NSString temporaries per call; without an outer pool, master accumulates
/// them all, while the branch drains them per iteration.
const APPLY_CHANGES_ITERS: usize = 200_000;

/// Reproduces the per-call NSString leak fixed by switching the key-equivalent
/// argument to `make_nsstring` on line 298. Each outer cycle gets its own
/// autorelease pool; the branch reclaims everything on drain, master keeps the
/// retained key-equivalent strings alive.
#[test]
fn make_menu_item_standard_action_memory_behavior() {
    unsafe {
        for _ in 0..MENU_ITEM_OUTER {
            let pool = NSAutoreleasePool::new(nil);
            for _ in 0..MENU_ITEM_INNER {
                // `Quit` has a non-empty key equivalent ("q"); `Close Window`
                // has an empty one. Mix the two so we cover both branches.
                let _ = make_menu_item(MenuItem::Standard(StandardAction::Quit));
                let _ = make_menu_item(MenuItem::Standard(StandardAction::Close));
            }
            pool.drain();
        }
    }
}

/// Reproduces the accumulation that the `apply_changes` local pool prevents.
/// Note the deliberate absence of an outer `NSAutoreleasePool` — this is what
/// makes the local-pool wrapper observable.
#[test]
fn apply_changes_local_pool_memory_behavior() {
    unsafe {
        // Hold a single menu item for the entire loop so that the only growth
        // we measure is the NSString temporaries inside `apply_changes`, not
        // the menu item objects themselves.
        let outer_pool = NSAutoreleasePool::new(nil);
        let item: *mut Object = msg_send![NSMenuItem::alloc(nil), init];
        // Retain so we can freely drain the outer pool after constructing it.
        let _: *mut Object = msg_send![item, retain];
        outer_pool.drain();

        for _ in 0..APPLY_CHANGES_ITERS {
            let changes = MenuItemPropertyChanges {
                name: Some("Warp Menu Item".to_string()),
                keystroke: Some(Some(Keystroke {
                    cmd: true,
                    key: "k".to_string(),
                    ..Default::default()
                })),
                disabled: Some(false),
                checked: Some(false),
                submenu: None,
            };
            apply_changes(changes, item);
        }

        // Balance the manual retain above.
        let _: () = msg_send![item, release];
    }
}

#[test]
fn resolve_native_edit_actions_match_standard_macos_selectors() {
    let cases = [
        (
            NativeEditAction::Undo,
            "Undo",
            objc2_sel!(undo:),
            "z",
            NSEventModifierFlags::Command,
        ),
        (
            NativeEditAction::Redo,
            "Redo",
            objc2_sel!(redo:),
            "Z",
            NSEventModifierFlags::Command | NSEventModifierFlags::Shift,
        ),
        (
            NativeEditAction::Cut,
            "Cut",
            objc2_sel!(cut:),
            "x",
            NSEventModifierFlags::Command,
        ),
        (
            NativeEditAction::Copy,
            "Copy",
            objc2_sel!(copy:),
            "c",
            NSEventModifierFlags::Command,
        ),
        (
            NativeEditAction::Paste,
            "Paste",
            objc2_sel!(paste:),
            "v",
            NSEventModifierFlags::Command,
        ),
        (
            NativeEditAction::SelectAll,
            "Select All",
            objc2_sel!(selectAll:),
            "a",
            NSEventModifierFlags::Command,
        ),
    ];

    for (action, title, selector, shortcut, modifiers) in cases {
        let props = resolve_native_edit_action(action);
        assert_eq!(props.title.to_string(), title);
        assert_eq!(props.action, selector);
        assert_eq!(props.shortcut.to_string(), shortcut);
        assert_eq!(props.modifiers, modifiers);
    }
}

#[test]
fn reserved_native_edit_keystrokes_only_match_standard_edit_shortcuts() {
    for shortcut in ["cmd-c", "cmd-v", "cmd-x", "cmd-a", "cmd-z", "cmd-shift-Z"] {
        let keystroke = Keystroke::parse(shortcut).expect("valid keystroke");
        assert!(
            is_reserved_native_edit_keystroke(Some(&keystroke)),
            "{shortcut} should be reserved for native WebView edit actions"
        );
    }

    assert!(!is_reserved_native_edit_keystroke(None));
    for shortcut in [
        "cmd-shift-C",
        "cmd-shift-V",
        "cmd-alt-v",
        "ctrl-c",
        "cmd-t",
        "cmd-w",
        "cmd-shift-J",
    ] {
        let keystroke = Keystroke::parse(shortcut).expect("valid keystroke");
        assert!(
            !is_reserved_native_edit_keystroke(Some(&keystroke)),
            "{shortcut} should not be reserved for native WebView edit actions"
        );
    }
}

#[test]
fn native_edit_action_keeps_custom_handler_and_validates_non_webview_state() {
    unsafe {
        let pool = NSAutoreleasePool::new(nil);
        let item = make_menu_item(MenuItem::Custom(
            CustomMenuItem::new(
                "Copy Selected Text",
                |_| {},
                |_, _| MenuItemPropertyChanges::default(),
                Keystroke::parse("cmd-c").ok(),
            )
            .with_native_edit_action(NativeEditAction::Copy),
        ));
        let menu_item = &*item.cast::<Objc2NSMenuItem>();
        let handler_ptr: *const Object = msg_send![item, representedObject];
        assert!(!handler_ptr.is_null());
        let initial_target: *const Object = msg_send![item, target];
        assert_eq!(initial_target, handler_ptr);
        assert_eq!(menu_item.action(), Some(objc2_sel!(itemWasTriggered:)));

        apply_native_edit_action(item, NativeEditAction::Copy);
        let target_after: *const Object = msg_send![item, target];
        assert_eq!(target_after, handler_ptr);
        assert_eq!(menu_item.action(), Some(objc2_sel!(itemWasTriggered:)));
        assert_eq!(menu_item.title().to_string(), "Copy");
        assert_eq!(menu_item.keyEquivalent().to_string(), "c");
        assert_eq!(
            menu_item.keyEquivalentModifierMask(),
            NSEventModifierFlags::Command
        );

        // Outside a focused WKWebView, validateMenuItem: falls back to the item's enabled flag.
        menu_item.setEnabled(false);
        let valid_when_disabled: bool = msg_send![handler_ptr, validateMenuItem: item];
        assert!(!valid_when_disabled);
        menu_item.setEnabled(true);
        let valid_when_enabled: bool = msg_send![handler_ptr, validateMenuItem: item];
        assert!(valid_when_enabled);

        pool.drain();
    }
}
