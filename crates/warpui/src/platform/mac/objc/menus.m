#import "menus.h"

#import <WebKit/WebKit.h>

void warp_menu_item_needs_update(NSMenuItem *, void *);
void warp_menu_item_triggered(NSMenuItem *, void *);
void warp_menu_item_deallocated(void *);

BOOL warp_is_native_webview_focused(void) {
    NSWindow *keyWindow = [NSApp keyWindow];
    if (!keyWindow) {
        return NO;
    }
    NSResponder *responder = keyWindow.firstResponder;
    if (![responder isKindOfClass:[NSView class]]) {
        return NO;
    }
    for (NSView *view = (NSView *)responder; view != nil; view = view.superview) {
        if ([view isKindOfClass:[WKWebView class]]) {
            return YES;
        }
    }
    return NO;
}

static BOOL warp_validate_native_edit_action(SEL action) {
    if (!action) {
        return NO;
    }
    NSMenuItem *proxy = [[[NSMenuItem alloc] initWithTitle:@"" action:action
                                             keyEquivalent:@""] autorelease];
    id target = [NSApp targetForAction:action to:nil from:proxy];
    if (!target) {
        return NO;
    }
    if ([target respondsToSelector:@selector(validateUserInterfaceItem:)]) {
        return [(id<NSUserInterfaceValidations>)target validateUserInterfaceItem:proxy];
    }
    if ([target respondsToSelector:@selector(validateMenuItem:)]) {
        return [target validateMenuItem:proxy];
    }
    return YES;
}

static BOOL warp_menu_item_has_reserved_native_edit_shortcut(NSMenuItem *item) {
    if (!item || item.keyEquivalent.length == 0) {
        return NO;
    }
    NSEventModifierFlags mask =
        item.keyEquivalentModifierMask & (NSEventModifierFlagCommand | NSEventModifierFlagOption |
                                          NSEventModifierFlagControl | NSEventModifierFlagShift);
    if ((mask & NSEventModifierFlagCommand) == 0 ||
        (mask & (NSEventModifierFlagOption | NSEventModifierFlagControl)) != 0) {
        return NO;
    }
    NSString *key = item.keyEquivalent.lowercaseString;
    if ((mask & NSEventModifierFlagShift) != 0) {
        return [key isEqualToString:@"z"];
    }
    return [key isEqualToString:@"z"] || [key isEqualToString:@"x"] || [key isEqualToString:@"c"] ||
           [key isEqualToString:@"v"] || [key isEqualToString:@"a"];
}

@implementation WarpCustomMenuItemHandler

- (id)initWithContext:(void *)context {
    self = [super init];
    rustContext = context;
    nativeEditAction = NULL;
    return self;
}

- (void)setNativeEditAction:(SEL)action {
    nativeEditAction = action;
}

- (void)itemWasTriggered:(NSMenuItem *)item {
    if (nativeEditAction != NULL && warp_is_native_webview_focused()) {
        [NSApp sendAction:nativeEditAction to:nil from:item];
        return;
    }
    if (rustContext && ![item hasSubmenu]) warp_menu_item_triggered(item, rustContext);
}

- (void)itemNeedsUpdate:(NSMenuItem *)item {
    if (rustContext) warp_menu_item_needs_update(item, rustContext);
}

- (void)dealloc {
    if (rustContext) warp_menu_item_deallocated(rustContext);
    [super dealloc];
}

// AppKit invokes validateMenuItem: during key-equivalent matching without always calling
// menuNeedsUpdate:, so native WebView edit delegation must be validated here as well.
- (BOOL)validateMenuItem:(NSMenuItem *)menuItem {
    if (warp_is_native_webview_focused()) {
        if (nativeEditAction != NULL) {
            return warp_validate_native_edit_action(nativeEditAction);
        }
        if (warp_menu_item_has_reserved_native_edit_shortcut(menuItem)) {
            return NO;
        }
    }
    return menuItem.isEnabled;
}

@end

void set_menu_item_submenu(NSMenuItem *item, NSMenu *submenu) {
    if (submenu == nil) {
        [item setAction:@selector(itemWasTriggered:)];
    } else {
        [item setAction:NULL];
    }
    [item setSubmenu:submenu];
}

void set_menu_item_native_edit_action(NSMenuItem *item, SEL action) {
    if (!item) {
        return;
    }
    id handler = item.representedObject;
    if ([handler isKindOfClass:[WarpCustomMenuItemHandler class]]) {
        [(WarpCustomMenuItemHandler *)handler setNativeEditAction:action];
    }
}
