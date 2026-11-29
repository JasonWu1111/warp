#import "webview.h"

#import <WebKit/WebKit.h>
#import <stdlib.h>
#import <string.h>

void warp_webview_did_update(WarpHostView *hostView);
void warp_webview_log(const char *messageUtf8);

static void *kWarpWebViewKVOContext = &kWarpWebViewKVOContext;

static void warp_log_webview(NSString *message) {
    if (message.UTF8String) {
        warp_webview_log(message.UTF8String);
    }
}

static BOOL warp_is_external_app_url(NSURL *url) {
    NSString *scheme = url.scheme.lowercaseString;
    if (scheme.length == 0) {
        return NO;
    }
    return ![scheme isEqualToString:@"http"] && ![scheme isEqualToString:@"https"] &&
           ![scheme isEqualToString:@"about"] && ![scheme isEqualToString:@"blob"] &&
           ![scheme isEqualToString:@"data"] && ![scheme isEqualToString:@"javascript"] &&
           ![scheme isEqualToString:@"file"];
}

static BOOL warp_is_http_url(NSURL *url) {
    NSString *scheme = url.scheme.lowercaseString;
    return [scheme isEqualToString:@"http"] || [scheme isEqualToString:@"https"];
}

static void warp_load_url_in_webview(WKWebView *webView, NSURL *url) {
    if (!webView || !url) {
        return;
    }
    if (url.isFileURL) {
        // Grant WebKit sandbox read access to the file's directory so relative CSS/JS/images load.
        NSString *parentPath = [url.path stringByDeletingLastPathComponent];
        NSURL *readAccessURL = parentPath.length > 0
                                   ? [NSURL fileURLWithPath:parentPath isDirectory:YES]
                                   : [url URLByDeletingLastPathComponent];
        [webView loadFileURL:url allowingReadAccessToURL:readAccessURL];
        return;
    }
    NSURLRequest *request = [NSURLRequest requestWithURL:url];
    [webView loadRequest:request];
}

static void warp_open_external_app_url_if_supported(NSURL *url) {
    BOOL hasHandler = YES;
    if (@available(macOS 10.15, *)) {
        hasHandler = ([[NSWorkspace sharedWorkspace] URLForApplicationToOpenURL:url] != nil);
    }
    warp_log_webview([NSString stringWithFormat:@"webview external scheme=%@ has_handler=%d",
                                                url.scheme ?: @"(nil)", hasHandler ? 1 : 0]);
    if (hasHandler) {
        [[NSWorkspace sharedWorkspace] openURL:url];
    }
}

@class WarpEmbeddedWebViewItem;

@interface WarpWebViewPopup : NSObject <WKNavigationDelegate, WKUIDelegate, NSWindowDelegate>
@property(nonatomic, assign) WarpEmbeddedWebViewItem *owner;
@property(nonatomic, retain) NSWindow *window;
@property(nonatomic, retain) WKWebView *webView;
@property(nonatomic, assign) BOOL tornDown;
- (instancetype)initWithConfiguration:(WKWebViewConfiguration *)configuration
                                owner:(WarpEmbeddedWebViewItem *)owner
                       windowFeatures:(WKWindowFeatures *)windowFeatures;
- (void)closePopup;
@end

@interface WarpEmbeddedWebViewItem : NSObject <WKNavigationDelegate, WKUIDelegate>
@property(nonatomic, assign) WarpHostView *hostView;
@property(nonatomic, retain) WKWebView *webView;
@property(nonatomic, retain) NSMutableArray<WarpWebViewPopup *> *popups;
@property(nonatomic, assign) BOOL observing;
- (instancetype)initWithHostView:(WarpHostView *)hostView;
- (void)removePopup:(WarpWebViewPopup *)popup;
- (void)teardown;
@end

@implementation WarpWebViewPopup

- (instancetype)initWithConfiguration:(WKWebViewConfiguration *)configuration
                                owner:(WarpEmbeddedWebViewItem *)owner
                       windowFeatures:(WKWindowFeatures *)windowFeatures {
    self = [super init];
    if (self) {
        _owner = owner;
        CGFloat width = windowFeatures.width ? MAX(360.0, windowFeatures.width.doubleValue) : 540.0;
        CGFloat height =
            windowFeatures.height ? MAX(360.0, windowFeatures.height.doubleValue) : 680.0;
        NSRect frame = NSMakeRect(0.0, 0.0, width, height);

        WKWebView *webView = [[WKWebView alloc] initWithFrame:frame configuration:configuration];
        webView.navigationDelegate = self;
        webView.UIDelegate = self;
        if (@available(macOS 13.3, *)) {
            webView.inspectable = YES;
        }
        _webView = webView;

        NSWindowStyleMask style =
            NSWindowStyleMaskTitled | NSWindowStyleMaskClosable | NSWindowStyleMaskResizable;
        NSWindow *window = [[NSWindow alloc] initWithContentRect:frame
                                                       styleMask:style
                                                         backing:NSBackingStoreBuffered
                                                           defer:NO];
        window.releasedWhenClosed = NO;
        window.title = @"Web";
        window.contentView = webView;
        window.delegate = self;
        _window = window;
    }
    return self;
}

