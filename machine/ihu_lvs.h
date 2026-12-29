/*
 * ihu_lvs.h : SCIFA1 (0xe6c50000) and what is at its other end: the centre
 * display, as far as LVS.dll talks to it. Part of ihu_h2.c. This is where
 * touches come from (lvs-link.md).
 *
 * The driver asks, the display answers, never the other way round:
 *   79 6d MSG LEN            -> c3, LEN-4 bytes, CRC32 (read from the display)
 *   79 6c MSG LEN, LEN bytes -> c3                       (write to the display)
 *   79 80|90 REG 01 VAL      -> c3                       (a register of the link's chips)
 *   79 81|91 REG 01          -> c3 VAL
 * A finger is announced by a pin (GPIO 0x82 or 0xb3, both set here); the
 * driver then asks MSG 0x20 (answer 1: touch) and reads MSG 0x11 every 4 ms
 * until the pin is low again. A press and a lifting each wait here until a
 * MSG 0x11 has told them, one per answer: a tap that is over before the
 * driver asks would else be a lifting of a finger it never saw, which it
 * drops.
 *
 * LVS.dll's threads wait for LVS_PowerUp, which the system calls when it
 * wakes from the suspend that ends the making of a start snapshot. This
 * machine starts without that, so lvs_wake() sets the driver's flag itself,
 * 20 s after the start, on the first processor's own thread; while the
 * flag's page is not there yet it tries again every second, LVS_WAKE_TRIES
 * times.
 */
#define LVS_BASE        0xe6c50000u
#define LVS_IRQ         177
#define LVS_AWAKE_VA    tab.lvs_awake   /* LVS.dll: set by LVS_PowerUp; ihu_tab.h */
#define LVS_NEV         16              /* presses and liftings not yet told */
#define LVS_WAKE_TRIES  30

static struct {
    uint32_t scr;
    GByteArray *rx;
    uint8_t req[300];
    unsigned n;
    QEMUTimer *wake;
    unsigned wake_tries;
    bool down;                  /* a finger is on the PC's side of the screen */
    bool told;                  /* the driver has heard of a finger, and not yet of its lifting */
    bool skipped;               /* a press found no room: its lifting is not told either */
    int x, y;
    struct {
        bool down;
        int x, y;
    } ev[LVS_NEV];
    unsigned ev_n;
    bool log;
    uint64_t requests, touches;
    uint32_t crc_tab[256];
} lvs;

static bool lvs_pin(void)
{
    return lvs.told || lvs.ev_n;
}

static void lvs_irq(void)
{
    bool on = (lvs.scr & 0x80) || ((lvs.scr & 0x140) && lvs.rx->len);

    qemu_set_irq(ihu.spi[LVS_IRQ - 32], on);
}

static uint32_t lvs_crc(uint8_t msg, const uint8_t *d, unsigned n)
{
    uint32_t v = lvs.crc_tab[~msg & 0xff] ^ 0xffffff00u, r = 0;
    unsigned i;

    for (i = 0; i < n; i++) {
        v = lvs.crc_tab[d[i] ^ (v >> 24)] ^ (v << 8);
    }
    for (i = 0; i < 32; i++) {
        r |= ((v >> i) & 1) << (31 - i);
    }
    return ~r;
}

/* the answer to a read: c3, the data, the CRC */
static void lvs_answer(uint8_t msg, const uint8_t *d, unsigned n)
{
    uint8_t a[300] = { 0xc3 };
    uint32_t crc = lvs_crc(msg, d, n);

    memcpy(a + 1, d, n);
    stl_be_p(a + 1 + n, crc);
    g_byte_array_append(lvs.rx, a, n + 5);
}

