#import <AppKit/AppKit.h>

// AppKit queues sheets on their parent window. If the parent goes away, dropping
// the completion block must still release the Rust sender and cancel the batch.
extern void oreo_conflict_reply(void *context, NSInteger button, bool apply);

@interface OreoConflictReply : NSObject
@property(nonatomic) void *context;
@property(nonatomic, copy) NSArray<NSButton *> *choices;
@property(nonatomic, copy) NSArray<NSString *> *notes;
@property(nonatomic, strong) NSButton *apply;
@property(nonatomic, strong) NSTextField *explanation;
@property(nonatomic, weak) NSButton *confirm;
@property(nonatomic) NSInteger selection;
- (void)choose:(NSButton *)sender;
@end

@implementation OreoConflictReply
- (void)choose:(NSButton *)sender {
    if (sender != self.apply) self.selection = sender.tag;
    for (NSButton *radio in self.choices) {
        radio.state = radio.tag == self.selection ? NSControlStateValueOn : NSControlStateValueOff;
    }
    BOOL replace = self.selection == 3;
    BOOL replaceAll = replace && self.apply.state == NSControlStateValueOn;
    self.explanation.stringValue = self.notes[replaceAll ? 4 : self.selection];
    self.explanation.textColor = replace ? NSColor.systemRedColor : NSColor.secondaryLabelColor;
    self.confirm.title = replaceAll ? self.notes[5] : self.choices[self.selection].title;
    if (@available(macOS 11.0, *)) self.confirm.hasDestructiveAction = replace;
    self.confirm.keyEquivalent = replace ? @"" : @"\r";
}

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
    // Radio buttons describe mutually exclusive strategies, not extra sheet exits.
    NSView *comparison = [[NSView alloc] initWithFrame:NSMakeRect(0, 0, 434, 260)];
    addEndpoint(comparison, source, 219);
    NSBox *divider = [[NSBox alloc] initWithFrame:NSMakeRect(0, 207, 434, 2)];
    divider.boxType = NSBoxSeparator;
    [comparison addSubview:divider];
    addEndpoint(comparison, target, 158);
    NSMutableArray *choices = [NSMutableArray arrayWithCapacity:4];
    NSMutableArray *notes = [NSMutableArray arrayWithCapacity:6];
    for (NSInteger i = 0; i < 6; ++i) {
        [notes addObject:[NSString stringWithUTF8String:prompt[3 + i]]];
    }
    reply.notes = notes;
    for (NSInteger i = 0; i < 4; ++i) {
        NSButton *radio = [NSButton radioButtonWithTitle:[NSString stringWithUTF8String:actions[i]]
                                                target:reply action:@selector(choose:)];
        radio.tag = i;
        radio.frame = NSMakeRect(i % 2 * 215, 117 - i / 2 * 26, 212, 22);
        [comparison addSubview:radio];
        [choices addObject:radio];
    }
    reply.choices = choices;
    reply.explanation = [NSTextField wrappingLabelWithString:@""];
    reply.explanation.frame = NSMakeRect(0, 40, 434, 43);
    reply.explanation.font = [NSFont systemFontOfSize:12];
    [comparison addSubview:reply.explanation];
    reply.apply = [NSButton checkboxWithTitle:[NSString stringWithUTF8String:prompt[2]]
                                       target:reply action:@selector(choose:)];
    reply.apply.frame = NSMakeRect(0, 3, 434, 22);
    reply.apply.state = NSControlStateValueOff;
    [comparison addSubview:reply.apply];
    alert.accessoryView = comparison;
    // Reserve enough room for the longest label, even in English.
    reply.confirm = [alert addButtonWithTitle:reply.notes[5]];
    [alert addButtonWithTitle:[NSString stringWithUTF8String:actions[4]]].keyEquivalent = @"\e";
    [alert layout];
    [reply choose:reply.choices.firstObject];
    [alert beginSheetModalForWindow:view.window completionHandler:^(NSModalResponse result) {
        void *sender = reply.context;
        reply.context = NULL;
        NSInteger choice = result == NSAlertFirstButtonReturn ? reply.selection + 1 : 0;
        if (sender) oreo_conflict_reply(sender, choice, reply.apply.state == NSControlStateValueOn);
    }];
}
