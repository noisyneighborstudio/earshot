// Exercise ScreenCaptureKit with this process's own nonactivating window only.
// The fixture receives a disposable directory and a private pasteboard.
#import <CoreMedia/CoreMedia.h>

@interface CaptureSwatch : NSView
@end
@implementation CaptureSwatch
- (void)drawRect:(NSRect)dirtyRect {
    [NSColor.blueColor setFill];
    NSRectFill(self.bounds);
    [NSColor.redColor setFill];
    NSRectFill(NSMakeRect(0, NSMidY(self.bounds), NSMidX(self.bounds), NSMidY(self.bounds)));
}
@end

static NSBitmapImageRep *copiedImage(void) {
    NSData *image = [testPasteboard dataForType:NSPasteboardTypeTIFF];
    assert(image);
    return [NSBitmapImageRep imageRepWithData:image];
}
static void checkColor(NSBitmapImageRep *image, int x, int y, BOOL red) {
    NSColor *pixel = [[image colorAtX:x y:y] colorUsingColorSpace:NSColorSpace.sRGBColorSpace];
    assert(red ? (pixel.redComponent > 0.85 && pixel.blueComponent < 0.2)
               : (pixel.blueComponent > 0.85 && pixel.redComponent < 0.2));
}
static NSArray *filesAt(NSURL *url) {
    NSArray *files = [NSFileManager.defaultManager contentsOfDirectoryAtURL:url
                                                 includingPropertiesForKeys:nil
                                                                    options:0
                                                                      error:NULL];
    assert(files);
    return files;
}
static void checkClip(NSURL *url) {
    AVURLAsset *asset = [AVURLAsset URLAssetWithURL:url options:nil];
    dispatch_semaphore_t read = dispatch_semaphore_create(0);
    [asset loadTracksWithMediaType:AVMediaTypeAudio
                 completionHandler:^(NSArray<AVAssetTrack *> *tracks, NSError *error) {
                   assert(!error && tracks && tracks.count == 0);
                   dispatch_semaphore_signal(read);
                 }];
    assert(waitCapture(read, 95, 3));
    [asset
        loadTracksWithMediaType:AVMediaTypeVideo
              completionHandler:^(NSArray<AVAssetTrack *> *tracks, NSError *error) {
                assert(!error && tracks.count == 1);
#pragma clang diagnostic push
#pragma clang diagnostic ignored "-Wdeprecated-declarations"
                double duration = CMTimeGetSeconds(tracks.firstObject.timeRange.duration);
#pragma clang diagnostic pop
                fprintf(stderr, "Fixture clip %.3f s, one video track and zero audio tracks\n", duration);
                assert(duration >= 0.7 && duration <= 1.5);
                dispatch_semaphore_signal(read);
              }];
    assert(waitCapture(read, 95, 3));
}

