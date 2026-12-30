/*
 * ihu_sub.h : HSCIF0 (0xe62c0000) and what is at its other end: a stand-in
 * for the unit's vehicle processor ("sub-CPU"). Part of ihu_h2.c.
 *
 * The link, as nk.exe and SUBCPU_SCIF.dll drive it (subcpu-link.md):
 *   main sends:  05 | 06 | 02 L payload 03 CS | 06
 *   sub sends:   05 | 06 | 02 L payload 03 CS | 06
 * L counts itself, the payload and 03; CS is the low byte of the sum from L
 * through 03. From 252 bytes of payload: 02 FE p0 p1 p2 LEN24 p3.. 03 CS.
 *
 * The serial port: a receive FIFO of any length; RDF (bit 1 of the status)
 * is set while it holds a byte, TDFE and TEND always. Interrupt 186 while
 * (RIE and a byte waits) or TIE.
 *
 * Who has the line. An ACK counts only when the unit has taken every byte of
 * what it answers (tx_wait): one that comes earlier belongs to an ENQ we gave
 * up on. From the unit's ENQ to the end of its frame the line is the unit's
 * (unit_line), and nothing of ours goes out: a byte from us stops its sending.
 * A frame that stops half way is dropped after SUB_GAP_MS without a byte, so
 * that the unit's next ENQ is not taken for a part of it.
 *
 * What the stand-in answers to a command is in sub_command().
 * IHU_SUBLOG=1 prints every message of both directions (out/io.txt).
 */
#include "ui/input.h"

#define SUB_BASE    0xe62c0000u
#define SUB_IRQ     186
#define SUB_ENQ     0x05
#define SUB_ACK     0x06
#define SUB_NAK     0x15
#define SUB_QMAX    64      /* messages that may wait for the unit */
#define SUB_GAP_MS  25      /* between two bytes of a frame: the unit sends
                             * them back to back and starts again from ENQ
                             * 50 ms after the first ACK */
#define SUB_LINE_MS 50      /* from our ACK of its ENQ to the frame's start */

typedef struct SubMsg {
    unsigned n;
    uint8_t d[1024];
} SubMsg;

static struct {
    uint32_t scr;
    GByteArray *rx;             /* bytes on their way to the unit */
    GQueue *out;                /* SubMsg: messages still to send */
    QEMUTimer *timer;
    QEMUTimer *guard;           /* ends the unit's turn, and a frame that stopped */
    int tx_state;               /* 0 idle, 1 ENQ sent, 2 frame sent */
    int tries;
    unsigned tx_wait;           /* bytes the unit must still take before it
                                 * has all of our last ENQ or frame */
    bool tx_lost;               /* it emptied the FIFO over them instead */
    bool unit_line;             /* the unit asked for the line and has it */
    /* a frame from the unit, as far as it has come: in_n counts every byte,
     * in[] keeps the first ones, the sum is of all but the newest */
    bool in_frame;
    unsigned in_n, in_need;
    uint8_t in_sum, in_prev, in_last;
    uint8_t in[1100];
    bool modes_told;            /* 8585 went out with the first 968F */
    bool log, full_said;
    uint64_t n_in, n_out, n_bad, n_dropped;
} sub;

static void sub_irq(void)
{
    bool on = ((sub.scr & 0x40) && sub.rx->len) || (sub.scr & 0x80);

    qemu_set_irq(ihu.spi[SUB_IRQ - 32], on);
}

static void sub_kick(int ms)
{
    timer_mod(sub.timer, qemu_clock_get_ns(QEMU_CLOCK_VIRTUAL) +
                         (int64_t)ms * SCALE_MS);
}

static void sub_byte(uint8_t b)
{
    g_byte_array_append(sub.rx, &b, 1);
    sub_irq();
}

/* the last bytes in the FIFO are an ENQ or a frame of ours: an ACK for them
 * cannot come before the unit has read up to here */
static void sub_sent(void)
{
    sub.tx_wait = sub.rx->len;
    sub.tx_lost = false;
}

static void sub_show(const char *dir, const uint8_t *p, unsigned n)
{
    unsigned i;

    if (!sub.log) {
        return;
    }
    fprintf(stderr, "sub %s %3u:", dir, n);
    for (i = 0; i < n && i < 48; i++) {
        fprintf(stderr, " %02x", p[i]);
    }
    fprintf(stderr, "%s\n", n > 48 ? " .." : "");
}

