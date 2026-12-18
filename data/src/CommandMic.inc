// The sink is selected before the engine starts. The offline sink only
// buffers PCM locally. It has no access to a socket or provider.
@protocol ESMicrophoneSink <NSObject>
@property(readonly) BOOL active;
@property(readonly) BOOL muted;
@property(readonly) NSUInteger audioGeneration;
- (void)fail;
- (void)sendAudio:(NSData *)pcm generation:(NSUInteger)generation;
@end
@interface ESCommandMic : NSObject
@property AVAudioEngine *engine;
@property BOOL tapped;
@end
@implementation ESCommandMic
- (void)stop {
    if (self.tapped)
        [self.engine.inputNode removeTapOnBus:0];
    [self.engine stop];
    self.engine = nil;
}
- (BOOL)start:(id<ESMicrophoneSink>)sink rate:(double)rate {
    if (!sink.active || [AVCaptureDevice authorizationStatusForMediaType:AVMediaTypeAudio] !=
                            AVAuthorizationStatusAuthorized)
        return NO;
    __weak id<ESMicrophoneSink> weak = sink;
    self.engine = [AVAudioEngine new];
    AVAudioInputNode *input = self.engine.inputNode;
    AVAudioFormat *format = [input outputFormatForBus:0];
    if (format.sampleRate < 8000 || !format.channelCount)
        return NO;
    AVAudioFormat *out = [[AVAudioFormat alloc] initWithCommonFormat:AVAudioPCMFormatInt16
                                                          sampleRate:rate
                                                            channels:1
                                                         interleaved:YES];
    AVAudioConverter *converter = [[AVAudioConverter alloc] initFromFormat:format toFormat:out];
    if (!converter)
        return NO;

    AVAudioNodeTapBlock tap = ^(AVAudioPCMBuffer *buffer, AVAudioTime *when) {
      @autoreleasepool {
          id<ESMicrophoneSink> live = weak;
          NSUInteger generation = live.audioGeneration;
          if (!live.active || live.muted)
              return;
          AVAudioFrameCount count =
              (AVAudioFrameCount)ceil(buffer.frameLength * rate / format.sampleRate) + 32;
          AVAudioPCMBuffer *converted =
              [[AVAudioPCMBuffer alloc] initWithPCMFormat:out frameCapacity:count];
          __block BOOL used = NO;
          NSError *error = nil;
          [converter convertToBuffer:converted
                               error:&error
                  withInputFromBlock:^AVAudioBuffer *(AVAudioPacketCount n,
                                                      AVAudioConverterInputStatus *status) {
                    if (used) {
                        *status = AVAudioConverterInputStatus_NoDataNow;
                        return nil;
                    }
                    used = YES;
                    *status = AVAudioConverterInputStatus_HaveData;
                    return buffer;
                  }];
          if (error) {
              [live fail];
              return;
          }
          if (converted.frameLength) {
              NSData *pcm = [NSData dataWithBytes:converted.int16ChannelData[0]
                                           length:converted.frameLength * sizeof(int16_t)];
              [live sendAudio:pcm generation:generation];
          }
      }
    };
#if __MAC_OS_X_VERSION_MAX_ALLOWED >= 270000
    if (@available(macOS 27.0, *)) {
        NSError *error = nil;
        if (![input installTapOnBus:0 bufferSize:4096 format:format error:&error block:tap])
            return NO;
    } else
#endif
    {
        [input installTapOnBus:0 bufferSize:4096 format:format block:tap];
    }

    self.tapped = YES;
    return weak.active && [self.engine startAndReturnError:NULL];
}
@end

@interface ESOfflineAudio : NSObject <ESMicrophoneSink>
@property uint64_t owner;
@property NSMutableData *samples;
@property BOOL failed;
@end
@implementation ESOfflineAudio
- (BOOL)active {
    return !self.failed && earshot_active(self.owner);
}
- (BOOL)muted {
    return NO;
}
- (NSUInteger)audioGeneration {
    return 0;
}
- (void)fail {
    self.failed = YES;
}
- (void)sendAudio:(NSData *)pcm generation:(NSUInteger)generation {
    @synchronized(self) {
        if (self.active && self.samples.length < 160000)
            [self.samples appendBytes:pcm.bytes length:MIN(160000 - self.samples.length, pcm.length)];
    }
}
@end

size_t earshot_offline_audio(uint64_t owner, uint8_t *out, size_t capacity) {
#ifdef EARSHOT_TEST
    return 0;
#else
    @autoreleasepool {
        if (getenv("EXACT_AGENT") || !earshot_active(owner) || !earshot_group(10))
            return 0;
        ESCommandMic *mic = [ESCommandMic new];
        ESOfflineAudio *sink = [ESOfflineAudio new];
        sink.owner = owner;
        sink.samples = NSMutableData.data;
        @try {
            if (![mic start:sink rate:16000])
                return 0;
            double end = NSProcessInfo.processInfo.systemUptime + 5;
            while (sink.active && NSProcessInfo.processInfo.systemUptime < end)
                [NSThread sleepForTimeInterval:0.025];
        } @catch (NSException *error) {
            return 0;
        } @finally {
            [mic stop];
        } @
        synchronized(sink) {
            if (!sink.active || !sink.samples.length || sink.samples.length > capacity)
                return 0;
            memcpy(out, sink.samples.bytes, sink.samples.length);
            return sink.samples.length;
        }
    }
#endif
}
