// Bind on the command worker. After physical approval, capture uses
// ScreenCaptureKit, never the meeting recorder, and requests no audio tracks.
#import <ScreenCaptureKit/ScreenCaptureKit.h>
#import <AVFoundation/AVFoundation.h>

static bool waitCapture(dispatch_semaphore_t signal, uint64_t session, double timeout) {
    double deadline = NSProcessInfo.processInfo.systemUptime + timeout;
    while (earshot_active(session) && NSProcessInfo.processInfo.systemUptime < deadline) {
        if (dispatch_semaphore_wait(signal, dispatch_time(DISPATCH_TIME_NOW, 20 * NSEC_PER_MSEC)) == 0)
            return earshot_active(session);
    }
    return false;
}

#ifdef EARSHOT_TEST
// Integration tests may select exactly one window owned by the test process.
// Never enumerate another app, capture a display, or touch the user pasteboard.
static CGWindowID testWindowID;
static SCShareableContent *testCaptureContent;
static NSPasteboard *testPasteboard;
static NSURL *testMovies;
static NSURL *testStaging;
#endif

bool earshot_screen_access(void) {
#ifdef EARSHOT_TEST
    return testWindowID != 0;
#else
    return CGPreflightScreenCaptureAccess();
#endif
}

@interface ESCaptureSource : NSObject
@property NSArray *focus;
@property CGRect windowRect;
@property CGRect displayRect;
@property CGDirectDisplayID display;
@property SCContentFilter *filter;
@end

@implementation ESCaptureSource
@end

static BOOL displayStillPresent(ESCaptureSource *source) {
    return !source.display || (CGDisplayIsActive(source.display) &&
                               CGRectEqualToRect(CGDisplayBounds(source.display), source.displayRect) &&
                               CGRectContainsRect(source.displayRect, source.windowRect));
}

bool earshot_source_valid(void *ptr) {
    @autoreleasepool {
        ESCaptureSource *source = (__bridge ESCaptureSource *)ptr;
        return source && !CGRectIsEmpty(source.windowRect) && displayStillPresent(source) &&
               CGRectEqualToRect(source.windowRect, boundsOf(source.focus[2])) &&
               earshot_matches((__bridge void *)source.focus, NULL);
    }
}

// Resolve the identity and geometry before approval, but do not start a
// stream or take a screenshot. Keep the same filter for all approved frames.
void *earshot_capture_source(void *target, uint64_t session, bool display) {
    @autoreleasepool {
        if (!earshot_active(session) || !earshot_screen_access() || !earshot_matches(target, NULL))
            return NULL;
        __block SCShareableContent *content;
        dispatch_semaphore_t ready = dispatch_semaphore_create(0);
        void (^resolved)(SCShareableContent *, NSError *) = ^(SCShareableContent *value, NSError *error) {
          if (!error)
              content = value;
          dispatch_semaphore_signal(ready);
        };
#ifdef EARSHOT_TEST
        if (display || earshot_pid(target) != getpid())
            return NULL;
        // The current-process API redacts geometry differently between
        // calls. Use the exact snapshot that supplied the synthetic AX bounds.
        resolved(testCaptureContent, nil);
#else
        [SCShareableContent getShareableContentExcludingDesktopWindows:YES
                                                   onScreenWindowsOnly:YES
                                                     completionHandler:resolved];
#endif
        if (!waitCapture(ready, session, 5) || !content)
            return NULL;
        ESCaptureSource *source = [ESCaptureSource new];
        source.focus = (__bridge NSArray *)target;
        source.windowRect = boundsOf(source.focus[2]);
        if (CGRectIsEmpty(source.windowRect))
            return NULL;
        if (display) {
            SCRunningApplication *own = nil;
            for (SCRunningApplication *app in content.applications)
                if (app.processID == getpid())
                    own = app;
            if (!own)
                return NULL;
            for (SCDisplay *screen in content.displays) {
                if (!CGRectContainsRect(screen.frame, source.windowRect))
                    continue;
                if (source.filter || !screen.displayID)
                    return NULL;
                source.display = screen.displayID;
                source.displayRect = screen.frame;
                source.filter = [[SCContentFilter alloc] initWithDisplay:screen
                                                   excludingApplications:@[ own ]
                                                        exceptingWindows:@[]];
            }
        } else {
            for (SCWindow *window in content.windows) {
                if (window.owningApplication.processID != earshot_pid(target) || window.windowLayer ||
                    !CGRectEqualToRect(source.windowRect, window.frame))
                    continue;
#ifdef EARSHOT_TEST
                if (window.windowID != testWindowID)
                    return NULL;
#endif
                if (source.filter)
                    return NULL;
                source.filter = [[SCContentFilter alloc] initWithDesktopIndependentWindow:window];
            }
        }
        if (!source.filter || !earshot_source_valid((__bridge void *)source) || !earshot_active(session))
            return NULL;
        return (void *)CFBridgingRetain(source);
    }
}