/*
 * Take the oldest waiting message of this command (-1: of any) out of the
 * queue. Never the one that is on the line. True: there was one.
 */
static bool sub_drop(int cmd)
{
    GList *l = sub.out->head;

    if (sub.tx_state && l) {
        l = l->next;
    }
    for (; l; l = l->next) {
        SubMsg *m = l->data;

        if (cmd < 0 || (m->n >= 2 && (m->d[0] << 8 | m->d[1]) == cmd)) {
            if (l == sub.out->head) {
                sub.tries = 0;
            }
            g_queue_delete_link(sub.out, l);
            g_free(m);
            sub.n_dropped++;
            return true;
        }
    }
    return false;
}

/* queue a message for the unit */
static void sub_send(const uint8_t *p, unsigned n)
{
    SubMsg *m;

    g_assert(n >= 1 && n <= sizeof(m->d));
    if (g_queue_get_length(sub.out) >= SUB_QMAX) {
        /* the unit does not listen (no RIE, or it stands still): the queue
         * must not grow for as long as that lasts */
        if (!(n >= 2 && sub_drop(p[0] << 8 | p[1]))) {
            sub_drop(-1);
        }
        if (!sub.full_said) {
            sub.full_said = true;
            warn_report("ihu-sub: the unit takes no messages; the oldest of "
                        "%u waiting ones are dropped", SUB_QMAX);
        }
    }
    m = g_new0(SubMsg, 1);
    m->n = n;
    memcpy(m->d, p, n);
    g_queue_push_tail(sub.out, m);
    if (!sub.tx_state) {
        sub_kick(2);
    }
}

#include "ihu_subcmd.h"

/* a message that says how something is now: one of the same command that
 * still waits is out of date, and would only reach the unit late */
static void sub_now(unsigned cmd, const uint8_t *d, unsigned n)
{
    while (sub_drop(cmd)) {
    }
    sub_reply(cmd, d, n);
}

static void sub_frame_out(const SubMsg *m)
{
    uint8_t f[1100], cs = 0;
    unsigned k = 0, i;

    f[k++] = 0x02;
    if (m->n <= 251) {
        f[k++] = m->n + 2;
        memcpy(f + k, m->d, m->n);
        k += m->n;
    } else {
        unsigned len = m->n + 5;

        f[k++] = 0xfe;
        memcpy(f + k, m->d, 3);
        k += 3;
        f[k++] = len >> 16;
        f[k++] = len >> 8;
        f[k++] = len;
        memcpy(f + k, m->d + 3, m->n - 3);
        k += m->n - 3;
    }
    f[k++] = 0x03;
    for (i = 1; i < k; i++) {
        cs += f[i];
    }
    f[k++] = cs;
    g_byte_array_append(sub.rx, f, k);
    sub_sent();
    sub_irq();
}

/* time to start, or to give up waiting for, a message of ours */
static void sub_tick(void *opaque)
{
    if (sub.in_frame || sub.unit_line) {
        /* the line is the unit's; sub_guard() ends that if the unit does not */
        sub_kick(5);
        return;
    }
    if (sub.tx_state) {
        /* no answer: from the start */
        sub.tx_state = 0;
        if (++sub.tries > 20) {
            g_free(g_queue_pop_head(sub.out));
            sub.n_dropped++;
            sub.tries = 0;
        }
    }
    if (!g_queue_is_empty(sub.out) && (sub.scr & 0x40)) {
        sub.tx_state = 1;
        sub_byte(SUB_ENQ);
        sub_sent();
        sub_kick(100);
    } else if (!g_queue_is_empty(sub.out)) {
        sub_kick(100);
    }
}

/* the unit's turn is over without a whole frame */
static void sub_guard(void *opaque)
{
    if (sub.in_frame) {
        /*
         * It stopped in the middle (a byte of ours, or its FIFO was reset).
         * No NAK: the unit waits for nothing but its own time-out, and then
         * starts again with ENQ, which must find us listening.
         */
        sub.in_frame = false;
        sub.n_bad++;
        if (sub.log) {
            fprintf(stderr, "sub <- a frame stopped after %u of %u bytes\n",
                    sub.in_n, sub.in_need);
        }
    }
    sub.unit_line = false;
}

/*
 * A whole frame from the unit: in[] holds L (or FE ..) through ETX and CS,
 * as far as it has room. As the unit's driver does with ours, a frame that
 * is too short, has no ETX or a wrong sum gets a NAK (subcpu-link.md, 2b).
 */
