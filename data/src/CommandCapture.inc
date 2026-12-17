// Called only on the command worker, after physical approval. Capture uses
// ScreenCaptureKit, never the meeting recorder, and requests no audio tracks.
#import <ScreenCaptureKit/ScreenCaptureKit.h>

static bool waitCapture(dispatch_semaphore_t signal, uint64_t session, double timeout) {
    double deadline = NSProcessInfo.processInfo.systemUptime + timeout;
    while (earshot_active(session) && NSProcessInfo.processInfo.systemUptime < deadline) {
        if (dispatch_semaphore_wait(signal, dispatch_time(DISPATCH_TIME_NOW, 20 * NSEC_PER_MSEC)) == 0)
            return earshot_active(session);
    }
    return false;
}

API_AVAILABLE(macos(15.0))
@interface ESClip : NSObject <SCRecordingOutputDelegate, SCStreamDelegate>
@property dispatch_semaphore_t finished;
@property BOOL failed;
@property BOOL abandoned;
@end
@implementation ESClip
- (void)recordingOutputDidFinishRecording:(SCRecordingOutput *)output {
    dispatch_semaphore_signal(self.finished);
}
- (void)recordingOutput:(SCRecordingOutput *)output didFailWithError:(NSError *)error {
    self.failed = YES;
    dispatch_semaphore_signal(self.finished);
}
- (void)stream:(SCStream *)stream didStopWithError:(NSError *)error {
    self.failed = YES;
    dispatch_semaphore_signal(self.finished);
}
@end

extern void earshot_countdown(uint64_t session, int seconds);

API_AVAILABLE(macos(15.0))
static bool recordClip(void *target, SCContentFilter *filter, SCStreamConfiguration *config,
                       uint64_t session, int seconds) {
    NSFileManager *fm = NSFileManager.defaultManager;
    NSURL *movies = [fm URLsForDirectory:NSMoviesDirectory inDomains:NSUserDomainMask].firstObject;
    if (!movies)
        return false;
    NSString *filename = [NSString stringWithFormat:@"Earshot %@.mp4", NSUUID.UUID.UUIDString];
    NSURL *destination = [movies URLByAppendingPathComponent:filename];
    NSURL *temp = [fm.temporaryDirectory URLByAppendingPathComponent:filename];
    SCRecordingOutputConfiguration *file = [SCRecordingOutputConfiguration new];
    file.outputURL = temp;
    ESClip *clip = [ESClip new];
    clip.finished = dispatch_semaphore_create(0);
    config.captureMicrophone = NO;
    SCStream *stream = [[SCStream alloc] initWithFilter:filter configuration:config delegate:clip];
    SCRecordingOutput *output = [[SCRecordingOutput alloc] initWithConfiguration:file delegate:clip];
    if (![stream addRecordingOutput:output error:NULL] || !earshot_active(session))
        return false;
    dispatch_semaphore_t started = dispatch_semaphore_create(0);
    __block BOOL ready = NO;
    [stream startCaptureWithCompletionHandler:^(NSError *error) {
      ready = !error;
      if (ready && (clip.abandoned || !earshot_active(session))) {
          [stream stopCaptureWithCompletionHandler:^(NSError *ignored) {
            [fm removeItemAtURL:temp error:NULL];
          }];
      }
      dispatch_semaphore_signal(started);
    }];
    bool ok = waitCapture(started, session, 5) && ready;
    clip.abandoned = !ok;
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
            ok = earshot_matches(target, NULL);
            nextCheck = now + 0.2;
        }
        ok = ok && !clip.failed && earshot_active(session);
        [NSThread sleepForTimeInterval:0.02];
    }
    dispatch_semaphore_t stopped = dispatch_semaphore_create(0);
    [stream stopCaptureWithCompletionHandler:^(NSError *error) {
      if (error)
          clip.failed = YES;
      dispatch_semaphore_signal(stopped);
    }];
    ok = dispatch_semaphore_wait(stopped, dispatch_time(DISPATCH_TIME_NOW, 3 * NSEC_PER_SEC)) == 0 && ok;
    ok = ok && waitCapture(clip.finished, session, 4) && !clip.failed && output.recordedFileSize > 0;
    if (ok && earshot_active(session) && [fm moveItemAtURL:temp toURL:destination error:NULL])
        return true;
    [fm removeItemAtURL:temp error:NULL];
    return false;
}

