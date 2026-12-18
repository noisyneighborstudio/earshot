// AppKit owns the editor. The command worker only receives retained, immutable
// AX references. No field values or images are read to identify a target.
#import <AppKit/AppKit.h>
#import <ApplicationServices/ApplicationServices.h>
#import <Carbon/Carbon.h>
#import <ServiceManagement/ServiceManagement.h>
#import <stdatomic.h>

extern void earshot_bar_action(int action, const char *text);
extern bool earshot_active(uint64_t session);
extern void earshot_prompt_visible(uint64_t ticket);

static id attribute(id item, CFStringRef key) {
#ifdef EARSHOT_TEST
    if ([item isKindOfClass:NSDictionary.class])
        return item[(__bridge NSString *)key];
#endif
    CFTypeRef value = NULL;
    if (!item || AXUIElementCopyAttributeValue((__bridge AXUIElementRef)item, key, &value))
        return nil;
    return CFBridgingRelease(value);
}

#ifdef EARSHOT_TEST
static NSArray *fixtureFocus;
static NSArray *readFocus(void) { return fixtureFocus; }
#else
static NSArray *readFocus(void) {
    NSRunningApplication *app = NSWorkspace.sharedWorkspace.frontmostApplication;
    if (!app.bundleIdentifier || app.processIdentifier == getpid() || !AXIsProcessTrusted() ||
        IsSecureEventInputEnabled())
        return nil;
    id ax = CFBridgingRelease(AXUIElementCreateApplication(app.processIdentifier));
    AXUIElementSetMessagingTimeout((__bridge AXUIElementRef)ax, 0.2);
    id window = attribute(ax, kAXFocusedWindowAttribute);
    id field = attribute(ax, kAXFocusedUIElementAttribute);
    NSString *role = attribute(field, kAXRoleAttribute);
    if (!window || !role || [attribute(field, kAXSubroleAttribute) isEqual:@"AXSecureTextField"] ||
        [role isEqual:@"AXSecureTextField"])
        return nil;
    return @[
        @(app.processIdentifier), app.bundleIdentifier, window, field,
        attribute(window, kAXDocumentAttribute) ?: @"", app.bundleURL ?: NSNull.null,
        attribute(window, kAXTitleAttribute) ?: @""
    ];
}

#endif

// Sample the frontmost PID at invocation without doing any AX work on the
// event tap. An intervening app activation invalidates even a switch back.
static atomic_uint activation;
static NSArray *focus(void) {
    unsigned before = atomic_load(&activation);
    NSArray *items = readFocus();
    return before == atomic_load(&activation) ? [items arrayByAddingObject:@(before)] : nil;
}

uint64_t earshot_invocation(void) {
    @autoreleasepool {
        unsigned before = atomic_load(&activation);
#ifdef EARSHOT_TEST
        int pid = [fixtureFocus[0] intValue];
#else
        int pid = NSWorkspace.sharedWorkspace.frontmostApplication.processIdentifier;
#endif
        if (pid <= 0 || pid == getpid() || before != atomic_load(&activation))
            return 0;
        return ((uint64_t)before << 32) | (uint32_t)pid;
    }
}

void *earshot_capture_invocation(uint64_t expected) {
    @autoreleasepool {
        if (!expected || expected != earshot_invocation())
            return NULL;
        NSArray *items = focus();
        if (!items || [items[0] unsignedIntValue] != (uint32_t)expected ||
            [items.lastObject unsignedIntValue] != (expected >> 32) || expected != earshot_invocation())
            return NULL;
        return (void *)CFBridgingRetain(items);
    }
}