#ifdef EARSHOT_TEST
static void (^testAfterStartRequest)(void);
static atomic_uint testStreamStarts, testStreamStops, testPublishAttempts;
#endif

API_AVAILABLE(macos(15.0))
@interface ESClip : NSObject <SCRecordingOutputDelegate, SCStreamDelegate>
@property dispatch_semaphore_t finished;
@property dispatch_semaphore_t started;
@property dispatch_semaphore_t stopped;
@property NSURL *staging;
@property SCStream *stream;
@property BOOL failed;
@property BOOL abandoned;
@property BOOL ready;
@property BOOL stopRequested;
@property BOOL stopIssued;
@end
@implementation ESClip
- (instancetype)init {
    self = [super init];
    if (self) {
        _finished = dispatch_semaphore_create(0);
        _started = dispatch_semaphore_create(0);
        _stopped = dispatch_semaphore_create(0);
    }
    return self;
}
- (void)discard {
    self.abandoned = YES;
    [NSFileManager.defaultManager removeItemAtURL:self.staging error:NULL];
}
// The worker can receive Stop before ScreenCaptureKit has started. Only
// issue stop once the stream is running, including after the worker timed
// out. The callback retains this object, never the command's raw target.
- (void)requestStop {
    @synchronized(self) {
        self.stopRequested = YES;
        if (!self.ready || self.stopIssued)
            return;
        self.stopIssued = YES;
    }
    [self.stream stopCaptureWithCompletionHandler:^(NSError *error) {
      if (error)
          self.failed = YES;
#ifdef EARSHOT_TEST
      else
          atomic_fetch_add(&testStreamStops, 1);
#endif
      dispatch_semaphore_signal(self.stopped);
    }];
}
- (void)start:(uint64_t)session {
    [self.stream startCaptureWithCompletionHandler:^(NSError *error) {
      if (error) {
          self.failed = YES;
          self.stream = nil;
          [self discard];
          dispatch_semaphore_signal(self.stopped);
      } else {
#ifdef EARSHOT_TEST
          atomic_fetch_add(&testStreamStarts, 1);
#endif
          // The recording delegate can run before SCStream accepts Stop.
          // Only this completion arms requestStop.
          self.ready = YES;
          if (self.stopRequested || !earshot_active(session)) {
              self.abandoned = YES;
              [self requestStop];
          }
      }
      dispatch_semaphore_signal(self.started);
    }];
#ifdef EARSHOT_TEST
    if (testAfterStartRequest)
        testAfterStartRequest();
#endif
}
- (void)recordingOutputDidFinishRecording:(SCRecordingOutput *)output {
    if (self.abandoned)
        [self discard];
    dispatch_semaphore_signal(self.finished);
}
- (void)recordingOutput:(SCRecordingOutput *)output didFailWithError:(NSError *)error {
    self.failed = YES;
    [self discard];
    dispatch_semaphore_signal(self.finished);
}
- (void)stream:(SCStream *)stream didStopWithError:(NSError *)error {
    self.failed = YES;
    self.abandoned = YES;
}
@end

