// Deliberately narrow C bridge. Objects crossing this interface are retained,
// and strings/data returned to Rust are malloc copies owned by the caller.
#import <AppKit/AppKit.h>
#import <CoreText/CoreText.h>
#import <objc/runtime.h>
#import <PDFKit/PDFKit.h>
#import <UniformTypeIdentifiers/UniformTypeIdentifiers.h>

static NSString *str(const char *s) { return s ? [NSString stringWithUTF8String:s] : @""; }
static NSColor *rgb(uint32_t v) {
    return [NSColor colorWithSRGBRed:((v>>16)&255)/255. green:((v>>8)&255)/255. blue:(v&255)/255. alpha:1.];
}
static void *bytes(NSData *data, size_t *len) {
    *len=data.length;
    if(!*len) return NULL;
    void *p=malloc(*len);
    if(p) memcpy(p,data.bytes,*len);
    return p;
}
void qb_release(void *p) { if(p) CFRelease(p); }
void qb_free(void *p) { free(p); }
static NSArray<UTType*> *types(const char *list) {
    NSMutableArray *a=[NSMutableArray array];
    for(NSString *ext in [str(list) componentsSeparatedByString:@","]) {
        UTType *t=[UTType typeWithFilenameExtension:ext];
        if(t) [a addObject:t];
    }
    return a;
}
char *qb_dialog(const char *filename,const char *ext) {
    @autoreleasepool {
        if(filename){
            NSSavePanel *p=[NSSavePanel savePanel];
            p.nameFieldStringValue=str(filename);
            p.allowedContentTypes=types(ext);
            p.canCreateDirectories=YES;
            if([p runModal]!=NSModalResponseOK) return NULL;
            return strdup(p.URL.path.fileSystemRepresentation);
        }
        NSOpenPanel *p=[NSOpenPanel openPanel];
        p.canChooseFiles=YES;
        p.canChooseDirectories=NO;
        p.allowsMultipleSelection=YES;
        p.allowedContentTypes=types(ext);
        if([p runModal]!=NSModalResponseOK) return NULL;
        NSData *data=[NSJSONSerialization dataWithJSONObject:[p.URLs valueForKey:@"path"] options:0 error:nil];
        return strdup([[[NSString alloc] initWithData:data encoding:NSUTF8StringEncoding] UTF8String]);
    }
}
static NSMutableArray<NSString*> *inbox;
static void (*wakeUI)(void);
void qb_waker(void (*callback)(void)) { wakeUI=callback; }

// Keep winit's delegate and launch lifecycle intact. Only add the optional
// document-open method it doesn't supply, before AppKit delivers launch URLs.
static void openURLs(id self, SEL cmd, NSApplication *app, NSArray<NSURL*> *urls) {
    (void)self; (void)cmd;
    for(NSURL *url in urls) if (url.isFileURL) [inbox addObject:url.path];
    [app activateIgnoringOtherApps:YES];
    [app.mainWindow makeKeyAndOrderFront:nil];
    if(wakeUI) wakeUI();
}
static void registerOpenHandler(void) {
    id delegate=NSApp.delegate;
    if(delegate) class_addMethod([delegate class],@selector(application:openURLs:),(IMP)openURLs,"v@:@@");
}
void qb_listen(void) {
    @autoreleasepool {
        if(!inbox){
            inbox=[NSMutableArray array];
            [NSNotificationCenter.defaultCenter addObserverForName:NSApplicationWillFinishLaunchingNotification
                object:nil queue:nil usingBlock:^(NSNotification *note){(void)note; registerOpenHandler();}];
        }
        registerOpenHandler();
    }
}
char *qb_pending(void) {
    if(!inbox.count) return NULL;
    char *p=strdup(inbox.firstObject.fileSystemRepresentation);
    [inbox removeObjectAtIndex:0];return p;
}

