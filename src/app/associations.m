#import <AppKit/AppKit.h>
#import <Security/Security.h>
#import <UniformTypeIdentifiers/UniformTypeIdentifiers.h>

// A mounted DMG, test bundle or executable built with cargo can share our
// bundle ID. Only offer a signed copy installed in an Applications folder.
static BOOL qb_distributed_app(NSURL *url) {
    if (![[NSBundle bundleWithURL:url].bundleIdentifier isEqualToString:@"local.qingban.gpui"]) return NO;
    SecStaticCodeRef code = NULL;
    SecRequirementRef requirement = NULL;
    BOOL valid = SecStaticCodeCreateWithPath((__bridge CFURLRef)url,
        kSecCSDefaultFlags, &code) == errSecSuccess &&
        SecRequirementCreateWithString(
            CFSTR("identifier \"local.qingban.gpui\" and anchor apple generic "
                  "and certificate leaf[field.1.2.840.113635.100.6.1.13] exists "
                  "and certificate leaf[subject.OU] = \"GB42NVZ3UA\""),
            kSecCSDefaultFlags, &requirement) == errSecSuccess &&
        SecStaticCodeCheckValidity(code, kSecCSDefaultFlags, requirement) == errSecSuccess;
    if (requirement) CFRelease(requirement);
    if (code) CFRelease(code);
    return valid;
}

int qb_installed_app(char *out, size_t length) {
    @autoreleasepool {
        NSFileManager *files = NSFileManager.defaultManager;
        NSArray<NSURL *> *roots = [files URLsForDirectory:NSApplicationDirectory
            inDomains:NSLocalDomainMask | NSUserDomainMask];
        NSURL *running = NSBundle.mainBundle.bundleURL;
        NSMutableOrderedSet<NSURL *> *candidates = [NSMutableOrderedSet orderedSetWithObject:running];
        for (NSURL *root in roots)
            [candidates addObject:[root URLByAppendingPathComponent:@"轻办.app" isDirectory:YES]];
        for (NSURL *url in candidates) {
            NSURL *resolved = url.URLByResolvingSymlinksInPath;
            for (NSURL *root in roots) {
                if ([resolved.URLByDeletingLastPathComponent.path
                        isEqualToString:root.URLByResolvingSymlinksInPath.path] &&
                    qb_distributed_app(resolved)) {
                    return [resolved.path getCString:out maxLength:length encoding:NSUTF8StringEncoding];
                }
            }
        }
        return 0;
    }
}

// Return the default app's display name and compare the actual bundle paths.
// Comparing bundle IDs alone would count stale copies as valid associations.
int qb_default_handler(const char *identifier, const char *installed, char *out, size_t length) {
    @autoreleasepool {
        if (@available(macOS 12, *)) {
            UTType *type = [UTType typeWithIdentifier:@(identifier)];
            if (!type) return 0;
            NSURL *handler = [NSWorkspace.sharedWorkspace URLForApplicationToOpenContentType:type];
            if (!handler) return 0;
            BOOL matched = [handler.URLByResolvingSymlinksInPath.path isEqualToString:@(installed)];
            NSString *name = [NSFileManager.defaultManager displayNameAtPath:handler.path];
            if ([name.pathExtension.lowercaseString isEqualToString:@"app"])
                name = name.stringByDeletingPathExtension;
            if (!matched && [[NSBundle bundleWithURL:handler].bundleIdentifier
                    isEqualToString:@"local.qingban.gpui"])
                name = @"轻办（其他副本）";
            if (![name getCString:out maxLength:length encoding:NSUTF8StringEncoding]) out[0] = 0;
            return matched;
        }
        return 0;
    }
}

// Invoked on a settings worker. macOS can display a consent sheet, so issue
// requests one at a time. The completion block owns its data even on timeout.
int qb_set_default_handler(const char *identifier, const char *installed) {
    @autoreleasepool {
        if (@available(macOS 12, *)) {
            if (NSThread.isMainThread || !installed[0]) return -1;
            NSURL *url = [NSURL fileURLWithPath:@(installed) isDirectory:YES];
            UTType *type = [UTType typeWithIdentifier:@(identifier)];
            // The previous consent sheet may have stayed open while the app
            // was moved or replaced. Never follow a different target.
            if (!type || type.dynamic || ![url.URLByResolvingSymlinksInPath.path
                    isEqualToString:@(installed)] || !qb_distributed_app(url)) return -1;
            dispatch_semaphore_t done = dispatch_semaphore_create(0);
            __block int result = 0;
            dispatch_async(dispatch_get_main_queue(), ^{
                [NSWorkspace.sharedWorkspace setDefaultApplicationAtURL:url
                    toOpenContentType:type completionHandler:^(NSError *error) {
                        if (error) result = error.code == NSUserCancelledError ||
                            error.code == -128 ? 1 : -1;
                        dispatch_semaphore_signal(done);
                    }];
            });
            if (dispatch_semaphore_wait(done, dispatch_time(DISPATCH_TIME_NOW, 120 * NSEC_PER_SEC)))
                return 2;
            return result;
        }
        return -1;
    }
}