static void sub_frame_in(void)
{
    bool ext = sub.in[0] == 0xfe;
    uint8_t *p;
    unsigned n;
    static uint8_t pay[1100];

    /* short: L, one byte, ETX, CS at least; extended: FE, three bytes, the
     * length, ETX, CS */
    if (sub.in_n < (ext ? 9u : 4u) || sub.in_sum != sub.in_last ||
        sub.in_prev != 0x03) {
        sub.n_bad++;
        sub_byte(SUB_NAK);
        return;
    }
    if (sub.in_n > sizeof(sub.in)) {
        /* good, but longer than anything this stand-in answers: taken and
         * left alone, so the unit does not send it six times */
        sub_byte(SUB_ACK);
        sub.n_in++;
        if (sub.log) {
            fprintf(stderr, "sub <- %u bytes: too long, not looked at\n",
                    sub.in_n);
        }
        return;
    }
    if (ext) {
        memcpy(pay, sub.in + 1, 3);
        n = sub.in_n - 9;
        memcpy(pay + 3, sub.in + 7, n);
        n += 3;
    } else {
        n = sub.in_n - 3;
        memcpy(pay, sub.in + 1, n);
    }
    p = pay;
    sub_byte(SUB_ACK);
    sub.n_in++;
    sub_show("<-", p, n);
    sub_command(p, n);
}

/* a byte from the unit */
static void sub_rx(uint8_t b)
{
    int64_t now = qemu_clock_get_ns(QEMU_CLOCK_VIRTUAL);

    if (sub.in_frame) {
        if (sub.in_n < sizeof(sub.in)) {
            sub.in[sub.in_n] = b;
        }
        sub.in_n++;
        sub.in_sum += sub.in_last;
        sub.in_prev = sub.in_last;
        sub.in_last = b;
        if (sub.in_n == 1) {
            sub.in_need = b == 0xfe ? 7 : b + 1u;
        } else if (sub.in[0] == 0xfe && sub.in_n == 7) {
            sub.in_need = ((sub.in[4] << 16) | (sub.in[5] << 8) | sub.in[6])
                          + 1;
        }
        if (sub.in_n >= sub.in_need) {
            sub.in_frame = false;
            sub.unit_line = false;
            timer_del(sub.guard);
            sub_frame_in();
        } else {
            timer_mod(sub.guard, now + SUB_GAP_MS * SCALE_MS);
        }
        return;
    }
    switch (b) {
    case 0x02:
        sub.in_frame = true;
        sub.in_n = 0;
        sub.in_sum = sub.in_prev = sub.in_last = 0;
        timer_mod(sub.guard, now + SUB_GAP_MS * SCALE_MS);
        break;
    case SUB_ENQ:
        /* the unit never yields: ours waits */
        if (sub.tx_state) {
            sub.tx_state = 0;
            sub_kick(8);
        }
        sub_byte(SUB_ACK);
        /* and until its frame is through, or it has let the time for one go
         * by, we do not ask for the line ourselves */
        sub.unit_line = true;
        timer_mod(sub.guard, now + SUB_LINE_MS * SCALE_MS);
        break;
    case SUB_ACK:
        if (sub.tx_state && (sub.tx_wait || sub.tx_lost)) {
            /* the unit has not read what we sent last, so this answers an
             * ENQ we gave up on: taking it for this one would shift every
             * answer after it by one */
            break;
        }
        if (sub.tx_state == 1) {
            sub.tx_state = 2;
            sub_frame_out(g_queue_peek_head(sub.out));
            sub_kick(200);
        } else if (sub.tx_state == 2) {
            SubMsg *m = g_queue_pop_head(sub.out);

            sub.n_out++;
            sub_show("->", m->d, m->n);
            g_free(m);
            sub.tx_state = 0;
            sub.tries = 0;
            if (!g_queue_is_empty(sub.out)) {
                sub_kick(2);
            }
        }
        break;
    case SUB_NAK:
        if (sub.tx_state) {
            sub.tx_state = 0;
            sub_kick(12);
        }
        break;
    }
}

static bool sub_read(hwaddr a, uint64_t *r)
{
    if (a < SUB_BASE || a >= SUB_BASE + 0x100) {
        return false;
    }
    switch (a - SUB_BASE) {
    case 0x08:
        *r = sub.scr;
        return true;
    case 0x10:
        *r = 0x60 | (sub.rx->len ? 2 : 0);
        return true;
    case 0x14:
        *r = 0;
        if (sub.rx->len) {
            *r = sub.rx->data[0];
            g_byte_array_remove_index(sub.rx, 0);
            if (sub.tx_wait) {
                sub.tx_wait--;
            }
            sub_irq();
        }
        return true;
    case 0x1c:
        *r = MIN(sub.rx->len, 0x7fu);
        return true;
    }
    return false;
}

