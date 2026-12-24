#import "webview.h"

#import <Carbon/Carbon.h>
#import <WebKit/WebKit.h>
#import <stdlib.h>
#import <string.h>

void warp_webview_did_update(WarpHostView *hostView);
void warp_webview_did_click_link(WarpHostView *hostView, uint64_t webviewId, const char *urlUtf8);
void warp_webview_log(const char *messageUtf8);

static void *kWarpWebViewKVOContext = &kWarpWebViewKVOContext;
static NSString *const kWarpLocalScheme = @"warpx-local";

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
           ![scheme isEqualToString:@"file"] && ![scheme isEqualToString:kWarpLocalScheme];
}

static BOOL warp_is_inline_media_path(NSString *path) {
    NSString *ext = path.pathExtension.lowercaseString;
    return [ext isEqualToString:@"gif"] || [ext isEqualToString:@"png"] ||
           [ext isEqualToString:@"jpg"] || [ext isEqualToString:@"jpeg"] ||
           [ext isEqualToString:@"webp"] || [ext isEqualToString:@"svg"] ||
           [ext isEqualToString:@"avif"] || [ext isEqualToString:@"bmp"] ||
           [ext isEqualToString:@"ico"] || [ext isEqualToString:@"mp4"] ||
           [ext isEqualToString:@"m4v"] || [ext isEqualToString:@"webm"] ||
           [ext isEqualToString:@"mov"];
}

