/*
 * ihu_vcp.h : the chip's video decoder, as far as its driver's first question.
 *
 * The unit's decoder driver (its device VCP1:) is told six register blocks: two decoder blocks of two parts each
 * (fe900000 + fe900200, fe910000 + fe910200), and fe908000, fe918000; and fe960000. At its start it reads the first
 * register of each part and wants 0x55f4 in the low half, else it takes the hardware for absent and does not load.
 * That answer is all there is here: NO picture is decoded. It exists to see what the driver asks next
 * (notes/video-decoder.md). Everything else in these blocks reads back what was written, as any register without a
 * model. On a normal start nobody loads that driver, so this changes nothing there.
 *
 * IHU_VCPLOG=N: the first N accesses to these blocks go to io.txt, each one (the common log keeps two per address).
 */
static struct {
    int log, said;
    uint32_t version;       /* IHU_VCPVER: a trial answer for the version register; the real one is not known */
} vcp;

static bool vcp_mine(hwaddr a)
{
    return (a >= 0xfe900000 && a < 0xfe920000) || (a >= 0xfe960000 && a < 0xfe961000) ||
           (a >= 0xfe940000 && a < 0xfe94c000);      /* and the three converters behind it, for the log */
}

static void vcp_log(hwaddr a, const char *what, uint64_t v)
{
    if (vcp.said < vcp.log) {
        vcp.said++;
        info_report("ihu-vcp: %s %08x %08x", what, (unsigned)a, (unsigned)v);
    }
}

/*
 * The decoder as the stand-in for uvcs_dec.dll uses it (standin/uvcs_dec, notes/video-decoder.md). That library
 * cannot reach a register; it hands the unit's own driver a request for the first part, and the driver writes the
 * request's words to fixed registers and the start last. Its words, when +0x0c holds VCP_MAGIC:
 *
 *   +0x10  what: 1 = find this memory, 2 = decode
 *   +0x60  where the stream lies (an address as the unit's hardware has it), +0x64 its bytes
 *   +0x84  the picture's luma, +0x88 its chroma (physical), +0x68 the bytes of a row there
 *   for "find": +0x60 an address as the hardware has it; there lie the words of +0x84 and +0x88 and then
 *                both of them inverted
 *   +0x08  bit 0: start
 *
 * and the answer, which the driver reads after the interrupt: +0x14 bit 0 (done), +0xc4 width, +0xd0 height,
 * +0xd8 what came of it (1 a picture, 0 none, 2 the PC's side is not there, 3 the memory was not found),
 * +0xb0 VCP_MAGIC. The pictures are decoded by the tool (tool/src/vdec.rs), at the port IHU_VDEC names.
 *
 * The addresses the unit's memory manager gives out for the hardware are not the processor's, and how they map is
 * the unit's choice, so the stand-in library has its buffer found once, by what it wrote there.
 */
#define VCP_MAGIC   0x49485556u
#define VCP_IRQ     258             /* the first part's line, which the driver enables when it loads */

static struct {
    uint32_t r[0x80];               /* the first part's registers, by word */
    int64_t shift;                  /* processor's address minus hardware's, once found */
    bool found;
    int sock;                       /* to the tool; 0: not tried, -1: not there */
    uint64_t asked, given;
    int64_t us, us_max;             /* the machine's wait for the PC's decoder, all requests and the longest */
} vdec;

static bool vdec_all(bool out, void *p, size_t n)
{
    uint8_t *b = p;

    while (n) {
        ssize_t k = out ? send(vdec.sock, (void *)b, n, 0) : recv(vdec.sock, (void *)b, n, 0);
        if (k <= 0) {
            return false;
        }
        b += k;
        n -= k;
    }
    return true;
}

static bool vdec_link(void)
{
    const char *port = getenv("IHU_VDEC");
    struct sockaddr_in to = { .sin_family = AF_INET };

    if (vdec.sock) {
        return vdec.sock > 0;
    }
    vdec.sock = -1;
    if (!port) {
        return false;
    }
    to.sin_port = htons(atoi(port));
    to.sin_addr.s_addr = htonl(INADDR_LOOPBACK);
    int s = socket(AF_INET, SOCK_STREAM, 0);
    if (s < 0 || connect(s, (struct sockaddr *)&to, sizeof to) < 0) {
        warn_report("ihu-vcp: the tool's video decoder is not at port %s", port);
        return false;
    }
    vdec.sock = s;
    return true;
}

/* where the hardware's address lies for the processor; false: nowhere known */
static bool vdec_at(uint32_t hw, hwaddr *pa)
{
    if (!vdec.found) {
        return false;
    }
    *pa = (hwaddr)((int64_t)hw + vdec.shift);
    return true;
}

static uint32_t vdec_find(void)
{
    uint32_t want[4] = { cpu_to_le32(vdec.r[0x84 / 4]), cpu_to_le32(vdec.r[0x88 / 4]),
                         cpu_to_le32(~vdec.r[0x84 / 4]), cpu_to_le32(~vdec.r[0x88 / 4]) };
    const size_t step = 16 * MiB;
    uint8_t *m = g_malloc(step);

    for (hwaddr at = RAM_BASE; at < RAM_BASE + current_machine->ram_size; at += step) {
        address_space_read(&address_space_memory, at, MEMTXATTRS_UNSPECIFIED, m, step);
        for (size_t o = 0; o < step; o += 0x100) {
            if (!memcmp(m + o, want, 16)) {
                vdec.shift = (int64_t)(at + o) - (int64_t)vdec.r[0x60 / 4];
                vdec.found = true;
                info_report("ihu-vcp: the decoder's memory: hardware %08x is %08x", vdec.r[0x60 / 4], (unsigned)(at + o));
                g_free(m);
                return 1;
            }
        }
    }
    g_free(m);
    return 3;
}