static bool sub_write(hwaddr a, uint64_t v)
{
    if (a < SUB_BASE || a >= SUB_BASE + 0x100) {
        return false;
    }
    switch (a - SUB_BASE) {
    case 0x08:
        sub.scr = v;
        sub_irq();
        return true;
    case 0x0c:
        sub_rx(v);
        return true;
    case 0x10:
        return true;
    case 0x18:
        if (v & 2) {
            g_byte_array_set_size(sub.rx, 0);
            if (sub.tx_wait) {
                /* our ENQ or frame went with it: no ACK can be for it */
                sub.tx_wait = 0;
                sub.tx_lost = true;
            }
            sub_irq();
        }
        return false;
    }
    return false;
}

/* ---- the PC's pointer as one finger on the unit's screen ---- */

static struct {
    int x, y;
    bool down, was_down;
    int sent_x, sent_y;
} ptr;

static void sub_ptr_event(DeviceState *dev, QemuConsole *src,
                          QemuInputEvent *evt)
{
    if (evt->type == INPUT_EVENT_KIND_ABS) {
        int v = evt->abs.value;

        if (evt->abs.axis == INPUT_AXIS_X) {
            ptr.x = qemu_input_scale_axis(v, 0, INPUT_EVENT_ABS_MAX, 0, 767);
        } else if (evt->abs.axis == INPUT_AXIS_Y) {
            ptr.y = qemu_input_scale_axis(v, 0, INPUT_EVENT_ABS_MAX, 0, 1023);
        }
    } else if (evt->type == INPUT_EVENT_KIND_BTN &&
               evt->btn.button == INPUT_BUTTON_LEFT) {
        ptr.down = evt->btn.down;
    }
}

static void sub_ptr_sync(DeviceState *dev)
{
    if (ptr.down == ptr.was_down &&
        (!ptr.down || (ptr.x == ptr.sent_x && ptr.y == ptr.sent_y))) {
        return;
    }
    lvs_touch(ptr.down, ptr.x, ptr.y);
    ptr.was_down = ptr.down;
    ptr.sent_x = ptr.x;
    ptr.sent_y = ptr.y;
}

static const QemuInputHandler sub_ptr = {
    .name = "IHU touch screen",
    .mask = INPUT_EVENT_MASK_BTN | INPUT_EVENT_MASK_ABS,
    .event = sub_ptr_event,
    .sync = sub_ptr_sync,
};

static void sub_report(void)
{
    fprintf(stderr, "sub: %" PRIu64 " messages from the unit, %" PRIu64
            " to it\n", sub.n_in, sub.n_out);
    if (sub.n_bad || sub.n_dropped) {
        fprintf(stderr, "sub: %" PRIu64 " frames of the unit not whole or "
                "wrong, %" PRIu64 " messages to it given up or replaced\n",
                sub.n_bad, sub.n_dropped);
    }
}

/*
 * The car's date and time. VehicleFunction sets the unit's local time from
 * the vehicle processor's message A288 (read from its receiver): year - 2000, month,
 * day, hour, minute, second, and a byte that must be 1. Nothing asks for it,
 * so it is sent IHU_TIME seconds after the start (default 60; 0: not at
 * all), with this PC's local time. Once: the link's driver takes a message
 * whether or not VehicleFunction listens yet, so a repeat would be safer,
 * but with repeats at +30 and +60 s the unit twice failed to take a swipe
 * made within a second or two of one (the Wi-Fi run, 2026-12-28), and the
 * single message has set the clock in every run so far.
 */
#define SUB_CLOCK_TIMES 1

static struct {
    QEMUTimer *timer;
    int after;
    unsigned sent;
} sub_clock;

static void sub_time(void *opaque)
{
    time_t now = time(NULL);
    struct tm t;
    uint8_t d[7];

    localtime_r(&now, &t);
    d[0] = t.tm_year - 100;
    d[1] = t.tm_mon + 1;
    d[2] = t.tm_mday;
    d[3] = t.tm_hour;
    d[4] = t.tm_min;
    d[5] = t.tm_sec;
    d[6] = 1;
    sub_now(0xa288, d, 7);
    if (++sub_clock.sent < SUB_CLOCK_TIMES) {
        timer_mod(sub_clock.timer, qemu_clock_get_ns(QEMU_CLOCK_VIRTUAL) +
                                   30 * NANOSECONDS_PER_SECOND);
    }
}

