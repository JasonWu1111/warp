#import "menus.h"

#import <WebKit/WebKit.h>

void warp_menu_item_needs_update(NSMenuItem *, void *);
void warp_menu_item_triggered(NSMenuItem *, void *);
void warp_menu_item_deallocated(void *);

@implementation WarpCustomMenuItemHandler

- (id)initWithContext:(void *)context {
    self = [super init];
    rustContext = context;
    return self;
}

- (void)itemWasTriggered:(NSMenuItem *)item {
    if (rustContext && ![item hasSubmenu]) warp_menu_item_triggered(item, rustContext);
}

- (void)itemNeedsUpdate:(NSMenuItem *)item {
    if (rustContext) warp_menu_item_needs_update(item, rustContext);
}

- (void)dealloc {
    if (rustContext) warp_menu_item_deallocated(rustContext);
    [super dealloc];
}

/// Our custom menu items set their enabled state in menuNeedsUpdate:, so do nothing here.
- (BOOL)validateMenuItem:(NSMenuItem *)menuItem {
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

void restore_menu_item_custom_target(NSMenuItem *item) {
    if (!item || [item hasSubmenu]) {
        return;
    }
    id handler = item.representedObject;
    if ([handler isKindOfClass:[WarpCustomMenuItemHandler class]]) {
        [item setTarget:handler];
        [item setAction:@selector(itemWasTriggered:)];
    }
}
