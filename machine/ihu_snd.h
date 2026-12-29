/*
 * Sound out of the unit: the three wave outputs that play through the
 * R-Car's Audio-DMAC0, channels 0 to 2 (notes/sound-chip.md has the chain
 * as the drivers use it, read from wavedevCA1.dll, wavedevRG1.dll and
 * wavedevRG2.dll):
 *
 *   channel 0  "Compress Audio Output"  music, what our apps play   SPI 320
 *   channel 1  "RG Output"                                           SPI 321
 *   channel 2  "RG Output2"                                          SPI 322
 *
 * A driver keeps its samples in two pages of fixed memory and lets the
 * DMA channel run round two descriptors (source, destination, count), one a
 * page. At the end of each page the channel sets "descriptor stage end"
 * (DMACHCR bit 19) and, with bit 18, raises its interrupt; the kernel's
 * routine clears the bit, and the driver's thread reads which page comes
 * next (DMACHCRB bits 23..16) and fills that one again.
 *
 * The model is that channel and nothing else of the chain: a timer for one
 * page at the rate the converter is told (SRCn_IFSVR), the page's samples
 * out of the unit's memory to the PC's sound (-audiodev ID, and IHU_SND=ID)
 * and, for tests, to a file (IHU_SND_DUMP=PREFIX: PREFIX-chN.s16, 16 bits,
 * stereo, at the stream's rate). Converters, SSI and clocks stay in the
 * plain store: the drivers read no status of theirs.
 *
 * A sample is a 32-bit word with its 16 (channel 0) or 24 bits at the top;
 * the top 16 are taken. Not here: the fourth output and the microphone
 * (wavedevHF.dll: channels 3 and 5 to 8, which also reads SSI status).
 * Guesses: that the interrupt comes at the end of a page and not earlier,
 * and that a page takes its frames' time at the input rate.
 */
#include "qemu/audio.h"

#define SND_BASE    0xec708000u         /* channel n at + n * 0x80 */
#define SND_NCH     3
#define SND_SPI     320
#define SND_CHCR    0x0c
#define SND_CHCRB   0x1c
#define SND_DPBASE  0x50
#define SND_DE      (1u << 0)           /* the channel runs */
#define SND_TE      (1u << 1)
#define SND_DSIE    (1u << 18)
#define SND_DSE     (1u << 19)
#define SND_QUEUE   (48000 * 4 / 4)     /* a quarter second waits for the PC at most */

static const hwaddr snd_ifsvr[SND_NCH] = { 0xec500260, 0xec500360, 0xec5003a0 };

static struct {
    AudioBackend *be;
    const char *dump;
    bool log;
    struct SndCh {
        uint32_t chcr, chcrb, dptr;     /* dptr: the descriptor that is loaded next */
        uint32_t cur;                   /* the one that is being sent */
        int64_t due;                    /* when its page is over (virtual ns) */
        QEMUTimer *t;
        SWVoiceOut *voice;
        uint32_t rate;                  /* of the open voice */
        FILE *f;
        uint8_t q[SND_QUEUE];
        size_t qn;
        uint64_t pages;
    } ch[SND_NCH];
} snd;

static uint32_t snd_stored(hwaddr a)
{
    return GPOINTER_TO_UINT(g_hash_table_lookup(ihu.regs, GUINT_TO_POINTER((guint)a)));
}

static void snd_irq(int n)
{
    struct SndCh *c = &snd.ch[n];

    qemu_set_irq(ihu.spi[SND_SPI + n], (c->chcr & (SND_DSE | SND_DSIE)) == (SND_DSE | SND_DSIE));
}

static uint32_t snd_rate(int n)
{
    uint64_t v = snd_stored(snd_ifsvr[n]);
    uint32_t rate = (v * 48000 + (1u << 21)) >> 22;

    return rate >= 4000 && rate <= 192000 ? rate : 48000;
}