bool earshot_screen_access(void) { return CGPreflightScreenCaptureAccess(); }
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

static bool captureScreen(void *target, uint64_t session, bool display, int seconds, unsigned x, unsigned y,
                          unsigned width, unsigned height, long clipboard, char **preview) {
    @autoreleasepool {
        if (!earshot_active(session) || !earshot_screen_access())
            return false;
        __block SCShareableContent *content;
        dispatch_semaphore_t ready = dispatch_semaphore_create(0);
        [SCShareableContent
            getShareableContentExcludingDesktopWindows:YES
                                   onScreenWindowsOnly:YES
                                     completionHandler:^(SCShareableContent *value, NSError *error) {
                                       content = value;
                                       dispatch_semaphore_signal(ready);
                                     }];
        if (!waitCapture(ready, session, 5) || !content)
            return false;
        NSArray *t = (__bridge NSArray *)target;
        CGRect rect = boundsOf(t[2]);
        if (CGRectIsEmpty(rect))
            return false;
        SCContentFilter *filter = nil;
        if (display) {
            SCRunningApplication *own = nil;
            for (SCRunningApplication *app in content.applications)
                if (app.processID == getpid())
                    own = app;
            if (!own)
                return false;
            for (SCDisplay *screen in content.displays) {
                if (!CGRectContainsRect(screen.frame, rect))
                    continue;
                if (filter)
                    return false;
                filter = [[SCContentFilter alloc] initWithDisplay:screen
                                            excludingApplications:@[ own ]
                                                 exceptingWindows:@[]];
            }
        } else {
            for (SCWindow *window in content.windows) {
                if (window.owningApplication.processID != earshot_pid(target) || window.windowLayer ||
                    !CGRectEqualToRect(rect, window.frame))
                    continue;
                if (filter)
                    return false;
                filter = [[SCContentFilter alloc] initWithDesktopIndependentWindow:window];
            }
        }
        if (!filter || !earshot_matches(target, NULL) || !earshot_active(session))
            return false;
        SCStreamConfiguration *config = [SCStreamConfiguration new];
        config.capturesAudio = NO;
        config.showsCursor = NO;
        config.width = filter.contentRect.size.width * filter.pointPixelScale;
        config.height = filter.contentRect.size.height * filter.pointPixelScale;
        if (width) {
            if (!height || x + width > config.width || y + height > config.height)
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
                return recordClip(target, filter, config, session, seconds);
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
        if (!waitCapture(done, session, 5) || !image || !earshot_matches(target, NULL))
            return false;
        if (preview) {
            CGImageRef pixels = [image CGImageForProposedRect:NULL context:nil hints:nil];
            if (!pixels)
                return false;
            NSBitmapImageRep *bitmap = [[NSBitmapImageRep alloc] initWithCGImage:pixels];
            NSData *png = [bitmap representationUsingType:NSBitmapImageFileTypePNG properties:@{}];
            if (!png.length || png.length > 6 * 1024 * 1024)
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
          NSPasteboard *board = NSPasteboard.generalPasteboard;
          if (board.changeCount == clipboard && earshot_active(session)) {
              [board clearContents];
              copied = [board writeObjects:@[ image ]];
          }
        });
        return copied;
    }
}

bool earshot_screen(void *target, uint64_t session, bool display, int seconds, unsigned x, unsigned y,
                    unsigned width, unsigned height, long clipboard) {
    return captureScreen(target, session, display, seconds, x, y, width, height, clipboard, NULL);
}
char *earshot_frame(void *target, uint64_t session, unsigned x, unsigned y, unsigned w, unsigned h) {
    char *png = NULL;
    captureScreen(target, session, false, 0, x, y, w, h, 0, &png);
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