static void lvs_request(void)
{
    uint8_t dev = lvs.req[1], msg = lvs.req[2], len = lvs.req[3];
    uint8_t d[256] = { 0 }, one;

    lvs.requests++;
    if (lvs.log && !(dev == 0x6d && (msg == 0x10 || msg == 0x11)) &&
        dev != 0x81) {
        fprintf(stderr, "lvs <- %02x %02x %02x\n", dev, msg, len);
    }
    switch (dev) {
    case 0x6d:
        if (len < 4) {
            break;
        }
        if (msg == 0x20) {
            d[0] = lvs_pin() ? 1 : 0;
        } else if (msg == 0x11 && lvs_pin()) {
            int x = lvs.x, y = lvs.y;

            if (lvs.ev_n) {
                /* the oldest press or lifting, where it happened */
                x = lvs.ev[0].x;
                y = lvs.ev[0].y;
                lvs.told = lvs.ev[0].down;
                lvs.ev_n--;
                memmove(lvs.ev, lvs.ev + 1, lvs.ev_n * sizeof(lvs.ev[0]));
            }
            d[7] = 1;
            stw_be_p(d + 8, x);
            stw_be_p(d + 10, y);
            d[12] = lvs.told ? 0 : 2;
            /* "confidence": GestureLib.dll drops a finger under 50 */
            d[15] = 100;
            stw_be_p(d, 768);       /* the panel's size */
            stw_be_p(d + 2, 1024);
            lvs.touches++;
        }
        lvs_answer(msg, d, len - 4);
        break;
    case 0x81:
    case 0x91:
        /* register 8 of the link's chip: both halves "locked" */
        one = 0xc3;
        g_byte_array_append(lvs.rx, &one, 1);
        one = msg == 8 ? 0x0a : 0;
        g_byte_array_append(lvs.rx, &one, 1);
        break;
    default:
        one = 0xc3;
        g_byte_array_append(lvs.rx, &one, 1);
        break;
    }
    lvs_irq();
}

static void lvs_tx(uint8_t b)
{
    unsigned need;

    if (lvs.n == 0 && b != 0x79) {
        return;
    }
    if (lvs.n < sizeof(lvs.req)) {
        lvs.req[lvs.n++] = b;
    }
    if (lvs.n < 4) {
        return;
    }
    need = 4;
    if (lvs.req[1] == 0x6c || lvs.req[1] == 0x80 || lvs.req[1] == 0x90) {
        need += lvs.req[3];
    }
    if (lvs.n >= need) {
        lvs_request();
        lvs.n = 0;
    }
}

static bool lvs_read(hwaddr a, uint64_t *r)
{
    if (a < LVS_BASE || a >= LVS_BASE + 0x100) {
        return false;
    }
    switch (a - LVS_BASE) {
    case 0x08:
        *r = lvs.scr;
        return true;
    case 0x14:
        *r = 0x60 | (lvs.rx->len ? 2 : 0);
        return true;
    case 0x1c:
        *r = MIN(lvs.rx->len, 0x7fu);
        return true;
    case 0x24:
        *r = 0;
        if (lvs.rx->len) {
            *r = lvs.rx->data[0];
            g_byte_array_remove_index(lvs.rx, 0);
            lvs_irq();
        }
        return true;
    }
    return false;
}

static bool lvs_write(hwaddr a, uint64_t v)
{
    if (a < LVS_BASE || a >= LVS_BASE + 0x100) {
        return false;
    }
    switch (a - LVS_BASE) {
    case 0x08:
        lvs.scr = v;
        lvs_irq();
        return true;
    case 0x14:
        return true;
    case 0x18:
        if (v & 2) {            /* before every request: forget the rest */
            g_byte_array_set_size(lvs.rx, 0);
            lvs.n = 0;
            lvs_irq();
        }
        return false;
    case 0x20:
        lvs_tx(v);
        return true;
    }
    return false;
}

/* one finger: down or up at x (0..767), y (0..1023) */
static void lvs_touch(bool down, int x, int y)
{
    if (down != lvs.down) {
        if (!down && lvs.skipped) {
            lvs.skipped = false;
        } else if (lvs.ev_n + (down ? 2 : 1) > LVS_NEV) {
            /* a press only with room for its lifting too (the driver does
             * not ask: it sleeps, or the unit stands) */
            lvs.skipped = true;
        } else {
            lvs.ev[lvs.ev_n].down = down;
            lvs.ev[lvs.ev_n].x = x;
            lvs.ev[lvs.ev_n].y = y;
            lvs.ev_n++;
        }
    }
    lvs.down = down;
    lvs.x = x;
    lvs.y = y;
}

