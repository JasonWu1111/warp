#import <AppKit/AppKit.h>
#import <stdint.h>

#import "host_view.h"

typedef struct {
    char *url;
    char *title;
    BOOL can_go_back;
    BOOL can_go_forward;
    BOOL is_loading;
} WarpWebViewState;

void *warp_webview_host_create(WarpHostView *hostView);
void warp_webview_host_destroy(void *hostPtr);
void warp_webview_load_url(void *hostPtr, uint64_t webviewId,
                           const char *urlUtf8);
void warp_webview_load_html(void *hostPtr, uint64_t webviewId,
                            const char *htmlUtf8, const char *baseUrlUtf8,
                            const char *allowedRootUtf8);
void warp_webview_sync_slot(void *hostPtr, uint64_t webviewId, double x,
                            double y, double width, double height);
void warp_webview_hide_all(void *hostPtr);
void warp_webview_destroy_instance(void *hostPtr, uint64_t webviewId);
void warp_webview_go_back(void *hostPtr, uint64_t webviewId);
void warp_webview_go_forward(void *hostPtr, uint64_t webviewId);
void warp_webview_reload(void *hostPtr, uint64_t webviewId);
void warp_webview_get_state(void *hostPtr, uint64_t webviewId,
                            WarpWebViewState *outState);
void warp_webview_free_state(WarpWebViewState *state);
