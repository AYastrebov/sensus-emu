/*
 * ihu_du.h : the display unit at 0xfeb00000, as DTD.dll uses it. Part of
 * ihu_h2.c.
 *
 * Registers are kept as written (the machine's store). Added here: the
 * frame interrupt 60 times a second (DSSR bit 11, cleared through DSRCR,
 * enabled in DIER; interrupt 288), and a QEMU screen of 768 x 1024 that
 * shows the planes of the centre display the way the registers say:
 * order and choice from the priority register, per plane size, position,
 * start address and 32-bit pixels with their own alpha.
 *
 * A plane has two start addresses. The driver asks for the other one by
 * setting bit 7 of the plane's mode register (with bits 4 and 5 zero) and
 * waits until the unit has cleared the bit, which it does at the next frame.
 * The status register then shows which of the two the plane is on (DFBn).
 *
 * IHU_DULOG=1 prints every write to the unit's common registers.
 */
#include "ui/console.h"
#include "ui/surface.h"

#define DU_BASE     0xfeb00000u
#define DU_DSSR     0x08
#define DU_DSRCR    0x0c
#define DU_DIER     0x10
#define DU_DPPR     0x18
#define DU_DS1PR    0x20
#define DU_VBK      (1u << 11)
#define DU_IRQ      288
#define DU_W        768
#define DU_H        1024
#define DU_DIM_W    640     /* the second output, for the driver display */
#define DU_DIM_H    480
#define DU_DIM_PLANE 2
#define DU_MAXDIM   0x100000u   /* no plane's width, stride or offset is near
                                 * this; under it du_plane()'s sums cannot wrap */

static struct {
    QemuConsole *con;
    QEMUTimer *timer;
    uint8_t *ram;
    uint64_t ram_size;
    uint32_t dssr;
    bool log;
    uint64_t frames;
    bool second[9];         /* plane shows its second start address */
    bool dirty;             /* a plane changed since the screen was painted */
    int64_t painted;        /* when, in ms of the PC's clock */
    /*
     * The second output: the picture for the driver display. Plane 2 is
     * its only plane (640 x 480; the unit's plane table says so, and the
     * navigation draws its map there). On the car it leaves the unit as
     * video and the driver display shows a part of it.
     */
    QemuConsole *con2;
    bool dirty2;
    int64_t painted2;
    const char *dim_file;   /* IHU_DIM: the picture is also kept in this file */
    uint32_t *dim_pic, *dim_old;
    int64_t dim_written;
    /*
     * IHU_SCREEN: the screen for a viewer in another program (the panel), in
     * a file both map: DU_MAP_* below, the pixels (XRGB) from byte 4096.
     */
    uint32_t *map;
    bool dirty_map;
    uint32_t asked;
    int64_t asked_at, mapped;
} du;

#define DU_MAP_MAGIC 0x53554849u    /* "IHUS" */
#define DU_MAP_SEQ  3       /* word: odd while a picture is being painted */
#define DU_MAP_ASK  4       /* word: the viewer counts it up while it looks */
#define DU_MAP_PIX  1024    /* words */

static uint32_t du_reg(uint32_t off)
{
    return GPOINTER_TO_UINT(g_hash_table_lookup(ihu.regs,
                                        GUINT_TO_POINTER(DU_BASE + off)));
}

static void du_irq(void)
{
    qemu_set_irq(ihu.spi[DU_IRQ - 32], (du.dssr & du_reg(DU_DIER)) != 0);
}

static bool du_read(hwaddr a, uint64_t *r)
{
    int n;

    if (a != DU_BASE + DU_DSSR) {
        return false;
    }
    /* DFBn, bit 15 + n: which of its two buffers plane n shows. DTD.dll
     * takes a change of this bit, seen at a frame interrupt, as the end of
     * a flip it asked for, and only then lets the plane be drawn to again
     * (ef05413c). */
    *r = du.dssr;
    for (n = 1; n <= 8; n++) {
        *r |= (uint32_t)du.second[n] << (15 + n);
    }
    return true;
}

