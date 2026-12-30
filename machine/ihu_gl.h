/*
 * ihu_gl.h : a stand-in for the unit's EGL and OpenGL ES libraries. Part of
 * ihu_h2.c, which includes it.
 *
 * The PowerVR chip has no model, so libegl.dll fails in eglInitialize and the
 * unit's interface never starts. Here the first instruction of each of the
 * 318 exports of libegl.dll and libGLESv2.dll is replaced, in the copy of the
 * image in memory, by a write to a processor register that only this machine
 * has. The write lands in gl_call(), which answers the call from the PC side
 * and returns to the caller. Nothing of the two libraries runs any more.
 *
 * EGL is answered here: one configuration, handles of our own, a window of
 * the size its native window says. The OpenGL ES calls go to the PC's OpenGL
 * ES (ihu_gles.h), and eglSwapBuffers hands the finished picture to the
 * unit's own display driver. Without OpenGL on the PC, or with IHU_GL=null,
 * every call succeeds and nothing is drawn.
 *
 * Who owns what: a context or surface belongs to the program that made it
 * and lives until it is destroyed and current nowhere (EGL's rule). The
 * unit does not tell when a thread or a program ends. A thread's number
 * that turns up in another program is a new thread: the old one's state
 * goes. A program that ends without eglTerminate is not seen: whoever
 * learns of it calls gl_process_gone(). gl_reset() drops everything.
 *
 * IHU_GL=off leaves the image as it is. IHU_GLLOG=N prints the first N calls
 * and, at the end, how often each function was called.
 */
#include "target/arm/cpregs.h"
#include "accel/tcg/cpu-loop.h"
#include "system/memory.h"
#include "qemu/rcu.h"

/* the image's own addresses: ihu_tab.h, read from a file at the start */
#define gltab                   tab.fn
#define GLTAB_IMAGE_SIZE        tab.image_size
#define GLTAB_SLEEP             tab.sleep
#define GLTAB_MALLOC            tab.malloc
#define GLTAB_FREE              tab.free
#define GLTAB_CREATEFILEW       tab.createfilew
#define GLTAB_DEVICEIOCONTROL   tab.deviceiocontrol
#define GLTAB_EGL_PAD_VA        tab.egl_pad[0]
#define GLTAB_EGL_PAD_OFF       tab.egl_pad[1]
#define GLTAB_EGL_PAD_LEN       tab.egl_pad[2]
#define GLTAB_GLES_PAD_VA       tab.gles_pad[0]
#define GLTAB_GLES_PAD_OFF      tab.gles_pad[1]
#define GLTAB_GLES_PAD_LEN      tab.gles_pad[2]

#define GL_TRAP     0xeeef0ffdu     /* mcr p15, 7, r0, c15, c13, 7 */
#define GL_NTAB     tab.n
#define GL_NEXTRA   16              /* functions that are no export: eglGetProcAddress hands them out */
#define GL_NFN      (TAB_MAXFN + GL_NEXTRA)
#define GL_MAXEXT   32              /* extensions named in glGetString */
#define GL_MAXPAIRS 64              /* longest attribute list of an EGL call */
/*
 * The kernel's page for programs: id of the running thread at +8 and of its
 * process at +12. With one processor the page is at 0xffffc800; with more
 * each has its own, and the register TPIDRURO points at it (kernel.dll
 * 80062804, 8004f8d0).
 */
#define GL_KDATA(c) ((uint32_t)(c)->env->cp15.tpidruro_ns ?: 0xffffc800u)
#define GL_KDATA_THREAD(c) (GL_KDATA(c) + 8)
#define GL_KDATA_PROCESS(c) (GL_KDATA(c) + 12)
#define GL_DTD_FLIP 0x800000a4u     /* request to DTD1: show the buffer at this physical address */
#define GL_W        768
#define GL_H        1024
#define GL_SWAP_MS  16
#define GL_PBUFFER  8192            /* largest pbuffer: what eglGetConfigAttrib says */

typedef struct GlCall {
    CPUARMState *env;
    CPUState *cs;
    struct GlThread *t;
    void *x;                /* the caller's context (GlCtx) */
    unsigned i;             /* the function, as an index of gl.name */
    uint32_t ret;
    uint32_t jump;          /* not 0: go on there instead of returning */
    uint32_t fault;         /* not 0: this address of the caller is not in memory yet; nothing was done */
} GlCall;

typedef void GlFn(GlCall *c);

typedef struct GlThread {
    uint32_t process;       /* the program it was last seen in */
    uint32_t ctx, draw, read;
    uint32_t egl_error;
    uint32_t buf_size;      /* of the last glBufferData, for glMapBufferOES */
    /* a call that goes on through functions of the unit itself */
    bool chain;
    int step;
    uint32_t ret_lr, ret_sp;
    uint32_t flip;          /* physical address of the buffer to show */
    /* glMapBuffer* under way: the buffer, and what its memory starts with */
    uint32_t map_ctx, map_buf, fill_len;
    uint8_t *fill;
} GlThread;

typedef struct GlSurface {
    uint32_t process;       /* the program that made it */
    bool dead;              /* destroyed, but still current somewhere */
    uint32_t w, h;
    void *host;             /* the PC's surface */
    bool window;
    uint32_t native;        /* a window: where its size and buffers are told */
    uint32_t buf[2];        /* a window's two buffers in the program's memory */
    int back;               /* the one to draw into next */
    unsigned frames;
    int32_t interval;       /* eglSwapInterval: kept, not acted on */
} GlSurface;

/* a context as EGL sees it; what OpenGL needs is in GlCtx (ihu_gles.h) */
typedef struct GlEctx {
    uint32_t version, process;
    bool dead;
} GlEctx;

enum { GL_STEP_RET1 = 1, GL_STEP_MAP, GL_STEP_OPEN, GL_STEP_FLIP };

static struct {
    bool on;
    int log;                        /* calls still to print */
    GHashTable *by_va;              /* address -> index in gltab, plus 1 */
    GHashTable *threads;            /* thread id -> GlThread */
    GHashTable *surfaces;           /* handle -> GlSurface */
    GHashTable *contexts;           /* handle -> GlEctx */
    const char *name[GL_NFN];
    uint32_t va[GL_NFN];
    GlFn *fn[GL_NFN];
    uint64_t count[GL_NFN];
    unsigned n;
    uint32_t next;                  /* next handle or object name */
    uint32_t ret1;                  /* stub: return 1 to the address on the stack */
    uint32_t cont;                  /* trap: a function of the unit has returned */
    uint32_t s_dtd;                 /* L"DTD1:" */
    GHashTable *dtd;                /* process id -> its handle of DTD1: */
    uint32_t s_egl_vendor, s_egl_version, s_egl_apis, s_egl_ext;
    uint32_t s_vendor, s_renderer, s_version, s_glsl, s_ext, s_empty;
    uint32_t s_version2, s_glsl2;   /* for a context of OpenGL ES 2; 0: no room */
    uint32_t s_exti[GL_MAXEXT];     /* the extensions one by one, for glGetStringi */
    unsigned n_ext;
    uint64_t swaps;
    /* work for the thread that owns the PC's contexts, done before its next call */
    bool reset;
    GArray *gone;                   /* ids of programs that have ended */
} gl;

/* ---- the caller's registers and memory ---- */

/*
 * n bytes from or to the caller's memory at a; the number done, which is
 * less than n if a page on the way is not there. Only memory is touched:
 * an address that leads to a device is refused, because a device's model
 * expects QEMU's big lock in the thread that calls it, and with more than
 * one processor this is the graphics thread, which does not hold it (the
 * processor that waits for us does). Nothing a program hands to OpenGL
 * lies in a device.
 */
static size_t gl_mem(GlCall *c, uint32_t a, void *buf, size_t n, bool write)
{
    uint8_t *p = buf;
    size_t done = 0;

    while (a && done < n) {
        uint32_t va = a + (uint32_t)done;
        TranslateForDebugResult tr;
        hwaddr page, l, xlat, ml;
        AddressSpace *as;
        MemoryRegion *mr;
        bool ram;

        if (!cpu_translate_for_debug(c->cs, va, &tr)) {
            break;
        }
        page = 1ull << MIN(tr.lg_page_size, 12);
        l = MIN(n - done, page - (tr.physaddr & (page - 1)));
        ml = l;
        as = cpu_get_address_space(c->cs,
                                   cpu_asidx_from_attrs(c->cs, tr.attrs));
        {
            RCU_READ_LOCK_GUARD();
            mr = address_space_translate(as, tr.physaddr, &xlat, &ml, write,
                                         tr.attrs);
            ram = ml >= l && memory_region_is_ram(mr) &&
                  !(write && (mr->readonly || mr->rom_device));
        }
        if (!ram || address_space_rw(as, tr.physaddr, tr.attrs, p + done, l,
                                     write) != MEMTX_OK) {
            break;
        }
        done += l;
    }
    return done;
}

static bool gl_read(GlCall *c, uint32_t a, void *buf, size_t n)
{
    return a && gl_mem(c, a, buf, n, false) == n;
}

static bool gl_write(GlCall *c, uint32_t a, const void *buf, size_t n)
{
    return a && gl_mem(c, a, (void *)buf, n, true) == n;
}

static uint32_t gl_arg(GlCall *c, int i)
{
    uint32_t v = 0;

    if (i < 4) {
        return c->env->regs[i];
    }
    gl_read(c, c->env->regs[13] + 4 * (i - 4), &v, 4);
    return v;
}

static void gl_put(GlCall *c, uint32_t a, uint32_t v)
{
    gl_write(c, a, &v, 4);
}

static void gl_putf(GlCall *c, uint32_t a, float f)
{
    gl_write(c, a, &f, 4);
}

static uint32_t gl_new(void)
{
    return ++gl.next;
}