// The live byte counter can still be zero when the writer finishes. Validate
// the actual output before a recording can leave the private staging folder.
static BOOL silentVideo(NSURL *url, uint64_t session) {
    AVURLAsset *movie = [AVURLAsset URLAssetWithURL:url options:nil];
    for (AVMediaType type in @[ AVMediaTypeVideo, AVMediaTypeAudio ]) {
        if (!earshot_active(session))
            return NO;
        dispatch_semaphore_t loaded = dispatch_semaphore_create(0);
        __block BOOL valid = NO;
        [movie loadTracksWithMediaType:type
                     completionHandler:^(NSArray<AVAssetTrack *> *tracks, NSError *error) {
                       valid =
                           !error && tracks && tracks.count == ([type isEqual:AVMediaTypeVideo] ? 1 : 0);
                       dispatch_semaphore_signal(loaded);
                     }];
        if (!waitCapture(loaded, session, 2) || !valid) {
            [movie cancelLoading];
            return NO;
        }
    }
    return YES;
}

extern void earshot_countdown(uint64_t session, int seconds);

API_AVAILABLE(macos(15.0))
static bool recordClip(void *target, SCContentFilter *filter, SCStreamConfiguration *config,
                       uint64_t session, int seconds) {
    NSFileManager *fm = NSFileManager.defaultManager;
#ifdef EARSHOT_TEST
    NSURL *movies = testMovies;
    NSURL *staging = testStaging;
#else
    NSURL *movies = [fm URLsForDirectory:NSMoviesDirectory inDomains:NSUserDomainMask].firstObject;
    NSURL *staging = fm.temporaryDirectory;
#endif
    if (!movies || !staging)
        return false;
    NSString *filename = [NSString stringWithFormat:@"Earshot %@.mp4", NSUUID.UUID.UUIDString];
    NSURL *destination = [movies URLByAppendingPathComponent:filename];
    // Isolate each output, including any sidecars. Removing this directory
    // prevents a late writer from recreating a discarded clip by filename.
    NSURL *folder = [staging URLByAppendingPathComponent:NSUUID.UUID.UUIDString isDirectory:YES];
    if (![fm createDirectoryAtURL:folder
            withIntermediateDirectories:NO
                             attributes:@{
                                 NSFilePosixPermissions : @0700
                             }
                                  error:NULL])
        return false;
    NSURL *temp = [folder URLByAppendingPathComponent:filename];
    SCRecordingOutputConfiguration *file = [SCRecordingOutputConfiguration new];
    file.outputURL = temp;
    ESClip *clip = [ESClip new];
    clip.staging = folder;
    config.captureMicrophone = NO;
    clip.stream = [[SCStream alloc] initWithFilter:filter configuration:config delegate:clip];
    SCRecordingOutput *output = [[SCRecordingOutput alloc] initWithConfiguration:file delegate:clip];
    if (![clip.stream addRecordingOutput:output error:NULL] || !earshot_source_valid(target) ||
        !earshot_active(session)) {
        clip.stream = nil;
        [clip discard];
        return false;
    }
    [clip start:session];
    bool ok = waitCapture(clip.started, session, 5) && clip.ready && !clip.failed;
    double end = NSProcessInfo.processInfo.systemUptime + seconds;
    int prior = 0;
    double nextCheck = 0;
    while (ok && NSProcessInfo.processInfo.systemUptime < end) {
        double now = NSProcessInfo.processInfo.systemUptime;
        int left = (int)ceil(end - now);
        if (left != prior) {
            earshot_countdown(session, left);
            prior = left;
        }
        if (now >= nextCheck) {
            ok = earshot_source_valid(target);
            nextCheck = now + 0.2;
        }
        ok = ok && !clip.failed && earshot_active(session);
        [NSThread sleepForTimeInterval:0.02];
    }
    if (!ok || !earshot_active(session))
        clip.abandoned = YES;
    [clip requestStop];
    // The stream and file writer complete independently. Even after Stop
    // give both callbacks a bounded opportunity to drain before cleanup.
    dispatch_time_t deadline = dispatch_time(DISPATCH_TIME_NOW, 3 * NSEC_PER_SEC);
    bool stopped = dispatch_semaphore_wait(clip.stopped, deadline) == 0;
    bool finalized = stopped && clip.ready && dispatch_semaphore_wait(clip.finished, deadline) == 0;
    if (stopped)
        clip.stream = nil;
    bool saved = false;
    if (finalized && ok && !clip.abandoned && !clip.failed && silentVideo(temp, session) &&
        earshot_source_valid(target) && earshot_active(session)) {
#ifdef EARSHOT_TEST
        atomic_fetch_add(&testPublishAttempts, 1);
#endif
        saved = [fm moveItemAtURL:temp toURL:destination error:NULL];
    }
    if (saved)
        [fm removeItemAtURL:folder error:NULL];
    else
        [clip discard];
    return saved;
}