void *earshot_capture(void) {
    @autoreleasepool {
        return (void *)CFBridgingRetain(focus());
    }
}
void earshot_release(void *target) {
    if (target)
        CFRelease(target);
}
bool earshot_matches(void *target, const char *path) {
    @autoreleasepool {
        NSArray *t = (__bridge NSArray *)target;
        return t && (!path || [t[5] isEqual:[NSURL fileURLWithPath:@(path)]]) && [t isEqual:focus()];
    }
}
int earshot_pid(void *target) { return [((__bridge NSArray *)target)[0] intValue]; }
// Use only the title already retained at invocation. It stays in local review.
char *earshot_window_title(void *target) {
    @autoreleasepool {
        NSArray *snapshot = (__bridge NSArray *)target;
        NSString *title = snapshot.count >= 8 ? snapshot[6] : nil;
        if (![title isKindOfClass:NSString.class] || !title.length)
            return NULL;
        return strdup(title.UTF8String);
    }
}
long earshot_clipboard(void) {
    @autoreleasepool {
        return NSPasteboard.generalPasteboard.changeCount;
    }
}
bool earshot_selected_field(void *target, void *results, bool consume);
bool earshot_input(void *target, uint64_t session, int code, uint64_t flags, const char *literal,
                   void *selection, int x, int y) {
    @autoreleasepool {
        if (literal) {
            NSArray *t = (__bridge NSArray *)target;
            NSString *role = attribute(t[3], kAXRoleAttribute);
            if (![@[ @"AXTextField", @"AXTextArea", @"AXComboBox" ] containsObject:role])
                return false;
            // A literal must not become Return, Tab, or an application shortcut.
            // AXSelectedText targets the retained field without a clipboard swap.
            Boolean writable = false;
            AXUIElementRef field = (__bridge AXUIElementRef)t[3];
            if (AXUIElementIsAttributeSettable(field, kAXSelectedTextAttribute, &writable) || !writable ||
                (selection && !earshot_selected_field(target, selection, true)) ||
                !earshot_matches(target, NULL) || !earshot_active(session))
                return false;
            return AXUIElementSetAttributeValue(field, kAXSelectedTextAttribute,
                                                (__bridge CFStringRef) @(literal)) == kAXErrorSuccess;
        }
        CGEventRef down = NULL, up = NULL;
        if (x || y) {
            down = CGEventCreateScrollWheelEvent(NULL, kCGScrollEventUnitLine, 2, y, x);
        } else {
            down = CGEventCreateKeyboardEvent(NULL, code, true);
            up = CGEventCreateKeyboardEvent(NULL, code, false);
            if (!down || !up) {
                if (down)
                    CFRelease(down);
                if (up)
                    CFRelease(up);
                return false;
            }
            CGEventSetFlags(down, flags);
            CGEventSetFlags(up, flags);
        }
        if (!down)
            return false;
        bool send = earshot_matches(target, NULL) && earshot_active(session);
        if (send) {
            CGEventPostToPid(earshot_pid(target), down);
            if (up)
                CGEventPostToPid(earshot_pid(target), up);
        }
        CFRelease(down);
        if (up)
            CFRelease(up);
        return send;
    }
}

@interface ESAskPanel : NSPanel <NSWindowDelegate>
@property BOOL replying;
@property uint64_t ticket;
@property NSTextField *reviewHint;
@property NSTextField *query;
@property NSTextField *status;
@property NSButton *mic;
@property NSButton *run;
@property NSButton *policy;
@property NSPopUpButton *shortcut;
@property NSPopUpButton *drift;
@property NSPopUpButton *options;
@property NSTextView *details;
@property NSString *guide;
@property NSScrollView *scroll;
@end