static uint32_t gl_process(GlCall *c)
{
    uint32_t id = 0;

    gl_read(c, GL_KDATA_PROCESS(c), &id, 4);
    return id;
}

/*
 * Go on through a function of the unit itself (coredll): the caller's thread
 * runs it with these arguments and comes back to gl_continue(), which sees
 * the step and either starts the next function or returns to the caller.
 */
static void gl_guest_call(GlCall *c, uint32_t fn, int step, int nargs, ...)
{
    GlThread *t = c->t;
    uint32_t a[8] = { 0 }, sp;
    va_list ap;
    int i;

    va_start(ap, nargs);
    for (i = 0; i < nargs && i < 8; i++) {
        a[i] = va_arg(ap, uint32_t);
    }
    va_end(ap);
    if (!t->chain) {
        t->ret_lr = c->env->regs[14];
        t->ret_sp = c->env->regs[13];
    }
    /* 16 bytes below the caller's stack are ours to use, then the arguments */
    sp = t->ret_sp - 48;
    if (!gl_write(c, sp, &a[4], 16)) {
        return;
    }
    t->chain = true;
    t->step = step;
    c->env->regs[1] = a[1];
    c->env->regs[2] = a[2];
    c->env->regs[3] = a[3];
    c->env->regs[13] = sp;
    c->env->regs[14] = gl.cont;
    c->ret = a[0];
    c->jump = fn;
}

#include "ihu_gles.h"

/* ---- who owns what, and when it goes ---- */

static bool gl_is_current(uint32_t handle, bool surface)
{
    GHashTableIter it;
    gpointer v;

    g_hash_table_iter_init(&it, gl.threads);
    while (handle && g_hash_table_iter_next(&it, NULL, &v)) {
        GlThread *t = v;

        if (surface ? t->draw == handle || t->read == handle :
                      t->ctx == handle) {
            return true;
        }
    }
    return false;
}

static void gl_ctx_free(uint32_t handle)
{
    if (host.ok) {
        host_context_free(handle);
    }
    g_hash_table_remove(gl.contexts, GUINT_TO_POINTER(handle));
}

static void gl_surface_free(uint32_t handle)
{
    GlSurface *s = g_hash_table_lookup(gl.surfaces, GUINT_TO_POINTER(handle));

    if (s && s->host) {
        host_uncurrent();
        eglDestroySurface(host.dpy, s->host);
    }
    g_hash_table_remove(gl.surfaces, GUINT_TO_POINTER(handle));
}

/*
 * EGL's rule: what is current in some thread lives on, without a handle,
 * until it is released there.
 */
static void gl_ctx_destroy(uint32_t handle)
{
    GlEctx *e = g_hash_table_lookup(gl.contexts, GUINT_TO_POINTER(handle));

    if (e && gl_is_current(handle, false)) {
        e->dead = true;
    } else if (e) {
        gl_ctx_free(handle);
    }
}

static void gl_surface_destroy(uint32_t handle)
{
    GlSurface *s = g_hash_table_lookup(gl.surfaces, GUINT_TO_POINTER(handle));

    if (s && gl_is_current(handle, true)) {
        s->dead = true;
    } else if (s) {
        gl_surface_free(handle);
    }
}

/* a thread has let go of these: what waited for that goes now */
static void gl_released(uint32_t ctx, uint32_t draw, uint32_t read)
{
    GlEctx *e = g_hash_table_lookup(gl.contexts, GUINT_TO_POINTER(ctx));
    GlSurface *s;

    if (e && e->dead && !gl_is_current(ctx, false)) {
        gl_ctx_free(ctx);
    }
    s = g_hash_table_lookup(gl.surfaces, GUINT_TO_POINTER(draw));
    if (s && s->dead && !gl_is_current(draw, true)) {
        gl_surface_free(draw);
    }
    s = g_hash_table_lookup(gl.surfaces, GUINT_TO_POINTER(read));
    if (s && s->dead && !gl_is_current(read, true)) {
        gl_surface_free(read);
    }
}

static void gl_thread_release(GlThread *t)
{
    uint32_t ctx = t->ctx, draw = t->draw, read = t->read;

    t->ctx = t->draw = t->read = 0;
    gl_released(ctx, draw, read);
}

/*
 * All contexts and surfaces of a program go (eglTerminate); with `gone` the
 * program itself has ended, and its threads and its DTD1: handle go too.
 */
static void gl_process_drop(uint32_t pid, bool gone)
{
    GHashTableIter it;
    gpointer v;
    GList *keys, *l;

    if (gone) {
        g_hash_table_iter_init(&it, gl.threads);
        while (g_hash_table_iter_next(&it, NULL, &v)) {
            GlThread *t = v;

            if (t->process == pid) {
                g_free(t->fill);
                g_free(t);
                g_hash_table_iter_remove(&it);
            }
        }
        g_hash_table_remove(gl.dtd, GUINT_TO_POINTER(pid));
    }
    keys = g_hash_table_get_keys(gl.contexts);
    for (l = keys; l; l = l->next) {
        GlEctx *e = g_hash_table_lookup(gl.contexts, l->data);

        if (e && e->process == pid) {
            gl_ctx_destroy(GPOINTER_TO_UINT(l->data));
        }
    }
    g_list_free(keys);
    keys = g_hash_table_get_keys(gl.surfaces);
    for (l = keys; l; l = l->next) {
        GlSurface *s = g_hash_table_lookup(gl.surfaces, l->data);

        if (s && s->process == pid) {
            gl_surface_destroy(GPOINTER_TO_UINT(l->data));
        }
    }
    g_list_free(keys);
}

/* the unit starts anew: nothing of its first life is left, here or on the PC */
static void gl_drop_all(void)
{
    GHashTableIter it;
    gpointer v;
    GList *keys, *l;

    host_uncurrent();
    g_hash_table_iter_init(&it, gl.threads);
    while (g_hash_table_iter_next(&it, NULL, &v)) {
        GlThread *t = v;

        g_free(t->fill);
        g_free(t);
        g_hash_table_iter_remove(&it);
    }
    keys = g_hash_table_get_keys(gl.contexts);
    for (l = keys; l; l = l->next) {
        gl_ctx_free(GPOINTER_TO_UINT(l->data));
    }
    g_list_free(keys);
    keys = g_hash_table_get_keys(gl.surfaces);
    for (l = keys; l; l = l->next) {
        gl_surface_free(GPOINTER_TO_UINT(l->data));
    }
    g_list_free(keys);
    g_hash_table_remove_all(gl.dtd);
}

/*
 * What was asked for from another thread (gl_reset, gl_process_gone). The
 * PC's contexts belong to the thread that does the calls, so it is done
 * there, before the next call.
 */
static void gl_pending(void)
{
    if (gl.reset) {
        gl.reset = false;
        g_array_set_size(gl.gone, 0);
        gl_drop_all();
    }
    while (gl.gone->len) {
        uint32_t pid = g_array_index(gl.gone, uint32_t, gl.gone->len - 1);

        g_array_set_size(gl.gone, gl.gone->len - 1);
        gl_process_drop(pid, true);
    }
}

/* ---- EGL ---- */

static void egl_true(GlCall *c)
{
    c->t->egl_error = EGL_SUCCESS;
    c->ret = 1;
}

/* the call fails: 0 (EGL_FALSE, or no handle) and the reason for eglGetError */
static void egl_fail(GlCall *c, uint32_t error)
{
    c->t->egl_error = error;
    c->ret = 0;
}

static void egl_GetError(GlCall *c)
{
    c->ret = c->t->egl_error;
    c->t->egl_error = EGL_SUCCESS;
}

static void egl_GetDisplay(GlCall *c)
{
    egl_true(c);
}

static void egl_Initialize(GlCall *c)
{
    gl_put(c, gl_arg(c, 1), 1);
    gl_put(c, gl_arg(c, 2), 4);
    egl_true(c);
}

/*
 * The display's end for this program: its contexts and surfaces go, those
 * current in a thread when they are released there.
 */
static void egl_Terminate(GlCall *c)
{
    gl_process_drop(gl_process(c), false);
    egl_true(c);
}

static void egl_QueryString(GlCall *c)
{
    switch (gl_arg(c, 1)) {
    case 0x3053: c->ret = gl.s_egl_vendor; break;
    case 0x3054: c->ret = gl.s_egl_version; break;
    case 0x3055: c->ret = gl.s_egl_ext; break;
    case 0x308d: c->ret = gl.s_egl_apis; break;
    default: egl_fail(c, EGL_BAD_PARAMETER); return;
    }
    c->t->egl_error = EGL_SUCCESS;
}

/* the attributes of a configuration that EGL 1.4 knows */
static bool egl_config_attr(uint32_t name)
{
    return name >= 0x3020 && name <= 0x3042;
}

/* one configuration, number 1: what Qt's screen plugin and the unit ask for */
static void egl_configs(GlCall *c, bool match, uint32_t list, uint32_t size,
                        uint32_t num)
{
    if (!num) {
        egl_fail(c, EGL_BAD_PARAMETER);
        return;
    }
    if (match && list && (int32_t)size > 0) {
        gl_put(c, list, 1);
    }
    gl_put(c, num, match ? 1 : 0);
    egl_true(c);
}

static void egl_GetConfigs(GlCall *c)
{
    egl_configs(c, true, gl_arg(c, 1), gl_arg(c, 2), gl_arg(c, 3));
}

/*
 * The one configuration is 8 bits a colour with alpha, 24 of depth, 8 of
 * stencil, for windows, pbuffers and pixmaps, for OpenGL ES 1 to 3. It is
 * offered if what is asked for fits into that; a wish for samples or the
 * like does not rule it out, since the unit's programs must get one.
 * A name EGL does not know is an error, as on the unit.
 */