/*
 * The car's speed. `ihu` keeps the file named in IHU_SPEED current: one
 * number, the speed in 1/256 m/s. Three messages carry it to the unit
 * (notes/subcpu-messages.md, "Speed"):
 *   A985  u16 big-endian, 1/256 m/s: VehicleFunction (and the camera's part
 *         of HMIManager)
 *   B389  u16 big-endian in 0.1 km/h, then 0 for km/h: HMIManager and Navi
 *   5481  gear: 8 = park, then 1: HMIManager; with B389 it decides whether
 *         the interface is restricted for driving. On the unit tried the
 *         rule is the speed alone: restricted from 7 km/h (its settings
 *         SpeedBlockLimit Item2 = 1, Item1 = 7, compared as Item1 x 10
 *         with this value in 0.1 km/h)
 * Nothing is sent before the car first moves, so a standing car is the
 * unit as it was without all this.
 *
 * The file: no file is a car that stands (`ihu` removes it when the drive
 * ends); a file that holds no plain number is passed over, with one warning,
 * and the speed stays what it was.
 */
static struct {
    QEMUTimer *timer;
    const char *file;
    uint32_t raw;
    unsigned quiet;                 /* timer turns since the last sending */
    bool told, warned, first, once;
} sub_car;

/*
 * What the car says besides: `ihu car ...` adds lines to the file named in
 * IHU_SUBSEND, each one message as hex ("AD96 00": the command, then the
 * data), and each complete line is sent to the unit once, as the vehicle
 * processor sends such things unasked. The meaning of the messages is the
 * tool's (tool/src/car.rs, notes/subcpu-car-state.md); only 8585, the
 * car's modes, is also kept here, because the unit asks for them again.
 */
static struct {
    const char *file;
    long at;
} sub_say;

/* one line of such a file: a message as hex, sent to the unit */
/* what a driven car counts: see sub_trip_turn() */
static struct {
    uint32_t clock;         /* 0.1 s */
    uint32_t m1024;         /* 1/1024 m not yet counted */
    uint32_t fuel;          /* 1/1000000 of a count not yet counted */
    uint32_t km, m;         /* the odometer */
    uint64_t driven;        /* m of this run */
    uint32_t seconds;
    uint8_t dist, used;
    unsigned turn, per100;
    bool set;
} sub_trip;

static void sub_line(const char *line)
{
    uint8_t m[260];
    unsigned n = 0;
    const char *p = line;

    for (; n < sizeof(m); p += 2) {
        while (*p == ' ') {
            p++;
        }
        if (!g_ascii_isxdigit(p[0]) || !g_ascii_isxdigit(p[1])) {
            break;
        }
        m[n++] = g_ascii_xdigit_value(p[0]) << 4 | g_ascii_xdigit_value(p[1]);
    }
    if (n < 2 || (*p != '\n' && *p != '\r')) {
        warn_report("ihu-sub: not a message: %s", line);
        return;
    }
    if (m[0] == 0x85 && m[1] == 0x85 && n == 10) {
        memcpy(sub_state, m + 2, 8);
    }
    if (m[0] == 0xad && m[1] == 0x94 && n == 5) {
        sub_trip.km = m[2] | m[3] << 8 | m[4] << 16;
        sub_trip.m = 0;
    }
    if (m[0] == 0x02 && m[1] == 0x81) {
        /* the car configuration comes in several frames of this one
         * command: each of them counts, none replaces another */
        sub_reply(0x0281, m + 2, n - 2);
    } else {
        sub_now(m[0] << 8 | m[1], m + 2, n - 2);
    }
}

static void sub_said(void)
{
    FILE *f = sub_say.file ? fopen(sub_say.file, "r") : NULL;
    char line[600];

    if (!f) {
        sub_say.at = 0;             /* a new file starts at its start */
        return;
    }
    if (fseek(f, 0, SEEK_END) == 0 && ftell(f) < sub_say.at) {
        sub_say.at = 0;
    }
    fseek(f, sub_say.at, SEEK_SET);
    while (fgets(line, sizeof(line), f) && strchr(line, '\n')) {
        sub_say.at = ftell(f);
        sub_line(line);
    }
    fclose(f);
}

