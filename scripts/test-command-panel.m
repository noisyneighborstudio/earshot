// Exercise the real editor and target comparison with private fixtures.
// The focus query and cross-process AX operations are substituted.
#define EARSHOT_TEST
#include "test-command-controls.inc"
#import "../data/src/AskEarshot.m"
#include <assert.h>

char *earshot_provider_url(const char *name) { return NULL; }
bool earshot_model_active(const void *session) { return true; }
static NSString *submitted;
static int submittedAction, submissions;
static atomic_bool capturing, activeLive;
static atomic_uint countdowns;
void earshot_countdown(uint64_t session, int seconds) {
    assert(seconds >= 1 && seconds <= 15);
    atomic_fetch_add(&countdowns, 1);
    if (session == 97)
        atomic_store(&capturing, false);
}
static uint64_t visible;
void earshot_bar_action(int action, const char *text) {
    if (action == 4)
        atomic_store(&activeLive, false);
    submissions++;
    submittedAction = action;
    submitted = @(text);
}
double earshot_live_remaining(uint64_t owner) { return earshot_active(owner) ? 35 : 0; }
void earshot_live_ended(uint64_t owner) {
    if (owner == 91)
        atomic_store(&activeLive, false);
}
bool earshot_active(uint64_t session) {
    return session == 95 || (session == 91 && atomic_load(&activeLive)) ||
           ((session == 96 || session == 97) && atomic_load(&capturing));
}
void earshot_prompt_visible(uint64_t ticket) { visible = ticket; }

static void drain(void) {
    [NSRunLoop.currentRunLoop runUntilDate:[NSDate dateWithTimeIntervalSinceNow:0.08]];
}

// Only the transport and native controls run. No microphone permission,
// Keychain lookup, desktop capture or external connection is used.
static void liveFixture(int port, NSString *reason) {
    assert(earshot_group(9) && !earshot_group(8));
    BOOL disconnect = [reason isEqual:@"disconnect"];
    BOOL switchApp = [reason isEqual:@"switch"];
    BOOL settings = [reason isEqual:@"settings"];
    BOOL sleep = [reason isEqual:@"sleep"];
    BOOL resign = [reason isEqual:@"resign"];
    if (sleep || resign)
        earshot_setup_panel();
    atomic_store(&activeLive, true);
    testEndpoint = [NSURL URLWithString:[NSString stringWithFormat:@"ws://127.0.0.1:%d", port]];
    CGRect frame = CGRectMake(20, 20, 320, 200);
    NSDictionary *window = @{
        @"AXPosition" : CFBridgingRelease(AXValueCreate(kAXValueCGPointType, &frame.origin)),
        @"AXSize" : CFBridgingRelease(AXValueCreate(kAXValueCGSizeType, &frame.size))
    };
    fixtureFocus = @[ @123, @"fixture", window, @"field", @"", NSNull.null ];
    ESCaptureSource *source = [ESCaptureSource new];
    source.focus = focus();
    source.windowRect = frame;
    earshot_panel(3, "Connecting", "", 0);
    drain();
    __block int result;
    dispatch_semaphore_t done = dispatch_semaphore_create(0);
    dispatch_async(dispatch_get_global_queue(QOS_CLASS_USER_INITIATED, 0), ^{
      result = earshot_live(91, (__bridge void *)source, "AQID");
      dispatch_semaphore_signal(done);
    });
    double deadline = NSProcessInfo.processInfo.systemUptime + 8;
    if ([reason isEqual:@"startup"]) {
        // The server has received session.update but has not authorized the mic.
        // Read on a worker so the main queue can still perform focus checks.
        dispatch_async(dispatch_get_global_queue(QOS_CLASS_USER_INITIATED, 0), ^{
          assert(getchar() == '!');
          atomic_store(&activeLive, false);
        });
        while (dispatch_semaphore_wait(done, DISPATCH_TIME_NOW)) {
            assert(NSProcessInfo.processInfo.systemUptime < deadline);
            drain();
        }
        assert(!atomic_load(&activeLive) && result < 0 && !testLive && !submissions);
        return;
    }
    while (!testLive && NSProcessInfo.processInfo.systemUptime < deadline)
        drain();
    assert(testLive && testLive.ready && testLive.muteButton.superview);
    assert(testLive.sharing && !testLive.muted && testLive.secondsLeft == 35);
    NSData *samples = [NSData dataWithBytes:"ab" length:2];
    [testLive mute:nil];
    assert(testLive.muted);
    [testLive sendAudio:samples generation:testLive.audioGeneration];
    NSUInteger old = testLive.audioGeneration;
    [testLive mute:nil];
    [testLive sendAudio:samples generation:old];
    if (disconnect || [reason isEqual:@"stop"]) {
        [testLive stopSharing:nil];
        [testLive sendImage:@"late"];
        assert(!testLive.sharing && !testLive.shareButton.enabled);
    }
    [testLive sendAudio:samples generation:testLive.audioGeneration];
    while (!testLive.reply.length && !testLive.ended && NSProcessInfo.processInfo.systemUptime < deadline)
        drain();
    assert([testLive.reply isEqual:@"click Send"]);
    assert(!submissions);
    if (switchApp)
        atomic_fetch_add(&activation, 1);
    else if (settings) {
        [testLive settings:nil];
        assert(!atomic_load(&activeLive) && submissions == 2 && submittedAction == 5);
    } else if (sleep || resign) {
        // Only notify observers in this process. Never sleep or lock the Mac.
        NSString *name = sleep ? NSWorkspaceWillSleepNotification : NSWorkspaceSessionDidResignActiveNotification;
        [NSWorkspace.sharedWorkspace.notificationCenter postNotificationName:name object:nil];
        assert(!atomic_load(&activeLive) && submissions == 1 && submittedAction == 4);
    } else if ([reason isEqual:@"deadline"])
        testLive.started = NSProcessInfo.processInfo.systemUptime - 46;
    else if (!disconnect)
        atomic_store(&activeLive, false);
    int expectedSubmissions = submissions;
    while (dispatch_semaphore_wait(done, DISPATCH_TIME_NOW)) {
        assert(NSProcessInfo.processInfo.systemUptime < deadline);
        drain();
    }
    assert(testLive.ended && !testLive.mic && !testLive.muteButton.superview);
    assert((result < 0) == (disconnect || switchApp) && submissions == expectedSubmissions);
    [testLive sendAudio:samples generation:testLive.audioGeneration];
    [testLive sendImage:@"late"];
    drain();
    assert(!imagePreview);
}