static void egl_ChooseConfig(GlCall *c)
{
    uint32_t attribs = gl_arg(c, 1), k, v;
    bool match = true;
    int n;

    for (n = 0; attribs; n++) {
        if (!gl_read(c, attribs + 8 * n, &k, 4) || k == 0x3038) {
            break;
        }
        if (n == GL_MAXPAIRS || !egl_config_attr(k) ||
            !gl_read(c, attribs + 8 * n + 4, &v, 4)) {
            egl_fail(c, EGL_BAD_ATTRIBUTE);
            return;
        }
        if (v == 0xffffffffu) {         /* EGL_DONT_CARE */
            continue;
        }
        switch (k) {
        case 0x3020: match &= (int32_t)v <= 32; break;      /* BUFFER_SIZE */
        case 0x3021: case 0x3022: case 0x3023: case 0x3024:
            match &= (int32_t)v <= 8;
            break;
        case 0x3025: match &= (int32_t)v <= 24; break;      /* DEPTH_SIZE */
        case 0x3026: match &= (int32_t)v <= 8; break;       /* STENCIL_SIZE */
        case 0x3028: match &= v == 1; break;                /* CONFIG_ID */
        /* SURFACE_TYPE: ours, and the two bits that only say how a swap behaves */
        case 0x3033: match &= !(v & ~0x607u); break;
        case 0x303d: case 0x303e: match &= (int32_t)v <= 0; break;  /* luminance, alpha mask */
        case 0x303f: match &= v == 0x308e; break;           /* COLOR_BUFFER_TYPE: RGB */
        case 0x3040: match &= !(v & ~0x45u); break;         /* RENDERABLE_TYPE */
        }
    }
    egl_configs(c, match, gl_arg(c, 2), gl_arg(c, 3), gl_arg(c, 4));
}

static void egl_GetConfigAttrib(GlCall *c)
{
    uint32_t v;

    if (!egl_config_attr(gl_arg(c, 2))) {
        egl_fail(c, EGL_BAD_ATTRIBUTE);
        return;
    }
    switch (gl_arg(c, 2)) {
    case 0x3020: v = 32; break;             /* BUFFER_SIZE */
    case 0x3021: case 0x3022: case 0x3023: case 0x3024: v = 8; break;
    case 0x3025: v = 24; break;             /* DEPTH_SIZE */
    case 0x3026: v = 8; break;              /* STENCIL_SIZE */
    case 0x3027: v = 0x3038; break;         /* CONFIG_CAVEAT: NONE */
    case 0x3028: v = 1; break;              /* CONFIG_ID */
    case 0x302a: case 0x302b: v = GL_PBUFFER; break;    /* MAX_PBUFFER_HEIGHT, PIXELS */
    case 0x302c: v = GL_PBUFFER; break;     /* MAX_PBUFFER_WIDTH */
    case 0x302d: v = 1; break;              /* NATIVE_RENDERABLE */
    case 0x3033: v = 7; break;              /* SURFACE_TYPE: window, pbuffer, pixmap */
    case 0x3034: v = 0x3038; break;         /* TRANSPARENT_TYPE: NONE */
    case 0x3039: case 0x303a: v = 1; break; /* BIND_TO_TEXTURE_RGB, RGBA */
    case 0x303b: v = 0; break;              /* MIN_SWAP_INTERVAL */
    case 0x303c: v = 10; break;             /* MAX_SWAP_INTERVAL */
    case 0x303f: v = 0x308e; break;         /* COLOR_BUFFER_TYPE: RGB */
    case 0x3040: case 0x3042: v = 0x45; break;  /* RENDERABLE_TYPE, CONFORMANT: ES 1, 2, 3 */
    default: v = 0; break;                  /* samples, level, masks */
    }
    gl_put(c, gl_arg(c, 3), v);
    egl_true(c);
}

static void egl_surface(GlCall *c, uint32_t attribs, uint32_t native,
                        bool window)
{
    uint32_t w = GL_W, h = GL_H, win[4], k, v;
    GlSurface *s;
    int n;

    for (n = 0; !native && attribs; n++) {
        if (!gl_read(c, attribs + 8 * n, &k, 4) || k == 0x3038) {
            break;
        }
        if (n == GL_MAXPAIRS || !gl_read(c, attribs + 8 * n + 4, &v, 4)) {
            egl_fail(c, EGL_BAD_ATTRIBUTE);
            return;
        }
        if (k == 0x3057) {
            w = v;
        } else if (k == 0x3056) {
            h = v;
        }
    }
    if ((int32_t)w < 0 || (int32_t)h < 0) {
        egl_fail(c, EGL_BAD_PARAMETER);
        return;
    }
    if (w > GL_PBUFFER || h > GL_PBUFFER) {
        egl_fail(c, EGL_BAD_ALLOC);
        return;
    }
    s = g_new0(GlSurface, 1);
    s->process = gl_process(c);
    s->w = w;
    s->h = h;
    /*
     * A window of wsegl_usermem.dll: width, height, the buffer on show and
     * the other one. A native window that is something else gets a surface
     * all the same, one that is drawn into and never shown: so it was
     * before, and a program whose window is not understood still runs.
     */
    if (window && gl_read(c, native, win, 16) && win[0] - 1 < 4096 &&
        win[1] - 1 < 4096) {
        s->window = true;
        s->native = native;
        s->w = win[0];
        s->h = win[1];
        s->buf[0] = win[2];
        s->buf[1] = win[3];
        s->back = 1;
    }
    if (host.ok) {
        s->host = host_surface(s->w, s->h);
        if (!s->host) {
            g_free(s);
            egl_fail(c, EGL_BAD_ALLOC);
            return;
        }
    }
    c->ret = gl_new();
    g_hash_table_insert(gl.surfaces, GUINT_TO_POINTER(c->ret), s);
    c->t->egl_error = EGL_SUCCESS;
    if (gl.log > 0 && native) {
        uint32_t d[8] = { 0 };

        gl_read(c, native, d, 32);
        fprintf(stderr, "gl surface %x: %s %ux%u native %08x: %x %x %x %x "
                "%x %x %x %x\n", c->ret, window ? "window" : "pixmap", s->w,
                s->h, native, d[0], d[1], d[2], d[3], d[4], d[5], d[6], d[7]);
    }
}

static void egl_CreateWindowSurface(GlCall *c)
{
    egl_surface(c, gl_arg(c, 3), gl_arg(c, 2), true);
}

static void egl_CreatePbufferSurface(GlCall *c)
{
    egl_surface(c, gl_arg(c, 2), 0, false);
}

static void egl_CreatePixmapSurface(GlCall *c)
{
    egl_surface(c, gl_arg(c, 3), gl_arg(c, 2), false);
}

static void egl_CreatePbufferFromClientBuffer(GlCall *c)
{
    egl_surface(c, gl_arg(c, 4), 0, false);
}

static void egl_DestroySurface(GlCall *c)
{
    GlSurface *s = g_hash_table_lookup(gl.surfaces,
                                       GUINT_TO_POINTER(gl_arg(c, 1)));

    if (!s || s->dead) {
        egl_fail(c, EGL_BAD_SURFACE);
        return;
    }
    gl_surface_destroy(gl_arg(c, 1));
    egl_true(c);
}

static void egl_DestroyContext(GlCall *c)
{
    GlEctx *e = g_hash_table_lookup(gl.contexts,
                                    GUINT_TO_POINTER(gl_arg(c, 1)));

    if (!e || e->dead) {
        egl_fail(c, EGL_BAD_CONTEXT);
        return;
    }
    gl_ctx_destroy(gl_arg(c, 1));
    egl_true(c);
}

static void egl_QuerySurface(GlCall *c)
{
    GlSurface *s = g_hash_table_lookup(gl.surfaces,
                                       GUINT_TO_POINTER(gl_arg(c, 1)));
    uint32_t name = gl_arg(c, 2), v;

    if (!s) {
        egl_fail(c, EGL_BAD_SURFACE);
        return;
    }
    switch (name) {
    case 0x3057: v = s->w; break;
    case 0x3056: v = s->h; break;
    case 0x3028: v = 1; break;              /* CONFIG_ID */
    case 0x3086: v = 0x3084; break;         /* RENDER_BUFFER: BACK_BUFFER */
    case 0x3093: v = 0x3095; break;         /* SWAP_BEHAVIOR: BUFFER_DESTROYED */
    default:
        /* LARGEST_PBUFFER, and the texture, resolution and VG attributes */
        if (name != 0x3058 && (name < 0x3080 || name > 0x3099)) {
            egl_fail(c, EGL_BAD_ATTRIBUTE);
            return;
        }
        v = 0;
        break;
    }
    gl_put(c, gl_arg(c, 3), v);
    egl_true(c);
}

static void egl_CreateContext(GlCall *c)
{
    uint32_t attribs = gl_arg(c, 3), version = 1, k, v;
    GlEctx *e;
    int n;

    for (n = 0; attribs; n++) {
        if (!gl_read(c, attribs + 8 * n, &k, 4) || k == 0x3038) {
            break;
        }
        if (n == GL_MAXPAIRS || !gl_read(c, attribs + 8 * n + 4, &v, 4)) {
            egl_fail(c, EGL_BAD_ATTRIBUTE);
            return;
        }
        if (k == 0x3098) {
            version = v;
        }
    }
    c->ret = gl_new();
    if (host.ok && !host_context(c->ret, version, gl_arg(c, 2))) {
        egl_fail(c, EGL_BAD_ALLOC);
        return;
    }
    e = g_new0(GlEctx, 1);
    e->version = version;
    e->process = gl_process(c);
    g_hash_table_insert(gl.contexts, GUINT_TO_POINTER(c->ret), e);
    c->t->egl_error = EGL_SUCCESS;
}

