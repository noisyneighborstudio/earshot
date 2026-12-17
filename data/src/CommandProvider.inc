// Only explicit assistant requests use this transport. Credentials never cross
// into Rust, executable tools, shared cookies, summaries, or application logs.
#import <Security/Security.h>
extern char *earshot_provider_url(const char *);
extern bool earshot_model_active(const void *);

static NSString *instructionKey(NSString *base) {
    return [@"AskInstructions-" stringByAppendingString:base];
}
char *earshot_instructions(const char *base) {
    @autoreleasepool {
        return strdup(([prefs() stringForKey:instructionKey(@(base))] ?: @"").UTF8String);
    }
}

static NSDictionary *account(NSString *base) {
    return @{
        (__bridge id)kSecClass : (__bridge id)kSecClassGenericPassword,
        (__bridge id)kSecAttrService : @"studio.noisyneighbor.earshot.ask",
        (__bridge id)kSecAttrAccount : base,
        (__bridge id)kSecAttrSynchronizable : @NO,
    };
}
static OSStatus changeKey(NSString *base, NSData *key) {
    NSDictionary *query = account(base);
    if (!key) {
        OSStatus status = SecItemDelete((__bridge CFDictionaryRef)query);
        return status == errSecItemNotFound ? errSecSuccess : status;
    }
    NSDictionary *fields = @{(__bridge id)kSecValueData : key};
    OSStatus status = SecItemUpdate((__bridge CFDictionaryRef)query, (__bridge CFDictionaryRef)fields);
    if (status != errSecItemNotFound)
        return status;
    NSMutableDictionary *item = query.mutableCopy;
    [item addEntriesFromDictionary:fields];
    item[(__bridge id)kSecAttrAccessible] = (__bridge id)kSecAttrAccessibleWhenUnlockedThisDeviceOnly;
    return SecItemAdd((__bridge CFDictionaryRef)item, NULL);
}

static void setupAssistant(void) {
    if (getenv("EXACT_AGENT"))
        return;
    NSAlert *choose = [NSAlert new];
    choose.messageText = @"Assistant setup";
    choose.informativeText = @"Enter ollama, lmstudio, vllm, monstarx, openai, google, openrouter, vercel, "
                             @"deepseek, trustedrouter or azure-RESOURCE.";
    NSTextField *name = [[NSTextField alloc] initWithFrame:NSMakeRect(0, 0, 360, 26)];
    name.placeholderString = @"Provider name";
    choose.accessoryView = name;
    [choose addButtonWithTitle:@"Continue"];
    [choose addButtonWithTitle:@"Cancel"];
    choose.window.initialFirstResponder = name;
    if (choose.runModal != NSAlertFirstButtonReturn)
        return;
    char *url = earshot_provider_url(name.stringValue.UTF8String);
    NSAlert *alert = [NSAlert new];
    if (!url) {
        alert.messageText = @"Unknown provider or invalid Azure resource name.";
        [alert runModal];
        return;
    }
    NSString *base = @(url);
    free(url);
    BOOL remote = [base hasPrefix:@"https://"];
    alert.messageText = base;
    alert.informativeText = remote
                                ? @"Leave the API key empty to keep it unchanged. Keys stay in Keychain. "
                                  @"Instructions are saved in preferences and sent with each question."
                                : @"Instructions are saved in preferences and sent with each question. "
                                  @"Local servers may forward data.";
    NSView *form = [[NSView alloc] initWithFrame:NSMakeRect(0, 0, 395, remote ? 68 : 30)];
    NSSecureTextField *key = [[NSSecureTextField alloc] initWithFrame:NSMakeRect(0, 39, 395, 26)];
    key.placeholderString = @"New API key";
    if (remote)
        [form addSubview:key];
    NSTextField *instructions = [[NSTextField alloc] initWithFrame:NSMakeRect(0, 0, 395, 26)];
    instructions.placeholderString = @"Optional instructions, up to 512 bytes";
    instructions.stringValue = [prefs() stringForKey:instructionKey(base)] ?: @"";
    [form addSubview:instructions];
    alert.accessoryView = form;
    [alert addButtonWithTitle:@"Save"];
    [alert addButtonWithTitle:@"Cancel"];
    [alert addButtonWithTitle:@"Remove settings"];
    NSModalResponse result = alert.runModal;
    BOOL remove = result == NSAlertThirdButtonReturn;
    if (!remove && result != NSAlertFirstButtonReturn)
        return;
    NSData *secret = [key.stringValue dataUsingEncoding:NSASCIIStringEncoding];
    BOOL valid =
        secret && secret.length <= 4096 &&
        [key.stringValue rangeOfCharacterFromSet:NSCharacterSet.whitespaceAndNewlineCharacterSet]
                .location == NSNotFound &&
        [key.stringValue rangeOfCharacterFromSet:NSCharacterSet.controlCharacterSet].location == NSNotFound;
    key.stringValue = @"";
    if ((!remove &&
         (!valid || [instructions.stringValue lengthOfBytesUsingEncoding:NSUTF8StringEncoding] > 512)) ||
        (remote && (remove || secret.length) && changeKey(base, remove ? nil : secret) != errSecSuccess)) {
        NSAlert *error = [NSAlert new];
        error.messageText = @"Could not save changes. Check the key, instructions and Keychain access.";
        [error runModal];
        return;
    }
    if (remove)
        [prefs() removeObjectForKey:instructionKey(base)];
    else
        [prefs() setObject:instructions.stringValue forKey:instructionKey(base)];
}

