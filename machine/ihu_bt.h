/*
 * ihu_bt.h : HSCIF1 (0xe62c8000) and what is at its other end: the Bluetooth
 * chip (a CSR one), as far as XBD.dll and the Bluetooth stack above it talk
 * to it. Part of ihu_h2.c (notes/bluetooth.md).
 *
 * The chip is there and well, and no phone is near: every command gets the
 * answer a chip gives, a search finds nobody, and a call to a phone the unit
 * knows ends with "page timeout". There is no radio behind it.
 *
 * What goes over the port is the plain UART transport of the Bluetooth
 * specification ("H4": a type byte, then the packet) and, inside vendor
 * command 0xfc00, CSR's own protocol, BCCMD. The driver sends by DMA and
 * takes an answer's first three bytes from the port by interrupt, the rest
 * by DMA.
 *
 * Before the first command the driver reads the chip's settings from an
 * EEPROM on I2C bus 2, which ihu_eth.h has: bt_eeprom() is one with a good
 * checksum and no settings in it.
 */
#define BT_BASE     0xe62c8000u
#define BT_IRQ      187
#define BT_DMA_TX   0x4d        /* DMARS: this port's two requests */
#define BT_DMA_RX   0x4e
#define BT_EEPROM   0x55        /* its address on the I2C bus */
#define BT_NAME     248

static struct {
    uint32_t scr;
    GByteArray *rx;             /* at the port: the unit can take them */
    GQueue *out;                /* GByteArray: answers on their way */
    QEMUTimer *timer;
    GByteArray *late;           /* how a search or a call ends, seconds later */
    QEMUTimer *late_timer;
    uint8_t in[4 + 65536 + 1];
    unsigned n;
    char name[BT_NAME];
    uint8_t cls[3], scan, ssp;
    bool log;
    uint64_t commands, unknown;
} bt;

static void bt_irq(void)
{
    qemu_set_irq(ihu.spi[BT_IRQ - 32], (bt.scr & 0x40) && bt.rx->len);
}

static void bt_kick(int ms)
{
    int64_t t = qemu_clock_get_ns(QEMU_CLOCK_VIRTUAL) + (int64_t)ms * SCALE_MS;

    timer_mod(bt.timer, t);
}

static GByteArray *bt_packet(uint8_t code, const uint8_t *d, unsigned n)
{
    GByteArray *m = g_byte_array_new();
    uint8_t h[3] = { 4, code, n };

    g_byte_array_append(m, h, 3);
    g_byte_array_append(m, d, n);
    return m;
}

static void bt_send(GByteArray *m, int ms)
{
    if (g_queue_is_empty(bt.out)) {
        bt_kick(ms);
    }
    g_queue_push_tail(bt.out, m);
}

/* an event goes to the unit, ms from now or behind the one before it */
static void bt_event(uint8_t code, const uint8_t *d, unsigned n, int ms)
{
    bt_send(bt_packet(code, d, n), ms);
}

/* the end of what takes a chip seconds, now if it is still to come */
static void bt_late_end(void *opaque)
{
    if (bt.late) {
        timer_del(bt.late_timer);
        bt_send(g_steal_pointer(&bt.late), 1);
    }
}

static void bt_event_late(uint8_t code, const uint8_t *d, unsigned n, int ms)
{
    bt_late_end(NULL);          /* one at a time */
    bt.late = bt_packet(code, d, n);
    timer_mod(bt.late_timer, qemu_clock_get_ns(QEMU_CLOCK_VIRTUAL) +
                             (int64_t)ms * SCALE_MS);
}

static void bt_tx(uint8_t b);