/*
 * The PC's context is made current when the thread's next OpenGL call
 * comes (gl_current). A context without surfaces is taken, as the PC does.
 */
static void egl_MakeCurrent(GlCall *c)
{
    uint32_t draw = gl_arg(c, 1), read = gl_arg(c, 2), ctx = gl_arg(c, 3);
    GlThread *t = c->t;
    uint32_t was[3] = { t->ctx, t->draw, t->read };
    GlEctx *e = g_hash_table_lookup(gl.contexts, GUINT_TO_POINTER(ctx));
    GlSurface *d = g_hash_table_lookup(gl.surfaces, GUINT_TO_POINTER(draw));
    GlSurface *r = g_hash_table_lookup(gl.surfaces, GUINT_TO_POINTER(read));

    if (!ctx && (draw || read)) {
        egl_fail(c, EGL_BAD_MATCH);
        return;
    }
    /* what was destroyed has no handle any more, unless it is this thread's */
    if (ctx && (!e || (e->dead && ctx != t->ctx))) {
        egl_fail(c, EGL_BAD_CONTEXT);
        return;
    }
    if ((draw && (!d || (d->dead && draw != t->draw && draw != t->read))) ||
        (read && (!r || (r->dead && read != t->draw && read != t->read)))) {
        egl_fail(c, EGL_BAD_SURFACE);
        return;
    }
    t->ctx = ctx;
    t->draw = draw;
    t->read = read;
    gl_released(was[0], was[1], was[2]);
    egl_true(c);
}

static void egl_GetCurrentContext(GlCall *c)
{
    c->ret = c->t->ctx;
}

static void egl_GetCurrentSurface(GlCall *c)
{
    c->ret = gl_arg(c, 0) == 0x305a ? c->t->read : c->t->draw;
}

static void egl_GetCurrentDisplay(GlCall *c)
{
    c->ret = c->t->ctx ? 1 : 0;
}

static void egl_QueryContext(GlCall *c)
{
    GlEctx *e = g_hash_table_lookup(gl.contexts,
                                    GUINT_TO_POINTER(gl_arg(c, 1)));
    uint32_t v;

    if (!e) {
        egl_fail(c, EGL_BAD_CONTEXT);
        return;
    }
    switch (gl_arg(c, 2)) {
    case 0x3028: v = 1; break;
    case 0x3097: v = 0x30a0; break;         /* CONTEXT_CLIENT_TYPE: OPENGL_ES_API */
    case 0x3098: v = e->version; break;
    case 0x3086: v = 0x3084; break;
    default: egl_fail(c, EGL_BAD_ATTRIBUTE); return;
    }
    gl_put(c, gl_arg(c, 3), v);
    egl_true(c);
}

static void egl_QueryAPI(GlCall *c)
{
    c->ret = 0x30a0;
}

/* the thread is done with EGL: nothing of it is kept */
static void egl_ReleaseThread(GlCall *c)
{
    gl_thread_release(c->t);
    egl_true(c);
}

/* how many frames a swap waits for. Kept for the asking; no swap waits here. */
static void egl_SwapInterval(GlCall *c)
{
    GlSurface *s = g_hash_table_lookup(gl.surfaces,
                                       GUINT_TO_POINTER(c->t->draw));

    if (s) {
        s->interval = MIN(MAX((int32_t)gl_arg(c, 1), 0), 10);
    }
    egl_true(c);
}

static void egl_CreateImageKHR(GlCall *c)
{
    c->ret = gl_new();
    c->t->egl_error = EGL_SUCCESS;
}

static void egl_ClientWaitSyncKHR(GlCall *c)
{
    c->ret = 0x30f6;                        /* CONDITION_SATISFIED */
}

static void egl_GetSyncAttribKHR(GlCall *c)
{
    gl_put(c, gl_arg(c, 3), gl_arg(c, 2) == 0x30f1 ? 0x30f2 : 0);  /* signaled */
    egl_true(c);
}

/* by name: an export, an export without its OES or EXT ending, or an extra */
static void egl_GetProcAddress(GlCall *c)
{
    char name[64] = "";
    unsigned i, n;

    /* as much of the name as is there: it may end at the end of a page */
    gl_mem(c, gl_arg(c, 0), name, sizeof(name) - 1, false);
    for (n = strlen(name); ; n -= 3) {
        for (i = 0; i < gl.n; i++) {
            if (!strncmp(gl.name[i], name, n) && !gl.name[i][n]) {
                c->ret = gl.va[i];
                return;
            }
        }
        if (n != strlen(name) || n < 6 || (strcmp(name + n - 3, "OES") &&
                                           strcmp(name + n - 3, "EXT"))) {
            break;
        }
    }
    warn_report("ihu-gl: eglGetProcAddress(%s): no such function", name);
}

/*
 * The end of a picture. Without the PC's OpenGL nothing was drawn, and the
 * caller is only sent through Sleep() of coredll so that a drawing loop does
 * not take the whole processor.
 *
 * With it: the picture is read back and written into the window's back
 * buffer in the unit's frame memory, as the chip would have left it. Then
 * the caller's thread asks the unit's display driver to show that buffer,
 * the request the unit's own graphics driver sends at this point
 * (DeviceIoControl(DTD1:, 0x800000a4, physical address)). The driver flips
 * the plane that owns the buffer and does its own bookkeeping.
 */
static void gl_flip(GlCall *c, uint32_t handle)
{
    uint32_t base = c->t->chain ? c->t->ret_sp : c->env->regs[13];
    uint32_t in[2] = { c->t->flip, 0 };

    if (gl_write(c, base - 16, in, 8)) {
        gl_guest_call(c, GLTAB_DEVICEIOCONTROL, GL_STEP_FLIP, 8, handle,
                      GL_DTD_FLIP, base - 16, 4, 0, 0, base - 12, 0);
    }
}

/*
 * After a swap the unit's back buffer holds nothing a program may count on
 * (EGL_BUFFER_DESTROYED is what it is told); the PC's would still hold the
 * last picture, and a program that draws only what changed would look right
 * here alone. So the colours are wiped, in a colour that is seen.
 */
static void gl_back_gone(void)
{
    GLint fb = 0;
    GLfloat was[4];
    GLboolean mask[4], scissor, discard;

    if (!host.strict) {
        return;
    }
    glGetIntegerv(GL_DRAW_FRAMEBUFFER_BINDING, &fb);
    glGetFloatv(GL_COLOR_CLEAR_VALUE, was);
    glGetBooleanv(GL_COLOR_WRITEMASK, mask);
    scissor = glIsEnabled(GL_SCISSOR_TEST);
    discard = glIsEnabled(GL_RASTERIZER_DISCARD);
    glBindFramebuffer(GL_DRAW_FRAMEBUFFER, 0);
    if (scissor) {
        glDisable(GL_SCISSOR_TEST);
    }
    if (discard) {
        glDisable(GL_RASTERIZER_DISCARD);
    }
    glColorMask(1, 1, 1, 1);
    glClearColor(1, 0, 1, 1);
    glClear(GL_COLOR_BUFFER_BIT);
    glClearColor(was[0], was[1], was[2], was[3]);
    glColorMask(mask[0], mask[1], mask[2], mask[3]);
    if (discard) {
        glEnable(GL_RASTERIZER_DISCARD);
    }
    if (scissor) {
        glEnable(GL_SCISSOR_TEST);
    }
    glBindFramebuffer(GL_DRAW_FRAMEBUFFER, fb);
}

/*
 * The finished picture of the surface that is current on the PC, into the
 * window's back buffer. The program's own settings for reading pixels are
 * not ours: every one that differs from what we need is set for the read
 * and put back, and the picture is taken from the surface's back buffer
 * whatever the program reads from.
 */
static void gl_readback(GlCall *c, GlSurface *s, uint32_t handle)
{
    size_t n = (size_t)s->w * s->h * 4;
    g_autofree uint8_t *in = g_try_malloc(n), *out = g_try_malloc(n);
    GlCtx *cx = c->x;
    GLint fb = 0, pack = 0, from = GL_BACK;
    uint32_t x, y;

    if (!in || !out) {
        return;
    }
    glGetIntegerv(GL_READ_FRAMEBUFFER_BINDING, &fb);
    glGetIntegerv(GL_PIXEL_PACK_BUFFER_BINDING, &pack);
    glBindFramebuffer(GL_READ_FRAMEBUFFER, 0);
    glBindBuffer(GL_PIXEL_PACK_BUFFER, 0);
    glGetIntegerv(GL_READ_BUFFER, &from);
    if (from != GL_BACK) {
        glReadBuffer(GL_BACK);
    }
    glPixelStorei(GL_PACK_ALIGNMENT, 1);
    if (cx->pack.row_length) {
        glPixelStorei(GL_PACK_ROW_LENGTH, 0);
    }
    if (cx->pack.skip_rows) {
        glPixelStorei(GL_PACK_SKIP_ROWS, 0);
    }
    if (cx->pack.skip_pixels) {
        glPixelStorei(GL_PACK_SKIP_PIXELS, 0);
    }
    glReadPixels(0, 0, s->w, s->h, GL_RGBA, GL_UNSIGNED_BYTE, in);
    glPixelStorei(GL_PACK_ALIGNMENT, cx->pack.align);
    if (cx->pack.row_length) {
        glPixelStorei(GL_PACK_ROW_LENGTH, cx->pack.row_length);
    }
    if (cx->pack.skip_rows) {
        glPixelStorei(GL_PACK_SKIP_ROWS, cx->pack.skip_rows);
    }
    if (cx->pack.skip_pixels) {
        glPixelStorei(GL_PACK_SKIP_PIXELS, cx->pack.skip_pixels);
    }
    if (from != GL_BACK) {
        glReadBuffer(from);
    }
    glBindBuffer(GL_PIXEL_PACK_BUFFER, pack);
    glBindFramebuffer(GL_READ_FRAMEBUFFER, fb);
    /* OpenGL's first row is the lowest; the plane wants blue first */
    for (y = 0; y < s->h; y++) {
        const uint8_t *i = in + (size_t)(s->h - 1 - y) * s->w * 4;
        uint8_t *o = out + (size_t)y * s->w * 4;

        for (x = 0; x < s->w; x++, i += 4, o += 4) {
            o[0] = i[2];
            o[1] = i[1];
            o[2] = i[0];
            o[3] = i[3];
        }
    }
    if (host.dump && (s->frames < 3 || s->frames % 60 == 0)) {
        g_autofree char *path = g_strdup_printf("%s/frame-%x-%u.bgra",
                                    host.dump, handle, s->frames);

        g_file_set_contents(path, (char *)out, n, NULL);
    }
    s->frames++;
    if (s->buf[s->back] && !gl_write(c, s->buf[s->back], out, n)) {
        gl_warn(c, "cannot write the window's buffer");
    }
}