@interface QBSource : NSObject
@property(strong) NSData *original;
@property(strong) PDFDocument *pdf;
@end
@implementation QBSource
@end
static PDFPage *page(void *source, size_t i){
    QBSource *s=(__bridge QBSource*)source;
    if(i>=s.pdf.pageCount) return nil;
    return [s.pdf pageAtIndex:i];
}
void *qb_pdf_open(const uint8_t *p,size_t len,size_t *count,int *flags) {
    @autoreleasepool {
        @try {
            QBSource *s=[QBSource new];
            s.original=[NSData dataWithBytes:p length:len];
            s.pdf=[[PDFDocument alloc] initWithData:s.original];
            if(!s.pdf||s.pdf.isLocked||s.pdf.pageCount==0) return NULL;
            *count=s.pdf.pageCount;
            *flags=(s.pdf.allowsDocumentAssembly && s.pdf.allowsCommenting && !s.pdf.isEncrypted ? 1:0) | (s.pdf.allowsCopying ? 2:0) | (s.pdf.allowsPrinting ? 4:0);
            return (__bridge_retained void*)s;
        } @catch(NSException *e){return NULL;}
    }
}
// QBSource owns this immutable data until the last page releases it.
const uint8_t *qb_pdf_original_view(void *source) {
    @autoreleasepool { return ((__bridge QBSource*)source).original.bytes; }
}
char *qb_pdf_text(void *source,size_t i) {
    @autoreleasepool { @try {
        PDFPage *p=page(source,i);
        return strdup([(p.string ?: @"") precomposedStringWithCompatibilityMapping].UTF8String);
    } @catch(NSException *e){return NULL;} }
}
// Comparison keeps the exact string returned by PDFKit. Applying compatibility
// normalization here would discard meaningful changes (e.g. ① vs 1) and
// invalidate the UTF-16 offsets used by selectionForRange:.
char *qb_pdf_compare_text(void *source, size_t i) {
    @autoreleasepool { @try {
        PDFPage *p = page(source, i);
        if (!p) return NULL;
        NSString *text = p.string ?: @"";
        if (text.length > 16 * 1024 * 1024) return NULL;
        const char *utf8 = text.UTF8String;
        if (!utf8 || strlen(utf8) != [text lengthOfBytesUsingEncoding:NSUTF8StringEncoding]) return NULL;
        return strdup(utf8);
    } @catch(NSException *e) { return NULL; } }
}
size_t qb_pdf_compare_rects(void *source, size_t i, int turns, size_t start,
                            size_t len, float *rects, size_t capacity) {
    @autoreleasepool { @try {
        PDFPage *p = page(source, i);
        NSUInteger n = p.string.length;
        if (!len || start >= n || len > n - start) return 0;
        PDFSelection *selection = [p selectionForRange:NSMakeRange(start, len)];
        CGRect crop = [p boundsForBox:kPDFDisplayBoxCropBox];
        int rotation = (int)((p.rotation + 90 * turns) % 360 + 360) % 360;
        size_t count = 0;
        for (PDFSelection *line in selection.selectionsByLine) {
            if (count >= capacity) break;
            CGRect r = CGRectIntersection([line boundsForPage:p], crop);
            if (CGRectIsEmpty(r)) continue;
            CGFloat left = CGRectGetMinX(r) - CGRectGetMinX(crop);
            CGFloat top = CGRectGetMaxY(crop) - CGRectGetMaxY(r);
            CGFloat w = r.size.width, h = r.size.height;
            CGFloat width = crop.size.width, height = crop.size.height;
            for (int angle = 0; angle < rotation; angle += 90) {
                CGFloat x = left, cw = width, rw = w;
                left = height - top - h; top = x;
                width = height; height = cw;
                w = h; h = rw;
            }
            float *out = rects + 4 * count++;
            out[0] = left; out[1] = top; out[2] = w; out[3] = h;
        }
        return count;
    } @catch(NSException *e) { return 0; } }
}
void qb_pdf_size(void *source,size_t i,float *wh) {
    @autoreleasepool { @try {
        PDFPage *p=page(source,i);
        CGRect r=[p boundsForBox:kPDFDisplayBoxCropBox];
        BOOL swap=p.rotation%180!=0;
        wh[0]=swap?r.size.height:r.size.width;
        wh[1]=swap?r.size.width:r.size.height;
    } @catch(NSException *e){} }
}
static void applyPageChanges(PDFPage *p,int turns,const char *notes) {
    if(turns) p.rotation=(p.rotation+turns*90)%360;
    if(notes){
        NSArray *a=[NSJSONSerialization JSONObjectWithData:[str(notes) dataUsingEncoding:NSUTF8StringEncoding] options:0 error:nil];
        CGRect crop=[p boundsForBox:kPDFDisplayBoxCropBox];
        CGAffineTransform t=[p transformForBox:kPDFDisplayBoxCropBox];
        CGRect bounds=CGRectApplyAffineTransform(crop,t);
        for(NSDictionary *n in a){
            CGFloat x=[n[@"x"] doubleValue]*bounds.size.width;
            CGFloat y=(1-[n[@"y"] doubleValue])*bounds.size.height;
            CGPoint center=CGPointApplyAffineTransform(CGPointMake(bounds.origin.x+x,bounds.origin.y+y),CGAffineTransformInvert(t));
            PDFAnnotation *ann;
            if([n[@"inline"] boolValue]){
                CGFloat size=MIN(96,MAX(8,[n[@"size"] doubleValue]));
                NSFont *font=[NSFont fontWithName:@"PingFangSC-Regular" size:size] ?: [NSFont systemFontOfSize:size];
                CGFloat width=MIN(crop.size.width*0.9,MAX(size*6,crop.size.width-center.x+crop.origin.x-6));
                NSRect extent=[n[@"text"] boundingRectWithSize:NSMakeSize(MAX(1,width-12),CGFLOAT_MAX)
                    options:NSStringDrawingUsesLineFragmentOrigin|NSStringDrawingUsesFontLeading attributes:@{NSFontAttributeName:font}];
                CGFloat height=MIN(crop.size.height,ceil(extent.size.height)+size*0.9+8);
                width=MIN(width,ceil(extent.size.width)+12);
                CGFloat left=MAX(CGRectGetMinX(crop),MIN(center.x,CGRectGetMaxX(crop)-width));
                CGFloat bottom=MAX(CGRectGetMinY(crop),MIN(center.y-height,CGRectGetMaxY(crop)-height));
                ann=[[PDFAnnotation alloc] initWithBounds:CGRectMake(left,bottom,width,height)
                    forType:PDFAnnotationSubtypeFreeText withProperties:nil];
                ann.font=font;
                ann.fontColor=rgb(0x133931);
                ann.color=NSColor.clearColor;
                PDFBorder *border=[PDFBorder new]; border.lineWidth=0; ann.border=border;
            }else{
                CGRect r=CGRectMake(center.x-10,center.y-10,20,20);
                ann=[[PDFAnnotation alloc] initWithBounds:r forType:PDFAnnotationSubtypeText withProperties:nil];
                ann.iconType=kPDFTextAnnotationIconNote;
                ann.color=rgb(0xF9C45D);
            }
            ann.contents=n[@"text"];
            ann.userName=@"轻办";
            ann.shouldDisplay=YES;
            [p addAnnotation:ann];
        }
    }
}
static PDFPage *prepare(void *source,size_t i,int turns,const char *notes, BOOL copy, PDFDocument **keep) {
    PDFPage *p=page(source,i);
    // PDFPage copies can share a mutable annotation collection. Work on an
    // isolated page whenever we rotate or add notes, including in previews.
    PDFDocument * __attribute__((objc_precise_lifetime)) isolated=nil;
    if(turns || notes) {
        isolated=[[PDFDocument alloc] initWithData:((__bridge QBSource*)source).original];
        p=[isolated pageAtIndex:i];
    }
    if(keep) *keep=isolated;
    if(copy) p=[p copy];
    applyPageChanges(p,turns,notes);
    return p;
}
int qb_pdf_draw(void *source,size_t i,int turns,const char *notes,uint8_t *pixels,size_t width,size_t height) {
    @autoreleasepool {
        CGContextRef ctx=NULL;
        @try {
            PDFDocument * __attribute__((objc_precise_lifetime)) kept=nil;
            PDFPage *p=prepare(source,i,turns,notes,NO,&kept);
            if(!p) return 0;
            CGRect r=[p boundsForBox:kPDFDisplayBoxCropBox];
            BOOL swap=p.rotation%180!=0;
            CGColorSpaceRef space=CGColorSpaceCreateWithName(kCGColorSpaceSRGB);
            ctx=CGBitmapContextCreate(pixels,width,height,8,width*4,space,kCGImageAlphaPremultipliedLast|kCGBitmapByteOrder32Big);
            CGColorSpaceRelease(space);
            if(!ctx) return 0;
            CGContextSetRGBFillColor(ctx,1,1,1,1);
            CGContextFillRect(ctx,CGRectMake(0,0,width,height));
            CGContextScaleCTM(ctx,width/(swap?r.size.height:r.size.width),height/(swap?r.size.width:r.size.height));
            [p drawWithBox:kPDFDisplayBoxCropBox toContext:ctx];
            return 1;
        } @catch(NSException *e) { return 0; }
        @finally { if(ctx) CGContextRelease(ctx); }
    }
}
// If page identities and order are unchanged, annotate a private copy of
// the document. This keeps the original outline, links and metadata attached.
void *qb_pdf_new(void *source) {
    @autoreleasepool { @try {
        PDFDocument *doc=source ? [[PDFDocument alloc] initWithData:((__bridge QBSource*)source).original]
                                : [PDFDocument new];
        return (__bridge_retained void*)doc;
    } @catch(NSException *e){return NULL;} }
}
int qb_pdf_edit(void *out,size_t i,int turns,const char *notes) {
    @autoreleasepool { @try {
        PDFPage *p=[(__bridge PDFDocument*)out pageAtIndex:i];
        if(!p) return 0;
        applyPageChanges(p,turns,notes);
        return 1;
    } @catch(NSException *e){return 0;} }
}
int qb_pdf_append(void *out,void *source,size_t i,int turns,const char *notes) {
    @autoreleasepool { @try {
        PDFDocument *d=(__bridge PDFDocument*)out;
        PDFDocument * __attribute__((objc_precise_lifetime)) kept=nil;
        PDFPage *p=prepare(source,i,turns,notes,YES,&kept);
        if(!p) return 0;
        [d insertPage:p atIndex:d.pageCount];
        return 1;
    } @catch(NSException *e){return 0;} }
}
void *qb_pdf_bytes(void *out,int redraw,size_t *len) {
    @autoreleasepool { @try {
        PDFDocument *doc=(__bridge PDFDocument*)out;
        if(redraw){
            // PDFKit's incremental writer can omit /Length from an embedded
            // free-text font. A temporary page triggers a full Quartz write
            // while keeping the original pages and their outline destinations.
            NSUInteger last=doc.pageCount;
            [doc insertPage:[PDFPage new] atIndex:last];
            [doc removePageAtIndex:last];
        }
        return bytes([doc dataRepresentation],len);
    }
        @catch(NSException *e){return NULL;} }
}