/* true: the write is done here and not stored */
static bool du_write(hwaddr a, uint64_t v)
{
    if (a < DU_BASE || a >= DU_BASE + 0x40000) {
        return false;
    }
    if (du.log && a != DU_BASE + DU_DSRCR) {
        fprintf(stderr, "du %05x <- %08x\n", (unsigned)(a - DU_BASE),
                (unsigned)v);
    }
    if (a >= DU_BASE + 0x100) {
        return false;
    }
    if (a == DU_BASE + DU_DSRCR) {
        du.dssr &= ~(uint32_t)v;
        du_irq();
        return true;
    }
    if (a == DU_BASE + DU_DIER) {
        ihu_reg_put(a, v);
        du_irq();
        return true;
    }
    return false;
}

static void du_dim_file(void);
static void du_screen_map(void);

static void du_tick(void *opaque)
{
    int n;

    du.frames++;
    for (n = 1; n <= 8; n++) {
        uint32_t mr = du_reg(0x100 * n);

        if ((mr & 0xb0) == 0x80) {
            du.second[n] = !du.second[n];
            if (n == DU_DIM_PLANE) {
                du.dirty2 = true;
            } else {
                du.dirty = true;
                du.dirty_map = true;
            }
            ihu_reg_put(DU_BASE + 0x100 * n, mr & ~0x80u);
        }
    }
    du.dssr |= DU_VBK;
    du_irq();
    du_dim_file();
    du_screen_map();
    timer_mod(du.timer, qemu_clock_get_ns(QEMU_CLOCK_VIRTUAL) +
                        NANOSECONDS_PER_SECOND / 60);
}

/* plane n (1 to 8) over what is in the picture already: a picture of ow x
 * oh; `placed`: at the plane's own position, else at the corner */
static void du_plane_to(uint32_t *out, uint32_t ow, uint32_t oh, int n,
                        bool placed)
{
    uint32_t b = 0x100 * n;
    uint32_t mw = du_reg(b + 0x04);
    uint32_t w = du_reg(b + 0x10), h = du_reg(b + 0x14);
    uint32_t px = placed ? du_reg(b + 0x18) : 0;
    uint32_t py = placed ? du_reg(b + 0x1c) : 0;
    uint32_t sx = du_reg(b + 0x30), sy = du_reg(b + 0x34);
    uint64_t a = du_reg(b + (du.second[n] ? 0x24 : 0x20)) & ~0xfu;
    uint32_t x, y;

    if (!a || a < RAM_BASE || !mw) {
        return;
    }
    /*
     * All of these are the guest's numbers. With each under DU_MAXDIM (and
     * y under DU_H) the row's place below stays far under 2^64, so the
     * check against the RAM's size cannot be passed by a sum that wrapped.
     */
    if (mw > DU_MAXDIM || w > DU_MAXDIM || sx > DU_MAXDIM || sy > DU_MAXDIM ||
        px >= ow || py >= oh) {
        return;
    }
    for (y = 0; y < h && py + y < oh; y++) {
        uint64_t row = a - RAM_BASE + (((uint64_t)sy + y) * mw + sx) * 4;
        uint32_t *o = out + (py + y) * ow + px;

        if (row > du.ram_size || (uint64_t)w * 4 > du.ram_size - row) {
            return;
        }
        for (x = 0; x < w && px + x < ow; x++) {
            uint32_t s = ldl_le_p(du.ram + row + 4 * x), d = o[x];
            uint32_t al = s >> 24, na = 255 - al;

            if (al == 255) {
                o[x] = s;
            } else if (al) {
                o[x] = 0xff000000 |
                    ((((s >> 16 & 255) * al + (d >> 16 & 255) * na) / 255) << 16) |
                    ((((s >> 8 & 255) * al + (d >> 8 & 255) * na) / 255) << 8) |
                    (((s & 255) * al + (d & 255) * na) / 255);
            }
        }
    }
}

static void du_plane(uint32_t *out, int n)
{
    du_plane_to(out, DU_W, DU_H, n, true);
}