API_AVAILABLE(macos(14.4))
static void captureChecks(void) {
    dispatch_semaphore_t ready = dispatch_semaphore_create(0);
    __block CGRect frame = CGRectZero;
    [SCShareableContent getCurrentProcessShareableContentWithCompletionHandler:^(
                            SCShareableContent *content, NSError *error) {
      assert(!error);
      testCaptureContent = content;
      for (SCWindow *window in content.windows)
          if (window.windowID == testWindowID && window.owningApplication.processID == getpid())
              frame = window.frame;
      dispatch_semaphore_signal(ready);
    }];
    assert(waitCapture(ready, 95, 4) && !CGRectIsEmpty(frame));
    NSMutableDictionary *window = [@{
        @"AXPosition" : CFBridgingRelease(AXValueCreate(kAXValueCGPointType, &frame.origin)),
        @"AXSize" : CFBridgingRelease(AXValueCreate(kAXValueCGSizeType, &frame.size))
    } mutableCopy];
    fixtureFocus = @[ @(getpid()), @"fixture", window, @"field", @"", NSNull.null, @"swatch" ];
    void *target = earshot_capture();
    assert(!earshot_capture_source(target, 94, false));
    assert(!earshot_capture_source(target, 95, true));
    void *ptr = earshot_capture_source(target, 95, false);
    assert(ptr && earshot_source_valid(ptr));
    ESCaptureSource *source = (__bridge ESCaptureSource *)ptr;
    unsigned width = source.filter.contentRect.size.width * source.filter.pointPixelScale;
    unsigned height = source.filter.contentRect.size.height * source.filter.pointPixelScale;
    assert(width > 100 && height > 100);
    assert(earshot_screen(ptr, 95, 0, 0, 0, 0, 0, testPasteboard.changeCount));
    NSBitmapImageRep *full = copiedImage();
    assert(full.pixelsWide == width && full.pixelsHigh == height);
    checkColor(full, width / 4, height / 4, YES);
    checkColor(full, 3 * width / 4, 3 * height / 4, NO);
    for (int i = 0; i < 2; i++) {
        unsigned x = i ? width * 3 / 4 : width / 4;
        unsigned y = i ? height * 3 / 4 : height / 4;
        assert(earshot_screen(ptr, 95, 0, x, y, 28, 18, testPasteboard.changeCount));
        NSBitmapImageRep *crop = copiedImage();
        assert(crop.pixelsWide == 28 && crop.pixelsHigh == 18);
        checkColor(crop, 1, 1, !i);
        checkColor(crop, 26, 16, !i);
    }
    // A provider preview must match the approved crop without touching the pasteboard.
    long stamp = testPasteboard.changeCount;
    char *encoded = earshot_frame(ptr, 95, width / 4, height / 4, 28, 18);
    assert(encoded);
    NSData *png = [[NSData alloc] initWithBase64EncodedString:@(encoded) options:0];
    free(encoded);
    NSBitmapImageRep *preview = [NSBitmapImageRep imageRepWithData:png];
    assert(preview.pixelsWide == 28 && preview.pixelsHigh == 18);
    checkColor(preview, 14, 9, YES);
    dispatch_sync(dispatch_get_main_queue(), ^{
      assert(imagePreview.visible && previewOwner == 95);
      NSImageView *view = imagePreview.contentView.subviews.firstObject;
      NSBitmapImageRep *shown = [NSBitmapImageRep imageRepWithData:view.image.TIFFRepresentation];
      assert(shown.pixelsWide == 28 && shown.pixelsHigh == 18);
      checkColor(shown, 14, 9, YES);
    });
    earshot_hide_preview(95);
    dispatch_sync(dispatch_get_main_queue(), ^{
      assert(!imagePreview);
    });
    assert(stamp == testPasteboard.changeCount);

    [testPasteboard clearContents];
    [testPasteboard setString:@"unchanged" forType:NSPasteboardTypeString];
    assert(!earshot_screen(ptr, 95, 0, 0, 0, 0, 0, stamp));
    stamp = testPasteboard.changeCount;
    assert(!earshot_screen(ptr, 95, 0, UINT_MAX, 0, 30, 20, stamp));
    assert(!earshot_screen(ptr, 95, 0, 0, height - 10, 30, 20, stamp));
    assert(!earshot_screen(ptr, 94, 0, 0, 0, 0, 0, stamp));
    assert(!earshot_screen(ptr, 95, 16, 0, 0, 0, 0, stamp));
    id original = window[@"AXSize"];
    CGSize size = CGSizeMake(300, 201);
    window[@"AXSize"] = CFBridgingRelease(AXValueCreate(kAXValueCGSizeType, &size));
    assert(!earshot_source_valid(ptr));
    assert(!earshot_screen(ptr, 95, 0, 0, 0, 0, 0, stamp));
    window[@"AXSize"] = original;
    source.display = UINT_MAX;
    assert(!earshot_source_valid(ptr));
    source.display = 0;
    assert(earshot_source_valid(ptr));
    if (@available(macOS 15.0, *)) {
        assert(earshot_screen(ptr, 95, 1, 0, 0, 0, 0, stamp));
        NSArray *clips = filesAt(testMovies);
        assert(clips.count == 1 && !filesAt(testStaging).count);
        assert(atomic_load(&testPublishAttempts) == 1);
        checkClip(clips.firstObject);
        assert(atomic_load(&countdowns) == 1);
        assert(atomic_load(&testStreamStarts) == 1 && atomic_load(&testStreamStops) == 1);

        // Cancel immediately after requesting startup, before waiting for the
        // native callback. Then interrupt a separate stream at its first tick.
        testAfterStartRequest = ^{
          atomic_store(&capturing, false);
        };
        for (uint64_t session = 96; session <= 97; session++) {
            atomic_store(&capturing, true);
            double before = NSProcessInfo.processInfo.systemUptime;
            assert(!earshot_screen(ptr, session, 15, 0, 0, 0, 0, stamp));
            double elapsed = NSProcessInfo.processInfo.systemUptime - before;
            assert(!atomic_load(&capturing) && elapsed < 4);
            assert(atomic_load(&testStreamStarts) == session - 94);
            assert(atomic_load(&testStreamStops) == session - 94);
            assert(atomic_load(&countdowns) == session - 95);
            assert(!filesAt(testStaging).count && [filesAt(testMovies) isEqual:clips]);
            testAfterStartRequest = nil;
            fprintf(stderr, "Stop during %s returned in %.1f ms\n", session == 96 ? "startup" : "recording",
                    elapsed * 1000);
        }
        // The destination is an existing file, so the final move must fail.
        NSURL *saved = testMovies;
        testMovies = clips.firstObject;
        assert(!earshot_screen(ptr, 95, 1, 0, 0, 0, 0, stamp));
        testMovies = saved;
        assert(atomic_load(&testPublishAttempts) == 2);
        assert(atomic_load(&testStreamStarts) == 4 && atomic_load(&testStreamStops) == 4);
        assert(!filesAt(testStaging).count && [filesAt(saved) isEqual:clips]);
    }
    assert(testPasteboard.changeCount == stamp);
    assert([[testPasteboard stringForType:NSPasteboardTypeString] isEqual:@"unchanged"]);
    earshot_release(ptr);
    earshot_release(target);
}