- (void)showWindowIfNeeded {
    if (self.tornDown || !self.window || self.window.isVisible) {
        return;
    }
    [self.window center];
    [self.window makeKeyAndOrderFront:nil];
}

- (void)teardownAndDetach {
    if (self.tornDown) {
        return;
    }
    self.tornDown = YES;
    [[self retain] autorelease];
    if (self.webView) {
        self.webView.navigationDelegate = nil;
        self.webView.UIDelegate = nil;
        self.webView = nil;
    }
    if (self.window) {
        self.window.delegate = nil;
        self.window.contentView = nil;
        self.window = nil;
    }
    WarpEmbeddedWebViewItem *owner = self.owner;
    self.owner = nil;
    [owner removePopup:self];
}

- (void)closePopup {
    if (self.tornDown) {
        return;
    }
    if (self.window && self.window.isVisible) {
        [self.window close];
    } else {
        [self teardownAndDetach];
    }
}

- (void)windowWillClose:(NSNotification *)notification {
    (void)notification;
    [self teardownAndDetach];
}

- (void)webViewDidClose:(WKWebView *)webView {
    (void)webView;
    [self closePopup];
}

- (void)webView:(WKWebView *)webView
    decidePolicyForNavigationAction:(WKNavigationAction *)navigationAction
                    decisionHandler:(void (^)(WKNavigationActionPolicy))decisionHandler {
    (void)webView;
    NSURL *url = navigationAction.request.URL;
    if (url && warp_is_external_app_url(url)) {
        warp_open_external_app_url_if_supported(url);
        decisionHandler(WKNavigationActionPolicyCancel);
        if (!self.window.isVisible) {
            dispatch_async(dispatch_get_main_queue(), ^{
              [self closePopup];
            });
        }
        return;
    }
    decisionHandler(WKNavigationActionPolicyAllow);
}

- (void)webView:(WKWebView *)webView didCommitNavigation:(WKNavigation *)navigation {
    (void)navigation;
    NSURL *url = webView.URL;
    if (url && warp_is_http_url(url)) {
        if (url.host.length > 0) {
            self.window.title = url.host;
        }
        [self showWindowIfNeeded];
    }
}

- (void)webView:(WKWebView *)webView didFinishNavigation:(WKNavigation *)navigation {
    (void)navigation;
    if (webView.title.length > 0 && self.window) {
        self.window.title = webView.title;
    }
}

- (void)webView:(WKWebView *)webView
    didFailProvisionalNavigation:(WKNavigation *)navigation
                       withError:(NSError *)error {
    (void)webView;
    (void)navigation;
    warp_log_webview(
        [NSString stringWithFormat:@"webview popup provisional_fail domain=%@ code=%ld",
                                   error.domain ?: @"(nil)", (long)error.code]);
}

- (void)dealloc {
    [self teardownAndDetach];
    [_webView release];
    [_window release];
    [super dealloc];
}

@end

@implementation WarpEmbeddedWebViewItem

- (instancetype)initWithHostView:(WarpHostView *)hostView {
    self = [super init];
    if (self) {
        _hostView = hostView;
        _popups = [[NSMutableArray alloc] init];
        WKWebViewConfiguration *config = [[WKWebViewConfiguration alloc] init];
        config.websiteDataStore = [WKWebsiteDataStore defaultDataStore];
        config.applicationNameForUserAgent = @"Version/17.0 Safari/605.1.15";
        config.preferences.javaScriptCanOpenWindowsAutomatically = YES;

        WKWebView *webView = [[WKWebView alloc] initWithFrame:NSZeroRect configuration:config];
        [config release];
        webView.navigationDelegate = self;
        webView.UIDelegate = self;
        webView.allowsBackForwardNavigationGestures = YES;
        webView.hidden = YES;
        if (@available(macOS 13.3, *)) {
            webView.inspectable = YES;
        }

        _webView = webView;
        [hostView addSubview:webView];

        NSKeyValueObservingOptions opts = NSKeyValueObservingOptionNew;
        [webView addObserver:self forKeyPath:@"URL" options:opts context:kWarpWebViewKVOContext];
        [webView addObserver:self forKeyPath:@"title" options:opts context:kWarpWebViewKVOContext];
        [webView addObserver:self
                  forKeyPath:@"canGoBack"
                     options:opts
                     context:kWarpWebViewKVOContext];
        [webView addObserver:self
                  forKeyPath:@"canGoForward"
                     options:opts
                     context:kWarpWebViewKVOContext];
        [webView addObserver:self
                  forKeyPath:@"loading"
                     options:opts
                     context:kWarpWebViewKVOContext];
        _observing = YES;
    }
    return self;
}