/* the driver display's picture, over black */
static void du_dim_paint(uint32_t *out)
{
    int i;

    for (i = 0; i < DU_DIM_W * DU_DIM_H; i++) {
        out[i] = 0xff000000;
    }
    du_plane_to(out, DU_DIM_W, DU_DIM_H, DU_DIM_PLANE, false);
}

static bool du_dim_update(void *opaque)
{
    DisplaySurface *s = qemu_console_surface(du.con2);
    int64_t now = qemu_clock_get_ms(QEMU_CLOCK_REALTIME);

    if (!(du.dirty2 && now - du.painted2 >= 50) && now - du.painted2 < 1000) {
        return true;
    }
    du.painted2 = now;
    if (surface_width(s) != DU_DIM_W || surface_height(s) != DU_DIM_H) {
        return true;
    }
    du_dim_paint(surface_data(s));
    qemu_console_update_full(du.con2);
    return true;
}

/*
 * The same picture as a file (PPM), for `ihu` and its panel: written beside
 * and moved into place, twice a second at most and only after a change.
 * Nothing is written before the plane has been set up.
 */
static void du_dim_file(void)
{
    int64_t now = qemu_clock_get_ms(QEMU_CLOCK_REALTIME);
    g_autofree char *tmp = NULL;
    g_autofree uint8_t *rgb = NULL;
    FILE *f;
    int i;

    /* after a flip of the plane, and once a second anyway: a program may
     * draw into the buffer that is shown */
    if (!du.dim_file || !du_reg(0x100 * DU_DIM_PLANE + 0x04) ||
        now - du.dim_written < (du.dirty2 ? 500 : 1000)) {
        return;
    }
    du.dim_written = now;
    du.dirty2 = false;
    du_dim_paint(du.dim_pic);
    if (du.dim_old && !memcmp(du.dim_old, du.dim_pic,
                              DU_DIM_W * DU_DIM_H * 4)) {
        return;
    }
    if (!du.dim_old) {
        du.dim_old = g_new(uint32_t, DU_DIM_W * DU_DIM_H);
    }
    memcpy(du.dim_old, du.dim_pic, DU_DIM_W * DU_DIM_H * 4);
    rgb = g_malloc(DU_DIM_W * DU_DIM_H * 3);
    for (i = 0; i < DU_DIM_W * DU_DIM_H; i++) {
        rgb[3 * i] = du.dim_pic[i] >> 16;
        rgb[3 * i + 1] = du.dim_pic[i] >> 8;
        rgb[3 * i + 2] = du.dim_pic[i];
    }
    tmp = g_strdup_printf("%s.tmp", du.dim_file);
    f = fopen(tmp, "wb");
    if (!f) {
        return;
    }
    fprintf(f, "P6\n%d %d\n255\n", DU_DIM_W, DU_DIM_H);
    fwrite(rgb, 3, DU_DIM_W * DU_DIM_H, f);
    fclose(f);
    if (g_rename(tmp, du.dim_file) != 0) {
        unlink(tmp);
        /* Windows: a reader has it open; the next look tries again */
        g_clear_pointer(&du.dim_old, g_free);
    }
}

static const GraphicHwOps du_dim_ops = {
    .gfx_update = du_dim_update,
};

/* the centre display's picture: its planes in their order, over black */
static void du_paint(uint32_t *out)
{
    uint32_t pr = du_reg(DU_DS1PR), dppr = du_reg(DU_DPPR);
    int i;

    /*
     * The unit's driver sets neither register: on the real unit the boot
     * loader has done it. Which order it leaves is not known (open); here
     * plane 1, the interface, lies over 3, 5, 6 and 7, and the 640 x 480
     * plane 2 is left out.
     */
    if (!pr && !dppr) {
        pr = 0x76531;
    }
    for (i = 0; i < DU_W * DU_H; i++) {
        out[i] = 0xff000000;
    }
    /* place 0 is on top, so paint from place 7 down */
    for (i = 7; i >= 0; i--) {
        if (pr) {
            int n = pr >> (4 * i) & 15;

            if (n >= 1 && n <= 8) {
                du_plane(out, n);
            }
        } else if (dppr >> (4 * i) & 8) {
            du_plane(out, (dppr >> (4 * i) & 7) + 1);
        }
    }
}