/* what waits goes to the PC's sound, as much as it takes now */
static void snd_flush(struct SndCh *c)
{
    while (c->voice && c->qn) {
        size_t n = audio_be_write(snd.be, c->voice, c->q, c->qn);

        if (!n) {
            break;
        }
        memmove(c->q, c->q + n, c->qn - n);
        c->qn -= n;
    }
}

static void snd_wants(void *opaque, int avail)
{
    snd_flush(opaque);
}

static void snd_voice(int n, uint32_t rate)
{
    struct SndCh *c = &snd.ch[n];
    struct audsettings as = { rate, 2, AUDIO_FORMAT_S16, 0 };
    static const char *const name[SND_NCH] = { "ihu-music", "ihu-rg", "ihu-rg2" };

    if (!snd.be || (c->voice && c->rate == rate)) {
        return;
    }
    c->voice = audio_be_open_out(snd.be, c->voice, name[n], c, snd_wants, &as);
    c->rate = rate;
    c->qn = 0;
}

/* one page is over: its samples out, the interrupt, the next page */
static void snd_page(void *opaque)
{
    int n = (intptr_t)opaque;
    struct SndCh *c = &snd.ch[n];
    hwaddr d = (snd_stored(SND_BASE + n * 0x80 + SND_DPBASE) & ~0xfu) + (c->cur & 0xf) * 16;
    uint32_t src = snd_stored(d), count = MIN(snd_stored(d + 8), 0x4000u);
    uint32_t stages = ((c->chcrb >> 24) & 0xff) + 1, rate = snd_rate(n), frames = count / 2, i;
    static uint32_t in[0x4000];
    static int16_t out[0x4000];

    if (!(c->chcr & SND_DE)) {
        return;
    }
    if (frames) {
        physical_memory_read(src, in, count * 4);
        for (i = 0; i < frames * 2; i++) {
            out[i] = (int16_t)(le32_to_cpu(in[i]) >> 16);
        }
        if (c->f) {
            fwrite(out, 4, frames, c->f);
            fflush(c->f);
        }
        snd_voice(n, rate);
        if (c->voice) {
            size_t bytes = frames * 4;

            if (c->qn + bytes > sizeof(c->q)) {         /* the PC is behind: the oldest goes */
                size_t drop = MIN(c->qn, c->qn + bytes - sizeof(c->q));

                memmove(c->q, c->q + drop, c->qn - drop);
                c->qn -= drop;
            }
            if (bytes <= sizeof(c->q)) {
                memcpy(c->q + c->qn, out, bytes);
                c->qn += bytes;
            }
            snd_flush(c);
        }
    } else {
        frames = 512;                   /* no descriptor yet: wait a page's time and look again */
    }
    c->pages++;
    c->cur = c->dptr;
    c->dptr = (c->dptr + 1) % stages;
    c->chcr |= SND_DSE;
    snd_irq(n);
    c->due += (int64_t)frames * NANOSECONDS_PER_SECOND / rate;
    /* never in the past by more than a page: a unit that stood still does not get a burst */
    c->due = MAX(c->due, qemu_clock_get_ns(QEMU_CLOCK_VIRTUAL));
    timer_mod(c->t, c->due);
}

static void snd_start(int n)
{
    struct SndCh *c = &snd.ch[n];
    hwaddr d = (snd_stored(SND_BASE + n * 0x80 + SND_DPBASE) & ~0xfu) + (c->cur & 0xf) * 16;
    uint32_t frames = MIN(snd_stored(d + 8), 0x4000u) / 2, rate = snd_rate(n);

    if (snd.log) {
        qemu_log("snd ch%d start: %u Hz, page %u of %u frames at %08x\n", n, rate, c->cur, frames, snd_stored(d));
    }
    if (snd.dump && !c->f) {
        g_autofree char *name = g_strdup_printf("%s-ch%d.s16", snd.dump, n);

        c->f = fopen(name, "ab");
    }
    snd_voice(n, rate);
    if (c->voice) {
        audio_be_set_active_out(snd.be, c->voice, true);
    }
    c->due = qemu_clock_get_ns(QEMU_CLOCK_VIRTUAL) + (int64_t)(frames ? frames : 512) * NANOSECONDS_PER_SECOND / rate;
    timer_mod(c->t, c->due);
}

