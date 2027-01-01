/*
 * ihu_fdp.h : the chip's three picture converters (FDP1, at fe940000, fe944000, fe948000), as far as the unit's
 * video path uses one: a picture without interlace is copied from one place in memory to another, each with its
 * own row length. The unit's decoder component hands every decoded picture through this (notes/video-decoder.md).
 *
 * The registers are the ones Linux's driver names (drivers/media/platform/renesas/rcar_fdp1.c):
 *
 *   +0x00 CTL_CMD  bit 0 start          +0x04 CTL_SGCMD  bit 0: take the set-up and go
 *   +0x38 CTL_IRQENB, +0x3c CTL_IRQSTA  bit 0 the frame is done; a write keeps the bits it has set
 *   +0x60 RPF_SIZE width << 16 | height +0x64 RPF_FORMAT, +0x68 RPF_PSTRIDE luma << 16 | chroma
 *   +0x78 RPF1_ADDR_Y, +0x7c RPF1_ADDR_C0   the picture to read
 *   +0xc0 WPF_FORMAT, +0xc8 WPF_PSTRIDE, +0xcc WPF_ADDR_Y, +0xd0 WPF_ADDR_C0   where to write it
 *
 * Only what was seen is done: both formats 0x42 (two planes, the second with both colours interleaved, half the
 * rows). Anything else is left undone and said once; the unit then runs into its own time-out, as without this.
 * No scaling, no de-interlacing, no other format.
 */
#define FDP_BASE    0xfe940000u
#define FDP_IRQ     262             /* the first one's line; the others follow */

static struct {
    uint32_t r[3][0x100 / 4];
    bool said;
    uint64_t done;
} fdp;

static bool fdp_mine(hwaddr a)
{
    return a >= FDP_BASE && a < FDP_BASE + 0xc000 && (a & 0x3fff) < 0x100;
}

static void fdp_irq(int n)
{
    qemu_set_irq(ihu.spi[FDP_IRQ + n], (fdp.r[n][0x3c / 4] & fdp.r[n][0x38 / 4]) != 0);
}

static void fdp_plane(hwaddr from, uint32_t from_row, hwaddr to, uint32_t to_row, uint32_t w, uint32_t rows)
{
    uint8_t *b = g_malloc(w);

    for (uint32_t y = 0; y < rows; y++) {
        address_space_read(&address_space_memory, from + (hwaddr)y * from_row, MEMTXATTRS_UNSPECIFIED, b, w);
        address_space_write(&address_space_memory, to + (hwaddr)y * to_row, MEMTXATTRS_UNSPECIFIED, b, w);
    }
    g_free(b);
}

static void fdp_go(int n)
{
    uint32_t *r = fdp.r[n], w = r[0x60 / 4] >> 16, h = r[0x60 / 4] & 0xffff;

    if ((r[0x64 / 4] & 0x7f) != 0x42 || (r[0xc0 / 4] & 0x7f) != 0x42 || !w || !h || w > 4096 || h > 4096 ||
        (r[0x68 / 4] >> 16) < w || (r[0xc8 / 4] >> 16) < w) {
        if (!fdp.said) {
            fdp.said = true;
            warn_report("ihu-fdp: a conversion that is not modelled: formats %08x to %08x, size %08x",
                        r[0x64 / 4], r[0xc0 / 4], r[0x60 / 4]);
        }
        return;
    }
    fdp_plane(r[0x78 / 4], r[0x68 / 4] >> 16, r[0xcc / 4], r[0xc8 / 4] >> 16, w, h);
    fdp_plane(r[0x7c / 4], r[0x68 / 4] & 0xffff, r[0xd0 / 4], r[0xc8 / 4] & 0xffff, w, h / 2);
    if (!fdp.done++) {
        info_report("ihu-fdp: the first picture, %ux%u, from %08x to %08x", w, h, r[0x78 / 4], r[0xcc / 4]);
    }
    r[0x3c / 4] |= 1;
    fdp_irq(n);
}

/* true: *r is the answer */
static bool fdp_read(hwaddr a, uint64_t *v)
{
    if (!fdp_mine(a)) {
        return false;
    }
    *v = fdp.r[(a - FDP_BASE) >> 14][(a & 0xfc) / 4];
    return true;
}

static bool fdp_write(hwaddr a, uint64_t v)
{
    int n = (a - FDP_BASE) >> 14;

    if (!fdp_mine(a)) {
        return false;
    }
    a &= 0xfc;
    if (a == 0x3c) {
        fdp.r[n][a / 4] &= v;
        fdp_irq(n);
        return true;
    }
    fdp.r[n][a / 4] = v;
    if (a == 0x38) {
        fdp_irq(n);
    }
    if (a == 0x04 && (v & 1) && (fdp.r[n][0] & 1)) {
        fdp_go(n);
    }
    return true;
}
