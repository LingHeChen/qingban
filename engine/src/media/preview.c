// Use the same decoder, file and in-memory frame buffers as normal playback.
// This file is the only translation unit for the original bridge.
#include "media.c"

// End of the last decoded frame, using the same frame rate as the bridge.
// A negative value distinguishes an audio-only stream from the first frame.
double qb_media_video_end(const QBMedia *m) {
    return m->video ? m->fallback_video : -1.0;
}

// Decode a single still without opening an audio queue or changing sound state.
// The RGBA pointer remains decoder-owned until the next video frame or close.
int qb_media_still(QBMedia *m, double at, QBFrame *out) {
    if (!m->video) return 0;
    int ret = qb_media_seek(m, at);
    if (ret < 0) return ret;
    int found = 0;
    for (;;) {
        if (m->format->interrupt_callback.callback(m->format->interrupt_callback.opaque))
            return AVERROR_EXIT;
        QBFrame frame = {0};
        ret = qb_media_next(m, &frame);
        if (ret < 0) return ret;
        if (ret == 0) break;
        if (frame.kind != 1) continue;
        *out = frame;
        found = 1;
        // The presentation interval of this frame covers the requested time.
        // At EOF the last video frame is valid even if audio continues.
        if (m->fallback_video > at + 1e-6) break;
    }
    return found;
}
