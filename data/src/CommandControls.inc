// Retain identities and global AX bounds, never values. AX uses points with
// the origin at the top left of the primary screen.
static CGRect boundsOf(id item) {
    id p = attribute(item, kAXPositionAttribute);
    id s = attribute(item, kAXSizeAttribute);
    CGRect r = CGRectZero;
    if (p && s && CFGetTypeID((__bridge CFTypeRef)p) == AXValueGetTypeID() &&
        CFGetTypeID((__bridge CFTypeRef)s) == AXValueGetTypeID()) {
        AXValueGetValue((__bridge AXValueRef)p, kAXValueCGPointType, &r.origin);
        AXValueGetValue((__bridge AXValueRef)s, kAXValueCGSizeType, &r.size);
    }
    return r;
}

static NSArray *describeControl(id item, id window) {
    NSString *role = attribute(item, kAXRoleAttribute);
    if (![@[
            @"AXButton", @"AXCheckBox", @"AXRadioButton", @"AXLink", @"AXMenuButton", @"AXPopUpButton",
            @"AXTextField", @"AXTextArea", @"AXComboBox"
        ] containsObject:role])
        return nil;
    if (![attribute(item, kAXEnabledAttribute) boolValue] ||
        [attribute(item, kAXSubroleAttribute) isEqual:@"AXSecureTextField"] ||
        ![attribute(item, kAXWindowAttribute) isEqual:window])
        return nil;
    NSString *name = attribute(item, kAXTitleAttribute);
    if (![name isKindOfClass:NSString.class] || !name.length)
        name = attribute(item, kAXDescriptionAttribute);
    if (![name isKindOfClass:NSString.class] || !name.length || name.length > 160)
        return nil;
    CGRect r = boundsOf(item);
    if (CGRectIsEmpty(r) || !CGRectContainsRect(boundsOf(window), r))
        return nil;
    return @[ item, role, name, [NSValue valueWithRect:r] ];
}

static CGRect badgeRect(NSArray *item) {
    CGRect r = [item[3] rectValue];
    return CGRectMake(r.origin.x, r.origin.y, 30, 22);
}

static bool hit(NSArray *record, CGPoint point) {
    AXUIElementRef system = AXUIElementCreateSystemWide();
    AXUIElementSetMessagingTimeout(system, 0.15);
    AXUIElementRef element = NULL;
    AXUIElementCopyElementAtPosition(system, point.x, point.y, &element);
    CFRelease(system);
    id value = CFBridgingRelease(element);
    for (int i = 0; i < 4 && value; i++) {
        if ([value isEqual:record[0]])
            return true;
        value = attribute(value, kAXParentAttribute);
    }
    return false;
}

// A native selection is bound to the snapshot that produced it. Reading
// labels or outlining does not authorize an action. One attempted input
// consumes the entire selection, even if delivery is uncertain.
@interface ESControlSelection : NSObject
@property NSArray *focus;
@property NSArray *records;
@property NSValue *point;
@property BOOL consumed;
@end
@implementation ESControlSelection
- (BOOL)claim:(NSArray *)focus {
    @synchronized(self) {
        if (self.consumed)
            return NO;
        self.consumed = YES;
        return [_focus isEqual:focus];
    }
}
@end

static void *selectionFor(NSArray *focus, NSArray *records, NSValue *point) {
    ESControlSelection *selection = [ESControlSelection new];
    selection.focus = focus;
    selection.records = [records copy];
    selection.point = point;
    return (void *)CFBridgingRetain(selection);
}