/*
 * A window that was given another size or other buffers since its surface
 * was made (an app's tile that goes to full screen): take them over. The
 * picture drawn for the old size is dropped.
 */
static bool gl_window_changed(GlCall *c, GlSurface *s)
{
    uint32_t win[4];

    if (!s->window || !gl_read(c, s->native, win, 16) ||
        win[0] - 1 >= 4096 || win[1] - 1 >= 4096 ||
        (win[0] == s->w && win[1] == s->h && win[2] == s->buf[0] &&
         win[3] == s->buf[1])) {
        return false;
    }
    if (gl.log > 0) {
        fprintf(stderr, "gl window %ux%u -> %ux%u, buffers %x %x -> %x %x\n",
                s->w, s->h, win[0], win[1], s->buf[0], s->buf[1], win[2],
                win[3]);
    }
    if (host.ok && (win[0] != s->w || win[1] != s->h)) {
        host_uncurrent();
        if (s->host) {
            eglDestroySurface(host.dpy, s->host);
        }
        s->host = host_surface(win[0], win[1]);
        if (!s->host) {
            gl_warn(c, "the PC gives no surface of the window's new size");
        }
    }
    s->w = win[0];
    s->h = win[1];
    s->buf[0] = win[2];
    s->buf[1] = win[3];
    s->back = 1;
    return true;
}

static void egl_SwapBuffers(GlCall *c)
{
    uint32_t handle = gl_arg(c, 1);
    GlSurface *s = g_hash_table_lookup(gl.surfaces, GUINT_TO_POINTER(handle));
    TranslateForDebugResult tr;
    uint32_t dtd, va;

    gl.swaps++;
    egl_true(c);
    if (!host.ok) {
        uint32_t frame[2] = { 0, c->env->regs[14] };
        uint32_t sp = c->env->regs[13] - 8;

        if (gl_write(c, sp, frame, 8)) {
            c->env->regs[13] = sp;
            c->env->regs[14] = gl.ret1;
            c->ret = GL_SWAP_MS;
            c->jump = GLTAB_SLEEP;
        }
        return;
    }
    if (!s) {
        egl_fail(c, EGL_BAD_SURFACE);
        return;
    }
    /* a pbuffer or pixmap has nothing to show: the swap is done */
    if (!s->window || gl_window_changed(c, s) || !s->host ||
        !gl_current(c)) {
        return;
    }
    /*
     * The picture is the one of the surface the call names. That is the
     * thread's draw surface as a rule; if it is not, or the thread reads
     * from another one, the named surface is made current for the read and
     * the thread's own come back with its next call.
     */
    if (handle != c->t->draw || c->t->read != c->t->draw) {
        host.cur_ctx = 0;
        if (!eglMakeCurrent(host.dpy, s->host, s->host,
                            ((GlCtx *)c->x)->host)) {
            return;
        }
    }
    gl_readback(c, s, handle);
    gl_back_gone();
    va = s->buf[s->back];
    if (!va || !cpu_translate_for_debug(c->cs, va, &tr)) {
        return;
    }
    s->back ^= 1;
    c->t->flip = (tr.physaddr & ~0xfffu) | (va & 0xfff);
    dtd = GPOINTER_TO_UINT(g_hash_table_lookup(gl.dtd,
                                    GUINT_TO_POINTER(gl_process(c))));
    if (dtd) {
        gl_flip(c, dtd);
    } else {
        gl_guest_call(c, GLTAB_CREATEFILEW, GL_STEP_OPEN, 7, gl.s_dtd,
                      0xc0000000u, 3, 0, 3, 0, 0);
    }
}

/* a function of the unit, called by gl_guest_call(), has returned */
static void gl_continue(GlCall *c)
{
    GlThread *t = c->t;
    uint32_t r0 = c->env->regs[0];
    int step = t->step;

    t->step = 0;
    c->ret = 1;
    switch (step) {
    case GL_STEP_MAP:
        gl_map_done(c, r0);
        break;
    case GL_STEP_OPEN:
        if (r0 && r0 != 0xffffffffu) {
            g_hash_table_insert(gl.dtd, GUINT_TO_POINTER(gl_process(c)),
                                GUINT_TO_POINTER(r0));
            gl_flip(c, r0);
        } else {
            gl_warn(c, "the program cannot open DTD1:");
        }
        break;
    case GL_STEP_FLIP:
        if (!r0) {
            /*
             * The handle may be one of a program that has ended and whose
             * number another one has now: the next swap opens DTD1: anew.
             */
            g_hash_table_remove(gl.dtd, GUINT_TO_POINTER(gl_process(c)));
            gl_warn(c, "DTD1: refused to show the buffer");
        }
        break;
    }
    if (!t->step) {
        /* nothing more to run: back to the caller of the first function */
        t->chain = false;
        c->env->regs[13] = t->ret_sp;
        c->jump = t->ret_lr;
    }
}

/* ---- OpenGL ES ---- */

static void gl_one(GlCall *c)
{
    c->ret = 1;
}

static void gl_name(GlCall *c)
{
    c->ret = gl_new();
}

static void gl_Gen(GlCall *c)
{
    uint32_t n = gl_arg(c, 0), a = gl_arg(c, 1), i;

    for (i = 0; i < n && i < 65536; i++) {
        gl_put(c, a + 4 * i, gl_new());
    }
}

/*
 * The texts are the unit's. A context made for OpenGL ES 2 says so, as the
 * unit's driver does, if the image had room for the two texts.
 */
static void gl_GetString(GlCall *c)
{
    GlEctx *e = g_hash_table_lookup(gl.contexts, GUINT_TO_POINTER(c->t->ctx));
    bool two = e && e->version == 2 && gl.s_version2 && gl.s_glsl2;

    switch (gl_arg(c, 0)) {
    case 0x1f00: c->ret = gl.s_vendor; break;
    case 0x1f01: c->ret = gl.s_renderer; break;
    case 0x1f02: c->ret = two ? gl.s_version2 : gl.s_version; break;
    case 0x1f03: c->ret = gl.s_ext; break;
    case 0x8b8c: c->ret = two ? gl.s_glsl2 : gl.s_glsl; break;
    default:
        c->ret = 0;
        if (host.ok) {
            gl_err(c, GL_INVALID_ENUM);
        }
        break;
    }
}

/* the extensions of glGetString one by one; GL_NUM_EXTENSIONS is their number */
static void gl_GetStringi(GlCall *c)
{
    if (gl_arg(c, 0) == 0x1f03 && gl_arg(c, 1) < gl.n_ext) {
        c->ret = gl.s_exti[gl_arg(c, 1)];
    } else {
        c->ret = 0;
        if (host.ok) {
            gl_err(c, gl_arg(c, 0) == 0x1f03 ? GL_INVALID_VALUE :
                                               GL_INVALID_ENUM);
        }
    }
}

static void gl_size(GlCall *c, uint32_t *w, uint32_t *h)
{
    GlSurface *s = g_hash_table_lookup(gl.surfaces,
                                       GUINT_TO_POINTER(c->t->draw));

    *w = s ? s->w : GL_W;
    *h = s ? s->h : GL_H;
}

/* the limits of the unit's driver (read from the driver); all else is 0 */
static int gl_integers(GlCall *c, uint32_t name, uint32_t v[4])
{
    v[0] = v[1] = v[2] = v[3] = 0;
    switch (name) {
    case 0x0d33: case 0x851c: case 0x84e8: v[0] = 8192; return 1;
    case 0x8073: case 0x88ff: v[0] = 2048; return 1;    /* 3D, array layers */
    case 0x0d3a: v[0] = v[1] = 8192; return 2;          /* MAX_VIEWPORT_DIMS */
    case 0x8869: v[0] = 16; return 1;                   /* MAX_VERTEX_ATTRIBS */
    case 0x8872: case 0x8b4c: v[0] = 16; return 1;      /* texture units */
    case 0x8b4d: v[0] = 32; return 1;
    case 0x8dfb: v[0] = 256; return 1;                  /* vertex uniform vectors */
    case 0x8dfd: v[0] = 224; return 1;                  /* fragment uniform vectors */
    case 0x8b4a: v[0] = 1024; return 1;
    case 0x8b49: v[0] = 896; return 1;
    case 0x8dfc: v[0] = 16; return 1;                   /* MAX_VARYING_VECTORS */
    case 0x8824: case 0x8cdf: case 0x8d57: v[0] = 8; return 1;
    case 0x821b: v[0] = 3; return 1;                    /* MAJOR_VERSION */
    case 0x821d: v[0] = gl.n_ext; return 1;             /* NUM_EXTENSIONS */
    case 0x0d52: case 0x0d53: case 0x0d54: case 0x0d55: v[0] = 8; return 1;
    case 0x0d56: v[0] = 24; return 1;
    case 0x0d57: v[0] = 8; return 1;
    case 0x0ba2: case 0x0c10: gl_size(c, &v[2], &v[3]); return 4;
    case 0x8b9a: v[0] = 0x1401; return 1;               /* read type: UNSIGNED_BYTE */
    case 0x8b9b: v[0] = 0x1908; return 1;               /* read format: RGBA */
    case 0x84e0: v[0] = 0x84c0; return 1;               /* ACTIVE_TEXTURE */
    case 0x0cf5: case 0x0d05: v[0] = 4; return 1;       /* alignments */
    case 0x0b21: v[0] = 1; return 1;                    /* LINE_WIDTH */
    case 0x846d: case 0x846e: v[0] = v[1] = 1; return 2;    /* size ranges */
    case 0x84ff: v[0] = 1; return 1;                    /* MAX_TEXTURE_MAX_ANISOTROPY */
    default: return 1;
    }
}