// Vector PDF writer for the lightweight Office views.
@interface QBWriter : NSObject
@property(strong) NSMutableData *data;
@property CGContextRef ctx;
@end
@implementation QBWriter
-(void)dealloc { if(_ctx) CGContextRelease(_ctx); }
@end
void *qb_writer(void){
    @autoreleasepool{
        QBWriter *w=[QBWriter new];
        w.data=[NSMutableData data];
        CGDataConsumerRef consumer=CGDataConsumerCreateWithCFData((__bridge CFMutableDataRef)w.data);
        w.ctx=CGPDFContextCreate(consumer,NULL,NULL);
        CGDataConsumerRelease(consumer);
        if(!w.ctx)return NULL;
        return (__bridge_retained void*)w;
    }
}
void qb_begin(void *writer,float width,float height){
    @autoreleasepool {
    QBWriter *w=(__bridge QBWriter*)writer;
    CGRect r=CGRectMake(0,0,width,height);
    CGContextBeginPage(w.ctx,&r);
    CGContextTranslateCTM(w.ctx,0,height);
    CGContextScaleCTM(w.ctx,1,-1);
    [NSGraphicsContext saveGraphicsState];
    NSGraphicsContext.currentContext=[NSGraphicsContext graphicsContextWithCGContext:w.ctx flipped:YES];
    }
}
void qb_end(void *writer){
    @autoreleasepool {
    QBWriter *w=(__bridge QBWriter*)writer;
    [NSGraphicsContext restoreGraphicsState];
    CGContextEndPage(w.ctx);
    }
}
void *qb_finish(void *writer,size_t *len){
    @autoreleasepool {
        QBWriter *w=(__bridge QBWriter*)writer;
        CGPDFContextClose(w.ctx);
        return bytes(w.data,len);
    }
}
void qb_geom(int kind,const float *rc,uint32_t color){
    @autoreleasepool {
        NSRect r=NSMakeRect(rc[0],rc[1],rc[2],rc[3]);
        [rgb(color) set];
        if(kind==0) NSRectFill(r);
        else if(kind==1)[[NSBezierPath bezierPathWithOvalInRect:r] fill];
        else if(kind==2){
            NSBezierPath *b=[NSBezierPath bezierPath];[b moveToPoint:NSMakePoint(NSMinX(r),NSMaxY(r))];
            [b lineToPoint:NSMakePoint(NSMidX(r),NSMinY(r))];[b lineToPoint:NSMakePoint(NSMaxX(r),NSMaxY(r))];[b closePath];[b fill];
        }else if(kind==3)[NSBezierPath strokeLineFromPoint:r.origin toPoint:NSMakePoint(NSMaxX(r),NSMaxY(r))];
        else NSFrameRectWithWidth(r,0.5);
    }
}
void qb_picture(const uint8_t *data,size_t len,const float *rc){
    @autoreleasepool {
        NSImage *im=[[NSImage alloc] initWithData:[NSData dataWithBytesNoCopy:(void*)data length:len freeWhenDone:NO]];
        [im drawInRect:NSMakeRect(rc[0],rc[1],rc[2],rc[3]) fromRect:NSZeroRect operation:NSCompositingOperationSourceOver fraction:1. respectFlipped:YES hints:nil];
    }
}
// Keep measurement and PDF drawing on the same face. CoreText performs
// glyph fallback for text outside a family's character set.
int qb_font_available(const char *name) {
    @autoreleasepool { return [NSFont fontWithName:str(name) size:12] != nil; }
}
static NSFont *qbFont(const char *family, CGFloat size, int flags) {
    if (family) {
        // Matching a family-only descriptor can return nil on a later call,
        // making measurement and drawing use different fonts. Start with
        // the named regular face and request only the traits it can supply.
        NSFont *face=[NSFont fontWithName:str(family) size:size];
        if (face) {
            CTFontSymbolicTraits traits=((flags&1)?kCTFontTraitBold:0) | ((flags&2)?kCTFontTraitItalic:0);
            if (traits) {
                CTFontRef styled=CTFontCreateCopyWithSymbolicTraits((__bridge CTFontRef)face,size,NULL,traits,traits);
                if (styled) return CFBridgingRelease(styled);
            }
            return face;
        }
    }
    return [NSFont systemFontOfSize:size weight:(flags&1)?NSFontWeightSemibold:NSFontWeightRegular];
}
float qb_line_ratio(const char *family) {
    @autoreleasepool {
        NSFont *font=qbFont(family,256,0);
        return (font.ascender-font.descender+font.leading)/font.pointSize;
    }
}
float qb_text_width(const char *s,float size,int flags,const char *family){
    @autoreleasepool {
        NSFont *font=qbFont(family,size,flags);
        return [str(s) sizeWithAttributes:@{NSFontAttributeName:font}].width;
    }
}
float qb_text(const char *s,const float *rc,uint32_t color,float size,int flags,int align,int draw,const char *family,float baseline){
    @autoreleasepool {
        NSFont *font=qbFont(family,size,flags);
        NSMutableParagraphStyle *p=[NSMutableParagraphStyle new];
        p.alignment=align==1?NSTextAlignmentCenter:align==2?NSTextAlignmentRight:NSTextAlignmentLeft;
        p.lineSpacing=size*0.18;
        BOOL synthItalic=(flags&2) && !(font.fontDescriptor.symbolicTraits & NSFontItalicTrait);
        BOOL synthBold=family && (flags&1) && !(font.fontDescriptor.symbolicTraits & NSFontBoldTrait);
        NSDictionary *attrs=@{NSFontAttributeName:font,NSForegroundColorAttributeName:rgb(color),NSParagraphStyleAttributeName:p,
            NSStrokeWidthAttributeName:@(synthBold?-2.25:0.),
            NSObliquenessAttributeName:@(synthItalic?0.18:0.),NSUnderlineStyleAttributeName:@((flags&4)?1:0)};
        NSString *text=str(s);
        NSStringDrawingOptions opts=NSStringDrawingUsesLineFragmentOrigin|NSStringDrawingUsesFontLeading;
        if(draw) {
            [NSGraphicsContext saveGraphicsState];
            NSRect r=NSMakeRect(rc[0],rc[1],rc[2],rc[3]); NSRectClip(r);
            if(draw==2){
                // The document paginator already placed this single line.
                CGFloat w=[text sizeWithAttributes:attrs].width;
                CGFloat dx=align==1?(r.size.width-w)/2:align==2?r.size.width-w:0;
                CGFloat dy=baseline>=0?baseline-round(font.ascender):0;
                [text drawAtPoint:NSMakePoint(r.origin.x+dx,r.origin.y+dy) withAttributes:attrs];
            } else [text drawWithRect:r options:opts attributes:attrs];
            [NSGraphicsContext restoreGraphicsState];
            return 0;
        }
        return ceil([text boundingRectWithSize:NSMakeSize(rc[2],CGFLOAT_MAX) options:opts attributes:attrs].size.height);
    }
}
char *qb_pdf_notes(void *source,size_t i) {
    @autoreleasepool { @try {
        PDFPage *p=page(source,i);
        NSMutableArray *results=[NSMutableArray array];
        for (PDFAnnotation *a in p.annotations) {
            if(a.contents.length && ![a.type isEqualToString:@"Popup"]) [results addObject:a.contents];
        }
        NSData *data=[NSJSONSerialization dataWithJSONObject:results options:0 error:nil];
        return strdup([[[NSString alloc] initWithData:data encoding:NSUTF8StringEncoding] UTF8String]);
    } @catch(NSException *e){return NULL;} }
}
void qb_style_window(void) {
    @autoreleasepool {
        NSWindow *window=NSApp.mainWindow;
        if(!window) for(NSWindow *candidate in NSApp.windows){
            if(candidate.contentView && candidate.frame.size.width>500){window=candidate;break;}
        }
        if(!window) return;
        window.appearance=[NSAppearance appearanceNamed:NSAppearanceNameAqua];
        window.backgroundColor=NSColor.whiteColor;
        window.titlebarAppearsTransparent=YES;
        window.titleVisibility=NSWindowTitleHidden;
        if (@available(macOS 11.0,*)) window.titlebarSeparatorStyle=NSTitlebarSeparatorStyleNone;
        // Route the system menu's Cmd-Q through winit's cancellable close flow.
        for(NSMenuItem *item in NSApp.mainMenu.itemArray.firstObject.submenu.itemArray){
            if(item.action==@selector(terminate:)){
                item.action=@selector(performClose:);
                item.target=window;
                item.title=@"退出轻办";
            }
        }
        #ifndef NDEBUG
        if(getenv("QINGBAN_WINDOW_INFO")){
            NSLog(@"Window %ld content %@ frame %@ titlebar=%d title=%ld",window.windowNumber,
                NSStringFromRect(window.contentView.bounds),NSStringFromRect(window.frame),
                window.titlebarAppearsTransparent,window.titleVisibility);
        }
        #endif
    }
}

