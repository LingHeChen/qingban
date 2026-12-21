// Extra primitives for the existing flipped AppKit PDF graphics context.
// No presentation content is executed or sent to external processes.
#import <AppKit/AppKit.h>

static NSColor *qb_color(unsigned c, CGFloat a) {
    return [NSColor colorWithSRGBRed:((c>>16)&255)/255. green:((c>>8)&255)/255.
                               blue:(c&255)/255. alpha:a];
}
static NSRect qb_frame(const float *v) {
    return NSMakeRect(v[0],v[1],v[2],v[3]);
}
void qb_slide_push(const float *bounds, float angle, int options, float alpha) {
    @autoreleasepool {
        [NSGraphicsContext saveGraphicsState];
        NSRect r=qb_frame(bounds);
        CGContextRef ctx=NSGraphicsContext.currentContext.CGContext;
        if (options & 1) CGContextClipToRect(ctx,r);
        if (angle || (options & 6)) {
            CGContextTranslateCTM(ctx,NSMidX(r),NSMidY(r));
            CGContextRotateCTM(ctx,angle*M_PI/180.);
            CGContextScaleCTM(ctx,(options&2)?-1:1,(options&4)?-1:1);
            CGContextTranslateCTM(ctx,-NSMidX(r),-NSMidY(r));
        }
        if (options & 16) [[NSBezierPath bezierPathWithOvalInRect:r] addClip];
        if (alpha<1.) CGContextSetAlpha(ctx,MAX(0.,alpha));
    }
}
void qb_slide_pop(void) {
    [NSGraphicsContext restoreGraphicsState];
}
typedef struct {
    float at;
    uint32_t color;
    float alpha;
} QBStop;
typedef struct {
    float x,y,w,h,focusX,focusY,angle,width,alpha;
    uint32_t stroke;
    int32_t flags;
} QBPath;
void qb_slide_path(const QBPath *p,const float *points,size_t count,const QBStop *stops,size_t n) {
    @autoreleasepool {
        NSRect r=NSMakeRect(p->x,p->y,p->w,p->h);
        NSBezierPath *b;
        if(count>1){
            b=[NSBezierPath bezierPath];
            for(size_t i=0;i<count;i++){
                NSPoint pt=NSMakePoint(r.origin.x+points[2*i]*r.size.width,
                                       r.origin.y+points[2*i+1]*r.size.height);
                if(i==0) [b moveToPoint:pt];
                else [b lineToPoint:pt];
            }
            if(p->flags&1) [b closePath];
        }else if(p->flags&2){
            b=[NSBezierPath bezierPathWithOvalInRect:r];
        }else if(p->flags&4){
            CGFloat radius=MIN(r.size.width,r.size.height)*0.16;
            b=[NSBezierPath bezierPathWithRoundedRect:r xRadius:radius yRadius:radius];
        }else b=[NSBezierPath bezierPathWithRect:r];
        if(n==1){
            [qb_color(stops[0].color,stops[0].alpha) setFill];[b fill];
        }else if(n>1){
            NSMutableArray *colors=[NSMutableArray array];
            n=MIN(n,128);
            CGFloat locations[128];
            for (size_t i=0;i<n;i++) {
                [colors addObject:qb_color(stops[i].color,stops[i].alpha)];
                locations[i]=MAX(0.,MIN(1.,stops[i].at));
            }
            NSGradient *g=[[NSGradient alloc] initWithColors:colors atLocations:locations colorSpace:NSColorSpace.sRGBColorSpace];
            if(p->flags&8){
                NSPoint focus = NSMakePoint(p->x+p->focusX*p->w, p->y+p->focusY*p->h);
                [NSGraphicsContext saveGraphicsState];
                [b addClip];
                [g drawFromCenter:focus radius:0 toCenter:focus radius:hypot(p->w,p->h)*0.5
                    options:NSGradientDrawsAfterEndingLocation | NSGradientDrawsBeforeStartingLocation];
                [NSGraphicsContext restoreGraphicsState];
            }else [g drawInBezierPath:b angle:p->angle];
        }
        if(p->width>0 && p->alpha>0){
            [qb_color(p->stroke,p->alpha) setStroke];
            b.lineWidth=p->width;
            if(p->flags&16){
                CGFloat dash[2]={p->width*4.,p->width*2.};
                [b setLineDash:dash count:2 phase:0.];
            }
            [b stroke];
        }
    }
}
typedef struct {
    const char *text,*face,*marker;
    float size,alpha,leading,indent,left,right,marker_size,before,after;
    int32_t flags,align;
    uint32_t color,background,marker_color;
    float tab_interval,scale;
    const float *stops;
    size_t stop_count;
} QBText;
static NSFont *qb_typeface(NSString *family,CGFloat size,BOOL bold) {
    if (!family.length) return [NSFont systemFontOfSize:size weight:bold?NSFontWeightBold:NSFontWeightRegular];
    NSFont *font = [NSFont fontWithName:family size:size];
    if (!font) {
        NSString *name=family.lowercaseString;
        if([name isEqualToString:@"calibri"] || [name isEqualToString:@"calibri light"]) {
            if([NSFont fontWithName:@"Carlito" size:size]) family=@"Carlito";
            else {family=@"Arial";size*=bold?0.87:0.92;}
        }
        else if([name isEqualToString:@"corbel"] || [name isEqualToString:@"candara"]) family=@"Gill Sans";
        else if([name isEqualToString:@"cambria"] && [NSFont fontWithName:@"Caladea" size:size]) family=@"Caladea";
        else if([name isEqualToString:@"cambria"] || [name isEqualToString:@"constantia"]) family=@"Times New Roman";
        else if([name isEqualToString:@"lucida sans unicode"]) {
            family=@"Lucida Grande";
            if(bold) size*=0.94;
        }
        else if([name isEqualToString:@"franklin gothic medium"] || [name isEqualToString:@"franklin gothic book"]) family=@"AvenirNextCondensed-Regular";
        else if([name isEqualToString:@"consolas"]) family=@"Menlo";
        else family=@"Arial";
        font=[NSFont fontWithName:family size:size] ?: [NSFont systemFontOfSize:size];
    }
    if (bold) {
        NSFontDescriptor *d=[font.fontDescriptor fontDescriptorWithSymbolicTraits:NSFontDescriptorTraitBold];
        if(d)font=[NSFont fontWithDescriptor:d size:size] ?: font;
    }
    return font;
}