static NSArray *formatArguments(NSString *format) {
    NSMutableArray *args = [NSMutableArray array];
    for (NSUInteger i = 0; i < format.length; i++) {
        if ([format characterAtIndex:i] != '%')
            continue;
        NSString *tail = [format substringFromIndex:i];
        assert([tail hasPrefix:@"%@"] || [tail hasPrefix:@"%lu"]);
        [args addObject:[tail hasPrefix:@"%@"] ? @"object" : @"count"];
    }
    return args;
}

static void testBarLanguages(void) {
    for (int language = 2; language <= 4; language++) {
        for (NSString *english in translations()) {
            NSString *value = localized(english, language);
            assert(value.length && ![value isEqual:english]);
            assert([formatArguments(value) isEqual:formatArguments(english)]);
        }
        NSArray *titles = settingsTitles(language);
        assert(titles.count == groups().count + 5);
        assert([NSSet setWithArray:titles].count == titles.count);
        assert([titles[2] isEqual:localized(@"Control targeting", language)]);
        assert([titles[3] isEqual:localized(@"Local capture", language)]);
        assert([titles[10] isEqual:localized(@"Offline commands", language)]);
        assert([titles[11] isEqual:localized(@"Live conversation", language)]);
        assert(![localized(@"Window on", language) isEqual:localized(@"Window off", language)]);
        assert(![localized(@"Muted", language) isEqual:localized(@"Mic on", language)]);
    }
}

static NSMutableDictionary *testNode(NSString *role, NSString *label, CGRect frame) {
    NSMutableDictionary *node = [@{
        @"AXRole" : role,
        @"AXTitle" : label,
        @"AXEnabled" : @YES,
        @"AXPosition" : CFBridgingRelease(AXValueCreate(kAXValueCGPointType, &frame.origin)),
        @"AXSize" : CFBridgingRelease(AXValueCreate(kAXValueCGSizeType, &frame.size))
    } mutableCopy];
    if (testAXWindow)
        node[@"AXWindow"] = testAXWindow;
    return node;
}