// Same physical-sheet layout as GDI. See printing/placement.rs.
typedef struct { double paperW, paperH, x, y, w, h; } QBPrintSheet;
typedef struct { double x, y, w, h, checkBorder; int32_t rotate; } QBPrintPlacement;
extern QBPrintPlacement qb_print_placement(QBPrintSheet, double, double);

// Inspect only the edge strips. The real print remains vector data. If a
// page has marks in the hardware margins, keep the full-page safe fit.
static BOOL qb_clear_print_edges(PDFPage *page, NSSize size, CGFloat border) {
    if (border<=0 || size.width>2048 || size.height>2048 ||
        MIN(size.width,size.height)<=2*border || page.annotations.count) return NO;
    size_t w=ceil(size.width), h=ceil(size.height);
    CGColorSpaceRef space=CGColorSpaceCreateDeviceRGB();
    CGContextRef ctx=CGBitmapContextCreate(NULL,w,h,8,w*4,space,
                                           kCGImageAlphaPremultipliedLast|kCGBitmapByteOrder32Big);
    CGColorSpaceRelease(space);
    if (!ctx) return NO;
    @try {
        uint32_t *pixels=CGBitmapContextGetData(ctx);
        memset(pixels,255,w*h*4);
        CGRect outer=CGRectMake(0,0,size.width,size.height);
        CGContextAddRect(ctx,outer);
        CGContextAddRect(ctx,CGRectInset(outer,border,border));
        CGContextEOClip(ctx);
        [page drawWithBox:kPDFDisplayBoxCropBox toContext:ctx];
        for (size_t i=0;i<w*h;i++) if (pixels[i]!=UINT32_MAX) return NO;
        return YES;
    } @catch (NSException *e) { return NO; }
    @finally { CGContextRelease(ctx); }
}

