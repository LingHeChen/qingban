/* Narrow, owned FFmpeg bridge. All decoder calls belong to one Rust worker. */
#include <libavformat/avformat.h>
#include <libavcodec/avcodec.h>
#include <libavutil/imgutils.h>
#include <libswscale/swscale.h>
#include <libswresample/swresample.h>
#ifdef _WIN32
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <mmsystem.h>
#else
#include <AudioToolbox/AudioToolbox.h>
#include <stdatomic.h>
#endif
#include <stdlib.h>
#include <string.h>
#include <math.h>

#define AUDIO_BUFFERS 8
#define AUDIO_BYTES (48000 * 4)
#ifndef _WIN32
typedef struct { AudioQueueBufferRef buffer; atomic_int busy; } AudioSlot;
#endif
typedef struct {
    AVFormatContext *format;
    AVCodecContext *video, *audio, *receiving;
    AVFrame *frame;
    AVPacket *packet;
    struct SwsContext *scale;
    SwrContext *resample;
    int video_index, audio_index, draining, flushed_video, flushed_audio;
    uint8_t *rgba, *pcm;
    int rgba_bytes, pcm_bytes;
    double start, fallback_video, fallback_audio;
#ifdef _WIN32
    HWAVEOUT queue;
    WAVEHDR *slots[AUDIO_BUFFERS];
    int silent;
#else
    AudioQueueRef queue;
    AudioSlot slots[AUDIO_BUFFERS];
    int queue_started;
#endif
} QBMedia;
typedef struct { int kind, width, height, bytes; double pts; const uint8_t *data; } QBFrame;