@interface ESModelResponse : NSObject <NSURLSessionDataDelegate>
@property NSMutableData *data;
@property dispatch_semaphore_t done;
@property int status;
@end
@implementation ESModelResponse
- (void)URLSession:(NSURLSession *)session
                          task:(NSURLSessionTask *)task
    willPerformHTTPRedirection:(NSHTTPURLResponse *)response
                    newRequest:(NSURLRequest *)request
             completionHandler:(void (^)(NSURLRequest *))completionHandler {
    completionHandler(nil);
}
- (void)URLSession:(NSURLSession *)session
                   task:(NSURLSessionTask *)task
    didReceiveChallenge:(NSURLAuthenticationChallenge *)challenge
      completionHandler:
          (void (^)(NSURLSessionAuthChallengeDisposition, NSURLCredential *))completionHandler {
    BOOL tls =
        [challenge.protectionSpace.authenticationMethod isEqual:NSURLAuthenticationMethodServerTrust];
    completionHandler(tls ? NSURLSessionAuthChallengePerformDefaultHandling
                          : NSURLSessionAuthChallengeCancelAuthenticationChallenge,
                      nil);
}
- (void)URLSession:(NSURLSession *)session
          dataTask:(NSURLSessionDataTask *)task
    didReceiveData:(NSData *)data {
    if (_data.length + data.length > 2 * 1024 * 1024) {
        [task cancel];
        return;
    }
    [_data appendData:data];
}
- (void)URLSession:(NSURLSession *)session
                    task:(NSURLSessionTask *)task
    didCompleteWithError:(NSError *)error {
    self.status = error ? 0 : (int)((NSHTTPURLResponse *)task.response).statusCode;
    dispatch_semaphore_signal(_done);
}
@end

static BOOL authorizeRequest(NSMutableURLRequest *request, NSString *base) {
    if (getenv("EXACT_AGENT"))
        return NO;
    NSMutableDictionary *query = account(base).mutableCopy;
    query[(__bridge id)kSecReturnData] = @YES;
    CFTypeRef data = NULL;
    if (SecItemCopyMatching((__bridge CFDictionaryRef)query, &data) != errSecSuccess)
        return NO;
    NSString *key = [[NSString alloc] initWithData:CFBridgingRelease(data) encoding:NSASCIIStringEncoding];
    if (!key.length ||
        [key rangeOfCharacterFromSet:NSCharacterSet.controlCharacterSet].location != NSNotFound)
        return NO;
    [request setValue:[@"Bearer " stringByAppendingString:key] forHTTPHeaderField:@"Authorization"];
    return YES;
}

int earshot_model_request(const char *endpoint, const char *body, const void *session, char **reply) {
    @autoreleasepool {
        NSString *base = @(endpoint);
        NSURL *url =
            [NSURL URLWithString:[base stringByAppendingString:body ? @"/chat/completions" : @"/models"]];
        if (earshot_group(8) || !url || !earshot_model_active(session))
            return 0;
        NSMutableURLRequest *request = [NSMutableURLRequest requestWithURL:url];
        if ([url.scheme isEqual:@"https"]) {
            if (!authorizeRequest(request, base))
                return -1;
        } else if (![url.scheme isEqual:@"http"] || ![url.host isEqual:@"127.0.0.1"])
            return 0;
        if (body) {
            request.HTTPMethod = @"POST";
            request.HTTPBody = [NSData dataWithBytes:body length:strlen(body)];
            [request setValue:@"application/json" forHTTPHeaderField:@"Content-Type"];
        }
        NSURLSessionConfiguration *config = NSURLSessionConfiguration.ephemeralSessionConfiguration;
        config.HTTPShouldSetCookies = NO;
        config.HTTPCookieStorage = nil;
        config.URLCredentialStorage = nil;
        config.URLCache = nil;
        config.connectionProxyDictionary = @{};
        config.timeoutIntervalForResource = 40;
        ESModelResponse *result = [ESModelResponse new];
        result.done = dispatch_semaphore_create(0);
        result.data = NSMutableData.data;
        NSURLSession *client =
            [NSURLSession sessionWithConfiguration:config delegate:result delegateQueue:nil];
        if (!earshot_model_active(session)) {
            [client invalidateAndCancel];
            return 0;
        }
        [[client dataTaskWithRequest:request] resume];
        while (dispatch_semaphore_wait(result.done, dispatch_time(DISPATCH_TIME_NOW, 50 * NSEC_PER_MSEC))) {
            if (!earshot_model_active(session)) {
                [client invalidateAndCancel];
                return 0;
            }
        }
        [client finishTasksAndInvalidate];
        if (result.status == 200) {
            if (!result.data.length || memchr(result.data.bytes, 0, result.data.length))
                return 0;
            NSString *text = [[NSString alloc] initWithData:result.data encoding:NSUTF8StringEncoding];
            if (!text)
                return 0;
            *reply = strdup(text.UTF8String);
        }
        return result.status;
    }
}