/*
 * The unit keeps the car configuration twice: one copy takes what 0281
 * brings, the other is what it saved at an earlier run, and that one its
 * programs read (the driver display's manager, for one). In a car the new
 * block is saved and counts from the next start. Here nothing is saved, so
 * the saved copy is changed in the unit's memory instead: the file named in
 * IHU_CARBLOCK holds the block as the unit has it and as it shall be
 * (0x800 bytes each). No address of the unit's programs is known here; a
 * copy is found by its content, record by record: a record of eight bytes
 * that changes is looked for together with the records beside it, as far
 * as 64 bytes to each side, as far as the block goes and as far as the
 * memory page goes (a copy lies in pages that need not be neighbours).
 * The result goes to IHU_CARBLOCK + ".done" for the tool: the bytes changed.
 */
static struct {
    QEMUTimer *timer;
    unsigned tries;
} sub_kept;

static unsigned sub_car_change(const uint8_t *was, const uint8_t *is)
{
    enum { SIZE = 0x800, SIDE = 64, PAGE = 4096 };
    MachineState *ms = MACHINE(qdev_get_machine());
    uint8_t *ram = memory_region_get_ram_ptr(ms->ram);
    uint8_t *end = ram + ms->ram_size;
    unsigned changed = 0, r, k;

    for (r = 0; r < SIZE / 8; r++) {
        const uint8_t *rec = was + r * 8;
        uint8_t *p;

        if (!memcmp(rec, is + r * 8, 8)) {
            continue;
        }
        for (p = ram; (p = memmem(p, end - p, rec, 8)); p++) {
            uintptr_t in_page = (p - ram) % PAGE;
            /* how far to the left and to the right the copy can be told */
            unsigned left = MIN(MIN(SIDE, r * 8), in_page);
            unsigned right = MIN(MIN(SIDE, SIZE - r * 8 - 8), PAGE - in_page - 8);

            if (left + right < 24 ||
                memcmp(p - left, rec - left, left) ||
                memcmp(p + 8, rec + 8, right)) {
                continue;
            }
            for (k = 0; k < 8; k++) {
                if (p[k] != is[r * 8 + k]) {
                    p[k] = is[r * 8 + k];
                    changed++;
                }
            }
        }
    }
    return changed;
}

static void sub_car_kept(void *opaque)
{
    enum { SIZE = 0x800 };
    const char *name = getenv("IHU_CARBLOCK");
    FILE *f = name && *name ? fopen(name, "rb") : NULL;
    uint8_t was[SIZE], is[SIZE];
    unsigned changed;
    g_autofree char *done = NULL;

    if (!f) {
        return;
    }
    if (fread(was, 1, SIZE, f) != SIZE || fread(is, 1, SIZE, f) != SIZE) {
        fclose(f);
        warn_report("ihu-sub: %s: not two car configurations", name);
        return;
    }
    fclose(f);
    changed = sub_car_change(was, is);
    if (!changed && ++sub_kept.tries < 20) {
        /* the unit has not loaded its saved copy yet: look again */
        timer_mod(sub_kept.timer, qemu_clock_get_ns(QEMU_CLOCK_VIRTUAL) +
                  NANOSECONDS_PER_SECOND / 2);
        return;
    }
    if (!changed) {
        warn_report("ihu-sub: the unit's saved car configuration was not "
                    "found in its memory: car_config changes nothing");
    } else {
        fprintf(stderr, "ihu-sub: car configuration: %u bytes changed in the "
                "unit's memory\n", changed);
    }
    done = g_strdup_printf("%s.done", name);
    f = fopen(done, "w");
    if (f) {
        fprintf(f, "%u\n", changed);
        fclose(f);
    }
}

/*
 * What the car says at the start: the lines of the file named in
 * IHU_SUBSTART, sent at every start right after the unit got its system
 * parameters. The tool writes the car configuration there (0281), which the
 * unit takes once and which its programs read early.
 */
static void sub_start_says(void)
{
    const char *name = getenv("IHU_SUBSTART");
    FILE *f = name && *name ? fopen(name, "r") : NULL;
    char line[600];

    if (!f) {
        return;
    }
    while (fgets(line, sizeof(line), f) && strchr(line, '\n')) {
        sub_line(line);
    }
    fclose(f);
    if (!sub_kept.timer) {
        sub_kept.timer = timer_new_ns(QEMU_CLOCK_VIRTUAL, sub_car_kept, NULL);
    }
    sub_kept.tries = 0;
    sub_car_kept(NULL);
}