/*
 * The screen for the panel: at every frame in which a plane changed, twice
 * a second otherwise (a program may draw into the buffer that is shown), and
 * only while somebody looks.
 */
static void du_screen_map(void)
{
    int64_t now = qemu_clock_get_ms(QEMU_CLOCK_REALTIME);
    uint32_t asked;

    if (!du.map) {
        return;
    }
    asked = qatomic_read(&du.map[DU_MAP_ASK]);
    if (asked != du.asked) {
        du.asked = asked;
        du.asked_at = now;
    }
    if (!du.asked || now - du.asked_at > 1500 ||
        now - du.mapped < (du.dirty_map ? 10 : 500)) {
        return;
    }
    du.mapped = now;
    du.dirty_map = false;
    qatomic_set(&du.map[DU_MAP_SEQ], du.map[DU_MAP_SEQ] + 1);
    smp_mb();
    du_paint(du.map + DU_MAP_PIX);
    smp_mb();
    qatomic_set(&du.map[DU_MAP_SEQ], du.map[DU_MAP_SEQ] + 1);
}

static void du_map_init(const char *file)
{
    size_t n = (DU_MAP_PIX + DU_W * DU_H) * 4;
    int fd = file && *file ? open(file, O_RDWR | O_CREAT | O_TRUNC |
                                  O_BINARY, 0600) : -1;
    void *m = NULL;

    if (fd >= 0 && ftruncate(fd, n) == 0) {
        m = ihu_map(fd, n, false);
    }
    if (fd >= 0) {
        close(fd);
    }
    if (!m) {
        if (file && *file) {
            warn_report("ihu: no screen for the panel in %s", file);
        }
        return;
    }
    du.map = m;
    du.map[1] = DU_W;
    du.map[2] = DU_H;
    smp_wmb();
    qatomic_set(&du.map[0], DU_MAP_MAGIC);
}

static bool du_update(void *opaque)
{
    DisplaySurface *s = qemu_console_surface(du.con);

    /*
     * Painting and the window's own redraw hold up the processor's thread:
     * only when a plane has changed its buffer, and once a second anyway.
     */
    {
        int64_t now = qemu_clock_get_ms(QEMU_CLOCK_REALTIME);

        if (!(du.dirty && now - du.painted >= 25) &&
            now - du.painted < 1000) {
            return true;
        }
        du.dirty = false;
        du.painted = now;
    }
    if (surface_width(s) != DU_W || surface_height(s) != DU_H) {
        return true;
    }
    du_paint(surface_data(s));
    qemu_console_update_full(du.con);
    return true;
}

static const GraphicHwOps du_ops = {
    .gfx_update = du_update,
};

/* a reset of the machine: no frame waits, every plane on its first buffer
 * (the plane registers go with the machine's store) */
static void du_reset(void)
{
    du.dssr = 0;
    memset(du.second, 0, sizeof(du.second));
    du.dirty = true;
    du.dirty2 = true;
    du_irq();
}

static void du_init(MachineState *machine)
{
    du.ram = memory_region_get_ram_ptr(machine->ram);
    du.ram_size = machine->ram_size;
    du.log = getenv("IHU_DULOG") != NULL;
    du.con = qemu_graphic_console_create(NULL, 0, &du_ops, NULL);
    qemu_console_resize(du.con, DU_W, DU_H);
    du.con2 = qemu_graphic_console_create(NULL, 1, &du_dim_ops, NULL);
    qemu_console_resize(du.con2, DU_DIM_W, DU_DIM_H);
    du.dim_file = getenv("IHU_DIM");
    if (du.dim_file && !*du.dim_file) {
        du.dim_file = NULL;
    }
    du.dim_pic = g_new0(uint32_t, DU_DIM_W * DU_DIM_H);
    du_map_init(getenv("IHU_SCREEN"));
    du.timer = timer_new_ns(QEMU_CLOCK_VIRTUAL, du_tick, NULL);
    du_tick(NULL);
}