static void bt_dma(void)
{
    uint8_t buf[256];
    bool done = false;
    int n;

    for (n = 0; n < DMAC_NCH; n++) {
        DmaCh *c = &mmc.ch[n];

        if (!(c->chcr & 1) || (c->chcr & 2) || !c->tcr ||
            (c->dmars != BT_DMA_TX && c->dmars != BT_DMA_RX)) {
            continue;
        }
        while (c->tcr) {
            bool tx = c->dmars == BT_DMA_TX;
            uint32_t l = MIN(c->tcr, sizeof(buf));

            if (!tx) {
                l = MIN(l, bt.rx->len);
            }
            if (!l) {
                break;
            }
            if (ihu_is_io(tx ? c->sar : c->dar, l)) {
                c->chcr = (c->chcr & ~1u) | 0x80000000u;    /* address error */
                break;
            }
            c->tcr -= l;
            if (tx) {
                address_space_read(&address_space_memory, c->sar,
                                   MEMTXATTRS_UNSPECIFIED, buf, l);
                c->sar += l;
                for (uint32_t i = 0; i < l; i++) {
                    bt_tx(buf[i]);
                }
            } else {
                address_space_write(&address_space_memory, c->dar,
                                    MEMTXATTRS_UNSPECIFIED, bt.rx->data, l);
                c->dar += l;
                g_byte_array_remove_range(bt.rx, 0, l);
            }
        }
        if (!c->tcr) {
            c->chcr |= 2;
            done = true;
        }
    }
    if (done) {
        mmc_irq();
        bt_irq();
    }
}

static void bt_timer(void *opaque)
{
    GByteArray *m = g_queue_pop_head(bt.out);

    if (m) {
        g_byte_array_append(bt.rx, m->data, m->len);
        g_byte_array_free(m, true);
    }
    if (!g_queue_is_empty(bt.out)) {
        bt_kick(1);
    }
    bt_dma();
    bt_irq();
}

/* "command complete" with a status of 0 and what the command asked for */
static void bt_done(uint16_t op, const void *d, unsigned n)
{
    uint8_t a[255] = { 1, op, op >> 8, 0 };

    memcpy(a + 4, d, n);
    bt_event(0x0e, a, 4 + n, 1);
}

static void bt_status(uint16_t op, uint8_t status)
{
    uint8_t a[4] = { status, 1, op, op >> 8 };

    bt_event(0x0f, a, 4, 1);
}

/* the chip has started, by its reset pin or by command: an empty "status" */
static void bt_started(int ms)
{
    static const uint8_t a[4] = { 0, 1, 0, 0 };

    bt_event(0x0f, a, 4, ms);
}

/*
 * BCCMD: c2, then words: type (0 get, 2 set), length, number, variable,
 * status, and the variable. The answer is the same with type 1.
 */
static void bt_bccmd(const uint8_t *p, unsigned n)
{
    uint8_t a[255];
    uint16_t var;

    if (n < 11 || p[0] != 0xc2) {
        return;
    }
    var = lduw_le_p(p + 7);
    if (var == 0x4001 || var == 0x4002) {   /* a cold or a warm reset */
        bt_started(20);
        return;
    }
    memcpy(a, p, n);
    stw_le_p(a + 1, 1);
    stw_le_p(a + 9, 0);
    if ((var == 0x505a || var == 0x505b) && n >= 13) {
        stw_le_p(a + 11, var == 0x505a ? 1 : 2);    /* a stream's number */
    }
    bt_event(0xff, a, n, 1);
}