static void lvs_wake_again(const char *why)
{
    if (++lvs.wake_tries < LVS_WAKE_TRIES) {
        timer_mod(lvs.wake, qemu_clock_get_ns(QEMU_CLOCK_VIRTUAL) +
                            NANOSECONDS_PER_SECOND);
    } else {
        warn_report("ihu-lvs: cannot wake the display link's driver (%s), "
                    "so no touch", why);
    }
}

/*
 * On the processor's own thread, between two of its instructions: its page
 * tables are read here, and from the timer's thread they could change under
 * the reading.
 */
static void lvs_wake_cpu(CPUState *cpu, run_on_cpu_data data)
{
    TranslateForDebugResult t;
    uint32_t v = 0xffffffff, one = 1;

    if (!cpu_translate_for_debug(cpu, LVS_AWAKE_VA, &t)) {
        lvs_wake_again("its flag is not in memory");
        return;
    }
    /* the address is from a file: only the unit's RAM is written, never a
     * register of ours */
    if (t.physaddr < RAM_BASE || t.physaddr - RAM_BASE > du.ram_size - 4) {
        warn_report("ihu-lvs: the image's table puts the wake flag outside "
                    "the unit's memory, so no touch");
        return;
    }
    if (cpu_memory_rw_debug(cpu, LVS_AWAKE_VA, &v, 4, false)) {
        lvs_wake_again("its flag cannot be read");
        return;
    }
    if (v == 0) {
        cpu_memory_rw_debug(cpu, LVS_AWAKE_VA, &one, 4, true);
    } else if (v != 1) {
        warn_report("ihu-lvs: cannot wake the display link's driver");
    }
}

static void lvs_wake(void *opaque)
{
    if (!LVS_AWAKE_VA) {
        warn_report("ihu-lvs: the image's table names no wake flag, so the "
                    "display link's driver stays asleep: no touch");
        return;
    }
    async_run_on_cpu(first_cpu, lvs_wake_cpu, RUN_ON_CPU_NULL);
}

/* a reset of the machine: the link empty, no finger, and the driver woken
 * again 20 s from now */
static void lvs_reset(void)
{
    g_byte_array_set_size(lvs.rx, 0);
    lvs.scr = 0;
    lvs.n = 0;
    lvs.ev_n = 0;
    lvs.told = false;
    /* a finger that is down now stays untold, with its lifting */
    lvs.skipped = lvs.down;
    lvs_irq();
    lvs.wake_tries = 0;
    if (lvs.wake) {
        timer_mod(lvs.wake, qemu_clock_get_ns(QEMU_CLOCK_VIRTUAL) +
                            20 * NANOSECONDS_PER_SECOND);
    }
}

static void lvs_report(void)
{
    fprintf(stderr, "lvs: %" PRIu64 " requests, %" PRIu64
            " answers with a finger\n", lvs.requests, lvs.touches);
}

static void lvs_init(void)
{
    unsigned i, k;

    for (i = 0; i < 256; i++) {
        uint32_t c = 0, u = i << 24;

        for (k = 0; k < 8; k++) {
            c = ((u ^ c) & 0x80000000u) ? (c << 1) ^ 0x04c11db7 : c << 1;
            u <<= 1;
        }
        lvs.crc_tab[i] = c;
    }
    lvs.rx = g_byte_array_new();
    lvs.log = getenv("IHU_LVSLOG") != NULL;
    /* always: "ihu check" takes from this line that the driver is awake */
    atexit(lvs_report);
    if (!getenv("IHU_NOTOUCH")) {
        /* set going by lvs_reset(), at the start as at every reset */
        lvs.wake = timer_new_ns(QEMU_CLOCK_VIRTUAL, lvs_wake, NULL);
    }
}