static void testControlScan(void) {
    testAXWindow = testNode(@"AXWindow", @"Fixture", CGRectMake(0, 0, 900, 600));
    NSMutableDictionary *find = testNode(@"AXButton", @"Search", CGRectMake(60, 80, 95, 36));
    NSMutableDictionary *other = testNode(@"AXButton", @"Filter", CGRectMake(200, 80, 95, 36));
    NSMutableDictionary *secure = testNode(@"AXTextField", @"Password", CGRectMake(60, 180, 100, 24));
    secure[@"AXSubrole"] = @"AXSecureTextField";
    testAXChildren = @[ find, other, secure ];
    fixtureFocus = @[ @(getpid()), @"fixture", testAXWindow, find, @"", NSNull.null, @"Fixture" ];
    void *target = earshot_capture();
    assert(!earshot_scan(target, 94, NULL));
    assert(!earshot_scan(target, 95, "Password"));
    assert(!earshot_scan(target, 95, "Missing"));
    other[@"AXTitle"] = @"search";
    assert(!earshot_scan(target, 95, "Search"));
    other[@"AXTitle"] = @"Filter";
    unreadable = other;
    assert(!earshot_scan(target, 95, "Search"));
    unreadable = nil;
    partialRead = YES;
    assert(!earshot_scan(target, 95, "Search"));
    partialRead = NO;
    void *list = earshot_scan(target, 95, NULL);
    assert(list && !earshot_label(list, 2));
    char *label = earshot_label(list, 1);
    assert(label && [@(label) isEqual:@"AXButton · Filter"]);
    free(label);
    earshot_mark(list, true, 95);
    drain();
    assert(markers.count == 2 && markers.firstObject.visible && markers.firstObject.ignoresMouseEvents);
    earshot_hide_marks(94);
    drain();
    assert(markers.count == 2);
    assert(earshot_outline(target, list, 1, 95));
    drain();
    assert(markers.count == 1 && !presses);
    earshot_hide_marks(95);
    drain();
    assert(!markers.count);
    assert(earshot_press(target, list, 1, 95));
    assert(!earshot_press(target, list, 1, 95));
    assert(!earshot_press(target, list, 0, 95));
    assert(presses == 1);
    earshot_release(list);
    for (int reason = 0; reason < 6; reason++) {
        list = earshot_scan(target, 95, "search");
        assert(list);
        NSDictionary *original = find.copy;
        NSArray *focus = fixtureFocus;
        if (reason == 0)
            occluded = find;
        if (reason == 1)
            find[@"AXTitle"] = @"Send";
        if (reason == 2)
            find[@"AXPosition"] = other[@"AXPosition"];
        if (reason == 3)
            find[@"AXEnabled"] = @NO;
        if (reason == 4)
            fixtureFocus = nil;
        uint64_t session = reason == 5 ? 94 : 95;
        assert(!earshot_outline(target, list, 0, session));
        assert(!earshot_press(target, list, 0, session));
        assert(presses == 1);
        fixtureFocus = focus;
        [find setDictionary:original];
        occluded = nil;
        earshot_release(list);
    }
    list = earshot_scan(target, 95, "Search");
    assert(list);
    rejectPress = YES;
    assert(!earshot_press(target, list, 0, 95));
    rejectPress = NO;
    assert(!earshot_press(target, list, 0, 95) && presses == 2);
    earshot_release(list);

    // Pointer events go only to recordInput above, including generated down/up
    // pairs. No global cursor or app receives a click from this test.
    testCursor = CGPointMake(105, 96);
    void *pointer = earshot_pointer(target);
    assert(pointer && earshot_pointer_click(target, pointer, 95, 2, false));
    assert(postedCount == 4 && posted[0] == kCGEventLeftMouseDown && posted[1] == kCGEventLeftMouseUp &&
           posted[2] == kCGEventLeftMouseDown && posted[3] == kCGEventLeftMouseUp);
    assert(!earshot_pointer_click(target, pointer, 95, 2, false));
    earshot_release(pointer);
    postedCount = 0;
    pointer = earshot_pointer(target);
    assert(pointer && earshot_pointer_click(target, pointer, 95, 1, true));
    assert(postedCount == 2 && posted[0] == kCGEventRightMouseDown && posted[1] == kCGEventRightMouseUp);
    earshot_release(pointer);
    pointer = earshot_pointer(target);
    testCursor.x++;
    assert(!earshot_pointer_click(target, pointer, 95, 1, false) && postedCount == 2);
    earshot_release(pointer);

    NSMutableArray *many = [NSMutableArray array];
    for (int i = 0; i < 49; i++)
        [many addObject:testNode(@"AXButton", @(i).stringValue,
                                 CGRectMake(40 + 80 * (i % 8), 50 + 55 * (i / 8), 50, 32))];
    testAXChildren = many;
    list = earshot_scan(target, 95, NULL);
    assert(list && !earshot_label(list, 48));
    label = earshot_label(list, 47);
    assert(label && [@(label) isEqual:@"AXButton · 47"]);
    free(label);
    earshot_release(list);
    earshot_release(target);
    fixtureFocus = nil;
    testAXWindow = nil;
    testAXChildren = nil;
}

