#import <AppKit/AppKit.h>

extern bool oreo_write_promise(void *context, const char *path);
extern void oreo_drop_promise(void *context);

@interface OreoPromise : NSObject <NSFilePromiseProviderDelegate, NSDraggingSource>
@property(nonatomic) void *context;
@property(nonatomic, copy) NSString *name;
@property(nonatomic, strong) NSOperationQueue *queue;
@end

@implementation OreoPromise
- (void)dealloc {
    oreo_drop_promise(_context);
}
- (NSDragOperation)draggingSession:(NSDraggingSession *)session
        sourceOperationMaskForDraggingContext:(NSDraggingContext)context {
    return context == NSDraggingContextOutsideApplication ? NSDragOperationCopy : NSDragOperationNone;
}
- (NSString *)filePromiseProvider:(NSFilePromiseProvider *)provider fileNameForType:(NSString *)type {
    return self.name;
}
- (NSOperationQueue *)operationQueueForFilePromiseProvider:(NSFilePromiseProvider *)provider {
    return self.queue;
}
- (void)filePromiseProvider:(NSFilePromiseProvider *)provider writePromiseToURL:(NSURL *)url
         completionHandler:(void (^)(NSError *))done {
    BOOL success = url.isFileURL && oreo_write_promise(self.context, url.fileSystemRepresentation);
    done(success ? nil : [NSError errorWithDomain:NSCocoaErrorDomain code:NSFileWriteUnknownError
        userInfo:@{NSFilePathErrorKey: url.path ?: self.name}]);
}
@end

// Each delegate owns exactly one Rust context, including cancelled drags.
void oreo_drag(NSView *view, void **contexts, const char **names, const bool *folders, size_t count) {
    NSMutableArray *items = [NSMutableArray array];
    NSOperationQueue *queue = [NSOperationQueue new];
    queue.maxConcurrentOperationCount = 2;
    NSEvent *event = NSApp.currentEvent;
    NSPoint point = [view convertPoint:event.locationInWindow fromView:nil];
    OreoPromise *source = nil;
    for (size_t i = 0; i < count; ++i) {
        OreoPromise *delegate = [OreoPromise new];
        delegate.context = contexts[i];
        delegate.queue = queue;
        delegate.name = [NSString stringWithUTF8String:names[i]];
        NSString *type = folders[i] ? @"public.folder" : @"public.data";
        NSFilePromiseProvider *provider = [[NSFilePromiseProvider alloc] initWithFileType:type delegate:delegate];
        provider.userInfo = delegate; // provider.delegate is weak
        NSDraggingItem *item = [[NSDraggingItem alloc] initWithPasteboardWriter:provider];
        NSImage *image = [NSImage imageNamed:folders[i] ? NSImageNameFolder : NSImageNameMultipleDocuments];
        [item setDraggingFrame:NSMakeRect(point.x - 16, point.y - 16, 32, 32) contents:image];
        [items addObject:item];
        source = delegate;
    }
    if (source && event.type == NSEventTypeLeftMouseDragged && event.window == view.window) {
        [view beginDraggingSessionWithItems:items event:event source:source];
    }
}
