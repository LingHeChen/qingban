#import <AppKit/AppKit.h>

// GPUI exposes phase but not momentumPhase. Read the event being dispatched
// without installing a scroll monitor or swallowing native scrolling.
int qb_scroll_source(void) {
    if (![NSThread isMainThread]) return 0;
    NSEvent *event = NSApp.currentEvent;
    if (event.type != NSEventTypeScrollWheel) return 0;
    if (event.momentumPhase != NSEventPhaseNone) return 1;
    return event.phase == NSEventPhaseNone ? 2 : 0;
}

// Only observe magnification events delivered to our own GPUI view. Leave
// keyboard, ordinary trackpad scrolling, system sheets and other windows alone.
typedef void (*QBZoomHandler)(const void *, float, float, float, bool);

void *qb_watch_zoom(void *rawView, const void *ctx, QBZoomHandler callback) {
    __weak NSView *target = (__bridge NSView *)rawView;
    id monitor = [NSEvent addLocalMonitorForEventsMatchingMask:
        NSEventMaskMagnify | NSEventMaskSmartMagnify handler:^NSEvent *(NSEvent *event) {
        NSView *view = target;
        if (!view.window || view.window != event.window || !view.window.isKeyWindow ||
            view.window.attachedSheet) return event;
        NSPoint pt = [view convertPoint:event.locationInWindow fromView:nil];
        if (!NSPointInRect(pt, view.bounds)) return event;
        CGFloat x = pt.x - NSMinX(view.bounds);
        CGFloat y = view.isFlipped ? pt.y - NSMinY(view.bounds) : NSMaxY(view.bounds) - pt.y;
        BOOL smart = (event.type == NSEventTypeSmartMagnify);
        CGFloat delta = smart ? 0.0 : event.magnification;
        if (smart || delta != 0) callback(ctx, x, y, delta, smart);
        return nil;
    }];
    return (__bridge_retained void *)monitor;
}

void qb_unwatch_zoom(void *token) {
    id monitor = (__bridge_transfer id)token;
    [NSEvent removeMonitor:monitor];
}