static void bt_command(uint16_t op, const uint8_t *p, unsigned n)
{
    static const uint8_t version[8] = {     /* 4.0, CSR; the build is ours */
        6, 0x01, 0x00, 6, 10, 0, 0x01, 0x00
    };
    static const uint8_t features[8] = {
        0xff, 0xff, 0x8f, 0xfe, 0x9b, 0xff, 0x59, 0x83
    };
    static const uint8_t addr[6] = { 0x01, 0x00, 0x00, 0x5b, 0x02, 0x00 };
    uint8_t d[250] = { 0 };

    bt.commands++;
    if (bt.log) {
        fprintf(stderr, "bt <- %04x (%u) at %" PRId64 " ms\n", op, n,
                qemu_clock_get_ms(QEMU_CLOCK_VIRTUAL));
    }
    switch (op) {
    case 0xfc00:
        bt_bccmd(p, n);
        break;
    case 0x0c03:                            /* reset */
        bt.scan = 0;
        bt_done(op, d, 0);
        break;
    case 0x0c35:                            /* flow control: no answer */
        break;
    case 0x1001:
        bt_done(op, version, 8);
        break;
    case 0x1002:                            /* the commands there are */
        memset(d, 0xff, 22);
        bt_done(op, d, 64);
        break;
    case 0x1003:
        bt_done(op, features, 8);
        break;
    case 0x1004:                            /* features, by page */
        d[0] = n ? p[0] : 0;
        d[1] = 1;
        if (d[0] == 0) {
            memcpy(d + 2, features, 8);
        } else if (d[0] == 1) {
            d[2] = bt.ssp;
        }
        bt_done(op, d, 10);
        break;
    case 0x1005:                            /* buffers: 10 * 310, 8 * 64 */
        stw_le_p(d, 310);
        d[2] = 64;
        stw_le_p(d + 3, 10);
        stw_le_p(d + 5, 8);
        bt_done(op, d, 7);
        break;
    case 0x1009:
        bt_done(op, addr, 6);
        break;
    case 0x0c13:
        memcpy(bt.name, p, MIN(n, BT_NAME));
        bt_done(op, d, 0);
        break;
    case 0x0c14:
        bt_done(op, bt.name, BT_NAME);
        break;
    case 0x0c1a:
        bt.scan = n ? p[0] : 0;
        bt_done(op, d, 0);
        break;
    case 0x0c19:
        bt_done(op, &bt.scan, 1);
        break;
    case 0x0c24:
        memcpy(bt.cls, p, MIN(n, 3));
        bt_done(op, d, 0);
        break;
    case 0x0c23:
        bt_done(op, bt.cls, 3);
        break;
    case 0x0c56:
        bt.ssp = n ? p[0] & 1 : 0;
        bt_done(op, d, 0);
        break;
    case 0x0c55:
        bt_done(op, &bt.ssp, 1);
        break;
    case 0x0c1b: case 0x0c1d:               /* scan interval and window */
        stw_le_p(d, 0x800);
        stw_le_p(d + 2, 0x12);
        bt_done(op, d, 4);
        break;
    case 0x0c0d: case 0x0c25:               /* keys kept: 0 of 0; voice */
        bt_done(op, d, op == 0x0c0d ? 4 : 2);
        break;
    case 0x0c12:                            /* keys deleted: 0 */
        bt_done(op, d, 2);
        break;
    case 0x0c38:                            /* access codes at a time */
        d[0] = 2;
        bt_done(op, d, 1);
        break;
    case 0x0c57:                            /* hash and randomizer */
        bt_done(op, d, 32);
        break;
    case 0x0c15: case 0x0c17: case 0x0c1f: case 0x0c42: case 0x0c44:
    case 0x0c46: case 0x0c58:               /* one byte, 0 */
        bt_done(op, d, op == 0x0c15 ? 2 : 1);
        break;
    case 0x0401:                            /* a search: nobody */
        bt_status(op, 0);
        bt_event_late(0x01, d, 1, (n > 3 ? p[3] : 8) * 1280);
        break;
    case 0x0402:                            /* no more searching */
        if (bt.late && bt.late->data[1] == 0x01) {
            timer_del(bt.late_timer);
            g_byte_array_free(g_steal_pointer(&bt.late), true);
        }
        bt_done(op, d, 0);
        break;
    case 0x0408: case 0x041a:               /* no more calling, or asking */
        memcpy(d, p, MIN(n, 6));
        bt_done(op, d, 6);
        bt_late_end(NULL);
        break;
    case 0x0405:                            /* a call: page timeout */
        bt_status(op, 0);
        d[0] = 0x04;
        memcpy(d + 3, p, MIN(n, 6));
        d[9] = 1;
        bt_event_late(0x03, d, 11, 5120);
        break;
    case 0x0419:                            /* a name: page timeout */
        bt_status(op, 0);
        d[0] = 0x04;
        memcpy(d + 1, p, MIN(n, 6));
        /* the name's 248 bytes are there and empty */
        {
            uint8_t e[255] = { 0 };

            memcpy(e, d, 7);
            bt_event_late(0x07, e, 255, 5120);
        }
        break;
    default:
        if (op >> 10 == 1 && op != 0x0403 && op != 0x0404) {
            /* about a link, and there is none: "unknown connection" */
            bt_status(op, 0x02);
            break;
        }
        if (op >> 10 != 3) {
            /* the settings of group 3 are taken as they come */
            bt.unknown++;
            if (bt.log) {
                fprintf(stderr, "bt: no answer of its own for %04x\n", op);
            }
        }
        bt_done(op, d, 0);
        break;
    }
}