static uint32_t vdec_decode(void)
{
    uint32_t n = vdec.r[0x64 / 4], row = vdec.r[0x68 / 4], head[2], w, h;
    hwaddr in;
    uint8_t *b;
    int64_t t0 = g_get_monotonic_time(), t;

    vdec.r[0xc4 / 4] = vdec.r[0xd0 / 4] = 0;
    if (!vdec_at(vdec.r[0x60 / 4], &in) || n > 16 * MiB) {
        return 3;
    }
    if (!vdec_link()) {
        return 2;
    }
    b = g_malloc(n + 4);
    stl_le_p(b, n);
    address_space_read(&address_space_memory, in, MEMTXATTRS_UNSPECIFIED, b + 4, n);
    vdec.asked++;
    if (!vdec_all(true, b, n + 4) || !vdec_all(false, head, 8)) {
        g_free(b);
        close(vdec.sock);
        vdec.sock = -1;
        return 2;
    }
    g_free(b);
    w = le32_to_cpu(head[0]);
    h = le32_to_cpu(head[1]);
    if (!w || !h) {
        return 0;
    }
    if (w > 4096 || h > 4096) {
        close(vdec.sock);
        vdec.sock = -1;
        return 2;
    }
    b = g_malloc((size_t)w * h * 3 / 2);
    if (!vdec_all(false, b, (size_t)w * h * 3 / 2)) {
        g_free(b);
        close(vdec.sock);
        vdec.sock = -1;
        return 2;
    }
    if (row >= w) {
        for (uint32_t y = 0; y < h; y++) {
            address_space_write(&address_space_memory, vdec.r[0x84 / 4] + (hwaddr)y * row, MEMTXATTRS_UNSPECIFIED, b + (size_t)y * w, w);
        }
        for (uint32_t y = 0; y < h / 2; y++) {
            address_space_write(&address_space_memory, vdec.r[0x88 / 4] + (hwaddr)y * row, MEMTXATTRS_UNSPECIFIED, b + (size_t)w * h + (size_t)y * w, w);
        }
    }
    g_free(b);
    t = g_get_monotonic_time() - t0;
    vdec.us += t;
    vdec.us_max = MAX(vdec.us_max, t);
    if (vdec.given % 100 == 99) {   /* the unit stands still meanwhile: worth knowing */
        info_report("ihu-vcp: %" PRIu64 " pictures; the last 100 held the unit %" PRId64 " ms each, at most %" PRId64,
                    vdec.given + 1, vdec.us / 100000, vdec.us_max / 1000);
        vdec.us = vdec.us_max = 0;
    }
    vdec.r[0xc4 / 4] = w;
    vdec.r[0xd0 / 4] = h;
    if (!vdec.given++) {
        info_report("ihu-vcp: the first picture, %ux%u", w, h);
    }
    return row >= w ? 1 : 0;
}

/* true: the write was the stand-in library's */
static bool vcp_write(hwaddr a, uint64_t v)
{
    if (a < 0xfe900000 || a >= 0xfe900200) {
        return false;
    }
    a -= 0xfe900000;
    if (a == 0x14) {                /* the driver clears what it has seen */
        vdec.r[0x14 / 4] &= v;
        qemu_set_irq(ihu.spi[VCP_IRQ], vdec.r[0x14 / 4] != 0);
        return false;
    }
    vdec.r[a / 4] = v;
    if (a != 0x08 || !(v & 1) || vdec.r[0x0c / 4] != VCP_MAGIC) {
        return false;
    }
    vdec.r[0xd8 / 4] = vdec.r[0x10 / 4] == 1 ? vdec_find() : vdec.r[0x10 / 4] == 2 ? vdec_decode() : 0;
    vdec.r[0xb0 / 4] = VCP_MAGIC;
    vdec.r[0x14 / 4] |= 1;
    qemu_set_irq(ihu.spi[VCP_IRQ], 1);
    return true;
}

/* true: *r is the answer */
static bool vcp_read(hwaddr a, uint64_t *r)
{
    if (!vcp_mine(a)) {
        return false;
    }
    switch (a) {
    case 0xfe900000: case 0xfe900200: case 0xfe910000: case 0xfe910200:
        *r = 0x55f4;
        vcp_log(a, "r", *r);
        return true;
    case 0xfe900004: case 0xfe900204: case 0xfe910004: case 0xfe910204:
        if (!vcp.version) {
            return false;
        }
        *r = vcp.version;
        vcp_log(a, "r", *r);
        return true;
    case 0xfe900014: case 0xfe9000b0: case 0xfe9000c4: case 0xfe9000d0: case 0xfe9000d8:
        *r = vdec.r[(a - 0xfe900000) / 4];
        vcp_log(a, "r", *r);
        return true;
    }
    return false;
}
