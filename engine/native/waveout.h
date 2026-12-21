/* Worker-thread-only PCM output. No callback can outlive the player.
   Each queued header and its samples stay allocated until the driver releases it. */
static void qb_wave_close(QBMedia *m) {
    if (!m->queue) return;
    waveOutReset(m->queue);
    for (int i = 0; i < AUDIO_BUFFERS; ++i) {
        WAVEHDR *h = m->slots[i];
        if (!h) continue;
        /* Never free a buffer that a failed audio driver still owns. */
        if (!(h->dwFlags & WHDR_PREPARED) ||
            waveOutUnprepareHeader(m->queue, h, sizeof(*h)) == MMSYSERR_NOERROR)
            free(h);
        m->slots[i] = NULL;
    }
    waveOutClose(m->queue);
    m->queue = NULL;
}

int qb_media_audio(QBMedia *m, const uint8_t *data, int bytes, float volume) {
    if (bytes <= 0) return 1;
    if (!data || bytes > AUDIO_BYTES || bytes % 4) return AVERROR(EINVAL);
    if (m->silent) return 1;
    if (!m->queue) {
        WAVEFORMATEX fmt = {WAVE_FORMAT_PCM, 2, 48000, 48000 * 4, 4, 16, 0};
        if (waveOutOpen(&m->queue, WAVE_MAPPER, &fmt, 0, 0, CALLBACK_NULL) != MMSYSERR_NOERROR) {
            m->queue = NULL;
            if (!m->video) return AVERROR_EXTERNAL;
            /* The video clock remains useful on machines with no playback device. */
            m->silent = 1;
            return 1;
        }
    }
    for (int i = 0; i < AUDIO_BUFFERS; ++i) {
        WAVEHDR *h = m->slots[i];
        if (!h) {
            h = calloc(1, sizeof(*h) + AUDIO_BYTES);
            if (!h) return AVERROR(ENOMEM);
            m->slots[i] = h;
        }
        if (h->dwFlags & WHDR_PREPARED) {
            MMRESULT result = waveOutUnprepareHeader(m->queue, h, sizeof(*h));
            if (result == WAVERR_STILLPLAYING) continue;
            if (result != MMSYSERR_NOERROR) return AVERROR_EXTERNAL;
        }
        memset(h, 0, sizeof(*h));
        h->lpData = (LPSTR)(h + 1);
        h->dwBufferLength = (DWORD)bytes;
        const int16_t *src = (const int16_t *)data;
        int16_t *dst = (int16_t *)h->lpData;
        float gain = fminf(1.0f, fmaxf(0.0f, volume));
        for (int j = 0; j < bytes / 2; ++j) dst[j] = (int16_t)(src[j] * gain);
        if (waveOutPrepareHeader(m->queue, h, sizeof(*h)) != MMSYSERR_NOERROR ||
            waveOutWrite(m->queue, h, sizeof(*h)) != MMSYSERR_NOERROR)
            return AVERROR_EXTERNAL;
        return 1;
    }
    return 0;
}

void qb_media_pause(QBMedia *m, int pause) {
    if (!m->queue) return;
    if (pause) waveOutPause(m->queue);
    else waveOutRestart(m->queue);
}

void qb_media_volume(QBMedia *m, float volume) {
    /* Apply gain when copying each packet, never change endpoint volume. */
    (void)m;
    (void)volume;
}