/* a byte from the unit */
static void bt_tx(uint8_t b)
{
    unsigned need;

    if (!bt.n && b != 1 && b != 2 && b != 3 && b != 0x81) {
        return;
    }
    bt.in[bt.n++] = b;
    switch (bt.in[0]) {
    case 0x81:              /* wakes the chip and tells it the line's speed */
        need = 12;
        break;
    case 2:
        need = bt.n < 5 ? 5 : 5 + lduw_le_p(bt.in + 3);
        break;
    default:
        need = bt.n < 4 ? 4 : 4 + bt.in[3];
        break;
    }
    need = MIN(need, sizeof(bt.in));
    if (bt.n < need) {
        return;
    }
    bt.n = 0;
    if (bt.in[0] == 0x81) {
        bt_started(5);
    } else if (bt.in[0] == 1) {
        bt_command(lduw_le_p(bt.in + 1), bt.in + 4, need - 4);
    }
    /* data for a link: there is none */
}

static bool bt_read(hwaddr a, uint64_t *r)
{
    if (a < BT_BASE || a >= BT_BASE + 0x100) {
        return false;
    }
    switch (a - BT_BASE) {
    case 0x08:
        *r = bt.scr;
        return true;
    case 0x10:
        *r = 0x60 | (bt.rx->len ? 2 : 0);
        return true;
    case 0x14:
        *r = 0;
        if (bt.rx->len) {
            *r = bt.rx->data[0];
            g_byte_array_remove_index(bt.rx, 0);
            bt_irq();
        }
        return true;
    case 0x1c:
        *r = MIN(bt.rx->len, 0x7fu);
        return true;
    case 0x24:
        *r = 0;
        return true;
    }
    return false;
}

static bool bt_write(hwaddr a, uint64_t v)
{
    if (a < BT_BASE || a >= BT_BASE + 0x100) {
        return false;
    }
    switch (a - BT_BASE) {
    case 0x08:
        bt.scr = v;
        bt_irq();
        return true;
    case 0x0c:
        bt_tx(v);
        return true;
    case 0x10:
        return true;
    case 0x18:
        if (v & 2) {
            g_byte_array_set_size(bt.rx, 0);
            bt_irq();
        }
        return false;
    }
    return false;
}

/*
 * The settings' EEPROM: where they start and end, and a CRC-32 of all before
 * it, in big-endian words of 32 bits whose bytes are swapped in pairs. Start
 * and end are both 8: no settings.
 */
static uint8_t bt_eeprom(unsigned at)
{
    uint8_t d[12] = { 0, 0, 0, 8, 0, 0, 0, 8 };

    stl_be_p(d + 8, crc32(0, d, 8));
    return at < 12 ? d[at ^ 1] : 0xff;
}

static void bt_reset(void)
{
    g_byte_array_set_size(bt.rx, 0);
    while (!g_queue_is_empty(bt.out)) {
        g_byte_array_free(g_queue_pop_head(bt.out), true);
    }
    timer_del(bt.timer);
    timer_del(bt.late_timer);
    if (bt.late) {
        g_byte_array_free(g_steal_pointer(&bt.late), true);
    }
    bt.scr = 0;
    bt.n = 0;
    bt.scan = bt.ssp = 0;
    memset(bt.name, 0, sizeof(bt.name));
    memset(bt.cls, 0, sizeof(bt.cls));
    bt_irq();
}

static void bt_report(void)
{
    fprintf(stderr, "bt: %" PRIu64 " commands, %" PRIu64
            " without an answer of their own\n", bt.commands, bt.unknown);
}

static void bt_init(void)
{
    bt.rx = g_byte_array_new();
    bt.out = g_queue_new();
    bt.timer = timer_new_ns(QEMU_CLOCK_VIRTUAL, bt_timer, NULL);
    bt.late_timer = timer_new_ns(QEMU_CLOCK_VIRTUAL, bt_late_end, NULL);
    bt.log = getenv("IHU_BTLOG") != NULL;
    atexit(bt_report);
}