void *earshot_scan(void *target, uint64_t session, const char *name) {
    @autoreleasepool {
        NSArray *t = (__bridge NSArray *)target;
        id window = t[2];
        NSMutableArray *todo = [NSMutableArray arrayWithObject:window];
        NSMutableArray *found = [NSMutableArray array];
        CFAbsoluteTime limit = CFAbsoluteTimeGetCurrent() + 2;
        for (NSUInteger i = 0; i < todo.count && found.count < 48; i++) {
            if (!earshot_active(session) || CFAbsoluteTimeGetCurrent() > limit) {
                if (name)
                    return NULL; // an incomplete lookup cannot establish uniqueness
                break;
            }
            id node = todo[i];
            NSArray *item = describeControl(node, window);
            if (item && (!name || [item[2] localizedCaseInsensitiveCompare:@(name)] == NSOrderedSame)) {
                CGRect r = [item[3] rectValue];
                bool visible = hit(item, CGPointMake(CGRectGetMidX(r), CGRectGetMidY(r)));
                if (!name)
                    for (NSArray *other in found)
                        if (CGRectIntersectsRect(badgeRect(item), badgeRect(other)))
                            visible = false;
                if (visible)
                    [found addObject:item];
                if (name && found.count > 1)
                    return NULL;
            }
            CFArrayRef children = NULL;
            CFIndex count = 0;
            AXUIElementRef element = (__bridge AXUIElementRef)node;
            AXError error = AXUIElementGetAttributeValueCount(element, kAXChildrenAttribute, &count);
            if (error == kAXErrorAttributeUnsupported || error == kAXErrorNoValue)
                continue;
            if (error || count < 0) {
                if (name)
                    return NULL;
                continue;
            }
            if (!count)
                continue;
            if (name && count > 384 - todo.count)
                return NULL;
            count = MIN(count, 384 - todo.count);
            if (!count)
                continue;
            AXError copied =
                AXUIElementCopyAttributeValues(element, kAXChildrenAttribute, 0, count, &children);
            NSArray *nodes = CFBridgingRelease(children);
            if (copied || nodes.count != (NSUInteger)count) {
                if (name)
                    return NULL;
                continue;
            }
            [todo addObjectsFromArray:nodes];
        }
        if (!found.count || !earshot_matches(target, NULL) || !earshot_active(session))
            return NULL;
        return selectionFor(t, found, nil);
    }
}

static NSArray *choice(void *results, unsigned index) {
    ESControlSelection *selection = (__bridge ESControlSelection *)results;
    NSArray *items = selection.records;
    return !selection.consumed && index < items.count ? items[index] : nil;
}
char *earshot_label(void *results, unsigned index) {
    @autoreleasepool {
        NSArray *item = choice(results, index);
        if (!item)
            return NULL;
        return strdup([NSString stringWithFormat:@"%@ · %@", item[1], item[2]].UTF8String);
    }
}
bool earshot_press(void *target, void *results, unsigned index, uint64_t session) {
    @autoreleasepool {
        NSArray *item = choice(results, index);
        NSArray *t = (__bridge NSArray *)target;
        ESControlSelection *selection = (__bridge ESControlSelection *)results;
        if (!item || selection.point || ![selection claim:t] ||
            ![item isEqual:describeControl(item[0], t[2])])
            return false;
        CGRect r = [item[3] rectValue];
        if (!earshot_matches(target, NULL) || !earshot_active(session))
            return false;
        if (!hit(item, CGPointMake(CGRectGetMidX(r), CGRectGetMidY(r))) || !earshot_active(session))
            return false;
        return AXUIElementPerformAction((__bridge AXUIElementRef)item[0], kAXPressAction) ==
               kAXErrorSuccess;
    }
}

static NSMutableArray<NSPanel *> *markers;
static uint64_t markerOwner;
void earshot_hide_marks(uint64_t owner) {
    dispatch_async(dispatch_get_main_queue(), ^{
      if (owner && owner != markerOwner)
          return;
      for (NSPanel *p in markers)
          [p orderOut:nil];
      markers = nil;
    });
}

static void markRecords(NSArray *items, bool numbers, uint64_t owner) {
    earshot_hide_marks(0);
    dispatch_async(dispatch_get_main_queue(), ^{
      markerOwner = owner;
      markers = [NSMutableArray array];
      CGFloat top = NSMaxY(NSScreen.screens.firstObject.frame);
      for (NSUInteger i = 0; i < items.count; i++) {
          NSRect r = numbers ? badgeRect(items[i]) : [items[i][3] rectValue];
          r.origin.y = top - NSMaxY(r);
          NSPanel *p = [[NSPanel alloc]
              initWithContentRect:r
                        styleMask:NSWindowStyleMaskBorderless | NSWindowStyleMaskNonactivatingPanel
                          backing:NSBackingStoreBuffered
                            defer:NO];
          p.ignoresMouseEvents = YES;
          p.hidesOnDeactivate = NO;
          p.level = NSFloatingWindowLevel;
          p.opaque = NO;
          p.backgroundColor = NSColor.clearColor;
          p.contentView.wantsLayer = YES;
          p.contentView.layer.borderColor = NSColor.systemBlueColor.CGColor;
          p.contentView.layer.borderWidth = 3;
          p.contentView.layer.cornerRadius = 6;
          if (numbers) {
              p.contentView.layer.backgroundColor = NSColor.systemBlueColor.CGColor;
              NSTextField *label = [NSTextField labelWithString:@(i + 1).stringValue];
              label.frame = NSMakeRect(0, 2, 30, 18);
              label.alignment = NSTextAlignmentCenter;
              label.font = [NSFont boldSystemFontOfSize:14];
              label.textColor = NSColor.whiteColor;
              [p.contentView addSubview:label];
          }
          [markers addObject:p];
          [p orderFrontRegardless];
      }
    });
}