/*
 * What a driven car counts (notes/car-values.md): the unit's trip computer
 * works its values out of rolling counters, and the stand-in feeds them from
 * the speed it has, once a second, from the car's first movement on:
 *   A28B  the car's clock, u32 big-endian in 0.1 s: the trip's time
 *   AF84  distance, a counter of metres modulo 256
 *   AF80, AF81  fuel, raw and filtered, counters of 0.2 ml modulo 256
 *   1290  average speed of the drive, u16 big-endian, then 0 for km/h
 *   AD94  odometer in km, 3 bytes low first, at every new km
 * The fuel use is IHU_FUEL in 0.1 l/100 km (70 without it), and 0.7 l an
 * hour while the car stands. A line `AD94 ...` of `ihu car` sets the
 * odometer; the unit's request 9704 is answered with it (9784, six digits).
 * A car that never moved sends none of this.
 */

static void sub_odometer_says(void)
{
    uint8_t d[3] = { sub_trip.km, sub_trip.km >> 8, sub_trip.km >> 16 };

    sub_now(0xad94, d, 3);
}

/* the answer to 9704: six digits, two to a byte */
static void sub_odometer_asked(void)
{
    uint32_t km = sub_trip.km % 1000000;
    uint8_t d[3];
    int i;

    for (i = 2; i >= 0; i--, km /= 100) {
        d[i] = (km / 10 % 10) << 4 | km % 10;
    }
    sub_reply(0x9784, d, 3);
}

/* a quarter of a second of driving at `raw` (1/256 m/s) */
static void sub_trip_turn(uint32_t raw)
{
    uint32_t m;

    if (!sub_trip.set) {
        const char *e = getenv("IHU_FUEL");

        sub_trip.set = true;
        sub_trip.per100 = e ? MIN(strtoul(e, NULL, 10), 500) : 70;
        e = getenv("IHU_ODOMETER");
        if (e && !sub_trip.km) {
            sub_trip.km = MIN(strtoul(e, NULL, 10), 999999);
        }
        sub_odometer_says();
    }
    sub_trip.m1024 += raw;
    m = sub_trip.m1024 / 1024;
    sub_trip.m1024 %= 1024;
    sub_trip.dist += m;
    sub_trip.driven += m;
    sub_trip.m += m;
    /* a count is 0.2 ml: per100 / 10 l in 100 km are per100 / 2 counts a
     * km; standing, 0.7 l an hour are about a count a second */
    sub_trip.fuel += raw ? m * sub_trip.per100 * 500 : 250000;
    sub_trip.used += sub_trip.fuel / 1000000;
    sub_trip.fuel %= 1000000;
    if (++sub_trip.turn % 4) {
        return;
    }
    sub_trip.clock += 10;
    sub_trip.seconds++;
    {
        uint8_t t[4] = { sub_trip.clock >> 24, sub_trip.clock >> 16,
                         sub_trip.clock >> 8, sub_trip.clock };
        uint32_t avg = sub_trip.driven * 36 / 10 / sub_trip.seconds;
        uint8_t a[3] = { avg >> 8, avg, 0 };

        sub_now(0xa28b, t, 4);
        sub_now(0xaf84, &sub_trip.dist, 1);
        sub_now(0xaf80, &sub_trip.used, 1);
        sub_now(0xaf81, &sub_trip.used, 1);
        if (sub_trip.seconds % 10 == 0) {
            sub_now(0x1290, a, 3);
        }
    }
    if (sub_trip.m >= 1000) {
        sub_trip.km += sub_trip.m / 1000;
        sub_trip.m %= 1000;
        sub_odometer_says();
    }
}