// PDFKit's scale-down operation can scale about the paper origin when the
// print panel spools a job, even if its Save as PDF preview was centered.
// Give AppKit a whole sheet per page and place the PDF on it exactly once.
@interface QBPrintView : NSView
@property(strong) PDFDocument *document;
@end

@implementation QBPrintView
- (BOOL)knowsPageRange:(NSRangePointer)range {
    if (range) *range=NSMakeRange(1,self.document.pageCount);
    return YES;
}
- (NSRect)rectForPage:(NSInteger)page {
    NSSize paper=NSPrintOperation.currentOperation.printInfo.paperSize;
    if (!NSEqualSizes(self.frame.size,paper)) [self setFrameSize:paper];
    return self.bounds;
}
- (NSPoint)locationOfPrintRect:(NSRect)rect {
    return NSZeroPoint;
}
- (void)drawRect:(NSRect)dirtyRect {
    @autoreleasepool {
        NSPrintOperation *op=NSPrintOperation.currentOperation;
        NSInteger index=op.currentPage-1;
        if (index<0 || (NSUInteger)index>=self.document.pageCount) return;
        PDFPage *page=[self.document pageAtIndex:(NSUInteger)index];
        NSSize src=[page boundsForBox:kPDFDisplayBoxCropBox].size;
        if (page.rotation%180) src=NSMakeSize(src.height,src.width);

        // Read the final printer, stock and orientation after panel changes.
        NSSize paper=op.printInfo.paperSize;
        NSRect area=op.printInfo.imageablePageBounds;
        QBPrintSheet sheet={paper.width,paper.height,area.origin.x,area.origin.y,
                            area.size.width,area.size.height};
        QBPrintPlacement dst=qb_print_placement(sheet,src.width,src.height);
        if (dst.w<=0 || dst.h<=0) return;
        CGContextRef ctx=NSGraphicsContext.currentContext.CGContext;
        CGContextSaveGState(ctx);
        CGContextTranslateCTM(ctx,dst.x+dst.w/2,dst.y+dst.h/2);
        if (dst.rotate) CGContextRotateCTM(ctx,M_PI_2);
        CGFloat scale=(dst.rotate?dst.h:dst.w)/src.width;
        if (qb_clear_print_edges(page,src,dst.checkBorder)) scale=1;
        CGContextScaleCTM(ctx,scale,scale);
        CGContextTranslateCTM(ctx,-src.width/2,-src.height/2);
        [page drawWithBox:kPDFDisplayBoxCropBox toContext:ctx];
        CGContextRestoreGState(ctx);
    }
}
@end