- (void)removePopup:(WarpWebViewPopup *)popup {
    if (popup) {
        [self.popups removeObject:popup];
    }
}

- (void)teardown {
    NSArray<WarpWebViewPopup *> *popupsCopy = [[self.popups copy] autorelease];
    for (WarpWebViewPopup *popup in popupsCopy) {
        [popup closePopup];
    }
    [self.popups removeAllObjects];
    if (self.observing && self.webView) {
        [self.webView removeObserver:self forKeyPath:@"URL" context:kWarpWebViewKVOContext];
        [self.webView removeObserver:self forKeyPath:@"title" context:kWarpWebViewKVOContext];
        [self.webView removeObserver:self forKeyPath:@"canGoBack" context:kWarpWebViewKVOContext];
        [self.webView removeObserver:self
                          forKeyPath:@"canGoForward"
                             context:kWarpWebViewKVOContext];
        [self.webView removeObserver:self forKeyPath:@"loading" context:kWarpWebViewKVOContext];
        self.observing = NO;
    }
    if (self.webView) {
        if (self.hostView && self.hostView.window.firstResponder == self.webView) {
            [self.hostView.window makeFirstResponder:self.hostView];
        }
        self.webView.navigationDelegate = nil;
        self.webView.UIDelegate = nil;
        [self.webView removeFromSuperview];
        self.webView = nil;
    }
    self.hostView = nil;
}

- (void)dealloc {
    [self teardown];
    [_popups release];
    [_webView release];
    [super dealloc];
}

- (void)notifyRustStateChanged {
    WarpHostView *host = self.hostView;
    if (host) {
        warp_webview_did_update(host);
    }
}

- (void)observeValueForKeyPath:(NSString *)keyPath
                      ofObject:(id)object
                        change:(NSDictionary<NSKeyValueChangeKey, id> *)change
                       context:(void *)context {
    (void)keyPath;
    (void)object;
    (void)change;
    if (context == kWarpWebViewKVOContext) {
        [self notifyRustStateChanged];
        return;
    }
    [super observeValueForKeyPath:keyPath ofObject:object change:change context:context];
}

- (void)webView:(WKWebView *)webView
    decidePolicyForNavigationAction:(WKNavigationAction *)navigationAction
                    decisionHandler:(void (^)(WKNavigationActionPolicy))decisionHandler {
    (void)webView;
    NSURL *url = navigationAction.request.URL;
    if (url && warp_is_external_app_url(url)) {
        // Hand custom app URL schemes (e.g. feishu://, lark://) to macOS so native app auth flows
        // work.
        warp_open_external_app_url_if_supported(url);
        decisionHandler(WKNavigationActionPolicyCancel);
        return;
    }
    decisionHandler(WKNavigationActionPolicyAllow);
}

- (WKWebView *)webView:(WKWebView *)webView
    createWebViewWithConfiguration:(WKWebViewConfiguration *)configuration
               forNavigationAction:(WKNavigationAction *)navigationAction
                    windowFeatures:(WKWindowFeatures *)windowFeatures {
    NSURL *url = navigationAction.request.URL;
    if (url && warp_is_external_app_url(url)) {
        warp_open_external_app_url_if_supported(url);
        return nil;
    }
    NSString *scheme = url.scheme.lowercaseString;
    BOOL needsPopup =
        (url == nil || url.absoluteString.length == 0 || [scheme isEqualToString:@"about"] ||
         windowFeatures.width != nil || windowFeatures.height != nil);
    warp_log_webview([NSString stringWithFormat:@"webview create_popup scheme=%@ host=%@ popup=%d",
                                                scheme ?: @"(nil)", url.host ?: @"(nil)",
                                                needsPopup ? 1 : 0]);
    if (needsPopup) {
        // Return a real child WKWebView backed by WebKit's configuration so window.open('')
        // trampolines (e.g. async deep-link redirects) and OAuth popups keep window.opener.
        WarpWebViewPopup *popup =
            [[[WarpWebViewPopup alloc] initWithConfiguration:configuration
                                                       owner:self
                                              windowFeatures:windowFeatures] autorelease];
        [self.popups addObject:popup];
        return popup.webView;
    }
    // Load regular target="_blank" links inline inside the drawer instead of silently dropping
    // them.
    if (!navigationAction.targetFrame.isMainFrame && url) {
        if (url.isFileURL) {
            warp_load_url_in_webview(webView, url);
        } else {
            [webView loadRequest:navigationAction.request];
        }
    }
    return nil;
}

