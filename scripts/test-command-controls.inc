// This file is included before the panel implementation in the fixture only.
// Substitute the system operations which could otherwise target a real app.
#import <AppKit/AppKit.h>
#import <ApplicationServices/ApplicationServices.h>
#include <assert.h>

static NSDictionary *testAXWindow;
static NSArray *testAXChildren;
static id unreadable, occluded;
static NSUInteger presses;
static BOOL rejectPress, partialRead;
static CGPoint testCursor;
static CGEventType posted[4];
static int postedCount;
static CGPoint fixtureCursor(CGEventRef event) { return testCursor; }
static void recordInput(pid_t pid, CGEventRef event) {
    assert(pid == getpid() && postedCount < 4);
    posted[postedCount++] = CGEventGetType(event);
    assert(CGEventGetIntegerValueField(event, kCGMouseEventClickState) == (postedCount + 1) / 2);
}
#define CGEventGetLocation fixtureCursor
#define CGEventPostToPid recordInput
static CGRect boundsOf(id item);

static AXError childCount(AXUIElementRef element, CFStringRef key, CFIndex *count) {
    assert(CFEqual(key, kAXChildrenAttribute));
    id node = (__bridge id)element;
    if (node == unreadable)
        return kAXErrorCannotComplete;
    if (node != testAXWindow)
        return kAXErrorAttributeUnsupported;
    *count = testAXChildren.count;
    return kAXErrorSuccess;
}

static AXError copyChildren(AXUIElementRef element, CFStringRef key, CFIndex first, CFIndex count,
                            CFArrayRef *out) {
    assert(CFEqual(key, kAXChildrenAttribute) && (__bridge id)element == testAXWindow);
    *out = (CFArrayRef)CFBridgingRetain(
        [testAXChildren subarrayWithRange:NSMakeRange(first, partialRead ? 1 : count)]);
    return kAXErrorSuccess;
}
static AXError hitControl(AXUIElementRef system, float x, float y, AXUIElementRef *out) {
    for (id child in testAXChildren) {
        if (child != occluded && CGRectContainsPoint(boundsOf(child), CGPointMake(x, y))) {
            *out = (AXUIElementRef)CFBridgingRetain(child);
            return kAXErrorSuccess;
        }
    }
    return kAXErrorNoValue;
}
static AXError pressControl(AXUIElementRef item, CFStringRef action) {
    assert(CFEqual(action, kAXPressAction) &&
           [testAXChildren indexOfObjectIdenticalTo:(__bridge id)item] != NSNotFound);
    presses++;
    return rejectPress ? kAXErrorCannotComplete : kAXErrorSuccess;
}
#define AXUIElementGetAttributeValueCount childCount
#define AXUIElementCopyAttributeValues copyChildren
#define AXUIElementCopyElementAtPosition hitControl
#define AXUIElementPerformAction pressControl

// Keep literal edits in memory. The fixture must never post a keystroke or
// use the system pasteboard to test a saved search.
static id editedField;
static NSString *editedText;
static unsigned edits;
static AXError writableField(AXUIElementRef element, CFStringRef key, Boolean *writable) {
    assert(CFEqual(key, kAXSelectedTextAttribute));
    *writable = YES;
    return kAXErrorSuccess;
}
static AXError editField(AXUIElementRef element, CFStringRef key, CFTypeRef value) {
    assert(CFEqual(key, kAXSelectedTextAttribute));
    editedField = (__bridge id)element;
    editedText = (__bridge NSString *)value;
    edits++;
    return kAXErrorSuccess;
}
#define AXUIElementIsAttributeSettable writableField
#define AXUIElementSetAttributeValue editField