// The native panel always asks the user to select a printer and confirm.
int qb_print_panel(const uint8_t *data, size_t length, const char *title) {
    @autoreleasepool { @try {
        PDFDocument *doc=[[PDFDocument alloc] initWithData:[NSData dataWithBytes:data length:length]];
        if(!doc.pageCount || doc.isLocked || !doc.allowsPrinting) return 0;
        NSPrintInfo *info=[NSPrintInfo.sharedPrintInfo copy];
        PDFPage *first=[doc pageAtIndex:0];
        NSSize size=[first boundsForBox:kPDFDisplayBoxMediaBox].size;
        if(first.rotation % 180) size=NSMakeSize(size.height,size.width);
        // Only select a standard stock. Keep the printer default for unusual
        // PDF crop sizes, and never change the user's shared print settings.
        CGFloat w=MIN(size.width,size.height),h=MAX(size.width,size.height);
        const NSSize papers[]={{595.28,841.89},{841.89,1190.55},{419.53,595.28},
                               {498.90,708.66},{612,792},{612,1008}};
        for(size_t i=0;i<sizeof(papers)/sizeof(papers[0]);++i) {
            if(fabs(w-papers[i].width)<1.5 && fabs(h-papers[i].height)<1.5) {
                info.paperSize=papers[i];
                break;
            }
        }
        info.orientation=size.width>size.height?NSPaperOrientationLandscape:NSPaperOrientationPortrait;
        // The PDF already includes the requested page margins.
        info.leftMargin=info.rightMargin=info.topMargin=info.bottomMargin=0;
        info.scalingFactor=1;
        QBPrintView *view=[[QBPrintView alloc] initWithFrame:(NSRect){NSZeroPoint,info.paperSize}];
        view.document=doc;
        NSPrintOperation *op=[NSPrintOperation printOperationWithView:view printInfo:info];
        if(!op) return 0;
        op.printPanel.options|=NSPrintPanelShowsPaperSize|NSPrintPanelShowsOrientation;
        op.jobTitle=str(title);
        op.showsPrintPanel=YES;
        op.showsProgressPanel=YES;
        [op runOperation];
        return 1;
    } @catch(NSException *e){return 0;} }
}