// A preview is local and transient. Approval is for the same encoded PNG
// shown here. It never enters the pasteboard, a file, or a meeting recording.
static NSPanel *imagePreview;
static uint64_t previewOwner;

void earshot_hide_preview(uint64_t session) {
    dispatch_async(dispatch_get_main_queue(), ^{
      if (session && session != previewOwner)
          return;
      [imagePreview orderOut:nil];
      imagePreview = nil;
      previewOwner = 0;
    });
}

static BOOL showPreview(NSData *png, uint64_t session) {
    NSImage *image = [[NSImage alloc] initWithData:png];
    if (!image || !bar || !earshot_active(session))
        return NO;
    NSRect area = (bar.screen ?: NSScreen.mainScreen).visibleFrame;
    CGFloat below = NSMinY(bar.frame) - NSMinY(area);
    CGFloat above = NSMaxY(area) - NSMaxY(bar.frame);
    CGFloat height = MIN(600, MAX(above, below) - 18);
    if (height < 100)
        return NO;
    CGFloat width = MIN(900, area.size.width);
    NSRect frame =
        NSMakeRect(NSMidX(area) - width / 2,
                   above > below ? NSMaxY(bar.frame) + 8 : NSMinY(bar.frame) - height - 8, width, height);
    [imagePreview orderOut:nil];
    imagePreview = [[NSPanel alloc]
        initWithContentRect:frame
                  styleMask:NSWindowStyleMaskBorderless | NSWindowStyleMaskNonactivatingPanel
                    backing:NSBackingStoreBuffered
                      defer:NO];
    imagePreview.ignoresMouseEvents = YES;
    imagePreview.hidesOnDeactivate = NO;
    imagePreview.level = NSFloatingWindowLevel;
    imagePreview.sharingType = NSWindowSharingNone;
    NSImageView *view = [NSImageView imageViewWithImage:image];
    view.imageScaling = NSImageScaleProportionallyUpOrDown;
    view.frame = imagePreview.contentView.bounds;
    [imagePreview.contentView addSubview:view];
    previewOwner = session;
    [imagePreview orderFrontRegardless];
    [imagePreview displayIfNeeded];
    return imagePreview.visible;
}

