#import <AppKit/AppKit.h>
#import <Carbon/Carbon.h>

// Carbon delivers application events on the AppKit thread, including when another
// app is active. Only this one combination is registered. No keystroke monitor.
static EventHotKeyRef registered;
static UInt32 choice;
static EventHandlerRef handler;
static NSRunningApplication *previous;
static __weak NSWindow *lastWorkspace;
static __weak NSWindow *recordingWindow;
static bool (*captureRegisteredKey)(UInt32);
static NSHashTable<NSWindow *> *workspaces;

// Carbon consumes the registered key before normal GPUI key events. Route
// only this key to the focused shortcut recorder while it is listening.
void oreo_record_hotkey(NSView *view, bool (*capture)(UInt32)) {
    recordingWindow = view.window;
    captureRegisteredKey = capture;
}

void oreo_workspace_window(NSView *view) {
    NSWindow *window = view.window;
    if (!window) return;
    if (!workspaces) {
        workspaces = [NSHashTable weakObjectsHashTable];
        [NSNotificationCenter.defaultCenter addObserverForName:NSWindowDidBecomeKeyNotification
            object:nil queue:nil usingBlock:^(NSNotification *note) {
                if ([workspaces containsObject:note.object]) lastWorkspace = note.object;
            }];
        [NSNotificationCenter.defaultCenter addObserverForName:NSApplicationDidResignActiveNotification
            object:NSApp queue:nil usingBlock:^(NSNotification *note) { (void)note; previous = nil; }];
        [NSNotificationCenter.defaultCenter addObserverForName:NSWindowWillCloseNotification
            object:nil queue:nil usingBlock:^(NSNotification *note) {
                [workspaces removeObject:note.object];
                if (lastWorkspace == note.object) lastWorkspace = nil;
            }];
    }
    [workspaces addObject:window];
    if (!lastWorkspace || window.isKeyWindow) lastWorkspace = window;
}

static void showWorkspace(NSWindow *window) {
    [NSApp unhideWithoutActivation];
    if (window.miniaturized) [window deminiaturize:nil];
    if (@available(macOS 14.0, *)) {
        [NSApp activate];
    } else {
        [NSApp activateIgnoringOtherApps:YES];
    }
    [window makeKeyAndOrderFront:nil];
}

// A notification action may run while OreoTerm is hidden or minimized.
// Defer AppKit callbacks until GPUI has released the window update borrow.
void oreo_reveal_workspace(NSView *view) {
    __weak NSWindow *target = view.window;
    dispatch_async(dispatch_get_main_queue(), ^{
        NSWindow *window = target;
        if (window && [workspaces containsObject:window]) showWorkspace(window);
    });
}

static OSStatus toggleWorkspace(EventHandlerCallRef next, EventRef event, void *context) {
    (void)next;
    (void)context;
    EventHotKeyID key;
    if (GetEventParameter(event, kEventParamDirectObject, typeEventHotKeyID, NULL,
                          sizeof(key), NULL, &key) != noErr ||
        key.signature != 'OrTm' || key.id != choice || !registered) {
        return eventNotHandledErr;
    }
    if (NSApp.isActive && recordingWindow && NSApp.keyWindow == recordingWindow
        && captureRegisteredKey && captureRegisteredKey(key.id)) return noErr;
    NSWindow *window = lastWorkspace ?: workspaces.anyObject;
    if (!window) return noErr;
    if (NSApp.isActive && [workspaces containsObject:NSApp.keyWindow]) {
        NSRunningApplication *restore = previous;
        previous = nil;
        [NSApp hide:nil];
        if (restore && !restore.terminated) [restore activateWithOptions:0];
    } else {
        if (!NSApp.isActive) previous = NSWorkspace.sharedWorkspace.frontmostApplication;
        showWorkspace(window);
    }
    return noErr;
}

// Match GPUI's Command layout. A character is not necessarily in its ANSI
// position, for example on a QWERTZ keyboard or a Dvorak-QWERTY layout.
static UInt32 virtualKeyForCharacter(UInt32 character) {
    switch (character) {
        case kSpaceCharCode: return kVK_Space;
        case kReturnCharCode: return kVK_Return;
        case kLeftArrowCharCode: return kVK_LeftArrow;
        case kRightArrowCharCode: return kVK_RightArrow;
        case kUpArrowCharCode: return kVK_UpArrow;
        case kDownArrowCharCode: return kVK_DownArrow;
    }
    UInt32 result = UINT32_MAX;
    TISInputSourceRef source = TISCopyCurrentKeyboardLayoutInputSource();
    if (!source) return result;
    CFDataRef data = TISGetInputSourceProperty(source, kTISPropertyUnicodeKeyLayoutData);
    if (data) {
        const UCKeyboardLayout *layout = (const UCKeyboardLayout *)CFDataGetBytePtr(data);
        const UInt32 keyboard = LMGetKbdType();
        // The main keyboard precedes the numeric keypad in the virtual key map.
        for (UInt16 code = 0; code <= kVK_ANSI_Grave; ++code) {
            UInt32 dead = 0;
            UniChar chars[4];
            UniCharCount count = 0;
            OSStatus status = UCKeyTranslate(layout, code, kUCKeyActionDown, cmdKey >> 8,
                keyboard, kUCKeyTranslateNoDeadKeysMask, &dead, 4, &count, chars);
            if (status == noErr && count == 1 && chars[0] == character) {
                result = code;
                break;
            }
        }
    }
    CFRelease(source);
    return result;
}

// Register the new key first so a conflict never disables a working shortcut.
OSStatus oreo_global_hotkey(UInt32 value) {
    if (value == choice) return noErr;
    EventHotKeyRef replacement = NULL;
    if (value != 0) {
        const UInt32 presets[] = {0, kVK_ANSI_T, kVK_ANSI_O, kVK_Space};
        UInt32 code, modifiers;
        if (value < sizeof(presets) / sizeof(presets[0])) {
            code = presets[value];
            modifiers = controlKey | optionKey | cmdKey;
        } else {
            modifiers = (value & (controlKey | optionKey | shiftKey)) | cmdKey;
            if (!(modifiers & (controlKey | optionKey))) return paramErr;
            code = virtualKeyForCharacter(value & 0xff);
            if (code == UINT32_MAX) return paramErr;
        }
        if (!handler) {
            EventTypeSpec type = { kEventClassKeyboard, kEventHotKeyPressed };
            OSStatus status = InstallApplicationEventHandler(toggleWorkspace, 1, &type, NULL, &handler);
            if (status != noErr) return status;
        }
        EventHotKeyID key = { 'OrTm', value };
        OSStatus status = RegisterEventHotKey(code, modifiers,
            key, GetApplicationEventTarget(), kEventHotKeyExclusive, &replacement);
        if (status != noErr) return status;
    }
    if (registered) {
        OSStatus status = UnregisterEventHotKey(registered);
        if (status != noErr) {
            if (replacement) UnregisterEventHotKey(replacement);
            return status;
        }
    }
    choice = value;
    registered = replacement;
    previous = nil;
    return noErr;
}