static void testSavedSearchField(void) {
    testAXWindow = testNode(@"AXWindow", @"Fixture", CGRectMake(0, 0, 900, 600));
    NSMutableDictionary *search = testNode(@"AXTextField", @"Search", CGRectMake(60, 80, 160, 32));
    NSMutableDictionary *other = testNode(@"AXTextField", @"Message", CGRectMake(60, 160, 160, 32));
    testAXChildren = @[ search, other ];
    NSArray *focused = @[ @(getpid()), @"fixture", testAXWindow, search, @"doc", NSNull.null, @"Fixture" ];
    const char *literal = "delete everything · 검색";
    for (int reason = 0; reason <= 8; reason++) {
        NSDictionary *original = search.copy;
        fixtureFocus = focused;
        void *target = earshot_capture();
        void *field = earshot_scan(target, 95, "Search");
        assert(field && earshot_selected_field(target, field, false));
        if (reason == 0)
            search[@"AXTitle"] = @"Message";
        if (reason == 1)
            search[@"AXSubrole"] = @"AXSecureTextField";
        if (reason == 2)
            search[@"AXEnabled"] = @NO;
        if (reason == 3)
            occluded = search;
        if (reason == 4)
            search[@"AXPosition"] = other[@"AXPosition"];
        if (reason == 5)
            fixtureFocus = @[ @(getpid()), @"fixture", testAXWindow, other, @"doc", NSNull.null, @"Fixture" ];
        if (reason == 6)
            fixtureFocus = @[ @(getpid()), @"fixture", testAXWindow, search, @"new", NSNull.null, @"Fixture" ];
        bool ok = earshot_input(target, reason == 7 ? 94 : 95, 0, 0, literal, field, 0, 0);
        assert(ok == (reason == 8));
        fixtureFocus = focused;
        occluded = nil;
        [search setDictionary:original];
        assert(!earshot_input(target, 95, 0, 0, literal, field, 0, 0));
        assert(edits == (reason == 8 ? 1 : 0));
        earshot_release(field);
        earshot_release(target);
    }
    assert(editedField == search && [editedText isEqual:@(literal)]);
    editedField = editedText = nil;
    fixtureFocus = testAXChildren = nil;
    testAXWindow = nil;
}

static void testScrollContext(NSWindow *window) {
    NSMutableDictionary *scroll = [@{
        @"AXRole" : @"AXScrollBar",
        @"AXWindow" : window,
        @"AXEnabled" : @YES,
        @"AXMinValue" : @10,
        @"AXMaxValue" : @50,
        @"AXValue" : @20
    } mutableCopy];
    NSMutableDictionary *area =
        [@{@"AXRole" : @"AXScrollArea", @"AXWindow" : window, @"AXVerticalScrollBar" : scroll} mutableCopy];
    NSMutableDictionary *child =
        [@{@"AXRole" : @"AXTextArea", @"AXWindow" : window, @"AXParent" : area} mutableCopy];
    fixtureFocus = @[ @123, @"fixture", window, child, @"", NSNull.null ];
    void *target = earshot_capture();
    void *context = earshot_scrollbar(target);
    assert(context && earshot_scroll_position(target, context) == 0.25);
    scroll[@"AXValue"] = @50;
    assert(earshot_scroll_position(target, context) == 1.0);
    for (id bad in @[ @60, @9, @"20", NSNull.null ]) {
        scroll[@"AXValue"] = bad;
        assert(isnan(earshot_scroll_position(target, context)));
    }
    scroll[@"AXValue"] = @20;
    scroll[@"AXMaxValue"] = @60;
    assert(isnan(earshot_scroll_position(target, context)));
    scroll[@"AXMaxValue"] = @50;
    child[@"AXSubrole"] = @"AXSecureTextField";
    assert(!earshot_scrollbar(target));
    [child removeObjectForKey:@"AXSubrole"];
    area[@"AXVerticalScrollBar"] = @{@"AXRole" : @"AXTextField"};
    assert(isnan(earshot_scroll_position(target, context)));
    earshot_release(context);
    earshot_release(target);
}