void qb_slide_text(const float *bounds,int anchor,int mode,const QBText *runs,size_t count) {
    @autoreleasepool {
        NSRect r=qb_frame(bounds);
        if(r.size.width<=0 || r.size.height<=0 || !count)return;
        NSMutableAttributedString *result=[NSMutableAttributedString new];
        for(size_t i=0;i<count;i++){
            const QBText *v=&runs[i];
            NSMutableParagraphStyle *para=[NSMutableParagraphStyle new];
            para.alignment=v->align==3?NSTextAlignmentJustified:
                v->align==1?NSTextAlignmentCenter:(v->align==2?NSTextAlignmentRight:NSTextAlignmentLeft);
            para.paragraphSpacingBefore=MAX(0.,v->before);
            para.paragraphSpacing=MAX(0.,v->after);
            para.headIndent=MAX(0.,v->left);
            para.firstLineHeadIndent=MAX(0.,v->indent);
            para.tailIndent=-MAX(0.,v->right);
            // Without a default interval AppKit sends every tab beyond the
            // bullet stop to the next line, including tabs inside a quote.
            para.defaultTabInterval=MAX(0.1,v->tab_interval);
            para.tabStops=@[];
            if(v->left>v->indent && v->left>0.) {
                [para addTabStop:[[NSTextTab alloc] initWithTextAlignment:NSTextAlignmentLeft location:v->left options:@{}]];
            }
            for(size_t j=0;j<v->stop_count;j++) {
                [para addTabStop:[[NSTextTab alloc] initWithTextAlignment:NSTextAlignmentLeft location:v->stops[j]*v->scale options:@{}]];
            }
            para.minimumLineHeight=para.maximumLineHeight=MAX(1.,v->leading);
            if(!(mode&1))para.lineBreakMode=NSLineBreakByClipping;
            NSFont *font=qb_typeface([NSString stringWithUTF8String:v->face],MAX(0.5,MIN(512.,v->size)),v->flags&1);
            NSMutableDictionary *style=[@{NSFontAttributeName:font,
                NSForegroundColorAttributeName:qb_color(v->color,v->alpha),
                NSParagraphStyleAttributeName:para,
                NSObliquenessAttributeName:@((v->flags&2)?0.17:0.),
                NSUnderlineStyleAttributeName:@((v->flags&4)?1:0),
                NSStrikethroughStyleAttributeName:@((v->flags&8)?1:0)} mutableCopy];
            if(v->flags&16)style[NSBackgroundColorAttributeName]=qb_color(v->background,1.);
            if(v->marker) {
                NSFont *mark=[NSFont systemFontOfSize:MAX(0.5,MIN(512.,v->marker_size))];
                NSDictionary *markerStyle=@{NSFontAttributeName:mark,
                    NSForegroundColorAttributeName:qb_color(v->marker_color,v->alpha),
                    NSParagraphStyleAttributeName:para};
                NSString *marker=[NSString stringWithUTF8String:v->marker];
                BOOL fits=[marker sizeWithAttributes:markerStyle].width+0.1 < para.headIndent-para.firstLineHeadIndent;
                marker=[marker stringByAppendingString:fits?@"\t":@" "];
                [result appendAttributedString:[[NSAttributedString alloc] initWithString:marker attributes:markerStyle]];
            }
            NSString *s=[NSString stringWithUTF8String:v->text] ?: @"";
            [result appendAttributedString:[[NSAttributedString alloc] initWithString:s attributes:style]];
        }
        NSStringDrawingOptions opts=NSStringDrawingUsesLineFragmentOrigin | NSStringDrawingUsesFontLeading;
        CGFloat width=r.size.width;
        CGFloat height=ceil([result boundingRectWithSize:NSMakeSize(width,CGFLOAT_MAX) options:opts].size.height);
        CGFloat ratio=1.;
        if((mode&6) && height>r.size.height+1.) {
            CGFloat lo=mode&2?0.5:0.88,hi=1.;
            for(int k=0;k<5;k++){
                CGFloat mid=(lo+hi)*0.5;
                CGFloat hh=ceil([result boundingRectWithSize:NSMakeSize(width/mid,CGFLOAT_MAX) options:opts].size.height);
                if(hh*mid<=r.size.height+0.5)lo=mid;
                else hi=mid;
            }
            CGFloat fit=ceil([result boundingRectWithSize:NSMakeSize(width/lo,CGFLOAT_MAX) options:opts].size.height);
            if((mode&2)||fit*lo<=r.size.height+1.){height=fit;ratio=lo;}
        }
        CGFloat y=(r.size.height-height*ratio)*(anchor==1?0.5:(anchor==2?1.:0.));
        [NSGraphicsContext saveGraphicsState];
        CGContextRef cx=NSGraphicsContext.currentContext.CGContext;
        CGContextTranslateCTM(cx,r.origin.x,r.origin.y+y);
        CGContextScaleCTM(cx,ratio,ratio);
        [result drawWithRect:NSMakeRect(0.,0.,width/ratio,height+1.) options:opts];
        [NSGraphicsContext restoreGraphicsState];
    }
}