static ESAskPanel *bar;
static NSUserDefaults *prefs(void) { return NSUserDefaults.standardUserDefaults; }
bool earshot_review_all(void) {
    @autoreleasepool {
        return [prefs() boolForKey:@"AskEveryInput"];
    }
}
long earshot_drift(void) {
    @autoreleasepool {
        return [prefs() integerForKey:@"AskDrift"] ? 24 : 8;
    }
}
static NSArray *groups(void) {
    return @[
        @"AskControls", @"AskCapture", @"AskAssistant", @"AskNavigation", @"AskBrowser", @"AskEditing",
        @"AskMeetingDrafts", @"AskVision", @"AskOffline", @"AskLive", @"AskOfflineModels"
    ];
}
bool earshot_group(int group) {
    @autoreleasepool {
        id value = [prefs() objectForKey:groups()[group]];
        return value ? [value boolValue] : (group >= 3 && group <= 5);
    }
}
// Keep Carbon and preferences off the event tap thread.
static atomic_int chosenKey;
static bool reserved(int code) {
    CFArrayRef keys = NULL;
    if (CopySymbolicHotKeys(&keys) != noErr || !keys)
        return false;
    for (NSDictionary *key in CFBridgingRelease(keys)) {
        if ([key[(__bridge NSString *)kHISymbolicHotKeyEnabled] boolValue] &&
            [key[(__bridge NSString *)kHISymbolicHotKeyCode] intValue] == code &&
            [key[(__bridge NSString *)kHISymbolicHotKeyModifiers] intValue] == (optionKey | shiftKey))
            return true;
    }
    return false;
}
static void refreshShortcut(void) {
    int code = [prefs() integerForKey:@"AskKey"] ? 40 : 49;
    atomic_store(&chosenKey, reserved(code) ? -1 : code);
}
int earshot_bar_key(void) { return atomic_load(&chosenKey); }
void earshot_setup_panel(void) {
    dispatch_async(dispatch_get_main_queue(), ^{
      refreshShortcut();
      [NSDistributedNotificationCenter.defaultCenter addObserverForName:@"com.apple.screenIsLocked"
                                                                 object:nil
                                                                  queue:NSOperationQueue.mainQueue
                                                             usingBlock:^(NSNotification *note) {
                                                               earshot_bar_action(4, "");
                                                             }];
      NSNotificationCenter *workspace = NSWorkspace.sharedWorkspace.notificationCenter;
      [workspace addObserverForName:NSWorkspaceDidActivateApplicationNotification
                             object:nil
                              queue:NSOperationQueue.mainQueue
                         usingBlock:^(NSNotification *note) {
                           atomic_fetch_add(&activation, 1);
                         }];
      for (NSString *event in @[
               NSWorkspaceWillSleepNotification, NSWorkspaceSessionDidResignActiveNotification,
               NSWorkspaceScreensDidSleepNotification
           ]) {
          [workspace addObserverForName:event
                                 object:nil
                                  queue:NSOperationQueue.mainQueue
                             usingBlock:^(NSNotification *note) {
                               earshot_bar_action(4, "");
                             }];
      }
    });
}
int earshot_layout_key(uint32_t character, int (*lookup)(uint32_t)) {
    if ([NSThread isMainThread])
        return lookup(character);
    __block int result;
    dispatch_sync(dispatch_get_main_queue(), ^{
      result = lookup(character);
    });
    return result;
}

#include "CommandLanguages.inc"
#include "CommandProvider.inc"

static NSArray *settingsTitles(int language) {
    NSMutableArray *titles = [NSMutableArray array];
    for (NSString *name in @[
             @"Settings", @"Voice Commands…", @"Control targeting", @"Local capture", @"Text assistant",
             @"Navigation", @"Browser keys", @"Editing", @"Meeting drafts", @"Screen assistance",
             @"Offline commands", @"Live conversation", @"Local model pilot", @"Assistant setup…",
             @"Languages…", @"Launch at login"
         ])
        [titles addObject:localized(name, language)];
    return titles;
}