static void gl_GetIntegerv(GlCall *c)
{
    uint32_t v[4];
    int n = gl_integers(c, gl_arg(c, 0), v);

    gl_write(c, gl_arg(c, 1), v, 4 * n);
}

static void gl_GetFloatv(GlCall *c)
{
    uint32_t v[4], a = gl_arg(c, 1);
    int n = gl_integers(c, gl_arg(c, 0), v), i;

    for (i = 0; i < n; i++) {
        gl_putf(c, a + 4 * i, v[i]);
    }
}

static void gl_GetBooleanv(GlCall *c)
{
    uint32_t v[4], a = gl_arg(c, 1);
    int n = gl_integers(c, gl_arg(c, 0), v), i;

    for (i = 0; i < n; i++) {
        uint8_t b = v[i] != 0;

        gl_write(c, a + i, &b, 1);
    }
}

static void gl_GetInteger64v(GlCall *c)
{
    uint32_t v[4], a = gl_arg(c, 1);
    int n = gl_integers(c, gl_arg(c, 0), v), i;

    for (i = 0; i < n; i++) {
        uint64_t q = v[i];

        gl_write(c, a + 8 * i, &q, 8);
    }
}

/* answers with one number in the third argument */
static void gl_zero3(GlCall *c)
{
    gl_put(c, gl_arg(c, 2), 0);
}

static void gl_GetShaderiv(GlCall *c)
{
    uint32_t name = gl_arg(c, 1);

    gl_put(c, gl_arg(c, 2), name == 0x8b81 ? 1 :        /* COMPILE_STATUS */
                            name == 0x8b4f ? 0x8b31 : 0);   /* SHADER_TYPE */
}

static void gl_GetProgramiv(GlCall *c)
{
    uint32_t name = gl_arg(c, 1);

    /* linked and valid, with no uniforms or attributes to list */
    gl_put(c, gl_arg(c, 2), name == 0x8b82 || name == 0x8b83);
}

static void gl_GetInfoLog(GlCall *c)
{
    uint8_t z = 0;

    gl_put(c, gl_arg(c, 2), 0);
    if ((int32_t)gl_arg(c, 1) > 0) {
        gl_write(c, gl_arg(c, 3), &z, 1);
    }
}

static void gl_GetShaderPrecisionFormat(GlCall *c)
{
    bool is_float = gl_arg(c, 1) < 0x8df3;
    uint32_t range[2] = { is_float ? 127 : 31, is_float ? 127 : 30 };

    gl_write(c, gl_arg(c, 2), range, 8);
    gl_put(c, gl_arg(c, 3), is_float ? 23 : 0);
}

static void gl_GetLocation(GlCall *c)
{
    char name[64] = "";
    uint32_t h = 0;
    int i;

    /* the same name gets the same place; a program has few of them */
    gl_mem(c, gl_arg(c, 1), name, sizeof(name) - 1, false);
    for (i = 0; name[i]; i++) {
        h = h * 31 + (uint8_t)name[i];
    }
    c->ret = h % 16;
}

static void gl_CheckFramebufferStatus(GlCall *c)
{
    c->ret = 0x8cd5;
}

static void gl_ClientWaitSync(GlCall *c)
{
    c->ret = 0x911a;                        /* ALREADY_SIGNALED */
}

static void gl_BufferData(GlCall *c)
{
    c->t->buf_size = gl_arg(c, 1);
}

/* memory for the program to write into: malloc() of coredll, never freed */
static void gl_MapBufferRange(GlCall *c)
{
    c->ret = MAX(gl_arg(c, 2), 16);
    c->jump = GLTAB_MALLOC;
}

static void gl_MapBufferOES(GlCall *c)
{
    c->ret = MAX(c->t->buf_size, 16);
    c->jump = GLTAB_MALLOC;
}

static const struct { const char *name; GlFn *fn; } gl_fns[] = {
    { "eglGetError", egl_GetError }, { "eglGetDisplay", egl_GetDisplay },
    { "eglInitialize", egl_Initialize }, { "eglTerminate", egl_Terminate },
    { "eglQueryString", egl_QueryString }, { "eglGetConfigs", egl_GetConfigs },
    { "eglChooseConfig", egl_ChooseConfig },
    { "eglGetConfigAttrib", egl_GetConfigAttrib },
    { "eglCreateWindowSurface", egl_CreateWindowSurface },
    { "eglCreatePbufferSurface", egl_CreatePbufferSurface },
    { "eglCreatePixmapSurface", egl_CreatePixmapSurface },
    { "eglCreatePbufferFromClientBuffer", egl_CreatePbufferFromClientBuffer },
    { "eglDestroySurface", egl_DestroySurface },
    { "eglQuerySurface", egl_QuerySurface },
    { "eglCreateContext", egl_CreateContext },
    { "eglDestroyContext", egl_DestroyContext },
    { "eglMakeCurrent", egl_MakeCurrent },
    { "eglGetCurrentContext", egl_GetCurrentContext },
    { "eglGetCurrentSurface", egl_GetCurrentSurface },
    { "eglGetCurrentDisplay", egl_GetCurrentDisplay },
    { "eglQueryContext", egl_QueryContext }, { "eglWaitGL", egl_true },
    { "eglWaitNative", egl_true }, { "eglWaitClient", egl_true },
    { "eglSwapBuffers", egl_SwapBuffers }, { "eglCopyBuffers", egl_true },
    { "eglSwapInterval", egl_SwapInterval }, { "eglSurfaceAttrib", egl_true },
    { "eglBindTexImage", egl_true }, { "eglReleaseTexImage", egl_true },
    { "eglBindAPI", egl_true }, { "eglQueryAPI", egl_QueryAPI },
    { "eglReleaseThread", egl_ReleaseThread },
    { "eglGetProcAddress", egl_GetProcAddress },
    /*
     * No exports. HMIManager's libraries fetch the image functions by name
     * and call them without looking at the extensions, so they stay,
     * though the extensions are no longer named: an image is a handle with
     * nothing behind it, and glEGLImageTargetTexture2DOES does nothing.
     */
    { "eglCreateImageKHR", egl_CreateImageKHR },
    { "eglDestroyImageKHR", egl_true },
    { "eglCreateSyncKHR", egl_CreateImageKHR },
    { "eglDestroySyncKHR", egl_true },
    { "eglClientWaitSyncKHR", egl_ClientWaitSyncKHR },
    { "eglGetSyncAttribKHR", egl_GetSyncAttribKHR },
    { "ihuContinue", gl_continue },

    { "glGetString", gl_GetString }, { "glGetStringi", gl_GetStringi },
    { "glCreateShader", gl_name }, { "glCreateProgram", gl_name },
    { "glCreateShaderProgramvEXT", gl_name }, { "glFenceSync", gl_name },
    { "glGenTextures", gl_Gen }, { "glGenBuffers", gl_Gen },
    { "glGenFramebuffers", gl_Gen }, { "glGenRenderbuffers", gl_Gen },
    { "glGenQueries", gl_Gen }, { "glGenSamplers", gl_Gen },
    { "glGenVertexArrays", gl_Gen }, { "glGenTransformFeedbacks", gl_Gen },
    { "glGenProgramPipelinesEXT", gl_Gen },
    { "glGetIntegerv", gl_GetIntegerv }, { "glGetFloatv", gl_GetFloatv },
    { "glGetBooleanv", gl_GetBooleanv },
    { "glGetInteger64v", gl_GetInteger64v },
    { "glGetShaderiv", gl_GetShaderiv }, { "glGetProgramiv", gl_GetProgramiv },
    { "glGetShaderInfoLog", gl_GetInfoLog },
    { "glGetProgramInfoLog", gl_GetInfoLog },
    { "glGetProgramPipelineInfoLogEXT", gl_GetInfoLog },
    { "glGetShaderPrecisionFormat", gl_GetShaderPrecisionFormat },
    { "glGetUniformLocation", gl_GetLocation },
    { "glGetAttribLocation", gl_GetLocation },
    { "glGetBufferParameteriv", gl_zero3 }, { "glGetTexParameteriv", gl_zero3 },
    { "glGetRenderbufferParameteriv", gl_zero3 },
    { "glGetVertexAttribiv", gl_zero3 }, { "glGetQueryiv", gl_zero3 },
    { "glGetQueryObjectuiv", gl_zero3 },
    { "glGetProgramPipelineivEXT", gl_zero3 },
    { "glCheckFramebufferStatus", gl_CheckFramebufferStatus },
    { "glClientWaitSync", gl_ClientWaitSync },
    { "glBufferData", gl_BufferData },
    { "glMapBufferRange", gl_MapBufferRange },
    { "glMapBufferOES", gl_MapBufferOES },
    { "glUnmapBuffer", gl_one }, { "glUnmapBufferOES", gl_one },
    { "glIsBuffer", gl_one }, { "glIsFramebuffer", gl_one },
    { "glIsProgram", gl_one }, { "glIsRenderbuffer", gl_one },
    { "glIsShader", gl_one }, { "glIsTexture", gl_one },
    { "glIsVertexArray", gl_one }, { "glIsSync", gl_one },
};