void earshot_mark(void *results, bool numbers, uint64_t owner) {
    ESControlSelection *selection = (__bridge ESControlSelection *)results;
    if (selection && !selection.consumed)
        markRecords(selection.records, numbers, owner);
}

// Resolve a label to the original retained control. This path can only
// draw an outline. No selection is installed in the numbered click session.
bool earshot_outline(void *target, void *results, unsigned index, uint64_t session) {
    @autoreleasepool {
        NSArray *item = choice(results, index);
        NSArray *t = (__bridge NSArray *)target;
        ESControlSelection *selection = (__bridge ESControlSelection *)results;
        if (!item || ![selection.focus isEqual:t] || ![item isEqual:describeControl(item[0], t[2])])
            return false;
        CGRect rect = [item[3] rectValue];
        if (!hit(item, CGPointMake(CGRectGetMidX(rect), CGRectGetMidY(rect))) ||
            !earshot_matches(target, NULL) || !earshot_active(session))
            return false;
        markRecords(@[ item ], false, session);
        return true;
    }
}

// A successful name lookup alone does not establish where typing will go.
// Recheck the retained field and its hit test just before the literal write.
bool earshot_selected_field(void *target, void *results, bool consume) {
    @autoreleasepool {
        NSArray *t = (__bridge NSArray *)target;
        ESControlSelection *selection = (__bridge ESControlSelection *)results;
        NSArray *item = choice(results, 0);
        if (!item || selection.point || selection.records.count != 1 ||
            !(consume ? [selection claim:t] : [selection.focus isEqual:t]) ||
            ![item[0] isEqual:t[3]] || ![item isEqual:describeControl(t[3], t[2])] ||
            ![@[ @"AXTextField", @"AXTextArea", @"AXComboBox" ] containsObject:item[1]])
            return false;
        CGRect r = [item[3] rectValue];
        return hit(item, CGPointMake(CGRectGetMidX(r), CGRectGetMidY(r))) && earshot_matches(target, NULL);
    }
}

bool earshot_expected_field(void *old, void *fresh, const char *name) {
    @autoreleasepool {
        NSArray *a = (__bridge NSArray *)old;
        NSArray *b = (__bridge NSArray *)fresh;
        if (![a[0] isEqual:b[0]] || ![a[1] isEqual:b[1]] || ![a[2] isEqual:b[2]] || ![a[4] isEqual:b[4]] ||
            ![a[6] isEqual:b[6]] || ![a.lastObject isEqual:b.lastObject])
            return false;
        NSArray *record = describeControl(b[3], b[2]);
        return record && [record[2] localizedCaseInsensitiveCompare:@(name)] == NSOrderedSame;
    }
}