#include "test-command-capture.inc"

int main(void) {
    @autoreleasepool {
        [NSApplication sharedApplication];
        if (getenv("EARSHOT_CAPTURE_FIXTURE")) {
            [NSApp setActivationPolicy:NSApplicationActivationPolicyProhibited];
            if (@available(macOS 14.4, *))
                captureFixture(@(getenv("EARSHOT_CAPTURE_FIXTURE")));
            else
                fprintf(stderr, "ScreenCaptureKit fixture requires macOS 14.4 or newer.\n");
            return 0;
        }
        if (getenv("EARSHOT_LIVE_FIXTURE")) {
            [NSApp setActivationPolicy:NSApplicationActivationPolicyProhibited];
            liveFixture(atoi(getenv("EARSHOT_LIVE_FIXTURE")), @(getenv("EARSHOT_LIVE_END")));
            return 0;
        }
        testBarLanguages();
        assert(earshot_group(8));
        char *reply = NULL;
        assert(earshot_model_request("http://127.0.0.1:1/v1", NULL, NULL, &reply) == 0 && !reply);
        assert(earshot_model_request("https://example.invalid/v1", NULL, NULL, &reply) == 0 && !reply);
        assert([localized(@"Stop", 2) isEqual:@"중지"]);
        assert([localized(@"Mic", 3) isEqual:@"麦克风"]);
        assert([localized(@"Mic", 4) isEqual:@"麥克風"]);
        assert([localized(@"Unknown", 2) isEqual:@"Unknown"]);
        assert([localized(@"Stop", 42) isEqual:@"Stop"]);
        [NSApp setActivationPolicy:NSApplicationActivationPolicyProhibited];
        NSWindow *a = [[NSWindow alloc] initWithContentRect:NSMakeRect(0, 0, 300, 200)
                                                  styleMask:NSWindowStyleMaskTitled
                                                    backing:NSBackingStoreBuffered
                                                      defer:NO];
        NSWindow *b = [[NSWindow alloc] initWithContentRect:a.frame
                                                  styleMask:NSWindowStyleMaskTitled
                                                    backing:NSBackingStoreBuffered
                                                      defer:NO];
        testControlScan();
        testSavedSearchField();
        testScrollContext(a);
        NSTextField *field = [NSTextField new];
        [a.contentView addSubview:field];
        fixtureFocus = @[ @123, @"fixture", a, field, @"", NSNull.null, @"Sample A" ];
        uint64_t invocation = earshot_invocation();
        void *initial = earshot_capture_invocation(invocation);
        assert(initial && earshot_matches(initial, NULL));
        char *title = earshot_window_title(initial);
        assert(title && [@(title) isEqual:@"Sample A"]);
        free(title);
        NSArray *original = fixtureFocus;
        fixtureFocus = @[ @456, @"other", b, field, @"", NSNull.null ];
        assert(!earshot_capture_invocation(invocation));
        fixtureFocus = original;
        atomic_fetch_add(&activation, 2);
        assert(!earshot_capture_invocation(invocation));
        assert(!earshot_matches(initial, NULL));
        earshot_release(initial);
        void *target = earshot_capture_invocation(earshot_invocation());
        assert(earshot_matches(target, NULL));
        assert(!earshot_capture_source(target, 1, false));
        assert(!earshot_capture_source(target, 95, false));
        assert(!waitCapture(dispatch_semaphore_create(0), 1, 5));
        assert(!earshot_group(0) && !earshot_group(1) && !earshot_group(2) && !earshot_group(6) &&
               !earshot_group(7));
        // A transcript or approval can literally match an interface string.
        // Only a status emitted by the app may be translated.
        earshot_status(2, "Listening… Press Finish to run.", "", 0);
        drain();
        assert([bar.status.stringValue isEqual:ui(@"Listening… Press Finish to run.")]);
        earshot_panel(2, "Listening… Press Finish to run.", "", 0);
        drain();
        assert([bar.status.stringValue isEqual:@"Listening… Press Finish to run."]);
        earshot_status(3, "", "", 15);
        drain();
        NSString *countdown = [NSString stringWithFormat:ui(@"Recording silently · %lu s left · Esc to discard"), 15UL];
        assert([bar.status.stringValue isEqual:countdown]);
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
        NSImage *word = [[NSImage alloc] initWithSize:NSMakeSize(800, 200)];
        [word lockFocus];
        [NSColor.whiteColor setFill];
        NSRectFill(NSMakeRect(0, 0, 800, 200));
        [@"HELLO WORLD" drawAtPoint:NSMakePoint(40, 40)
                     withAttributes:@{
                         NSFontAttributeName : [NSFont boldSystemFontOfSize:80],
                         NSForegroundColorAttributeName : NSColor.blackColor
                     }];
        [word unlockFocus];
        NSBitmapImageRep *sample = [[NSBitmapImageRep alloc] initWithData:word.TIFFRepresentation];
        NSData *rendered = [sample representationUsingType:NSBitmapImageFileTypePNG properties:@{}];
        NSString *encoded = [rendered base64EncodedStringWithOptions:0];
        assert(!earshot_read_text(encoded.UTF8String, 94));
        __block char *recognized = NULL;
        dispatch_semaphore_t finished = dispatch_semaphore_create(0);
        dispatch_async(dispatch_get_global_queue(QOS_CLASS_USER_INITIATED, 0), ^{
          recognized = earshot_read_text(encoded.UTF8String, 95);
          dispatch_semaphore_signal(finished);
        });
        while (dispatch_semaphore_wait(finished, DISPATCH_TIME_NOW))
            drain();
        assert(recognized && [@(recognized) localizedCaseInsensitiveContainsString:@"HELLO"]);
        free(recognized);
        NSTextView *editor = (NSTextView *)bar.query.currentEditor;
        assert(editor && [editor isKindOfClass:NSTextView.class]);
        [editor insertText:@"type " replacementRange:NSMakeRange(NSNotFound, 0)];
        [editor setMarkedText:@"한"
                selectedRange:NSMakeRange(1, 0)
             replacementRange:NSMakeRange(NSNotFound, 0)];
        assert(editor.hasMarkedText);
        [bar submit:nil];
        assert(submissions == 0 && editor.hasMarkedText && bar.visible);
        [editor insertText:@"한글, 世界!" replacementRange:editor.markedRange];
        assert(!editor.hasMarkedText);
        [bar submit:nil];
        [bar submit:nil];
        assert(submissions == 1 && submittedAction == 1 && [submitted isEqual:@"type 한글, 世界!"]);
        assert(!bar.visible && earshot_matches(target, NULL));
        earshot_panel(1, "Ready", "", 0);
        drain();
        editor = (NSTextView *)bar.query.currentEditor;
        [editor setMarkedText:@"取消"
                selectedRange:NSMakeRange(2, 0)
             replacementRange:NSMakeRange(NSNotFound, 0)];
        assert(editor.hasMarkedText);
        [bar cancelOperation:nil];
        assert(submissions == 2 && submittedAction == 3);
        earshot_panel(4, "Stopped.", "", 0);
        drain();
        [bar submit:nil];
        assert(submissions == 2 && !bar.query.stringValue.length && !editor.hasMarkedText);
        earshot_panel(7, "Click Send", "", 0);
        drain();
        assert(bar.query.enabled && !bar.replying && [bar.query.stringValue isEqual:@"Click Send"]);
        assert(submissions == 2 && submittedAction == 3);
        earshot_panel(3, "Remove settings", "", 73);
        assert(visible == 0);
        drain();
        assert(visible == 73 && !bar.query.enabled);
        assert([bar.details.string isEqual:@"Remove settings"]);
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
        fixtureFocus = @[ @123, @"fixture", b, field, @"", NSNull.null, @"Sample A" ];
        assert(!earshot_matches(target, NULL));
        fixtureFocus = @[ @123, @"fixture", a, field, @"", NSNull.null, @"Sample B" ];
        assert(!earshot_matches(target, NULL));
        fixtureFocus = @[ @123, @"fixture", a, [NSTextField new], @"", NSNull.null, @"Sample A" ];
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