- (void)webView:(WKWebView *)webView didFinishNavigation:(WKNavigation *)navigation {
    (void)webView;
    (void)navigation;
    [self notifyRustStateChanged];
}

- (void)webView:(WKWebView *)webView
    didFailNavigation:(WKNavigation *)navigation
            withError:(NSError *)error {
    (void)webView;
    (void)navigation;
    warp_log_webview([NSString stringWithFormat:@"webview nav_fail domain=%@ code=%ld",
                                                error.domain ?: @"(nil)", (long)error.code]);
    [self notifyRustStateChanged];
}

- (void)webView:(WKWebView *)webView
    didFailProvisionalNavigation:(WKNavigation *)navigation
                       withError:(NSError *)error {
    (void)webView;
    (void)navigation;
    warp_log_webview([NSString stringWithFormat:@"webview provisional_fail domain=%@ code=%ld",
                                                error.domain ?: @"(nil)", (long)error.code]);
    [self notifyRustStateChanged];
}

@end

@interface WarpWebViewHost : NSObject
@property(nonatomic, assign) WarpHostView *hostView;
@property(nonatomic, retain) NSMutableDictionary<NSNumber *, WarpEmbeddedWebViewItem *> *items;
- (instancetype)initWithHostView:(WarpHostView *)hostView;
- (WarpEmbeddedWebViewItem *)getOrCreateItem:(uint64_t)webviewId;
- (void)teardownAll;
@end

@implementation WarpWebViewHost

- (instancetype)initWithHostView:(WarpHostView *)hostView {
    self = [super init];
    if (self) {
        _hostView = hostView;
        _items = [[NSMutableDictionary alloc] init];
    }
    return self;
}

- (WarpEmbeddedWebViewItem *)getOrCreateItem:(uint64_t)webviewId {
    NSNumber *key = @(webviewId);
    WarpEmbeddedWebViewItem *item = self.items[key];
    if (!item && self.hostView) {
        item = [[[WarpEmbeddedWebViewItem alloc] initWithHostView:self.hostView] autorelease];
        self.items[key] = item;
    }
    return item;
}

- (void)restoreFirstResponderIfNeededForWebView:(WKWebView *)webView {
    WarpHostView *host = self.hostView;
    if (!host || !host.window) return;
    NSResponder *responder = host.window.firstResponder;
    if ([responder isKindOfClass:[NSView class]] && [(NSView *)responder isDescendantOf:webView]) {
        [host.window makeFirstResponder:host];
    }
}

- (void)teardownAll {
    for (WarpEmbeddedWebViewItem *item in self.items.allValues) {
        [item teardown];
    }
    [self.items removeAllObjects];
    self.hostView = nil;
}

- (void)dealloc {
    [self teardownAll];
    [_items release];
    [super dealloc];
}

@end

void *warp_webview_host_create(WarpHostView *hostView) {
    if (!hostView) return NULL;
    WarpWebViewHost *host = [[WarpWebViewHost alloc] initWithHostView:hostView];
    return (void *)host;
}

void warp_webview_host_destroy(void *hostPtr) {
    if (!hostPtr) return;
    WarpWebViewHost *host = (WarpWebViewHost *)hostPtr;
    [host teardownAll];
    [host release];
}

void warp_webview_load_url(void *hostPtr, uint64_t webviewId, const char *urlUtf8) {
    if (!hostPtr || !urlUtf8) return;
    WarpWebViewHost *host = (WarpWebViewHost *)hostPtr;
    NSString *urlString = [NSString stringWithUTF8String:urlUtf8];
    if (!urlString) return;
    NSURL *url = [NSURL URLWithString:urlString];
    if (!url) return;
    WarpEmbeddedWebViewItem *item = [host getOrCreateItem:webviewId];
    if (!item.webView) return;
    warp_load_url_in_webview(item.webView, url);
}