/*
 * The extensions named to the programs: the unit's, without those that
 * would promise what is not here. `needs` is the PC's extension without
 * which the PC cannot do it. Not named any more: GL_OES_EGL_image (and
 * EGL_KHR_image*), whose pictures never arrive. The two PowerVR ones stay
 * on purpose: programs that find them missing may not start at all, and
 * what they get instead is known (README).
 */
static const struct { const char *name, *needs; } gl_exts[] = {
    { "GL_OES_rgb8_rgba8" }, { "GL_OES_depth24" },
    { "GL_OES_vertex_half_float" }, { "GL_OES_texture_float" },
    { "GL_OES_texture_half_float" }, { "GL_OES_mapbuffer" },
    { "GL_OES_fragment_precision_high" },
    { "GL_OES_compressed_ETC1_RGB8_texture",
      "GL_OES_compressed_ETC1_RGB8_texture" },
    { "GL_OES_standard_derivatives" }, { "GL_OES_texture_npot" },
    { "GL_EXT_texture_format_BGRA8888", "GL_EXT_texture_format_BGRA8888" },
    { "GL_EXT_color_buffer_float", "GL_EXT_color_buffer_float" },
    { "GL_IMG_shader_binary" }, { "GL_IMG_texture_compression_pvrtc" },
    { "GL_IMG_texture_compression_pvrtc2" }, { "GL_IMG_texture_npot" },
    { "GL_IMG_read_format", "GL_EXT_read_format_bgra" },
    { "GL_REL_texture_format_ARGB1555" },
};
QEMU_BUILD_BUG_ON(ARRAY_SIZE(gl_exts) > GL_MAXEXT);

/* ---- the trap ---- */

static GlThread *gl_thread(GlCall *c)
{
    uint32_t id = 0, pid = gl_process(c);
    GlThread *t;

    gl_read(c, GL_KDATA_THREAD(c), &id, 4);
    t = g_hash_table_lookup(gl.threads, GUINT_TO_POINTER(id));
    if (t && pid && t->process && t->process != pid) {
        /*
         * The number of a thread that was in another program: that thread
         * has ended and the number was given out again. What it had
         * current is released, and a call it was in the middle of is over.
         */
        gl_thread_release(t);
        g_free(t->fill);
        memset(t, 0, sizeof(*t));
        t->egl_error = EGL_SUCCESS;
    }
    if (!t) {
        t = g_new0(GlThread, 1);
        t->egl_error = EGL_SUCCESS;
        g_hash_table_insert(gl.threads, GUINT_TO_POINTER(id), t);
    }
    if (pid) {
        t->process = pid;
    }
    return t;
}

/* the call itself: function i for the caller in c */
static void gl_do(GlCall *c, unsigned i)
{
    gl_pending();
    c->i = i;
    c->t = gl_thread(c);
    if (gl.fn[i] && (!host.ok || gl.name[i][0] != 'g' || gl_current(c))) {
        gl.fn[i](c);
    }
    if (host.tmp) {
        g_slist_free_full(host.tmp, g_free);
        host.tmp = NULL;
    }
}

/*
 * With more than one processor each has a thread of its own on the PC, and
 * an OpenGL context of the PC belongs to one thread at a time. So all calls
 * are done by one more thread, which owns every context; the processor that
 * trapped waits for it. It waits with QEMU's big lock held (the register is
 * marked as a device's), so there is never more than one call under way;
 * the lock is also what keeps two from posting at once (gl_reset comes from
 * the main loop, which holds it too). The graphics thread itself does not
 * hold the lock: see gl_mem().
 */
static struct {
    bool on;
    QemuThread thread;
    QemuMutex lock;
    QemuCond posted, done;
    GlCall *c;              /* NULL: only what is pending */
    unsigned i;
    bool busy;
} glw;

static void *gl_worker(void *opaque)
{
    qemu_mutex_lock(&glw.lock);
    for (;;) {
        while (!glw.busy) {
            qemu_cond_wait(&glw.posted, &glw.lock);
        }
        if (glw.c) {
            gl_do(glw.c, glw.i);
        } else {
            gl_pending();
        }
        glw.busy = false;
        qemu_cond_broadcast(&glw.done);
    }
    return NULL;
}

/* hand a call to the graphics thread and wait until it is done */
static void gl_post(GlCall *c, unsigned i)
{
    qemu_mutex_lock(&glw.lock);
    while (glw.busy) {
        qemu_cond_wait(&glw.done, &glw.lock);
    }
    glw.c = c;
    glw.i = i;
    glw.busy = true;
    qemu_cond_signal(&glw.posted);
    while (glw.busy) {
        qemu_cond_wait(&glw.done, &glw.lock);
    }
    qemu_mutex_unlock(&glw.lock);
}

/*
 * The machine is reset: every thread, context, surface and handle of the
 * unit's first life goes, and the PC's objects with them. With a graphics
 * thread that is done now; with one processor the contexts belong to the
 * processor's thread, which does it before its next call.
 */
static void gl_reset(void)
{
    if (!gl.on) {
        return;
    }
    gl.reset = true;
    if (glw.on) {
        gl_post(NULL, 0);
    }
}

/*
 * A program of the unit has ended (its process id, as at 0xffffc80c): all
 * it had goes. Nothing calls this yet: the unit does not tell, and the
 * traps cannot see it. For whoever learns of a program's end elsewhere;
 * call it with QEMU's big lock held.
 */
static G_GNUC_UNUSED void gl_process_gone(uint32_t pid)
{
    if (gl.on) {
        g_array_append_val(gl.gone, pid);
    }
}

static void gl_call(CPUARMState *env, const ARMCPRegInfo *ri, uint64_t value)
{
    GlCall c = { .env = env, .cs = env_cpu(env) };
    uint32_t pc = env->regs[15] | env->thumb;
    unsigned i = gl.on ? GPOINTER_TO_UINT(g_hash_table_lookup(gl.by_va,
                                                GUINT_TO_POINTER(pc))) : 0;
    uint32_t to;

    if (!i) {
        return;         /* not one of ours: the instruction does nothing */
    }
    i--;
    gl.count[i]++;
    if (glw.on) {
        gl_post(&c, i);
    } else {
        gl_do(&c, i);
    }
    if (gl.log > 0) {
        uint32_t id = 0;

        gl.log--;
        gl_read(&c, GL_KDATA_THREAD(&c), &id, 4);
        fprintf(stderr, "gl %08x %s(%x, %x, %x, %x) -> %x%s from %08x\n", id,
                gl.name[i], env->regs[0], env->regs[1], env->regs[2],
                env->regs[3], c.ret, c.jump ? " via coredll" : "",
                env->regs[14]);
    }
    if (c.fault) {
        /*
         * Windows CE brings a program's pages in when they are first touched,
         * and a text that the program never read itself (a shader's source in
         * its constants) is not there yet. The unit's own library would fault
         * on it and go on; so the caller faults here, at the trap, and when
         * the kernel has brought the page the trap runs the call again.
         */
        static uint32_t last, times;

        times = c.fault >> 12 == last >> 12 ? times + 1 : 0;
        last = c.fault;
        if (times < 4) {
            env->exception.vaddress = c.fault;
            env->exception.fsr = 0x7;       /* translation fault, page */
            env->exception.syndrome = 0;
            env->exception.target_el = 1;
            c.cs->exception_index = EXCP_DATA_ABORT;
            cpu_loop_exit(c.cs);
        }
        warn_report("ihu-gl: %s: the caller's memory at %08x does not come",
                    gl.name[i], c.fault);
    }
    to = c.jump ? c.jump : env->regs[14];
    env->regs[0] = c.ret;
    env->regs[15] = to & ~1u;
    env->thumb = to & 1;
    env->condexec_bits = 0;
    cpu_loop_exit(c.cs);
}

static void gl_report(void)
{
    unsigned i;

    if (!gl.on) {
        return;
    }
    fprintf(stderr, "gl: %" PRIu64 " swaps, %u threads\n", gl.swaps,
            g_hash_table_size(gl.threads));
    for (i = 0; i < gl.n; i++) {
        if (gl.count[i]) {
            fprintf(stderr, "gl: %8" PRIu64 " %s%s\n", gl.count[i],
                    gl.name[i], gl.fn[i] ? "" : " (does nothing)");
        }
    }
}

/* a text into the room that is left; 0 if it does not fit */
static uint32_t gl_text(uint8_t *image, uint32_t *at, uint32_t end,
                        uint32_t va_of_0, const char *s)
{
    uint32_t a = *at, n = strlen(s) + 1;

    if (n > end - a) {
        return 0;
    }
    memcpy(image + a, s, n);
    *at = a + n;
    return va_of_0 + a;
}

static const char gl_s_egl_vendor[] = "Imagination Technologies";
static const char gl_s_egl_version[] = "1.4 build 1.2.WINEC7@2829345";
static const char gl_s_egl_apis[] = "OpenGL_ES";
static const char gl_s_egl_ext[] = "EGL_IMG_context_priority";
static const char gl_s_vendor[] = "Imagination Technologies";
static const char gl_s_renderer[] = "PowerVR Rogue Hood";
static const char gl_s_version[] = "OpenGL ES 3.0 build 1.2.WINEC7@2829345";
static const char gl_s_glsl[] =
    "OpenGL ES GLSL ES 3.00 build 1.2.WINEC7@2829345";
static const char gl_s_version2[] = "OpenGL ES 2.0 build 1.2.WINEC7@2829345";
static const char gl_s_glsl2[] =
    "OpenGL ES GLSL ES 1.00 build 1.2.WINEC7@2829345";