@implementation ESAskPanel
- (BOOL)canBecomeKeyWindow {
    return YES;
}
- (NSButton *)button:(NSString *)title x:(CGFloat)x y:(CGFloat)y width:(CGFloat)w action:(SEL)action {
    NSButton *button = [NSButton buttonWithTitle:ui(title) target:self action:action];
    button.frame = NSMakeRect(x, y, w, 30);
    [self.contentView addSubview:button];
    return button;
}
- (instancetype)init {
    self = [super initWithContentRect:NSMakeRect(0, 0, 560, 232)
                            styleMask:NSWindowStyleMaskTitled | NSWindowStyleMaskNonactivatingPanel
                              backing:NSBackingStoreBuffered
                                defer:NO];
    if (!self)
        return nil;
    self.title = @"Ask Earshot";
    self.level = NSFloatingWindowLevel;
    self.hidesOnDeactivate = NO;
    self.movableByWindowBackground = YES;
    self.collectionBehavior =
        NSWindowCollectionBehaviorCanJoinAllSpaces | NSWindowCollectionBehaviorFullScreenAuxiliary;
    self.delegate = self;
    NSTextField *caption = [NSTextField labelWithString:ui(@"Pointer drift")];
    caption.frame = NSMakeRect(18, 196, 88, 20);
    [self.contentView addSubview:caption];
    _drift = [[NSPopUpButton alloc] initWithFrame:NSMakeRect(108, 192, 104, 26)];
    [_drift addItemsWithTitles:@[ ui(@"8 points"), ui(@"24 points") ]];
    [_drift selectItemAtIndex:earshot_drift() == 24];
    _drift.target = self;
    _drift.action = @selector(configure:);
    [self.contentView addSubview:_drift];
    _options = [[NSPopUpButton alloc] initWithFrame:NSMakeRect(224, 192, 102, 26) pullsDown:YES];
    [_options addItemsWithTitles:settingsTitles(earshot_language(0))];
    for (int i = 0; i < groups().count; i++)
        [_options itemAtIndex:i + 2].state = earshot_group(i);
    _options.lastItem.state = SMAppService.mainAppService.status == SMAppServiceStatusEnabled;
    _options.target = self;
    _options.action = @selector(settings:);
    [self.contentView addSubview:_options];
    [self button:@"Test access" x:332 y:190 width:116 action:@selector(testAccess:)];
    [self button:@"Retry" x:456 y:190 width:90 action:@selector(retry:)];
    _query = [[NSTextField alloc] initWithFrame:NSMakeRect(16, 150, 388, 32)];
    _query.placeholderString = ui(@"Type a command or search the guide");
    _query.font = [NSFont systemFontOfSize:17];
    _query.target = self;
    _query.action = @selector(submit:);
    [(NSTextFieldCell *)_query.cell setSendsActionOnEndEditing:NO];
    [self.contentView addSubview:_query];
    _run = [self button:@"Run" x:408 y:150 width:64 action:@selector(submit:)];
    _mic = [self button:@"Mic" x:472 y:150 width:76 action:@selector(microphone:)];
    _reviewHint = [NSTextField labelWithString:@""];
    _reviewHint.frame = NSMakeRect(18, 154, 524, 24);
    _reviewHint.font = [NSFont boldSystemFontOfSize:14];
    _reviewHint.hidden = YES;
    [self.contentView addSubview:_reviewHint];
    _status = [NSTextField wrappingLabelWithString:@""];
    _status.frame = NSMakeRect(18, 62, 524, 78);
    _status.selectable = YES;
    [self.contentView addSubview:_status];
    _policy = [NSButton checkboxWithTitle:ui(@"Ask for every input")
                                   target:self
                                   action:@selector(configure:)];
    _policy.frame = NSMakeRect(16, 22, 164, 24);
    _policy.state = earshot_review_all();
    [self.contentView addSubview:_policy];
    _shortcut = [[NSPopUpButton alloc] initWithFrame:NSMakeRect(183, 19, 116, 28)];
    [_shortcut addItemsWithTitles:@[ @"⌥⇧ Space", @"⌥⇧ K" ]];
    [_shortcut selectItemAtIndex:earshot_bar_key() == 40];
    _shortcut.target = self;
    _shortcut.action = @selector(configure:);
    [self.contentView addSubview:_shortcut];
    [self button:@"Guide" x:302 y:18 width:78 action:@selector(help:)];
    [self button:@"Stop" x:382 y:18 width:76 action:@selector(stop:)];
    [self button:@"Close" x:460 y:18 width:88 action:@selector(closeBar:)];
    _scroll = [[NSScrollView alloc] initWithFrame:NSMakeRect(16, 58, 528, 86)];
    _scroll.hasVerticalScroller = YES;
    _details = [[NSTextView alloc] initWithFrame:_scroll.bounds];
    _details.editable = NO;
    _details.textContainer.widthTracksTextView = YES;
    _scroll.documentView = _details;
    _scroll.hidden = YES;
    [self.contentView addSubview:_scroll];
    [self center];
    [self setFrameAutosaveName:@"EarshotAsk"];
    return self;
}
- (void)clearEditor {
    _run.enabled = NO;
    NSTextView *editor = (NSTextView *)_query.currentEditor;
    if (editor.hasMarkedText) {
        [editor.inputContext discardMarkedText];
        [editor unmarkText];
    }
    [_query abortEditing];
    _query.enabled = NO;
    _query.stringValue = @"";
}
- (void)submit:(id)sender {
    NSTextView *editor = (NSTextView *)_query.currentEditor;
    if (!_query.enabled || editor.hasMarkedText)
        return;
    NSString *value = [(editor ? editor.string : _query.stringValue) copy];
    if (!value.length)
        return;
    [self clearEditor];
    [self orderOut:nil];
    earshot_bar_action(_replying ? 6 : 1, value.UTF8String);
}
- (void)microphone:(id)sender {
    earshot_bar_action(2, "");
}
- (void)stop:(id)sender {
    [self clearEditor];
    earshot_bar_action(3, "");
}
- (void)cancelOperation:(id)sender {
    [self stop:sender];
}
- (void)closeBar:(id)sender {
    earshot_bar_action(4, "");
}
- (void)settings:(id)sender {
    NSInteger group = _options.indexOfSelectedItem - 2;
    if (group < 0) {
        earshot_bar_action(5, "");
        return;
    }
    if (group == groups().count) {
        earshot_bar_action(4, "");
        setupAssistant();
        return;
    }
    if (group == groups().count + 1) {
        earshot_bar_action(4, "");
        setupLanguages();
        return;
    }
    if (group == groups().count + 2) {
        SMAppService *service = SMAppService.mainAppService;
        NSError *error = nil;
        BOOL success = service.status == SMAppServiceStatusEnabled
                           ? [service unregisterAndReturnError:&error]
                           : [service registerAndReturnError:&error];
        _options.lastItem.state = service.status == SMAppServiceStatusEnabled;
        _scroll.hidden = YES;
        _status.stringValue = success ? (service.status == SMAppServiceStatusRequiresApproval
                                             ? ui(@"Review Earshot in System Settings → Login Items.")
                                             : ui(@"Login preference updated."))
                                      : error.localizedDescription;
        return;
    }
    BOOL enabled = !earshot_group((int)group);
    [prefs() setBool:enabled forKey:groups()[group]];
    [_options itemAtIndex:group + 2].state = enabled;
    if (group == 1 && enabled && !CGPreflightScreenCaptureAccess())
        CGRequestScreenCaptureAccess();
    if ((group == 2 && !enabled) || group == 8)
        earshot_bar_action(4, "");
}
- (void)retry:(id)sender {
    if (!_mic.enabled || _query.enabled)
        earshot_bar_action(0, "");
}
- (void)testAccess:(id)sender {
    if (!_query.enabled)
        return;
    _scroll.hidden = YES;
    _status.stringValue =
        [NSString stringWithFormat:ui(@"Accessibility %@   ·   Input Monitoring %@"),
                                   AXIsProcessTrusted() ? ui(@"ready") : ui(@"off"),
                                   CGPreflightListenEventAccess() ? ui(@"ready") : ui(@"off")];
}
- (void)configure:(id)sender {
    [prefs() setInteger:_drift.indexOfSelectedItem forKey:@"AskDrift"];
    [prefs() setBool:_policy.state forKey:@"AskEveryInput"];
    if (reserved(_shortcut.indexOfSelectedItem ? 40 : 49)) {
        [_shortcut selectItemAtIndex:[prefs() integerForKey:@"AskKey"] ? 1 : 0];
        _scroll.hidden = YES;
        _status.stringValue = ui(@"This shortcut is reserved by macOS. Choose the other shortcut.");
        return;
    }
    [prefs() setInteger:_shortcut.indexOfSelectedItem forKey:@"AskKey"];
    refreshShortcut();
}
- (void)help:(id)sender {
    if (!_query.enabled || _replying)
        return;
    NSString *query = _query.stringValue;
    NSMutableArray *lines = [NSMutableArray array];
    for (NSString *line in [_guide componentsSeparatedByString:@"\n"])
        if (!query.length || [line localizedCaseInsensitiveContainsString:query])
            [lines addObject:line];
    _scroll.hidden = NO;
    _details.string = lines.count ? [lines componentsJoinedByString:@"\n"] : ui(@"No matching commands.");
}
@end