void warp_webview_sync_slot(void *hostPtr, uint64_t webviewId, double x, double y, double width,
                            double height) {
    if (!hostPtr) return;
    WarpWebViewHost *host = (WarpWebViewHost *)hostPtr;
    WarpHostView *hostView = host.hostView;
    if (!hostView) return;

    NSNumber *activeKey = @(webviewId);
    for (NSNumber *key in host.items) {
        if (![key isEqualToNumber:activeKey]) {
            WarpEmbeddedWebViewItem *other = host.items[key];
            if (other.webView && !other.webView.hidden) {
                [host restoreFirstResponderIfNeededForWebView:other.webView];
                other.webView.hidden = YES;
            }
        }
    }

    WarpEmbeddedWebViewItem *item = [host getOrCreateItem:webviewId];
    if (!item.webView) return;

    CGFloat hostHeight = hostView.bounds.size.height;
    CGFloat appkitY = hostView.isFlipped ? y : (hostHeight - (y + height));
    NSRect targetFrame = NSMakeRect(x, appkitY, MAX(0.0, width), MAX(0.0, height));
    if (!NSEqualRects(item.webView.frame, targetFrame)) {
        item.webView.frame = targetFrame;
    }
    if (item.webView.hidden) {
        item.webView.hidden = NO;
    }
}

void warp_webview_hide_all(void *hostPtr) {
    if (!hostPtr) return;
    WarpWebViewHost *host = (WarpWebViewHost *)hostPtr;
    for (WarpEmbeddedWebViewItem *item in host.items.allValues) {
        if (item.webView && !item.webView.hidden) {
            [host restoreFirstResponderIfNeededForWebView:item.webView];
            item.webView.hidden = YES;
        }
    }
}

void warp_webview_destroy_instance(void *hostPtr, uint64_t webviewId) {
    if (!hostPtr) return;
    WarpWebViewHost *host = (WarpWebViewHost *)hostPtr;
    NSNumber *key = @(webviewId);
    WarpEmbeddedWebViewItem *item = host.items[key];
    if (item) {
        [item teardown];
        [host.items removeObjectForKey:key];
    }
}

void warp_webview_go_back(void *hostPtr, uint64_t webviewId) {
    if (!hostPtr) return;
    WarpWebViewHost *host = (WarpWebViewHost *)hostPtr;
    WarpEmbeddedWebViewItem *item = host.items[@(webviewId)];
    if (item.webView && item.webView.canGoBack) {
        [item.webView goBack];
    }
}

void warp_webview_go_forward(void *hostPtr, uint64_t webviewId) {
    if (!hostPtr) return;
    WarpWebViewHost *host = (WarpWebViewHost *)hostPtr;
    WarpEmbeddedWebViewItem *item = host.items[@(webviewId)];
    if (item.webView && item.webView.canGoForward) {
        [item.webView goForward];
    }
}

void warp_webview_reload(void *hostPtr, uint64_t webviewId) {
    if (!hostPtr) return;
    WarpWebViewHost *host = (WarpWebViewHost *)hostPtr;
    WarpEmbeddedWebViewItem *item = host.items[@(webviewId)];
    if (item.webView) {
        if (item.webView.URL.isFileURL) {
            [item.webView reloadFromOrigin];
        } else {
            [item.webView reload];
        }
    }
}

void warp_webview_get_state(void *hostPtr, uint64_t webviewId, WarpWebViewState *outState) {
    if (!outState) return;
    memset(outState, 0, sizeof(WarpWebViewState));
    if (!hostPtr) return;
    WarpWebViewHost *host = (WarpWebViewHost *)hostPtr;
    WarpEmbeddedWebViewItem *item = host.items[@(webviewId)];
    if (!item.webView) return;

    NSString *urlStr = item.webView.URL.absoluteString;
    if (urlStr) {
        outState->url = strdup(urlStr.UTF8String);
    }
    NSString *titleStr = item.webView.title;
    if (titleStr) {
        outState->title = strdup(titleStr.UTF8String);
    }
    outState->can_go_back = item.webView.canGoBack;
    outState->can_go_forward = item.webView.canGoForward;
    outState->is_loading = item.webView.isLoading;
}

void warp_webview_free_state(WarpWebViewState *state) {
    if (!state) return;
    if (state->url) {
        free(state->url);
        state->url = NULL;
    }
    if (state->title) {
        free(state->title);
        state->title = NULL;
    }
}