#ifdef _WIN32
#include "waveout.h"
#else
static void audio_done(void *opaque, AudioQueueRef queue, AudioQueueBufferRef buffer) {
    (void)queue;
    QBMedia *m = opaque;
    for (int i = 0; i < AUDIO_BUFFERS; i++)
        if (m->slots[i].buffer == buffer) { atomic_store(&m->slots[i].busy, 0); break; }
}
#endif
void qb_media_close(QBMedia *m) {
    if (!m) return;
#ifdef _WIN32
    qb_wave_close(m);
#else
    if (m->queue) { AudioQueueStop(m->queue, true); AudioQueueDispose(m->queue, true); }
#endif
    sws_freeContext(m->scale); swr_free(&m->resample);
    avcodec_free_context(&m->video); avcodec_free_context(&m->audio);
    av_frame_free(&m->frame); av_packet_free(&m->packet);
    avformat_close_input(&m->format); av_free(m->rgba); av_free(m->pcm); free(m);
}
static int decoder(QBMedia *m, enum AVMediaType kind, AVCodecContext **ctx) {
    int index = av_find_best_stream(m->format, kind, -1, -1, NULL, 0);
    if (index == AVERROR_STREAM_NOT_FOUND) return -1;
    if (index < 0) return index;
    AVCodecParameters *p = m->format->streams[index]->codecpar;
    const AVCodec *codec = avcodec_find_decoder(p->codec_id);
    if (!codec) return AVERROR_DECODER_NOT_FOUND;
    *ctx = avcodec_alloc_context3(codec);
    if (!*ctx) return AVERROR(ENOMEM);
    (*ctx)->thread_count = 2;
    (*ctx)->max_pixels = 4096LL * 4096;
    int ret = avcodec_parameters_to_context(*ctx, p);
    if (ret < 0) return ret;
    ret = avcodec_open2(*ctx, codec, NULL);
    return ret < 0 ? ret : index;
}
QBMedia *qb_media_open(const char *path, int (*interrupt)(void *), void *opaque, int *error, double *duration) {
    QBMedia *m = calloc(1, sizeof(*m));
    if (!m) { *error = AVERROR(ENOMEM); return NULL; }
#ifndef _WIN32
    for (int i = 0; i < AUDIO_BUFFERS; i++) atomic_init(&m->slots[i].busy, 0);
#endif
    m->format = avformat_alloc_context();
    if (!m->format) { *error = AVERROR(ENOMEM); qb_media_close(m); return NULL; }
    m->format->interrupt_callback = (AVIOInterruptCB){ interrupt, opaque };
    AVDictionary *options = NULL;
    av_dict_set(&options, "protocol_whitelist", "file", 0);
    av_dict_set(&options, "probesize", "5000000", 0);
    av_dict_set(&options, "analyzeduration", "5000000", 0);
    int ret = avformat_open_input(&m->format, path, NULL, &options);
    av_dict_free(&options);
    if (ret >= 0) ret = avformat_find_stream_info(m->format, NULL);
    if (ret < 0) { *error = ret; qb_media_close(m); return NULL; }
    m->video_index = decoder(m, AVMEDIA_TYPE_VIDEO, &m->video);
    m->audio_index = decoder(m, AVMEDIA_TYPE_AUDIO, &m->audio);
    if (m->video_index < -1 || m->audio_index < -1 || (!m->video && !m->audio)) {
        *error = m->video_index < -1 ? m->video_index : m->audio_index < -1 ? m->audio_index : AVERROR_STREAM_NOT_FOUND;
        qb_media_close(m); return NULL;
    }
    m->frame = av_frame_alloc(); m->packet = av_packet_alloc();
    if (!m->frame || !m->packet) { *error = AVERROR(ENOMEM); qb_media_close(m); return NULL; }
    m->start = m->format->start_time == AV_NOPTS_VALUE ? 0 : m->format->start_time / (double)AV_TIME_BASE;
    *duration = m->format->duration == AV_NOPTS_VALUE ? 0 : m->format->duration / (double)AV_TIME_BASE;
    *error = 0; return m;
}
static int convert(QBMedia *m, QBFrame *out) {
    AVFrame *f = m->frame;
    int video = m->receiving == m->video;
    int index = video ? m->video_index : m->audio_index;
    double *fallback = video ? &m->fallback_video : &m->fallback_audio;
    double pts = f->best_effort_timestamp == AV_NOPTS_VALUE ? *fallback :
        f->best_effort_timestamp * av_q2d(m->format->streams[index]->time_base) - m->start;
    if (!isfinite(pts)) return AVERROR_INVALIDDATA;
    out->pts = fmax(0, pts);
    if (video) {
        if (f->width < 1 || f->height < 1 || f->width > 4096 || f->height > 4096) return AVERROR(EINVAL);
        int size = av_image_get_buffer_size(AV_PIX_FMT_RGBA, f->width, f->height, 1);
        if (size < 0 || size > 64 * 1024 * 1024) return AVERROR(EINVAL);
        if (size > m->rgba_bytes) {
            void *p = av_realloc(m->rgba, size);
            if (!p) return AVERROR(ENOMEM);
            m->rgba = p; m->rgba_bytes = size;
        }
        m->scale = sws_getCachedContext(m->scale, f->width, f->height, f->format,
            f->width, f->height, AV_PIX_FMT_RGBA, SWS_BILINEAR, NULL, NULL, NULL);
        if (!m->scale) return AVERROR(ENOMEM);
        uint8_t *dst[4] = {m->rgba, NULL, NULL, NULL}; int stride[4] = {f->width * 4, 0, 0, 0};
        if (sws_scale(m->scale, (const uint8_t *const *)f->data, f->linesize, 0, f->height, dst, stride) != f->height)
            return AVERROR_INVALIDDATA;
        *out = (QBFrame){1, f->width, f->height, size, out->pts, m->rgba};
        AVRational rate = av_guess_frame_rate(m->format, m->format->streams[index], f);
        *fallback = out->pts + (rate.num > 0 && rate.den > 0 ? av_q2d(av_inv_q(rate)) : 1.0 / 30);
    } else {
        if (f->sample_rate < 1 || f->nb_samples < 0 || f->nb_samples > 192000) return AVERROR_INVALIDDATA;
        if (!m->resample) {
            AVChannelLayout stereo = AV_CHANNEL_LAYOUT_STEREO;
            int ret = swr_alloc_set_opts2(&m->resample, &stereo, AV_SAMPLE_FMT_S16, 48000,
                &f->ch_layout, f->format, f->sample_rate, 0, NULL);
            if (ret < 0) return ret;
            if ((ret = swr_init(m->resample)) < 0) return ret;
        }
        int samples = swr_get_out_samples(m->resample, f->nb_samples);
        if (samples < 0 || samples > 48000) return AVERROR(EINVAL);
        int size = samples * 4;
        if (size > m->pcm_bytes) {
            void *p = av_realloc(m->pcm, size);
            if (!p) return AVERROR(ENOMEM);
            m->pcm = p; m->pcm_bytes = size;
        }
        int ret = swr_convert(m->resample, &m->pcm, samples, (const uint8_t **)f->extended_data, f->nb_samples);
        if (ret < 0) return ret;
        *out = (QBFrame){2, 0, 0, ret * 4, out->pts, m->pcm};
        *fallback = out->pts + f->nb_samples / (double)f->sample_rate;
    }
    return 1;
}
/* 1: frame; 0: EOF; negative: FFmpeg error. Returned data is borrowed until next call. */
int qb_media_next(QBMedia *m, QBFrame *out) {
    for (;;) {
        if (m->receiving) {
            int ret = avcodec_receive_frame(m->receiving, m->frame);
            if (ret >= 0) { ret = convert(m, out); av_frame_unref(m->frame); return ret; }
            if (ret != AVERROR(EAGAIN) && ret != AVERROR_EOF) return ret;
            m->receiving = NULL;
        }
        if (m->draining) {
            if (m->video && !m->flushed_video) { m->flushed_video = 1; m->receiving = m->video; }
            else if (m->audio && !m->flushed_audio) { m->flushed_audio = 1; m->receiving = m->audio; }
            else return 0;
            int ret = avcodec_send_packet(m->receiving, NULL);
            if (ret < 0 && ret != AVERROR_EOF) return ret;
            continue;
        }
        int ret = av_read_frame(m->format, m->packet);
        if (ret == AVERROR_EOF) { m->draining = 1; continue; }
        if (ret < 0) return ret;
        AVCodecContext *ctx = m->packet->stream_index == m->video_index ? m->video :
            m->packet->stream_index == m->audio_index ? m->audio : NULL;
        if (ctx) ret = avcodec_send_packet(ctx, m->packet);
        av_packet_unref(m->packet);
        if (ctx && ret < 0) return ret;
        m->receiving = ctx;
    }
}
#ifndef _WIN32
int qb_media_audio(QBMedia *m, const uint8_t *data, int bytes, float volume) {
    if (bytes <= 0) return 1;
    if (bytes > AUDIO_BYTES) return AVERROR(EINVAL);
    if (!m->queue) {
        AudioStreamBasicDescription fmt = {0};
        fmt.mSampleRate = 48000; fmt.mFormatID = kAudioFormatLinearPCM;
        fmt.mFormatFlags = kLinearPCMFormatFlagIsSignedInteger | kLinearPCMFormatFlagIsPacked;
        fmt.mBytesPerPacket = 4; fmt.mFramesPerPacket = 1; fmt.mBytesPerFrame = 4;
        fmt.mChannelsPerFrame = 2; fmt.mBitsPerChannel = 16;
        if (AudioQueueNewOutput(&fmt, audio_done, m, NULL, NULL, 0, &m->queue) != noErr) return AVERROR_EXTERNAL;
        for (int i = 0; i < AUDIO_BUFFERS; i++)
            if (AudioQueueAllocateBuffer(m->queue, AUDIO_BYTES, &m->slots[i].buffer) != noErr) return AVERROR_EXTERNAL;
    }
    AudioQueueSetParameter(m->queue, kAudioQueueParam_Volume, volume);
    for (int i = 0; i < AUDIO_BUFFERS; i++) {
        if (!atomic_load(&m->slots[i].busy)) {
            AudioQueueBufferRef b = m->slots[i].buffer;
            memcpy(b->mAudioData, data, bytes); b->mAudioDataByteSize = bytes;
            atomic_store(&m->slots[i].busy, 1);
            if (AudioQueueEnqueueBuffer(m->queue, b, 0, NULL) != noErr) { atomic_store(&m->slots[i].busy, 0); return AVERROR_EXTERNAL; }
            if (!m->queue_started) {
                if (AudioQueueStart(m->queue, NULL) != noErr) return AVERROR_EXTERNAL;
                m->queue_started = 1;
            }
            return 1;
        }
    }
    return 0;
}
void qb_media_pause(QBMedia *m, int pause) {
    if (m->queue) { if (pause) AudioQueuePause(m->queue); else AudioQueueStart(m->queue, NULL); }
}
void qb_media_volume(QBMedia *m, float volume) {
    if (m->queue) AudioQueueSetParameter(m->queue, kAudioQueueParam_Volume, volume);
}
#endif
int qb_media_seek(QBMedia *m, double seconds) {
    int ret = av_seek_frame(m->format, -1, (int64_t)((seconds + m->start) * AV_TIME_BASE), AVSEEK_FLAG_BACKWARD);
    if (ret < 0) return ret;
    if (m->video) avcodec_flush_buffers(m->video);
    if (m->audio) avcodec_flush_buffers(m->audio);
    swr_free(&m->resample); m->receiving = NULL; m->draining = m->flushed_video = m->flushed_audio = 0;
    m->fallback_audio = m->fallback_video = seconds;
#ifdef _WIN32
    qb_wave_close(m);
    m->silent = 0;
#else
    if (m->queue) {
        AudioQueueStop(m->queue, true); AudioQueueReset(m->queue); m->queue_started = 0;
        for (int i = 0; i < AUDIO_BUFFERS; i++) atomic_store(&m->slots[i].busy, 0);
    }
#endif
    return 0;
}
void qb_media_error(int code, char *buffer, size_t len) { av_strerror(code, buffer, len); }