// A pointer action is bound to the hit-tested, named AX control and position
// from review. Never fall back to clicking unverified coordinates.
static CGPoint cursorPoint(void) {
    CGEventRef event = CGEventCreate(NULL);
    if (!event)
        return CGPointMake(NAN, NAN);
    CGPoint point = CGEventGetLocation(event);
    CFRelease(event);
    return point;
}
void *earshot_pointer(void *target) {
    @autoreleasepool {
        NSArray *t = (__bridge NSArray *)target;
        CGPoint point = cursorPoint();
        if (!isfinite(point.x))
            return NULL;
        AXUIElementRef system = AXUIElementCreateSystemWide();
        AXUIElementSetMessagingTimeout(system, 0.15);
        AXUIElementRef element = NULL;
        AXUIElementCopyElementAtPosition(system, point.x, point.y, &element);
        CFRelease(system);
        id node = CFBridgingRelease(element);
        for (int i = 0; i < 4 && node; i++) {
            NSArray *record = describeControl(node, t[2]);
            if (record && CGRectContainsPoint([record[3] rectValue], point))
                return selectionFor(t, @[ record ], [NSValue valueWithPoint:point]);
            node = attribute(node, kAXParentAttribute);
        }
        return NULL;
    }
}
bool earshot_pointer_click(void *target, void *selection, uint64_t session, int count, bool secondary) {
    @autoreleasepool {
        NSArray *t = (__bridge NSArray *)target;
        ESControlSelection *pointer = (__bridge ESControlSelection *)selection;
        if (!pointer.point || ![pointer claim:t] || count < 1 || count > 2 || (secondary && count != 1))
            return false;
        NSArray *item = pointer.records.firstObject;
        CGPoint point = pointer.point.pointValue;
        for (int i = 1; i <= count; i++) {
            if (![item isEqual:describeControl(item[0], t[2])] || !hit(item, point) ||
                !earshot_matches(target, NULL) || !CGPointEqualToPoint(point, cursorPoint()))
                return false;
            CGMouseButton button = secondary ? kCGMouseButtonRight : kCGMouseButtonLeft;
            CGEventRef down = CGEventCreateMouseEvent(
                NULL, secondary ? kCGEventRightMouseDown : kCGEventLeftMouseDown, point, button);
            CGEventRef up = CGEventCreateMouseEvent(
                NULL, secondary ? kCGEventRightMouseUp : kCGEventLeftMouseUp, point, button);
            bool ok = down && up && earshot_active(session);
            if (ok) {
                CGEventSetIntegerValueField(down, kCGMouseEventClickState, i);
                CGEventSetIntegerValueField(up, kCGMouseEventClickState, i);
                CGEventPostToPid(earshot_pid(target), down);
                CGEventPostToPid(earshot_pid(target), up);
            }
            if (down)
                CFRelease(down);
            if (up)
                CFRelease(up);
            if (!ok)
                return false;
        }
        return true;
    }
}

// Read numeric attributes only on a verified vertical scrollbar. A different
// container, window, control or value range invalidates the sequence.
static NSArray *scrollContext(NSArray *target) {
    id node = target[3];
    for (int depth = 0; node && depth < 16; depth++) {
        NSString *role = attribute(node, kAXRoleAttribute);
        if (![role isKindOfClass:NSString.class] || [role isEqual:@"AXTextField"] ||
            [role isEqual:@"AXSecureTextField"] || [role isEqual:@"AXComboBox"] ||
            [attribute(node, kAXSubroleAttribute) isEqual:@"AXSecureTextField"] ||
            ![attribute(node, kAXWindowAttribute) isEqual:target[2]])
            return nil;
        id bar = attribute(node, kAXVerticalScrollBarAttribute);
        if (bar) {
            if (![attribute(bar, kAXRoleAttribute) isEqual:@"AXScrollBar"] ||
                ![attribute(bar, kAXWindowAttribute) isEqual:target[2]] ||
                ![attribute(bar, kAXEnabledAttribute) boolValue])
                return nil;
            id low = attribute(bar, kAXMinValueAttribute), high = attribute(bar, kAXMaxValueAttribute);
            if (![low isKindOfClass:NSNumber.class] || ![high isKindOfClass:NSNumber.class])
                return nil;
            return @[ node, bar, low, high ];
        }
        if ([role isEqual:@"AXScrollArea"])
            return nil;
        node = attribute(node, kAXParentAttribute);
    }
    return nil;
}

void *earshot_scrollbar(void *target) {
    @autoreleasepool {
        NSArray *context = scrollContext((__bridge NSArray *)target);
        return context && earshot_matches(target, NULL) ? (void *)CFBridgingRetain(context) : NULL;
    }
}

double earshot_scroll_position(void *target, void *context) {
    @autoreleasepool {
        NSArray *expected = (__bridge NSArray *)context;
        if (![expected isEqual:scrollContext((__bridge NSArray *)target)])
            return NAN;
        id value = attribute(expected[1], kAXValueAttribute);
        if (![value isKindOfClass:NSNumber.class])
            return NAN;
        double low = [expected[2] doubleValue], high = [expected[3] doubleValue], pos = [value doubleValue];
        if (!isfinite(high - low) || high <= low || pos < low || pos > high)
            return NAN;
        return (pos - low) / (high - low);
    }
}