static bool captureScreen(void *ptr, uint64_t session, int seconds, unsigned x, unsigned y, unsigned width,
                          unsigned height, long clipboard, char **preview) {
    @autoreleasepool {
        if (!earshot_active(session) || !earshot_screen_access() || !earshot_source_valid(ptr) ||
            seconds < 0 || seconds > 15 || (seconds && (width || preview)))
            return false;
        ESCaptureSource *source = (__bridge ESCaptureSource *)ptr;
        SCContentFilter *filter = source.filter;
        SCStreamConfiguration *config = [SCStreamConfiguration new];
        config.capturesAudio = NO;
        config.showsCursor = NO;
        config.ignoreShadowsSingleWindow = YES;
        if (!isfinite(filter.pointPixelScale) || filter.pointPixelScale <= 0)
            return false;
        config.width = filter.contentRect.size.width * filter.pointPixelScale;
        config.height = filter.contentRect.size.height * filter.pointPixelScale;
        if (!config.width || !config.height)
            return false;
        if (x || y || width || height) {
            if (source.display || !width || !height || x >= config.width || y >= config.height ||
                width > config.width - x || height > config.height - y)
                return false;
            CGFloat scale = filter.pointPixelScale;
            config.sourceRect = CGRectMake(x / scale, y / scale, width / scale, height / scale);
            config.width = width;
            config.height = height;
        }
        if (preview) {
            CGFloat scale = MAX(config.width, config.height) / 1600.0;
            if (scale > 1) {
                config.width = MAX(1, round(config.width / scale));
                config.height = MAX(1, round(config.height / scale));
            }
        }
        if (seconds) {
            if (@available(macOS 15.0, *)) {
                return recordClip(ptr, filter, config, session, seconds);
            }
            return false;
        }
        __block NSImage *image;
        dispatch_semaphore_t done = dispatch_semaphore_create(0);
        [SCScreenshotManager captureImageWithFilter:filter
                                      configuration:config
                                  completionHandler:^(CGImageRef frame, NSError *error) {
                                    if (frame && !error)
                                        image = [[NSImage alloc] initWithCGImage:frame size:NSZeroSize];
                                    dispatch_semaphore_signal(done);
                                  }];
        if (!waitCapture(done, session, 5) || !image || !earshot_source_valid(ptr) ||
            !earshot_active(session))
            return false;
        if (preview) {
            CGImageRef pixels = [image CGImageForProposedRect:NULL context:nil hints:nil];
            if (!pixels)
                return false;
            NSBitmapImageRep *bitmap = [[NSBitmapImageRep alloc] initWithCGImage:pixels];
            NSData *png = [bitmap representationUsingType:NSBitmapImageFileTypePNG properties:@{}];
            if (!png.length || png.length > 6 * 1024 * 1024 || !earshot_source_valid(ptr) ||
                !earshot_active(session))
                return false;
            __block BOOL visible = NO;
            dispatch_sync(dispatch_get_main_queue(), ^{
              visible = showPreview(png, session);
            });
            if (!visible || !earshot_active(session)) {
                earshot_hide_preview(session);
                return false;
            }
            *preview = strdup([png base64EncodedStringWithOptions:0].UTF8String);
            return *preview != NULL;
        }
        __block BOOL copied = NO;
        dispatch_sync(dispatch_get_main_queue(), ^{
#ifdef EARSHOT_TEST
          NSPasteboard *board = testPasteboard;
#else
          NSPasteboard *board = NSPasteboard.generalPasteboard;
#endif
          if (board.changeCount == clipboard && earshot_active(session)) {
              [board clearContents];
              copied = [board writeObjects:@[ image ]];
          }
        });
        return copied;
    }
}

bool earshot_screen(void *target, uint64_t session, int seconds, unsigned x, unsigned y, unsigned width,
                    unsigned height, long clipboard) {
    return captureScreen(target, session, seconds, x, y, width, height, clipboard, NULL);
}
char *earshot_frame(void *target, uint64_t session, unsigned x, unsigned y, unsigned w, unsigned h) {
    char *png = NULL;
    captureScreen(target, session, 0, x, y, w, h, 0, &png);
    return png;
}

// Local text recognition uses only the approved single frame. No assistant
// endpoint, fallback, text-to-command conversion or clipboard write.
#import <Vision/Vision.h>
char *earshot_read_text(const char *png, uint64_t session) {
    @autoreleasepool {
        if (!earshot_active(session))
            return NULL;
        NSData *bytes = [[NSData alloc] initWithBase64EncodedString:@(png) options:0];
        if (!bytes.length)
            return NULL;
        VNRecognizeTextRequest *request = [VNRecognizeTextRequest new];
        request.recognitionLevel = VNRequestTextRecognitionLevelFast;
        request.automaticallyDetectsLanguage = NO;
        request.usesLanguageCorrection = NO;
        dispatch_semaphore_t done = dispatch_semaphore_create(0);
        __block BOOL ok = NO;
        dispatch_async(dispatch_get_global_queue(QOS_CLASS_USER_INITIATED, 0), ^{
          @autoreleasepool {
              VNImageRequestHandler *reader =
                  [[VNImageRequestHandler alloc] initWithData:bytes options:@{}];
              ok = earshot_active(session) && [reader performRequests:@[ request ] error:NULL];
              dispatch_semaphore_signal(done);
          }
        });
        if (!waitCapture(done, session, 10)) {
            [request cancel];
            return NULL;
        }
        if (!ok)
            return NULL;
        NSMutableArray *lines = [NSMutableArray array];
        NSUInteger length = 0;
        for (VNRecognizedTextObservation *match in request.results) {
            NSString *line = [match topCandidates:1].firstObject.string;
            if (!line.length)
                continue;
            length += line.length;
            if (length > 8192 || lines.count >= 128) {
                [lines addObject:@"…"];
                break;
            }
            [lines addObject:line];
        }
        if (!lines.count || !earshot_active(session))
            return NULL;
        return strdup([lines componentsJoinedByString:@"\n"].UTF8String);
    }
}