static NSString *warp_mime_type_for_path(NSString *path) {
    NSString *ext = path.pathExtension.lowercaseString;
    if ([ext isEqualToString:@"gif"]) return @"image/gif";
    if ([ext isEqualToString:@"png"]) return @"image/png";
    if ([ext isEqualToString:@"jpg"] || [ext isEqualToString:@"jpeg"]) return @"image/jpeg";
    if ([ext isEqualToString:@"webp"]) return @"image/webp";
    if ([ext isEqualToString:@"svg"]) return @"image/svg+xml";
    if ([ext isEqualToString:@"ico"]) return @"image/x-icon";
    if ([ext isEqualToString:@"avif"]) return @"image/avif";
    if ([ext isEqualToString:@"bmp"]) return @"image/bmp";
    if ([ext isEqualToString:@"mp4"] || [ext isEqualToString:@"m4v"]) return @"video/mp4";
    if ([ext isEqualToString:@"webm"]) return @"video/webm";
    if ([ext isEqualToString:@"mov"]) return @"video/quicktime";
    if ([ext isEqualToString:@"css"]) return @"text/css; charset=utf-8";
    if ([ext isEqualToString:@"js"] || [ext isEqualToString:@"mjs"]) {
        return @"application/javascript; charset=utf-8";
    }
    if ([ext isEqualToString:@"html"] || [ext isEqualToString:@"htm"]) {
        return @"text/html; charset=utf-8";
    }
    if ([ext isEqualToString:@"json"]) return @"application/json; charset=utf-8";
    if ([ext isEqualToString:@"txt"] || [ext isEqualToString:@"md"]) {
        return @"text/plain; charset=utf-8";
    }
    return @"application/octet-stream";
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

static SEL warp_webview_edit_selector_for_event(NSEvent *event) {
    if (!event || event.type != NSEventTypeKeyDown) {
        return NULL;
    }
    NSEventModifierFlags flags =
        event.modifierFlags & (NSEventModifierFlagCommand | NSEventModifierFlagOption |
                               NSEventModifierFlagControl | NSEventModifierFlagShift);
    if ((flags & NSEventModifierFlagCommand) == 0 ||
        (flags & (NSEventModifierFlagOption | NSEventModifierFlagControl)) != 0) {
        return NULL;
    }
    BOOL hasShift = (flags & NSEventModifierFlagShift) != 0;
    NSString *chars = event.charactersIgnoringModifiers.lowercaseString;
    if (hasShift) {
        if ([chars isEqualToString:@"z"] || event.keyCode == kVK_ANSI_Z) {
            return @selector(redo:);
        }
        return NULL;
    }
    if ([chars isEqualToString:@"c"] || event.keyCode == kVK_ANSI_C) return @selector(copy:);
    if ([chars isEqualToString:@"v"] || event.keyCode == kVK_ANSI_V) return @selector(paste:);
    if ([chars isEqualToString:@"x"] || event.keyCode == kVK_ANSI_X) return @selector(cut:);
    if ([chars isEqualToString:@"a"] || event.keyCode == kVK_ANSI_A) return @selector(selectAll:);
    if ([chars isEqualToString:@"z"] || event.keyCode == kVK_ANSI_Z) return @selector(undo:);
    return NULL;
}

@interface WarpWebView : WKWebView
@end

@implementation WarpWebView

// Dispatch standard macOS edit shortcuts directly via the responder chain when this WebView owns
// focus. WebKit2's async performKeyEquivalent: returns YES immediately and does not reliably
// re-invoke Warp's custom NSMenu items for real hardware key equivalents, so handling these
// selectors up front guarantees Cmd+C/V/X/A/Z/Shift+Z work across drawer pages, local previews,
// and popup windows.
- (BOOL)performKeyEquivalent:(NSEvent *)event {
    if (!self.isHiddenOrHasHiddenAncestor) {
        NSResponder *responder = self.window.firstResponder;
        BOOL isFocused = (responder == self) || ([responder isKindOfClass:[NSView class]] &&
                                                 [(NSView *)responder isDescendantOf:self]);
        if (isFocused) {
            SEL action = warp_webview_edit_selector_for_event(event);
            if (action != NULL && [NSApp sendAction:action to:nil from:self]) {
                return YES;
            }
        }
    }
    return [super performKeyEquivalent:event];
}

@end

@class WarpEmbeddedWebViewItem;

@interface WarpLocalSchemeHandler : NSObject <WKURLSchemeHandler>
@property(nonatomic, assign) WarpEmbeddedWebViewItem *owner;
- (instancetype)initWithOwner:(WarpEmbeddedWebViewItem *)owner;
@end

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
@property(nonatomic, assign) uint64_t webviewId;
@property(nonatomic, retain) WKWebView *webView;
@property(nonatomic, retain) NSMutableArray<WarpWebViewPopup *> *popups;
@property(nonatomic, retain) WarpLocalSchemeHandler *localSchemeHandler;
@property(nonatomic, copy) NSString *allowedRootPath;
@property(nonatomic, copy) NSString *htmlDocumentBasePath;
@property(nonatomic, assign) BOOL observing;
- (instancetype)initWithHostView:(WarpHostView *)hostView webviewId:(uint64_t)webviewId;
- (void)removePopup:(WarpWebViewPopup *)popup;
- (void)teardown;
@end

@implementation WarpLocalSchemeHandler

- (instancetype)initWithOwner:(WarpEmbeddedWebViewItem *)owner {
    self = [super init];
    if (self) {
        _owner = owner;
    }
    return self;
}

static BOOL warp_parse_byte_range(NSString *rangeHeader, unsigned long long totalLength,
                                  unsigned long long *outStart, unsigned long long *outEnd) {
    if (!rangeHeader || totalLength == 0 || ![rangeHeader hasPrefix:@"bytes="]) {
        return NO;
    }
    NSString *spec = [[rangeHeader substringFromIndex:6]
        stringByTrimmingCharactersInSet:[NSCharacterSet whitespaceCharacterSet]];
    NSRange comma = [spec rangeOfString:@","];
    if (comma.location != NSNotFound) {
        spec = [spec substringToIndex:comma.location];
    }
    NSRange dash = [spec rangeOfString:@"-"];
    if (dash.location == NSNotFound) {
        return NO;
    }
    NSString *startPart = [[spec substringToIndex:dash.location]
        stringByTrimmingCharactersInSet:[NSCharacterSet whitespaceCharacterSet]];
    NSString *endPart = [[spec substringFromIndex:dash.location + 1]
        stringByTrimmingCharactersInSet:[NSCharacterSet whitespaceCharacterSet]];

    unsigned long long start = 0;
    unsigned long long end = totalLength - 1;
    if (startPart.length == 0) {
        if (endPart.length == 0) {
            return NO;
        }
        unsigned long long suffixLen = strtoull(endPart.UTF8String, NULL, 10);
        if (suffixLen == 0) {
            return NO;
        }
        start = suffixLen >= totalLength ? 0 : (totalLength - suffixLen);
    } else {
        start = strtoull(startPart.UTF8String, NULL, 10);
        if (start >= totalLength) {
            return NO;
        }
        if (endPart.length > 0) {
            end = strtoull(endPart.UTF8String, NULL, 10);
            if (end >= totalLength) {
                end = totalLength - 1;
            }
            if (end < start) {
                return NO;
            }
        } else {
            // Cap open-ended ranges so AVFoundation / <video> scrubs large files without reading
            // the entire video into memory at once.
            const unsigned long long kMaxOpenRangeChunk = 4ULL * 1024ULL * 1024ULL;
            if (totalLength - start > kMaxOpenRangeChunk) {
                end = start + kMaxOpenRangeChunk - 1;
            }
        }
    }

    *outStart = start;
    *outEnd = end;
    return YES;
}

- (void)webView:(WKWebView *)webView startURLSchemeTask:(id<WKURLSchemeTask>)urlSchemeTask {
    (void)webView;
    NSURL *url = urlSchemeTask.request.URL;
    NSString *rawPath = url.path;
    NSString *allowedRoot = self.owner.allowedRootPath;

    NSString *resolvedFilePath = nil;
    unsigned long long totalLength = 0;
    NSString *mimeType = @"application/octet-stream";

    if (rawPath.length > 0 && allowedRoot.length > 0) {
        NSString *resolvedRoot =
            [[allowedRoot stringByStandardizingPath] stringByResolvingSymlinksInPath];
        NSString *resolvedPath =
            [[rawPath stringByStandardizingPath] stringByResolvingSymlinksInPath];
        NSString *rootPrefix = [resolvedRoot isEqualToString:@"/"]
                                   ? @"/"
                                   : [resolvedRoot stringByAppendingString:@"/"];
        BOOL allowed =
            [resolvedPath isEqualToString:resolvedRoot] || [resolvedPath hasPrefix:rootPrefix];
        if (allowed) {
            BOOL isDir = NO;
            NSFileManager *fm = [NSFileManager defaultManager];
            if ([fm fileExistsAtPath:resolvedPath isDirectory:&isDir] && !isDir) {
                NSDictionary<NSFileAttributeKey, id> *attrs =
                    [fm attributesOfItemAtPath:resolvedPath error:nil];
                totalLength = [attrs[NSFileSize] unsignedLongLongValue];
                resolvedFilePath = resolvedPath;
                mimeType = warp_mime_type_for_path(resolvedPath);
            }
        }
    }

    if (!resolvedFilePath) {
        NSHTTPURLResponse *response = [[[NSHTTPURLResponse alloc]
             initWithURL:url
              statusCode:404
             HTTPVersion:@"HTTP/1.1"
            headerFields:@{@"Content-Type" : @"text/plain"}] autorelease];
        [urlSchemeTask didReceiveResponse:response];
        [urlSchemeTask didReceiveData:[NSData data]];
        [urlSchemeTask didFinish];
        return;
    }

    NSString *rangeHeader = [urlSchemeTask.request valueForHTTPHeaderField:@"Range"];
    if (rangeHeader.length > 0) {
        unsigned long long start = 0;
        unsigned long long end = 0;
        if (!warp_parse_byte_range(rangeHeader, totalLength, &start, &end)) {
            NSDictionary<NSString *, NSString *> *headers = @{
                @"Content-Range" : [NSString stringWithFormat:@"bytes */%llu", totalLength],
                @"Accept-Ranges" : @"bytes",
                @"Access-Control-Allow-Origin" : @"*",
            };
            NSHTTPURLResponse *response =
                [[[NSHTTPURLResponse alloc] initWithURL:url
                                             statusCode:416
                                            HTTPVersion:@"HTTP/1.1"
                                           headerFields:headers] autorelease];
            [urlSchemeTask didReceiveResponse:response];
            [urlSchemeTask didReceiveData:[NSData data]];
            [urlSchemeTask didFinish];
            return;
        }

        NSFileHandle *handle = [NSFileHandle fileHandleForReadingAtPath:resolvedFilePath];
        NSData *sliceData = nil;
        if (handle) {
            @try {
                [handle seekToFileOffset:start];
                NSUInteger lengthToRead = (NSUInteger)(end - start + 1);
                sliceData = [handle readDataOfLength:lengthToRead];
            } @catch (NSException *exception) {
                (void)exception;
                sliceData = nil;
            } @finally {
                [handle closeFile];
            }
        }

        if (sliceData) {
            unsigned long long actualEnd =
                sliceData.length > 0 ? (start + (unsigned long long)sliceData.length - 1) : start;
            NSDictionary<NSString *, NSString *> *headers = @{
                @"Content-Type" : mimeType,
                @"Accept-Ranges" : @"bytes",
                @"Content-Range" : [NSString
                    stringWithFormat:@"bytes %llu-%llu/%llu", start, actualEnd, totalLength],
                @"Content-Length" :
                    [NSString stringWithFormat:@"%lu", (unsigned long)sliceData.length],
                @"Cache-Control" : @"no-cache",
                @"Access-Control-Allow-Origin" : @"*",
            };
            NSHTTPURLResponse *response =
                [[[NSHTTPURLResponse alloc] initWithURL:url
                                             statusCode:206
                                            HTTPVersion:@"HTTP/1.1"
                                           headerFields:headers] autorelease];
            [urlSchemeTask didReceiveResponse:response];
            [urlSchemeTask didReceiveData:sliceData];
            [urlSchemeTask didFinish];
            return;
        }
    }

    NSData *fileData = [NSData dataWithContentsOfFile:resolvedFilePath];
    if (fileData) {
        NSDictionary<NSString *, NSString *> *headers = @{
            @"Content-Type" : mimeType,
            @"Accept-Ranges" : @"bytes",
            @"Content-Length" : [NSString stringWithFormat:@"%lu", (unsigned long)fileData.length],
            @"Cache-Control" : @"no-cache",
            @"Access-Control-Allow-Origin" : @"*",
        };
        NSHTTPURLResponse *response = [[[NSHTTPURLResponse alloc] initWithURL:url
                                                                   statusCode:200
                                                                  HTTPVersion:@"HTTP/1.1"
                                                                 headerFields:headers] autorelease];
        [urlSchemeTask didReceiveResponse:response];
        [urlSchemeTask didReceiveData:fileData];
        [urlSchemeTask didFinish];
    } else {
        NSHTTPURLResponse *response = [[[NSHTTPURLResponse alloc]
             initWithURL:url
              statusCode:404
             HTTPVersion:@"HTTP/1.1"
            headerFields:@{@"Content-Type" : @"text/plain"}] autorelease];
        [urlSchemeTask didReceiveResponse:response];
        [urlSchemeTask didReceiveData:[NSData data]];
        [urlSchemeTask didFinish];
    }
}

- (void)webView:(WKWebView *)webView stopURLSchemeTask:(id<WKURLSchemeTask>)urlSchemeTask {
    (void)webView;
    (void)urlSchemeTask;
}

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

        WKWebView *webView = [[WarpWebView alloc] initWithFrame:frame configuration:configuration];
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

- (instancetype)initWithHostView:(WarpHostView *)hostView webviewId:(uint64_t)webviewId {
    self = [super init];
    if (self) {
        _hostView = hostView;
        _webviewId = webviewId;
        _popups = [[NSMutableArray alloc] init];
        _localSchemeHandler = [[WarpLocalSchemeHandler alloc] initWithOwner:self];
        WKWebViewConfiguration *config = [[WKWebViewConfiguration alloc] init];
        config.websiteDataStore = [WKWebsiteDataStore defaultDataStore];
        config.applicationNameForUserAgent = @"Version/17.0 Safari/605.1.15";
        config.preferences.javaScriptCanOpenWindowsAutomatically = YES;
        config.mediaTypesRequiringUserActionForPlayback = WKAudiovisualMediaTypeNone;
        [config setURLSchemeHandler:_localSchemeHandler forURLScheme:kWarpLocalScheme];

        WKWebView *webView = [[WarpWebView alloc] initWithFrame:NSZeroRect configuration:config];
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
        if (self.hostView && self.hostView.window) {
            NSResponder *responder = self.hostView.window.firstResponder;
            if (responder == self.webView || ([responder isKindOfClass:[NSView class]] &&
                                              [(NSView *)responder isDescendantOf:self.webView])) {
                [self.hostView.window makeFirstResponder:self.hostView];
            }
        }
        self.webView.navigationDelegate = nil;
        self.webView.UIDelegate = nil;
        [self.webView removeFromSuperview];
        self.webView = nil;
    }
    self.localSchemeHandler.owner = nil;
    self.localSchemeHandler = nil;
    self.allowedRootPath = nil;
    self.htmlDocumentBasePath = nil;
    self.hostView = nil;
}

- (void)dealloc {
    [self teardown];
    [_localSchemeHandler release];
    [_allowedRootPath release];
    [_htmlDocumentBasePath release];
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
    if (url && self.htmlDocumentBasePath.length > 0 &&
        navigationAction.navigationType == WKNavigationTypeLinkActivated) {
        NSString *scheme = url.scheme.lowercaseString;
        if ([scheme isEqualToString:kWarpLocalScheme]) {
            BOOL isSameDocAnchor =
                [url.path isEqualToString:self.htmlDocumentBasePath] && url.fragment.length > 0;
            if (isSameDocAnchor || warp_is_inline_media_path(url.path)) {
                decisionHandler(WKNavigationActionPolicyAllow);
                return;
            }
            if (self.hostView && url.absoluteString.UTF8String) {
                warp_webview_did_click_link(self.hostView, self.webviewId,
                                            url.absoluteString.UTF8String);
            }
            decisionHandler(WKNavigationActionPolicyCancel);
            return;
        }
        if (warp_is_http_url(url)) {
            if (self.hostView && url.absoluteString.UTF8String) {
                warp_webview_did_click_link(self.hostView, self.webviewId,
                                            url.absoluteString.UTF8String);
            }
            decisionHandler(WKNavigationActionPolicyCancel);
            return;
        }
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
    if (url && self.htmlDocumentBasePath.length > 0 &&
        ([scheme isEqualToString:kWarpLocalScheme] || warp_is_http_url(url))) {
        if (self.hostView && url.absoluteString.UTF8String) {
            warp_webview_did_click_link(self.hostView, self.webviewId,
                                        url.absoluteString.UTF8String);
        }
        return nil;
    }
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
        item = [[[WarpEmbeddedWebViewItem alloc] initWithHostView:self.hostView
                                                        webviewId:webviewId] autorelease];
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
    item.allowedRootPath = nil;
    item.htmlDocumentBasePath = nil;
    warp_load_url_in_webview(item.webView, url);
}

void warp_webview_load_html(void *hostPtr, uint64_t webviewId, const char *htmlUtf8,
                            const char *baseUrlUtf8, const char *allowedRootUtf8) {
    if (!hostPtr || !htmlUtf8) return;
    WarpWebViewHost *host = (WarpWebViewHost *)hostPtr;
    NSString *htmlString = [NSString stringWithUTF8String:htmlUtf8];
    if (!htmlString) return;
    NSURL *baseURL = nil;
    if (baseUrlUtf8 && baseUrlUtf8[0] != '\0') {
        NSString *baseString = [NSString stringWithUTF8String:baseUrlUtf8];
        if (baseString) {
            baseURL = [NSURL URLWithString:baseString];
        }
    }
    NSString *allowedRoot = nil;
    if (allowedRootUtf8 && allowedRootUtf8[0] != '\0') {
        allowedRoot = [NSString stringWithUTF8String:allowedRootUtf8];
    }
    WarpEmbeddedWebViewItem *item = [host getOrCreateItem:webviewId];
    if (!item.webView) return;
    item.allowedRootPath = allowedRoot;
    item.htmlDocumentBasePath =
        (baseURL && [baseURL.scheme.lowercaseString isEqualToString:kWarpLocalScheme])
            ? baseURL.path
            : nil;
    // These pages paint their own themed background, so show the panel behind the web view, not
    // WebKit's white, until the page appears.
    if ([item.webView respondsToSelector:NSSelectorFromString(@"_setDrawsBackground:")]) {
        [item.webView setValue:@NO forKey:@"drawsBackground"];
    }
    [item.webView loadHTMLString:htmlString baseURL:baseURL];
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