/*
 * Put the traps into the image that is about to be loaded. False, and
 * nothing changed, if it is not the image the table was made from, or if
 * the table is one this stand-in cannot use: every check comes before the
 * first write, and nothing is written outside the two areas the table
 * gives for our texts and extra traps.
 */
static bool gl_patch(uint8_t *image, size_t size, const char *mode)
{
    static const uint16_t dtd[] = { 'D', 'T', 'D', '1', ':', 0 };
    const char *ext_name[GL_MAXEXT];
    g_autoptr(GString) ext = g_string_new(NULL);
    uint32_t at, end, va0, need;
    unsigned i, j, extra = 0, n_ext = 0;

    if (!tab.ok || size != GLTAB_IMAGE_SIZE) {
        return false;
    }
    if (GLTAB_EGL_PAD_OFF + (uint64_t)GLTAB_EGL_PAD_LEN > size ||
        GLTAB_GLES_PAD_OFF + (uint64_t)GLTAB_GLES_PAD_LEN > size) {
        warn_report("ihu-gl: the table's room for the stand-in lies outside "
                    "the image");
        return false;
    }
    /* traps and the stub are ARM instructions: they need an ARM address */
    if (GLTAB_EGL_PAD_VA & 3) {
        warn_report("ihu-gl: the table's room for the traps is not at an "
                    "address for ARM code");
        return false;
    }
    for (i = 0; i < GL_NTAB; i++) {
        if (gltab[i].va & 1) {
            /* a Thumb function would need the two halves the other way round */
            warn_report("ihu-gl: %s is Thumb code in this image; the "
                        "stand-in can only replace ARM code", gltab[i].name);
            return false;
        }
        if (gltab[i].off + 4ull > size ||
            ldl_le_p(image + gltab[i].off) != gltab[i].was) {
            return false;
        }
    }
    /* our functions that the image does not export get traps of their own */
    for (j = 0; j < ARRAY_SIZE(gl_fns); j++) {
        for (i = 0; i < GL_NTAB && strcmp(gl_fns[j].name, gltab[i].name);
             i++) {
        }
        extra += i == GL_NTAB;
    }
    if (extra > GL_NEXTRA) {
        warn_report("ihu-gl: the image lacks %u functions of the stand-in, "
                    "more than there is room for", extra);
        return false;
    }

    /* with the PC's OpenGL: which of the unit's extensions it can stand for */
    if (!(mode && !strcmp(mode, "null")) && !host_init()) {
        warn_report("ihu-gl: no OpenGL of the PC: nothing will be drawn");
    }
    for (i = 0; i < ARRAY_SIZE(gl_exts); i++) {
        if (!host.ok || !gl_exts[i].needs || host_has(gl_exts[i].needs)) {
            g_string_append_printf(ext, "%s%s", n_ext ? " " : "",
                                   gl_exts[i].name);
            ext_name[n_ext++] = gl_exts[i].name;
        }
    }

    /* is there room for all that must be written? */
    need = 8 + 4 * extra + sizeof(dtd) + sizeof(gl_s_egl_vendor) +
           sizeof(gl_s_egl_version) + sizeof(gl_s_egl_apis) +
           sizeof(gl_s_egl_ext);
    if (need > GLTAB_EGL_PAD_LEN) {
        warn_report("ihu-gl: the stand-in needs %u bytes in libEGL, the "
                    "table gives %u", need, GLTAB_EGL_PAD_LEN);
        host.ok = false;
        return false;
    }
    need = 1 + sizeof(gl_s_vendor) + sizeof(gl_s_renderer) +
           sizeof(gl_s_version) + sizeof(gl_s_glsl) + ext->len + 1;
    if (need > GLTAB_GLES_PAD_LEN) {
        warn_report("ihu-gl: the stand-in needs %u bytes in libGLESv2, the "
                    "table gives %u", need, GLTAB_GLES_PAD_LEN);
        host.ok = false;
        return false;
    }

    gl.by_va = g_hash_table_new(NULL, NULL);
    gl.threads = g_hash_table_new(NULL, NULL);
    gl.surfaces = g_hash_table_new_full(NULL, NULL, NULL, g_free);
    gl.contexts = g_hash_table_new_full(NULL, NULL, NULL, g_free);
    gl.dtd = g_hash_table_new(NULL, NULL);
    gl.gone = g_array_new(false, false, sizeof(uint32_t));
    gl.next = 0x1000;
    for (i = 0; i < GL_NTAB; i++) {
        stl_le_p(image + gltab[i].off, GL_TRAP);
        gl.name[i] = gltab[i].name;
        gl.va[i] = gltab[i].va;
    }
    gl.n = GL_NTAB;

    /* texts, a stub and the extra functions live where code of the replaced
     * functions was */
    at = GLTAB_EGL_PAD_OFF;
    end = at + GLTAB_EGL_PAD_LEN;
    va0 = GLTAB_EGL_PAD_VA - GLTAB_EGL_PAD_OFF;
    gl.ret1 = va0 + at;
    stl_le_p(image + at, 0xe3a00001);       /* mov r0, #1 */
    stl_le_p(image + at + 4, 0xe8bd8002);   /* pop {r1, pc} */
    at += 8;
    for (j = 0; j < ARRAY_SIZE(gl_fns); j++) {
        for (i = 0; i < gl.n && strcmp(gl_fns[j].name, gl.name[i]); i++) {
        }
        if (i == gl.n) {
            stl_le_p(image + at, GL_TRAP);
            gl.name[i] = gl_fns[j].name;
            gl.va[i] = va0 + at;
            at += 4;
            gl.n++;
        }
        gl.fn[i] = gl_fns[j].fn;
        if (!strcmp(gl_fns[j].name, "ihuContinue")) {
            gl.cont = gl.va[i];
        }
    }
    /* with the PC's OpenGL: its functions instead of the ones that only answer */
    for (j = 0; host.ok && j < ARRAY_SIZE(gl_host_fns); j++) {
        for (i = 0; i < gl.n && strcmp(gl_host_fns[j].name, gl.name[i]);
             i++) {
        }
        if (i < gl.n) {
            gl.fn[i] = gl_host_fns[j].fn;
        }
    }
    /*
     * An export of OpenGL ES that still has no function would return as if
     * it had worked. It gets an error instead. The one exception is called
     * by HMIManager at every start  and has always done
     * nothing: its texture stays empty.
     */
    for (i = 0; host.ok && i < gl.n; i++) {
        if (!gl.fn[i] && !strncmp(gl.name[i], "gl", 2) &&
            strcmp(gl.name[i], "glEGLImageTargetTexture2DOES")) {
            gl.fn[i] = h_unhandled;
        }
    }
    /* still at a multiple of 4 from the start, as a wide text must be */
    memcpy(image + at, dtd, sizeof(dtd));
    gl.s_dtd = va0 + at;
    at += sizeof(dtd);
    for (i = 0; i < gl.n; i++) {
        g_hash_table_insert(gl.by_va, GUINT_TO_POINTER(gl.va[i]),
                            GUINT_TO_POINTER(i + 1));
    }
    gl.s_egl_vendor = gl_text(image, &at, end, va0, gl_s_egl_vendor);
    gl.s_egl_version = gl_text(image, &at, end, va0, gl_s_egl_version);
    gl.s_egl_apis = gl_text(image, &at, end, va0, gl_s_egl_apis);
    gl.s_egl_ext = gl_text(image, &at, end, va0, gl_s_egl_ext);

    at = GLTAB_GLES_PAD_OFF;
    end = at + GLTAB_GLES_PAD_LEN;
    va0 = GLTAB_GLES_PAD_VA - GLTAB_GLES_PAD_OFF;
    gl.s_empty = gl_text(image, &at, end, va0, "");
    gl.s_vendor = gl_text(image, &at, end, va0, gl_s_vendor);
    gl.s_renderer = gl_text(image, &at, end, va0, gl_s_renderer);
    gl.s_version = gl_text(image, &at, end, va0, gl_s_version);
    gl.s_glsl = gl_text(image, &at, end, va0, gl_s_glsl);
    gl.s_ext = gl_text(image, &at, end, va0, ext->str);
    /* what is good to have, as far as the room goes */
    gl.s_version2 = gl_text(image, &at, end, va0, gl_s_version2);
    gl.s_glsl2 = gl_text(image, &at, end, va0, gl_s_glsl2);
    for (i = 0; i < n_ext; i++) {
        gl.s_exti[i] = gl_text(image, &at, end, va0, ext_name[i]);
        if (!gl.s_exti[i]) {
            break;
        }
    }
    gl.n_ext = i;       /* all or the first few: glGetStringi never gives 0 below it */

    gl.on = true;
    return true;
}

static void gl_init_cpu(ARMCPU *cpu)
{
    static const ARMCPRegInfo reg = {
        .name = "IHU_GL", .cp = 15, .crn = 15, .crm = 13, .opc1 = 7, .opc2 = 7,
        .access = PL0_W, .type = ARM_CP_RAISES_EXC | ARM_CP_NO_RAW |
                                 ARM_CP_OVERRIDE | ARM_CP_IO,
        .writefn = gl_call,
    };
    const char *e = getenv("IHU_GLLOG");

    define_one_arm_cp_reg(cpu, &reg);
    if (cpu != ihu.cpu0 && !glw.on) {
        glw.on = true;
        qemu_mutex_init(&glw.lock);
        qemu_cond_init(&glw.posted);
        qemu_cond_init(&glw.done);
        qemu_thread_create(&glw.thread, "ihu-gl", gl_worker, NULL,
                           QEMU_THREAD_DETACHED);
    }
    if (cpu == ihu.cpu0 && e) {
        gl.log = atoi(e);
        atexit(gl_report);
    }
}