static void snd_stop(int n)
{
    struct SndCh *c = &snd.ch[n];

    timer_del(c->t);
    if (c->voice) {
        audio_be_set_active_out(snd.be, c->voice, false);
    }
    c->qn = 0;
    if (snd.log) {
        qemu_log("snd ch%d stop after %" PRIu64 " pages\n", n, c->pages);
    }
    c->pages = 0;
}

static int snd_ch(hwaddr a, uint32_t *off)
{
    if (a < SND_BASE || a >= SND_BASE + SND_NCH * 0x80 || !snd.ch[0].t) {
        return -1;
    }
    *off = (a - SND_BASE) % 0x80;
    return (a - SND_BASE) / 0x80;
}

static bool snd_read(hwaddr a, uint64_t *r)
{
    uint32_t off;
    int n = snd_ch(a, &off);

    if (n < 0 || (off != SND_CHCR && off != SND_CHCRB)) {
        return false;
    }
    *r = off == SND_CHCR ? snd.ch[n].chcr : (snd.ch[n].chcrb & ~0xff0000u) | (snd.ch[n].dptr & 0xff) << 16;
    return true;
}

static bool snd_write(hwaddr a, uint64_t v)
{
    uint32_t off;
    int n = snd_ch(a, &off);
    struct SndCh *c = &snd.ch[n];

    if (n < 0 || (off != SND_CHCR && off != SND_CHCRB)) {
        return false;
    }
    if (off == SND_CHCRB) {
        c->chcrb = v & ~0x8000u;                /* bit 15 does its work and reads 0 */
        if (v & 0x8000) {
            c->dptr = 0;
        }
        return true;
    }
    /* DMACHCR: the two flags are set by the channel only; a write of 0 clears them */
    {
        uint32_t old = c->chcr, flags = SND_DSE | SND_TE;

        c->chcr = (v & ~flags) | (old & v & flags);
        snd_irq(n);
        if (!(old & SND_DE) && (c->chcr & SND_DE)) {
            uint32_t stages = ((c->chcrb >> 24) & 0xff) + 1;

            c->cur = c->dptr % stages;          /* the descriptor the pointer names is sent first */
            c->dptr = (c->cur + 1) % stages;
            snd_start(n);
        } else if ((old & SND_DE) && !(c->chcr & SND_DE)) {
            snd_stop(n);
        }
    }
    return true;
}

static void snd_reset(void)
{
    int n;

    for (n = 0; n < SND_NCH && snd.ch[0].t; n++) {
        struct SndCh *c = &snd.ch[n];

        if (c->chcr & SND_DE) {
            snd_stop(n);
        }
        c->chcr = c->chcrb = c->dptr = c->cur = 0;
        snd_irq(n);
    }
}

static void snd_init(void)
{
    const char *id = getenv("IHU_SND");
    intptr_t n;

    if (id && !strcmp(id, "off")) {
        return;                         /* as before: the registers only stored, nothing played */
    }
    snd.dump = getenv("IHU_SND_DUMP");
    snd.log = getenv("IHU_SNDLOG") != NULL;
    if (id && *id) {
        Error *e = NULL;

        snd.be = audio_be_by_name(id, &e);
        if (!snd.be) {
            warn_report("ihu-snd: no -audiodev with id %s: the unit plays, nothing is heard", id);
            error_free(e);
        }
    }
    for (n = 0; n < SND_NCH; n++) {
        snd.ch[n].t = timer_new_ns(QEMU_CLOCK_VIRTUAL, snd_page, (void *)n);
    }
}
