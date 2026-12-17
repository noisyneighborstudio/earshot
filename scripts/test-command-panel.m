// Exercise the real editor and target comparison without AX permission or
// injecting any global input. Only the system's focus query is substituted.
#define EARSHOT_TEST
#import "../data/src/AskEarshot.m"
#include <assert.h>

char *earshot_provider_url(const char *name) { return NULL; }
bool earshot_model_active(const void *session) { return false; }
static NSString *submitted;
static int submittedAction;
void earshot_countdown(uint64_t session, int seconds) {}
static uint64_t visible;
void earshot_bar_action(int action, const char *text) {
    submittedAction = action;
    submitted = @(text);
}
bool earshot_active(uint64_t session) { return session == 95; }
void earshot_prompt_visible(uint64_t ticket) { visible = ticket; }

static void drain(void) {
    [NSRunLoop.currentRunLoop runUntilDate:[NSDate dateWithTimeIntervalSinceNow:0.08]];
}

int main(void) {
    @autoreleasepool {
        [NSApplication sharedApplication];
        [NSApp setActivationPolicy:NSApplicationActivationPolicyProhibited];
        NSWindow *a = [[NSWindow alloc] initWithContentRect:NSMakeRect(0, 0, 300, 200)
                                                  styleMask:NSWindowStyleMaskTitled
                                                    backing:NSBackingStoreBuffered
                                                      defer:NO];
        NSWindow *b = [[NSWindow alloc] initWithContentRect:a.frame
                                                  styleMask:NSWindowStyleMaskTitled
                                                    backing:NSBackingStoreBuffered
                                                      defer:NO];
        NSTextField *field = [NSTextField new];
        [a.contentView addSubview:field];
        fixtureFocus = @[ @123, @"fixture", a, field, @"", NSNull.null ];
        void *target = earshot_capture();
        assert(earshot_matches(target, NULL));
        assert(!earshot_screen(target, 1, false, 5, 0, 0, 0, 0, 0));
        assert(!waitCapture(dispatch_semaphore_create(0), 1, 5));
        assert(!earshot_group(0) && !earshot_group(1) && !earshot_group(2) && !earshot_group(6) &&
               !earshot_group(7));
        earshot_panel(1, "Ready", "find on page", 0);
        drain();
        assert(bar.query.enabled && (bar.styleMask & NSWindowStyleMaskNonactivatingPanel));
        NSBitmapImageRep *bitmap = [[NSBitmapImageRep alloc] initWithBitmapDataPlanes:NULL
                                                                           pixelsWide:32
                                                                           pixelsHigh:32
                                                                        bitsPerSample:8
                                                                      samplesPerPixel:3
                                                                             hasAlpha:NO
                                                                             isPlanar:NO
                                                                       colorSpaceName:NSDeviceRGBColorSpace
                                                                          bytesPerRow:0
                                                                         bitsPerPixel:0];
        memset(bitmap.bitmapData, 0, bitmap.bytesPerRow * bitmap.pixelsHigh);
        NSData *png = [bitmap representationUsingType:NSBitmapImageFileTypePNG properties:@{}];
        assert(!showPreview(png, 94));
        assert(showPreview(png, 95));
        assert(imagePreview.visible && imagePreview.ignoresMouseEvents &&
               !NSIntersectsRect(bar.frame, imagePreview.frame));
        earshot_hide_preview(94);
        drain();
        assert(imagePreview.visible);
        earshot_hide_preview(95);
        drain();
        assert(!imagePreview);
        bar.query.stringValue = @"type 한글, 世界!";
        [bar submit:nil];
        assert(submittedAction == 1 && [submitted isEqual:@"type 한글, 世界!"]);
        assert(!bar.visible && earshot_matches(target, NULL));
        earshot_panel(3, "Allow once", "", 73);
        assert(visible == 0);
        drain();
        assert(visible == 73 && !bar.query.enabled);
        NSString *longReview = [@"Review this text carefully. " stringByPaddingToLength:900
                                                                             withString:@"More content. "
                                                                        startingAtIndex:0];
        earshot_panel(3, longReview.UTF8String, "", 74);
        drain();
        assert(visible == 73 && !bar.reviewHint.hidden);
        earshot_next_review(73);
        drain();
        assert(visible == 73);
        for (int index = 0; index < 12 && visible != 74; index++) {
            earshot_next_review(74);
            drain();
        }
        assert(visible == 74);
        fixtureFocus = @[ @123, @"fixture", b, field, @"", NSNull.null ];
        assert(!earshot_matches(target, NULL));
        fixtureFocus = @[ @123, @"fixture", a, [NSTextField new], @"", NSNull.null ];
        assert(!earshot_matches(target, NULL));
        fixtureFocus = nil;
        assert(!earshot_matches(target, NULL));
        earshot_panel(5, "Which?", "", 0);
        drain();
        assert(!bar.mic.enabled && bar.query.enabled);
        bar.query.stringValue = @"click Send";
        [bar submit:nil];
        assert(submittedAction == 6 && [submitted isEqual:@"click Send"]);
        earshot_release(target);
        earshot_panel(0, "", "", 0);
        drain();
        assert(!bar.visible && !bar.details.string.length && !bar.query.stringValue.length);
    }
}
