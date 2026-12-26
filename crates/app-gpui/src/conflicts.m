#import <AppKit/AppKit.h>

// AppKit queues sheets on their parent window. If the parent goes away, dropping
// the completion block must still release the Rust sender and cancel the batch.
extern void oreo_conflict_reply(void *context, NSInteger button, bool apply);

@interface OreoConflictReply : NSObject
@property(nonatomic) void *context;
@end

@implementation OreoConflictReply
- (void)dealloc {
    if (_context) oreo_conflict_reply(_context, 0, false);
}
@end

// Each endpoint contains its role and host, the complete path, and the metadata.
static void addEndpoint(NSView *comparison, const char *const *fields, CGFloat y) {
    CGFloat width = comparison.frame.size.width;
    NSTextField *role = [NSTextField labelWithString:[NSString stringWithUTF8String:fields[0]]];
    role.font = [NSFont systemFontOfSize:12 weight:NSFontWeightSemibold];
    NSTextField *info = [NSTextField labelWithString:[NSString stringWithUTF8String:fields[2]]];
    info.font = [NSFont monospacedDigitSystemFontOfSize:11 weight:NSFontWeightRegular];
    info.textColor = NSColor.secondaryLabelColor;
    [info sizeToFit];
    CGFloat statsWidth = info.frame.size.width;
    info.frame = NSMakeRect(width - statsWidth, y + 21, statsWidth, 17);
    role.frame = NSMakeRect(0, y + 21, width - statsWidth - 10, 17);
    role.lineBreakMode = NSLineBreakByTruncatingMiddle;
    role.toolTip = role.stringValue;
    NSTextField *path = [NSTextField labelWithString:[NSString stringWithUTF8String:fields[1]]];
    path.frame = NSMakeRect(0, y, width, 18);
    path.font = [NSFont systemFontOfSize:13];
    path.selectable = YES;
    path.lineBreakMode = NSLineBreakByTruncatingMiddle;
    path.toolTip = path.stringValue;
    [comparison addSubview:role];
    [comparison addSubview:info];
    [comparison addSubview:path];
}

// Rust strings are borrowed only for the synchronous construction of the sheet.
void oreo_conflict_sheet(NSView *view, void *context, const char *const *prompt,
                         const char *const *source, const char *const *target,
                         const char *const *actions) {
    OreoConflictReply *reply = [OreoConflictReply new];
    reply.context = context;
    if (!view.window) return;

    NSAlert *alert = [NSAlert new];
    alert.messageText = [NSString stringWithUTF8String:prompt[0]];
    alert.informativeText = [NSString stringWithUTF8String:prompt[1]];
    alert.showsSuppressionButton = YES;
    NSButton *apply = alert.suppressionButton;
    apply.title = [NSString stringWithUTF8String:prompt[2]];
    apply.state = NSControlStateValueOff;

    NSView *comparison = [[NSView alloc] initWithFrame:NSMakeRect(0, 0, 414, 100)];
    addEndpoint(comparison, source, 60);
    NSBox *divider = [[NSBox alloc] initWithFrame:NSMakeRect(0, 49, 414, 2)];
    divider.boxType = NSBoxSeparator;
    [comparison addSubview:divider];
    addEndpoint(comparison, target, 2);
    alert.accessoryView = comparison;
    for (NSInteger i = 0; i < 5; ++i) {
        NSButton *button = [alert addButtonWithTitle:[NSString stringWithUTF8String:actions[i]]];
        // Keep Both is the sole Return action. Escape and dismissal always cancel.
        button.keyEquivalent = i == 0 ? @"\r" : i == 4 ? @"\e" : @"";
        if (@available(macOS 11.0, *)) {
            if (i == 3) button.hasDestructiveAction = YES;
        }
    }
    [alert beginSheetModalForWindow:view.window completionHandler:^(NSModalResponse result) {
        void *sender = reply.context;
        reply.context = NULL;
        if (sender) oreo_conflict_reply(sender, result - NSAlertFirstButtonReturn + 1,
                                         apply.state == NSControlStateValueOn);
    }];
}