static void sub_speed(void *opaque)
{
    gchar *text = NULL;
    GError *err = NULL;
    uint32_t raw = sub_car.raw;

    if (g_file_get_contents(sub_car.file, &text, NULL, &err)) {
        guint64 v;

        /* digits only: strtoull would take "-5" for a very large number */
        if (g_ascii_string_to_unsigned(g_strstrip(text), 10, 0, G_MAXUINT32,
                                       &v, NULL)) {
            raw = MIN(v, 125 * 256);
        } else if (!sub_car.warned) {
            sub_car.warned = true;
            warn_report("ihu-sub: %s holds no speed (a number, 1/256 m/s); "
                        "the car goes on as it was", sub_car.file);
        }
        g_free(text);
    } else {
        if (g_error_matches(err, G_FILE_ERROR, G_FILE_ERROR_NOENT)) {
            raw = 0;
        }
        g_error_free(err);
    }
    /*
     * On a change, and once a second without one, as a car sends them often:
     * a program that was not yet listening when the speed settled hears it
     * then. The gear goes with them every time for the same reason.
     */
    sub_car.quiet++;
    /* once at the start also when the car stands: the camera service waits
     * for a speed and cannot ask for one */
    if (!sub_car.first) {
        sub_car.first = true;
        sub_car.told = !raw;
        sub_car.quiet = 4;
        sub_car.once = !raw;
    }
    if ((raw != sub_car.raw && (raw || sub_car.told)) ||
        (sub_car.told && sub_car.quiet >= 4)) {
        uint32_t tenth = MIN((raw * 9 + 32) / 64, 0xffe); /* raw / 256 * 36 */
        uint8_t a[2] = { raw >> 8, raw };
        uint8_t b[3] = { 0, 0, 0 };
        uint8_t g[2] = { raw ? 0 : 8, 1 };

        /* 1 to 0xffe are speeds: a car that creeps is not one that stands */
        if (raw && !tenth) {
            tenth = 1;
        }
        b[0] = tenth >> 8;
        b[1] = tenth;
        sub_car.quiet = 0;
        sub_now(0x5481, g, 2);
        sub_now(0xa985, a, 2);
        sub_now(0xb389, b, 3);
        sub_car.told = !sub_car.once;
        sub_car.once = false;
        sub_car.raw = raw;
    }
    if (sub_car.told) {
        sub_trip_turn(sub_car.raw);
    }
    sub_said();
    timer_mod(sub_car.timer,
              qemu_clock_get_ns(QEMU_CLOCK_VIRTUAL) + NANOSECONDS_PER_SECOND / 4);
}

/*
 * A reset of the machine: the link as at the start, nothing waiting, and the
 * things that happen once after a start (the clock, the first speed) counted
 * from now.
 */
static void sub_reset(void)
{
    int64_t now = qemu_clock_get_ns(QEMU_CLOCK_VIRTUAL);
    SubMsg *m;

    while ((m = g_queue_pop_head(sub.out))) {
        g_free(m);
    }
    g_byte_array_set_size(sub.rx, 0);
    sub.scr = 0;
    sub.tx_state = sub.tries = 0;
    sub.tx_wait = 0;
    sub.tx_lost = sub.unit_line = sub.in_frame = false;
    sub.in_n = sub.in_need = 0;
    sub.modes_told = false;
    timer_del(sub.timer);
    timer_del(sub.guard);
    sub_irq();
    sub_clock.sent = 0;
    if (sub_clock.timer) {
        timer_mod(sub_clock.timer,
                  now + sub_clock.after * NANOSECONDS_PER_SECOND);
    }
    sub_car.raw = 0;
    sub_car.quiet = 0;
    sub_car.told = false;
    sub_car.first = sub_car.once = false;
    if (sub_car.timer) {
        /* not before the unit's programs listen: the start takes a minute */
        timer_mod(sub_car.timer, now + 45 * NANOSECONDS_PER_SECOND);
    }
}

static void sub_init(void)
{
    const char *e = getenv("IHU_TIME");

    /* the timers of the clock and the speed are set going by sub_reset(),
     * which the machine calls at its start as at every reset */
    sub_clock.after = e ? atoi(e) : 60;
    if (sub_clock.after > 0) {
        sub_clock.timer = timer_new_ns(QEMU_CLOCK_VIRTUAL, sub_time, NULL);
    }
    sub_say.file = getenv("IHU_SUBSEND");
    sub_car.file = getenv("IHU_SPEED");
    if (sub_car.file && *sub_car.file) {
        sub_car.timer = timer_new_ns(QEMU_CLOCK_VIRTUAL, sub_speed, NULL);
    }
    sub.rx = g_byte_array_new();
    sub.out = g_queue_new();
    sub.timer = timer_new_ns(QEMU_CLOCK_VIRTUAL, sub_tick, NULL);
    sub.guard = timer_new_ns(QEMU_CLOCK_VIRTUAL, sub_guard, NULL);
    sub.log = getenv("IHU_SUBLOG") != NULL;
    if (sub.log) {
        atexit(sub_report);
    }
    qemu_input_handler_activate(qemu_input_handler_register(NULL, &sub_ptr));
}