API_AVAILABLE(macos(14.4))
static void captureFixture(NSString *directory) {
    NSURL *root = [NSURL fileURLWithPath:directory isDirectory:YES];
    assert(!filesAt(root).count);
    testMovies = [root URLByAppendingPathComponent:@"Movies"];
    testStaging = [root URLByAppendingPathComponent:@"staging"];
    for (NSURL *url in @[ testMovies, testStaging ])
        assert([NSFileManager.defaultManager createDirectoryAtURL:url
                                      withIntermediateDirectories:NO
                                                       attributes:nil
                                                            error:NULL]);
    testPasteboard = [NSPasteboard pasteboardWithUniqueName];
    NSWindow *window = [[NSWindow alloc] initWithContentRect:NSMakeRect(36, 36, 320, 200)
                                                   styleMask:NSWindowStyleMaskBorderless
                                                     backing:NSBackingStoreBuffered
                                                       defer:NO];
    window.ignoresMouseEvents = YES;
    window.hasShadow = NO;
    window.contentView = [[CaptureSwatch alloc] initWithFrame:window.contentView.bounds];
    [window orderFrontRegardless];
    [window displayIfNeeded];
    testWindowID = (CGWindowID)window.windowNumber;
    // Cover the top left sample with another process-local panel. The
    // underlying window must still supply the red pixels, never this green.
    NSPanel *overlay = [[NSPanel alloc]
        initWithContentRect:NSMakeRect(66, 150, 100, 82)
                  styleMask:NSWindowStyleMaskBorderless | NSWindowStyleMaskNonactivatingPanel
                    backing:NSBackingStoreBuffered
                      defer:NO];
    overlay.ignoresMouseEvents = YES;
    overlay.hidesOnDeactivate = NO;
    overlay.backgroundColor = NSColor.greenColor;
    overlay.level = NSFloatingWindowLevel;
    [overlay orderFrontRegardless];
    [overlay displayIfNeeded];
    assert(overlay.visible && NSPointInRect(NSMakePoint(116, 186), overlay.frame));
    earshot_panel(3, "Testing the synthetic window", "", 0);
    drain();
    dispatch_semaphore_t done = dispatch_semaphore_create(0);
    dispatch_async(dispatch_get_global_queue(QOS_CLASS_USER_INITIATED, 0), ^{
      @autoreleasepool {
          captureChecks();
          dispatch_semaphore_signal(done);
      }
    });
    while (dispatch_semaphore_wait(done, DISPATCH_TIME_NOW))
        drain();
    [overlay orderOut:nil];
    [window orderOut:nil];
    [bar orderOut:nil];
    [testPasteboard releaseGlobally];
    fprintf(stderr, "Window, crop and private pasteboard checks passed\n");
}