// Scrolling the desktop cancels a command. Page long reviews inside the
// panel with a dedicated key and only arm approval after the last page.
static void showReviewPage(BOOL next) {
    [bar.details.layoutManager ensureLayoutForTextContainer:bar.details.textContainer];
    NSRect view = bar.scroll.documentVisibleRect;
    if (next) {
        [bar.details scrollPoint:NSMakePoint(0, NSMinY(view) + MAX(1, NSHeight(view) - 22))];
        view = bar.scroll.documentVisibleRect;
    }
    CGFloat bottom =
        NSMaxY([bar.details.layoutManager usedRectForTextContainer:bar.details.textContainer]) +
        bar.details.textContainerInset.height;
    BOOL more = NSMaxY(view) + 0.5 < bottom;
    bar.reviewHint.stringValue =
        more ? ui(@"⌥ ↓ to read more · Esc to stop") : ui(@"⌥ Return to allow once · Esc to stop");
    [bar displayIfNeeded];
    if (!more)
        earshot_prompt_visible(bar.ticket);
}

void earshot_next_review(uint64_t ticket) {
    dispatch_async(dispatch_get_main_queue(), ^{
      if (ticket && bar.ticket == ticket && bar.visible)
          showReviewPage(YES);
    });
}

// Modes: hidden, editing, listening, executing, result, text-only reply.
void earshot_panel(int mode, const char *message, const char *guide, uint64_t ticket) {
    @autoreleasepool {
        NSString *text = @(message);
        NSString *commands = @(guide);
        dispatch_async(dispatch_get_main_queue(), ^{
          if (mode != 1)
              [bar clearEditor];
          if (!mode) {
              [bar orderOut:nil];
              bar.status.stringValue = @"";
              bar.details.string = @"";
              return;
          }
          if (!bar)
              bar = [ESAskPanel new];
          bar.guide = commands;
          bar.ticket = ticket;
          bar.reviewHint.hidden = !ticket;
          bar.run.hidden = bar.mic.hidden = bar.query.hidden = ticket != 0;
          BOOL transcript = mode == 7;
          if (transcript)
              bar.query.stringValue = text;
          bar.status.stringValue = transcript
                                       ? ui(@"Whisper preview · Check the text, then press Run or Escape.")
                                   : (mode == 1 && earshot_bar_key() == -1)
                                       ? ui(@"Shortcut conflict. Choose another shortcut below.")
                                       : text;
          bar.details.string = @"";
          bar.scroll.hidden = transcript || (!ticket && text.length < 145);
          if (!bar.scroll.hidden) {
              bar.details.string = text;
              [bar.details scrollPoint:NSZeroPoint];
          }
          bar.query.enabled = bar.run.enabled = mode == 1 || mode == 5 || transcript;
          bar.replying = mode == 5;
          bar.run.title = ui(mode == 5 ? @"Reply" : @"Run");
          bar.query.placeholderString =
              mode == 5 ? ui(@"Text follow-up or /choose N") : ui(@"Type a command or search the guide");
          bar.mic.enabled = mode == 1 || mode == 2;
          bar.mic.title = ui(mode == 2 ? @"Finish" : @"Mic");
          bar.mic.toolTip = ui(@"On-device command recognition");
          bar.options.enabled = bar.policy.enabled = bar.drift.enabled = bar.shortcut.enabled = mode != 3;
          bar.status.selectable = mode != 3;
          if (mode == 1 || mode == 5 || transcript) {
              [bar setFrame:[bar constrainFrameRect:bar.frame toScreen:bar.screen ?: NSScreen.mainScreen]
                    display:NO];
              [bar makeKeyAndOrderFront:nil];
              [bar makeFirstResponder:bar.query];
          } else {
              [bar resignKeyWindow];
              [bar orderFrontRegardless];
              if (ticket)
                  showReviewPage(NO);
          }
        });
    }
}
// Only trusted status strings take this path. Keep transcripts, questions,
// answers, review payloads and application-provided labels verbatim.
void earshot_status(int mode, const char *key, const char *guide, int seconds) {
    @autoreleasepool {
        NSString *message = seconds > 0
            ? [NSString stringWithFormat:ui(@"Recording silently · %lu s left · Esc to discard"),
                                         (unsigned long)seconds]
            : ui(@(key));
        earshot_panel(mode, message.UTF8String, guide, 0);
    }
}
#include "CommandControls.inc"
#include "CommandCapture.inc"

#include "CommandLive.inc"