typedef struct {
    const char *text, *family;
    float rect[4], size;
    uint32_t flags, rgba, background;
} QBFragment;

// Draw already wrapped GPUI runs without asking AppKit to reflow them.
int qb_slide_bitmap(uint8_t *out, size_t w, size_t h, float degrees, float stretchX, float stretchY,
                    const QBFragment *parts, size_t n) {
    @autoreleasepool {
        CGColorSpaceRef colors=CGColorSpaceCreateWithName(kCGColorSpaceSRGB);
        if(!colors) return 0;
        CGContextRef c=CGBitmapContextCreate(out,w,h,8,w*4,colors,
                            kCGImageAlphaPremultipliedLast | kCGBitmapByteOrder32Big);
        CGColorSpaceRelease(colors);
        if(!c) return 0;
        NSGraphicsContext *previous=NSGraphicsContext.currentContext;
        NSGraphicsContext.currentContext=[NSGraphicsContext graphicsContextWithCGContext:c flipped:YES];
        CGContextTranslateCTM(c,w*0.5,h*0.5);
        CGContextScaleCTM(c,1.,-1.);
        CGContextRotateCTM(c,degrees*M_PI/180.);
        CGContextScaleCTM(c,stretchX,stretchY);
        CGContextSetShouldSmoothFonts(c,false);
        for (size_t i=0;i<n;i++) {
            @autoreleasepool {
                const QBFragment *v=parts+i;
                NSString *text=[NSString stringWithUTF8String:v->text];
                if (!text.length) continue;
                NSRect r=qb_frame(v->rect);
                if(v->background&255){
                    [qb_color(v->background>>8,(v->background&255)/255.) setFill];
                    NSRectFillUsingOperation(r,NSCompositingOperationSourceOver);
                }
                NSFont *font=qb_typeface([NSString stringWithUTF8String:v->family],v->size,v->flags&1);
                NSDictionary *style=@{NSFontAttributeName:font,
                    NSForegroundColorAttributeName:qb_color(v->rgba>>8,(v->rgba&255)/255.),
                    NSObliquenessAttributeName:@((v->flags&2)?0.17:0.),
                    NSUnderlineStyleAttributeName:@((v->flags&4)?1:0),
                    NSStrikethroughStyleAttributeName:@((v->flags&8)?1:0)};
                NSSize sz=[text sizeWithAttributes:style];
                CGFloat sx=sz.width>0 && r.size.width>0 ? MAX(.5,MIN(2.,r.size.width/sz.width)):1.;
                CGContextSaveGState(c);
                CGContextTranslateCTM(c,r.origin.x,NSMidY(r)-sz.height*.5);
                CGContextScaleCTM(c,sx,1.);
                [text drawAtPoint:NSZeroPoint withAttributes:style];
                CGContextRestoreGState(c);
            }
        }
        NSGraphicsContext.currentContext=previous;
        CGContextRelease(c);
        return 1;
    }
}
