/*
 * ihu_gles.h : the OpenGL ES calls of the unit's programs, passed on to the
 * PC's OpenGL ES. Part of ihu_gl.h.
 *
 * Every program's context is a context of the PC's EGL (no window, a
 * pbuffer per surface), made current in the one thread that does all calls
 * before each call. Object names are the PC's. What a call points at is read
 * from the caller's memory first; what it returns through a pointer is
 * written back.
 *
 * Not the PC's way, so done here:
 * - vertex data and indices in the program's own memory (no buffer bound):
 *   remembered by glVertexAttribPointer, copied at each draw into a buffer
 *   that the context keeps, because the PC keeps the pointer;
 * - glMapBuffer*: the program gets memory from its own malloc, filled with
 *   what the buffer holds, and glUnmapBuffer copies it into the PC's buffer;
 * - shaders compiled for the PowerVR chip (glShaderBinary): cannot run here.
 *   See gl_binary_shader().
 *
 * Every size that comes from the program is bounded before memory is taken
 * for it; a call that asks for more gets an OpenGL error, as do the exports
 * that have no function here (h_unhandled).
 */
#if defined(__APPLE__) || defined(_WIN32)
/* neither has OpenGL ES; ANGLE draws it through Metal or Direct3D 11
 * (machine/angle.sh) */
#include <EGL/egl.h>
#include <GLES3/gl3.h>
#include <GLES2/gl2ext.h>
#else
#include <epoxy/gl.h>
#include <epoxy/egl.h>
#endif

#define GL_NATTR    16
#define GL_MAX_IN   (512u << 20)    /* most of the caller's memory one call brings over */
#define GL_MAX_BUF  (256u << 20)    /* largest buffer object */
#define GL_MAX_COPY (64u << 20)     /* largest buffer a copy is kept of */
#define GL_MAX_SRC  (4u << 20)      /* longest shader source */

typedef struct GlAttrib {
    bool on, norm, integer;
    bool lost;              /* its buffer was deleted: nothing to draw from */
    int size, stride;
    uint32_t type, ptr, buffer, divisor;
    uint8_t *copy;          /* a client array on the PC; the PC keeps the pointer */
    size_t room;
} GlAttrib;

/* a buffer object: what the stand-in must know of it besides the PC */
typedef struct GlBuf {
    uint32_t size;
    uint8_t *copy;          /* its content, if copy_ok: indices, and what a mapping starts with */
    bool copy_ok;
    bool keep;              /* keep the copy up to date: an index buffer, or one that was mapped */
    bool fresh;             /* made without data and not written since */
    bool mapped;
    uint32_t map_ptr, map_off, map_len, map_access;
} GlBuf;

/* what contexts made with a share context have in common */
typedef struct GlShare {
    int ref;
    GHashTable *bufs;       /* buffer name -> GlBuf */
    GHashTable *binary;     /* shader name -> 1: came through glShaderBinary */
    GHashTable *attrs;      /* program name -> the attribute places it reads, | 0x10000 */
    GHashTable *syncs;      /* our name -> the PC's sync object */
} GlShare;

typedef struct GlPix {
    uint32_t align, row_length, skip_rows, skip_pixels, image_height,
             skip_images;
} GlPix;

typedef struct GlCtx {
    EGLContext host;
    uint32_t handle, version;
    GlShare *share;
    uint32_t array_buffer, element_buffer, pack_buffer, unpack_buffer, vao;
    GHashTable *vaos;       /* vertex array name -> its index buffer, while not bound */
    GlPix pack, unpack;
    bool restart;           /* PRIMITIVE_RESTART_FIXED_INDEX */
    uint32_t err;           /* an error of ours the program has not asked for yet */
    GlAttrib attr[GL_NATTR];
} GlCtx;

static struct {
    EGLDisplay dpy;
    EGLConfig cfg;
    bool ok;
    uint32_t cur_ctx, cur_draw, cur_read;
    GHashTable *ctx;            /* handle -> GlCtx */
    GSList *tmp;                /* memory to free after the call */
    const char *dump;           /* folder for pictures and shaders, IHU_GLDUMP */
    char *exts;                 /* the PC's extensions; NULL: not known */
    uint32_t max_tex;           /* the PC's largest texture; 0: not known yet */
    unsigned warned;
    bool strict;                /* refuse what the unit's chip refuses (not IHU_GLLIMITS=pc) */
    unsigned stricts;
} host;

#define I(n)    gl_arg(c, n)
#define F(n)    gl_f(c, n)
#define X       ((GlCtx *)c->x)
#define H(name) static void h_##name(GlCall *c)

static float gl_f(GlCall *c, int i)
{
    uint32_t v = gl_arg(c, i);
    float f;

    memcpy(&f, &v, 4);
    return f;
}

static void gl_warn(GlCall *c, const char *what)
{
    if (host.warned++ < 40) {
        warn_report("ihu-gl: %s (caller %08x)", what, c->env->regs[14]);
    }
}

/* an error the PC did not raise itself; glGetError hands it out */
static void gl_err(GlCall *c, uint32_t e)
{
    if (X && !X->err) {
        X->err = e;
    }
}

/*
 * The unit's limits (read from its driver, docs/graphics.md). A PC's are
 * wider: what passes here and not there would be found in a car only. With
 * host.strict the stand-in answers and refuses as the unit, and says so in
 * a line that begins "ihu-strict:".
 */
#define UNIT_MAX_TEX        8192
#define UNIT_MAX_DEPTH      2048
#define UNIT_MAX_SAMPLES    8

static void G_GNUC_PRINTF(2, 3) gl_strict(GlCall *c, const char *fmt, ...)
{
    va_list ap;
    g_autofree char *what = NULL;

    if (host.stricts++ >= 60) {
        return;
    }
    va_start(ap, fmt);
    what = g_strdup_vprintf(fmt, ap);
    va_end(ap);
    warn_report("ihu-strict: %s (caller %08x)", what, c->env->regs[14]);
}

/* the unit's limit for a question of glGet*; 0: not a limit of ours */
static uint32_t gl_unit_limit(uint32_t name)
{
    switch (name) {
    case 0x0d33: case 0x851c: case 0x84e8: case 0x0d3a:
        return UNIT_MAX_TEX;        /* texture, cube side, renderbuffer, viewport */
    case 0x8073: case 0x88ff:
        return UNIT_MAX_DEPTH;      /* 3D depth, array layers */
    case 0x8869: case 0x8872: case 0x8b4c: case 0x8dfc:
        return 16;                  /* attributes, texture units, varying vectors */
    case 0x8b4d: return 32;         /* texture units together */
    case 0x8dfb: return 256;        /* vertex uniform vectors */
    case 0x8dfd: return 224;        /* fragment uniform vectors */
    case 0x8b4a: return 1024;       /* vertex uniform components */
    case 0x8b49: return 896;        /* fragment uniform components */
    case 0x8824: case 0x8cdf: return 8;     /* draw buffers, colour attachments */
    case 0x8d57: return UNIT_MAX_SAMPLES;
    default: return 0;
    }
}

/* the compressed formats the unit's driver lists: ETC1, ETC2 and EAC, PVRTC, PVRTC2 */
static const uint32_t unit_formats[] = {
    0x8d64,
    0x9270, 0x9271, 0x9272, 0x9273, 0x9274, 0x9275, 0x9276, 0x9277, 0x9278,
    0x9279,
    0x8c00, 0x8c01, 0x8c02, 0x8c03, 0x9137, 0x9138,
};

static bool gl_unit_format(uint32_t format)
{
    unsigned i;

    for (i = 0; i < ARRAY_SIZE(unit_formats); i++) {
        if (unit_formats[i] == format) {
            return true;
        }
    }
    return false;
}

/* a compressed format at all (S3TC, RGTC, BPTC, ETC, ASTC, PVRTC, ATC)? */
static bool gl_compressed(uint32_t f)
{
    return (f >= 0x83f0 && f <= 0x83f3) || (f >= 0x8c4c && f <= 0x8c4f) ||
           (f >= 0x8dbb && f <= 0x8dbe) || (f >= 0x8e8c && f <= 0x8e8f) ||
           (f >= 0x93b0 && f <= 0x93dd) || f == 0x8c92 || f == 0x8c93 ||
           f == 0x87ee || gl_unit_format(f);
}

/* false: the unit has no such compressed format; the error is set */
static bool gl_format_ok(GlCall *c, uint32_t format)
{
    if (!host.strict || gl_unit_format(format)) {
        return true;
    }
    gl_strict(c, "compressed texture format %#x: the unit's chip has only "
              "ETC1, ETC2/EAC and PVRTC", format);
    gl_err(c, GL_INVALID_ENUM);
    return false;
}

/* false: larger than the unit's largest; the error is set */
static bool gl_size_ok(GlCall *c, const char *what, uint32_t w, uint32_t h,
                       uint32_t d)
{
    if (!host.strict || ((int32_t)w <= UNIT_MAX_TEX &&
                         (int32_t)h <= UNIT_MAX_TEX &&
                         (int32_t)d <= UNIT_MAX_DEPTH)) {
        return true;
    }
    gl_strict(c, "%s of %dx%dx%d: the unit's largest is %dx%d, %d deep",
              what, w, h, d, UNIT_MAX_TEX, UNIT_MAX_TEX, UNIT_MAX_DEPTH);
    gl_err(c, GL_INVALID_VALUE);
    return false;
}

/* false: a texture parameter of an extension the unit has not; the error is set */
static bool gl_param_ok(GlCall *c, uint32_t name)
{
    if (!host.strict || name != 0x84fe) {
        return true;
    }
    gl_strict(c, "anisotropic filtering: the unit's driver has no such "
              "extension");
    gl_err(c, GL_INVALID_ENUM);
    return false;
}

/* n bytes of the caller's memory, freed after the call; NULL if not there */
static void *gl_in(GlCall *c, uint32_t a, size_t n)
{
    void *p;

    if (!a || n > GL_MAX_IN) {
        return NULL;
    }
    p = g_try_malloc(n + 8);
    if (!p) {
        return NULL;
    }
    {
        size_t got = gl_mem(c, a, p, n, false);

        if (got != n) {
            /*
             * Not in memory: most often a page of the program's constants
             * that Windows CE has not brought in yet. The caller faults on
             * it at the trap and the call runs again (gl_call, README point
             * 26); this run of the call does without the data. If the page
             * never comes, gl_call says so.
             */
            g_free(p);
            if (!c->fault) {
                c->fault = a + got;
            }
            return NULL;
        }
    }
    host.tmp = g_slist_prepend(host.tmp, p);
    return p;
}

/* zeroed memory for the length of the call; NULL if the PC has none */
static void *gl_tmp(size_t n)
{
    void *p = g_try_malloc0(n + 8);

    if (p) {
        host.tmp = g_slist_prepend(host.tmp, p);
    }
    return p;
}

/*
 * A text of the caller, up to 255 characters. It may end just before memory
 * that is not there, so what can be read is taken, not all or nothing.
 */
static char *gl_str(GlCall *c, uint32_t a)
{
    char *s = gl_tmp(256);

    if (!s) {
        return (char *)"";
    }
    if (a) {
        size_t got = gl_mem(c, a, s, 255, false);

        /* the name's end is on a page that is not in memory yet: the
         * caller faults on it and calls again (gl_in) */
        if (got < 255 && !memchr(s, 0, got) && !c->fault) {
            c->fault = a + got;
        }
    }
    return s;
}

/* ---- contexts ---- */

static bool host_has(const char *ext)
{
    size_t n = strlen(ext);
    const char *p = host.exts;

    if (!p) {
        return true;            /* not known: as before, taken as there */
    }
    while ((p = strstr(p, ext))) {
        if ((p == host.exts || p[-1] == ' ') && (!p[n] || p[n] == ' ')) {
            return true;
        }
        p += n;
    }
    return false;
}

static EGLSurface host_surface(uint32_t w, uint32_t h)
{
    EGLint a[] = { EGL_WIDTH, MAX(w, 1), EGL_HEIGHT, MAX(h, 1), EGL_NONE };

    return eglCreatePbufferSurface(host.dpy, host.cfg, a);
}

static void host_uncurrent(void)
{
    if (host.ok) {
        eglMakeCurrent(host.dpy, EGL_NO_SURFACE, EGL_NO_SURFACE,
                       EGL_NO_CONTEXT);
        host.cur_ctx = host.cur_draw = host.cur_read = 0;
    }
}

/*
 * What the PC's driver can do, asked once with a context of its own: which
 * of the unit's extensions it has too, and its largest texture. If this
 * fails nothing is lost: all extensions are named as before and the size is
 * asked at the first call of a program.
 */
static void host_probe(void)
{
    static const EGLint a[] = { EGL_CONTEXT_CLIENT_VERSION, 3, EGL_NONE };
    EGLContext x = eglCreateContext(host.dpy, host.cfg, EGL_NO_CONTEXT, a);
    EGLSurface s = host_surface(16, 16);

    if (x != EGL_NO_CONTEXT && s != EGL_NO_SURFACE &&
        eglMakeCurrent(host.dpy, s, s, x)) {
        const char *e = (const char *)glGetString(GL_EXTENSIONS);
        GLint v = 0;

        if (e) {
            host.exts = g_strdup(e);
        }
        if (getenv("IHU_GLLOG")) {
            fprintf(stderr, "ihu-gl: drawn by: %s\n",
                    (const char *)glGetString(GL_RENDERER));
        }
        glGetIntegerv(GL_MAX_TEXTURE_SIZE, &v);
        host.max_tex = MAX(v, 0);
        eglMakeCurrent(host.dpy, EGL_NO_SURFACE, EGL_NO_SURFACE,
                       EGL_NO_CONTEXT);
    }
    if (s != EGL_NO_SURFACE) {
        eglDestroySurface(host.dpy, s);
    }
    if (x != EGL_NO_CONTEXT) {
        eglDestroyContext(host.dpy, x);
    }
}

static bool host_init(void)
{
    static const EGLint want[] = {
        EGL_SURFACE_TYPE, EGL_PBUFFER_BIT, EGL_RENDERABLE_TYPE,
        EGL_OPENGL_ES3_BIT, EGL_RED_SIZE, 8, EGL_GREEN_SIZE, 8,
        EGL_BLUE_SIZE, 8, EGL_ALPHA_SIZE, 8, EGL_DEPTH_SIZE, 24,
        EGL_STENCIL_SIZE, 8, EGL_NONE
    };
    EGLint n = 0;
    const char *how = getenv("IHU_EGL");

#if defined(__APPLE__) || defined(_WIN32)
    /*
     * ANGLE, asked for by name to draw through Metal or Direct3D 11: its own
     * choice may be the system's old OpenGL. IHU_EGL=default leaves the choice to it.
     */
    if (!(how && !strcmp(how, "default"))) {
        static const EGLAttrib by[] = {
            0x3203 /* EGL_PLATFORM_ANGLE_TYPE_ANGLE */,
#ifdef _WIN32
            0x3208 /* EGL_PLATFORM_ANGLE_TYPE_D3D11_ANGLE */, EGL_NONE
#else
            0x3489 /* EGL_PLATFORM_ANGLE_TYPE_METAL_ANGLE */, EGL_NONE
#endif
        };

        host.dpy = eglGetPlatformDisplay(0x3202 /* EGL_PLATFORM_ANGLE_ANGLE */,
                                         (void *)EGL_DEFAULT_DISPLAY, by);
#ifdef _WIN32
        how = "ANGLE, Direct3D 11";
#else
        how = "ANGLE, Metal";
#endif
    } else {
        host.dpy = eglGetDisplay(EGL_DEFAULT_DISPLAY);
        how = "default";
    }
#else
    /*
     * Where the pictures are drawn: Mesa's display without a window system,
     * which is what Linux has. Without it, or with IHU_EGL=default, the EGL
     * library's default display; all drawing goes to pbuffers either way, so
     * no window is needed.
     */
    if (!(how && !strcmp(how, "default")) &&
        epoxy_has_egl_extension(EGL_NO_DISPLAY,
                                "EGL_MESA_platform_surfaceless")) {
        host.dpy = eglGetPlatformDisplayEXT(EGL_PLATFORM_SURFACELESS_MESA,
                                            EGL_DEFAULT_DISPLAY, NULL);
        how = "surfaceless";
    } else {
        host.dpy = eglGetDisplay(EGL_DEFAULT_DISPLAY);
        how = "default";
    }
#endif
    if (getenv("IHU_GLLOG")) {
        fprintf(stderr, "ihu-gl: the PC's EGL display: %s\n", how);
    }
    if (host.dpy == EGL_NO_DISPLAY || !eglInitialize(host.dpy, NULL, NULL) ||
        !eglBindAPI(EGL_OPENGL_ES_API) ||
        !eglChooseConfig(host.dpy, want, &host.cfg, 1, &n) || n < 1) {
        return false;
    }
    host.ctx = g_hash_table_new(NULL, NULL);
    host.dump = getenv("IHU_GLDUMP");
    host.strict = g_strcmp0(getenv("IHU_GLLIMITS"), "pc") != 0;
    host_probe();
    host.ok = true;
    return true;
}

static void gl_buf_free(gpointer p)
{
    GlBuf *b = p;

    g_free(b->copy);
    g_free(b);
}

static bool host_context(uint32_t handle, uint32_t version, uint32_t share)
{
    static const EGLint a[] = { EGL_CONTEXT_CLIENT_VERSION, 3, EGL_NONE };
    GlCtx *s = g_hash_table_lookup(host.ctx, GUINT_TO_POINTER(share)), *x;
    EGLContext hc = eglCreateContext(host.dpy, host.cfg,
                                     s ? s->host : EGL_NO_CONTEXT, a);

    if (hc == EGL_NO_CONTEXT) {
        warn_report("ihu-gl: the PC gives no OpenGL ES 3 context (%x)",
                    eglGetError());
        return false;
    }
    x = g_new0(GlCtx, 1);
    x->host = hc;
    x->handle = handle;
    x->version = version;
    x->unpack.align = x->pack.align = 4;
    x->vaos = g_hash_table_new(NULL, NULL);
    if (s) {
        x->share = s->share;
    } else {
        x->share = g_new0(GlShare, 1);
        x->share->bufs = g_hash_table_new_full(NULL, NULL, NULL, gl_buf_free);
        x->share->binary = g_hash_table_new(NULL, NULL);
        x->share->attrs = g_hash_table_new(NULL, NULL);
        x->share->syncs = g_hash_table_new(NULL, NULL);
    }
    x->share->ref++;
    g_hash_table_insert(host.ctx, GUINT_TO_POINTER(handle), x);
    return true;
}

/* the context goes, with all that only it had; in the thread that owns it */
static void host_context_free(uint32_t handle)
{
    GlCtx *x = g_hash_table_lookup(host.ctx, GUINT_TO_POINTER(handle));
    int i;

    if (!x) {
        return;
    }
    host_uncurrent();
    eglDestroyContext(host.dpy, x->host);
    for (i = 0; i < GL_NATTR; i++) {
        g_free(x->attr[i].copy);
    }
    g_hash_table_destroy(x->vaos);
    if (!--x->share->ref) {
        /* the PC drops the objects themselves with the last context */
        g_hash_table_destroy(x->share->bufs);
        g_hash_table_destroy(x->share->binary);
        g_hash_table_destroy(x->share->attrs);
        g_hash_table_destroy(x->share->syncs);
        g_free(x->share);
    }
    g_hash_table_remove(host.ctx, GUINT_TO_POINTER(handle));
    g_free(x);
}

/* make the caller's context the PC's current one; false if it has none */
static bool gl_current(GlCall *c)
{
    GlThread *t = c->t;
    GlCtx *x = g_hash_table_lookup(host.ctx, GUINT_TO_POINTER(t->ctx));

    if (!x) {
        return false;
    }
    if (host.cur_ctx != t->ctx || host.cur_draw != t->draw ||
        host.cur_read != t->read) {
        GlSurface *d = g_hash_table_lookup(gl.surfaces,
                                           GUINT_TO_POINTER(t->draw));
        GlSurface *r = g_hash_table_lookup(gl.surfaces,
                                           GUINT_TO_POINTER(t->read));

        if (!eglMakeCurrent(host.dpy, d ? d->host : EGL_NO_SURFACE,
                            r ? r->host : (d ? d->host : EGL_NO_SURFACE),
                            x->host)) {
            gl_warn(c, "the PC's eglMakeCurrent failed");
            return false;
        }
        host.cur_ctx = t->ctx;
        host.cur_draw = t->draw;
        host.cur_read = t->read;
        if (!host.max_tex) {
            GLint v = 0;

            glGetIntegerv(GL_MAX_TEXTURE_SIZE, &v);
            host.max_tex = MAX(v, 0);
        }
    }
    c->x = x;
    return true;
}

/* ---- calls with numbers only ---- */

H(glActiveTexture) { glActiveTexture(I(0)); }
H(glAttachShader) { glAttachShader(I(0), I(1)); }
H(glBeginQuery) { glBeginQuery(I(0), I(1)); }
H(glBeginTransformFeedback) { glBeginTransformFeedback(I(0)); }
H(glBindBufferBase) { glBindBufferBase(I(0), I(1), I(2)); }
H(glBindBufferRange)
{
    glBindBufferRange(I(0), I(1), I(2), (int32_t)I(3), (int32_t)I(4));
}
H(glBindFramebuffer) { glBindFramebuffer(I(0), I(1)); }
H(glBindRenderbuffer) { glBindRenderbuffer(I(0), I(1)); }
H(glBindSampler) { glBindSampler(I(0), I(1)); }
H(glBindTexture) { glBindTexture(I(0), I(1)); }
H(glBindTransformFeedback) { glBindTransformFeedback(I(0), I(1)); }
H(glBlendColor) { glBlendColor(F(0), F(1), F(2), F(3)); }
H(glBlendEquation) { glBlendEquation(I(0)); }
H(glBlendEquationSeparate) { glBlendEquationSeparate(I(0), I(1)); }
H(glBlendFunc) { glBlendFunc(I(0), I(1)); }
H(glBlendFuncSeparate) { glBlendFuncSeparate(I(0), I(1), I(2), I(3)); }
H(glBlitFramebuffer)
{
    glBlitFramebuffer(I(0), I(1), I(2), I(3), I(4), I(5), I(6), I(7), I(8),
                      I(9));
}
H(glCheckFramebufferStatus) { c->ret = glCheckFramebufferStatus(I(0)); }
H(glClear) { glClear(I(0)); }
H(glClearBufferfi) { glClearBufferfi(I(0), I(1), F(2), I(3)); }
H(glClearColor) { glClearColor(F(0), F(1), F(2), F(3)); }
H(glClearDepthf) { glClearDepthf(F(0)); }
H(glClearStencil) { glClearStencil(I(0)); }
H(glColorMask) { glColorMask(I(0), I(1), I(2), I(3)); }
H(glCompileShader)
{
    GLint ok = 1;
    char why[400] = "";

    glCompileShader(I(0));
    glGetShaderiv(I(0), GL_COMPILE_STATUS, &ok);
    if (!ok) {
        /* what the PC's compiler says: an app's author needs it, and the unit's log has only "does not compile" */
        glGetShaderInfoLog(I(0), sizeof(why), NULL, why);
        g_strdelimit(why, "\n", ' ');
        {
            g_autofree char *text = g_strdup_printf("a shader does not compile here: %s",
                                                    why[0] ? why : "(no reason given; no context is current?)");

            gl_warn(c, text);
        }
    }
}
H(glCopyTexImage2D)
{
    glCopyTexImage2D(I(0), I(1), I(2), I(3), I(4), I(5), I(6), I(7));
}
H(glCopyTexSubImage2D)
{
    glCopyTexSubImage2D(I(0), I(1), I(2), I(3), I(4), I(5), I(6), I(7));
}
H(glCopyTexSubImage3D)
{
    glCopyTexSubImage3D(I(0), I(1), I(2), I(3), I(4), I(5), I(6), I(7), I(8));
}
H(glCreateProgram) { c->ret = glCreateProgram(); }
H(glCreateShader) { c->ret = glCreateShader(I(0)); }
H(glCullFace) { glCullFace(I(0)); }
H(glDeleteProgram) { glDeleteProgram(I(0)); }
H(glDeleteShader) { glDeleteShader(I(0)); }
H(glDepthFunc) { glDepthFunc(I(0)); }
H(glDepthMask) { glDepthMask(I(0)); }
H(glDepthRangef) { glDepthRangef(F(0), F(1)); }
H(glDetachShader) { glDetachShader(I(0), I(1)); }
H(glEndQuery) { glEndQuery(I(0)); }
H(glEndTransformFeedback) { glEndTransformFeedback(); }
H(glFinish) { glFinish(); }
H(glFlush) { glFlush(); }
H(glFramebufferRenderbuffer)
{
    glFramebufferRenderbuffer(I(0), I(1), I(2), I(3));
}
H(glFramebufferTexture2D) { glFramebufferTexture2D(I(0), I(1), I(2), I(3), I(4)); }
H(glFramebufferTextureLayer)
{
    glFramebufferTextureLayer(I(0), I(1), I(2), I(3), I(4));
}
H(glFrontFace) { glFrontFace(I(0)); }
H(glGenerateMipmap) { glGenerateMipmap(I(0)); }
H(glHint) { glHint(I(0), I(1)); }
H(glIsBuffer) { c->ret = glIsBuffer(I(0)); }
H(glIsEnabled) { c->ret = glIsEnabled(I(0)); }
H(glIsFramebuffer) { c->ret = glIsFramebuffer(I(0)); }
H(glIsProgram) { c->ret = glIsProgram(I(0)); }
H(glIsQuery) { c->ret = glIsQuery(I(0)); }
H(glIsRenderbuffer) { c->ret = glIsRenderbuffer(I(0)); }
H(glIsSampler) { c->ret = glIsSampler(I(0)); }
H(glIsShader) { c->ret = glIsShader(I(0)); }
H(glIsTexture) { c->ret = glIsTexture(I(0)); }
H(glIsTransformFeedback) { c->ret = glIsTransformFeedback(I(0)); }
H(glIsVertexArray) { c->ret = glIsVertexArray(I(0)); }
H(glLineWidth) { glLineWidth(F(0)); }
H(glPauseTransformFeedback) { glPauseTransformFeedback(); }
H(glPolygonOffset) { glPolygonOffset(F(0), F(1)); }
H(glProgramParameteri) { glProgramParameteri(I(0), I(1), I(2)); }
H(glReadBuffer) { glReadBuffer(I(0)); }
H(glReleaseShaderCompiler) { glReleaseShaderCompiler(); }
H(glRenderbufferStorage)
{
    if (gl_size_ok(c, "a renderbuffer", I(2), I(3), 0)) {
        glRenderbufferStorage(I(0), I(1), I(2), I(3));
    }
}
H(glRenderbufferStorageMultisample)
{
    if (host.strict && (int32_t)I(1) > UNIT_MAX_SAMPLES) {
        gl_strict(c, "a renderbuffer with %d samples: the unit's most is %d",
                  I(1), UNIT_MAX_SAMPLES);
        gl_err(c, GL_INVALID_OPERATION);
        return;
    }
    if (gl_size_ok(c, "a renderbuffer", I(3), I(4), 0)) {
        glRenderbufferStorageMultisample(I(0), I(1), I(2), I(3), I(4));
    }
}
H(glResumeTransformFeedback) { glResumeTransformFeedback(); }
H(glSampleCoverage) { glSampleCoverage(F(0), I(1)); }
H(glSamplerParameterf)
{
    if (gl_param_ok(c, I(1))) {
        glSamplerParameterf(I(0), I(1), F(2));
    }
}
H(glSamplerParameteri)
{
    if (gl_param_ok(c, I(1))) {
        glSamplerParameteri(I(0), I(1), I(2));
    }
}
H(glScissor) { glScissor(I(0), I(1), I(2), I(3)); }
H(glStencilFunc) { glStencilFunc(I(0), I(1), I(2)); }
H(glStencilFuncSeparate) { glStencilFuncSeparate(I(0), I(1), I(2), I(3)); }
H(glStencilMask) { glStencilMask(I(0)); }
H(glStencilMaskSeparate) { glStencilMaskSeparate(I(0), I(1)); }
H(glStencilOp) { glStencilOp(I(0), I(1), I(2)); }
H(glStencilOpSeparate) { glStencilOpSeparate(I(0), I(1), I(2), I(3)); }
H(glTexParameterf)
{
    if (gl_param_ok(c, I(1))) {
        glTexParameterf(I(0), I(1), F(2));
    }
}
H(glTexParameteri)
{
    if (gl_param_ok(c, I(1))) {
        glTexParameteri(I(0), I(1), I(2));
    }
}
H(glTexStorage2D)
{
    if ((!gl_compressed(I(2)) || gl_format_ok(c, I(2))) &&
        gl_size_ok(c, "a texture", I(3), I(4), 0)) {
        glTexStorage2D(I(0), I(1), I(2), I(3), I(4));
    }
}
H(glTexStorage3D)
{
    if ((!gl_compressed(I(2)) || gl_format_ok(c, I(2))) &&
        gl_size_ok(c, "a texture", I(3), I(4), I(5))) {
        glTexStorage3D(I(0), I(1), I(2), I(3), I(4), I(5));
    }
}
H(glUniform1f) { glUniform1f(I(0), F(1)); }
H(glUniform2f) { glUniform2f(I(0), F(1), F(2)); }
H(glUniform3f) { glUniform3f(I(0), F(1), F(2), F(3)); }
H(glUniform4f) { glUniform4f(I(0), F(1), F(2), F(3), F(4)); }
H(glUniform1i) { glUniform1i(I(0), I(1)); }
H(glUniform2i) { glUniform2i(I(0), I(1), I(2)); }
H(glUniform3i) { glUniform3i(I(0), I(1), I(2), I(3)); }
H(glUniform4i) { glUniform4i(I(0), I(1), I(2), I(3), I(4)); }
H(glUniform1ui) { glUniform1ui(I(0), I(1)); }
H(glUniform2ui) { glUniform2ui(I(0), I(1), I(2)); }
H(glUniform3ui) { glUniform3ui(I(0), I(1), I(2), I(3)); }
H(glUniform4ui) { glUniform4ui(I(0), I(1), I(2), I(3), I(4)); }
H(glUniformBlockBinding) { glUniformBlockBinding(I(0), I(1), I(2)); }
H(glUseProgram) { glUseProgram(I(0)); }
H(glValidateProgram) { glValidateProgram(I(0)); }
H(glVertexAttrib1f) { glVertexAttrib1f(I(0), F(1)); }
H(glVertexAttrib2f) { glVertexAttrib2f(I(0), F(1), F(2)); }
H(glVertexAttrib3f) { glVertexAttrib3f(I(0), F(1), F(2), F(3)); }
H(glVertexAttrib4f) { glVertexAttrib4f(I(0), F(1), F(2), F(3), F(4)); }
H(glVertexAttribI4i) { glVertexAttribI4i(I(0), I(1), I(2), I(3), I(4)); }
H(glVertexAttribI4ui) { glVertexAttribI4ui(I(0), I(1), I(2), I(3), I(4)); }
H(glViewport) { glViewport(I(0), I(1), I(2), I(3)); }
/* the PC has no samples for a texture in a framebuffer: without them */
H(glFramebufferTexture2DMultisampleIMG)
{
    glFramebufferTexture2D(I(0), I(1), I(2), I(3), I(4));
}

H(glEnable)
{
    if (I(0) == GL_PRIMITIVE_RESTART_FIXED_INDEX) {
        X->restart = true;
    }
    glEnable(I(0));
}

H(glDisable)
{
    if (I(0) == GL_PRIMITIVE_RESTART_FIXED_INDEX) {
        X->restart = false;
    }
    glDisable(I(0));
}

/* the PC's errors first, then ours, one at a call as OpenGL has it */
H(glGetError)
{
    c->ret = glGetError();
    if (!c->ret) {
        c->ret = X->err;
        X->err = 0;
    }
}

/* the places a program reads change when it is linked */
H(glLinkProgram)
{
    g_hash_table_remove(X->share->attrs, GUINT_TO_POINTER(I(0)));
    glLinkProgram(I(0));
}

/*
 * An export that has no function here. Returning as if it had worked would
 * leave the program with a result it never got, so it gets an error.
 */
H(unhandled)
{
    static uint8_t said[GL_NFN];

    gl_err(c, GL_INVALID_OPERATION);
    if (c->i < GL_NFN && !said[c->i]) {
        said[c->i] = 1;
        warn_report("ihu-gl: %s has no stand-in: GL_INVALID_OPERATION "
                    "(caller %08x)", gl.name[c->i], c->env->regs[14]);
    }
}

/* ---- arrays in and out ---- */

static void gl_gen(GlCall *c, void (*fn)(GLsizei, GLuint *))
{
    int32_t n = I(0);
    GLuint *ids;

    if (n <= 0 || n > 65536) {
        if (n) {
            gl_err(c, GL_INVALID_VALUE);
        }
        return;
    }
    ids = gl_tmp(4 * n);
    if (ids) {
        fn(n, ids);
        gl_write(c, I(1), ids, 4 * n);
    }
}

static void gl_delete(GlCall *c, void (*fn)(GLsizei, const GLuint *))
{
    int32_t n = I(0);
    GLuint *ids = n > 0 && n <= 65536 ? gl_in(c, I(1), 4 * n) : NULL;

    if (ids) {
        fn(n, ids);
    }
}

H(glGenTextures) { gl_gen(c, glGenTextures); }
H(glGenBuffers) { gl_gen(c, glGenBuffers); }
H(glGenFramebuffers) { gl_gen(c, glGenFramebuffers); }
H(glGenRenderbuffers) { gl_gen(c, glGenRenderbuffers); }
H(glGenQueries) { gl_gen(c, glGenQueries); }
H(glGenSamplers) { gl_gen(c, glGenSamplers); }
H(glGenTransformFeedbacks) { gl_gen(c, glGenTransformFeedbacks); }
H(glDeleteTextures) { gl_delete(c, glDeleteTextures); }
H(glDeleteFramebuffers) { gl_delete(c, glDeleteFramebuffers); }
H(glDeleteRenderbuffers) { gl_delete(c, glDeleteRenderbuffers); }
H(glDeleteQueries) { gl_delete(c, glDeleteQueries); }
H(glDeleteSamplers) { gl_delete(c, glDeleteSamplers); }
H(glDeleteTransformFeedbacks) { gl_delete(c, glDeleteTransformFeedbacks); }

H(glDeleteBuffers)
{
    int32_t n = I(0), i, k;
    GLuint *ids = n > 0 && n <= 65536 ? gl_in(c, I(1), 4 * n) : NULL;

    if (!ids) {
        return;
    }
    for (i = 0; i < n; i++) {
        if (!ids[i]) {
            continue;
        }
        g_hash_table_remove(X->share->bufs, GUINT_TO_POINTER(ids[i]));
        if (X->array_buffer == ids[i]) {
            X->array_buffer = 0;
        }
        if (X->element_buffer == ids[i]) {
            X->element_buffer = 0;
        }
        if (X->pack_buffer == ids[i]) {
            X->pack_buffer = 0;
        }
        if (X->unpack_buffer == ids[i]) {
            X->unpack_buffer = 0;
        }
        /* an attribute that drew from it has nothing left to draw from */
        for (k = 0; !X->vao && k < GL_NATTR; k++) {
            if (X->attr[k].buffer == ids[i]) {
                X->attr[k].buffer = 0;
                X->attr[k].ptr = 0;
                X->attr[k].lost = true;
            }
        }
    }
    glDeleteBuffers(n, ids);
}

#define UNIFORM_V(name, type, per)                                      \
    static void h_##name(GlCall *c)                                     \
    {                                                                   \
        int32_t n = I(1);                                               \
        type *v = n > 0 && n < 4096 ? gl_in(c, I(2), 4 * per * n) : NULL; \
        if (v) {                                                        \
            name(I(0), n, v);                                           \
        }                                                               \
    }
UNIFORM_V(glUniform1fv, GLfloat, 1)
UNIFORM_V(glUniform2fv, GLfloat, 2)
UNIFORM_V(glUniform3fv, GLfloat, 3)
UNIFORM_V(glUniform4fv, GLfloat, 4)
UNIFORM_V(glUniform1iv, GLint, 1)
UNIFORM_V(glUniform2iv, GLint, 2)
UNIFORM_V(glUniform3iv, GLint, 3)
UNIFORM_V(glUniform4iv, GLint, 4)
UNIFORM_V(glUniform1uiv, GLuint, 1)
UNIFORM_V(glUniform2uiv, GLuint, 2)
UNIFORM_V(glUniform3uiv, GLuint, 3)
UNIFORM_V(glUniform4uiv, GLuint, 4)

#define UNIFORM_M(name, per)                                            \
    static void h_##name(GlCall *c)                                     \
    {                                                                   \
        int32_t n = I(1);                                               \
        GLfloat *v = n > 0 && n < 4096 ? gl_in(c, I(3), 4 * per * n) : NULL; \
        if (v) {                                                        \
            name(I(0), n, I(2), v);                                     \
        }                                                               \
    }
UNIFORM_M(glUniformMatrix2fv, 4)
UNIFORM_M(glUniformMatrix3fv, 9)
UNIFORM_M(glUniformMatrix4fv, 16)
UNIFORM_M(glUniformMatrix2x3fv, 6)
UNIFORM_M(glUniformMatrix3x2fv, 6)
UNIFORM_M(glUniformMatrix2x4fv, 8)
UNIFORM_M(glUniformMatrix4x2fv, 8)
UNIFORM_M(glUniformMatrix3x4fv, 12)
UNIFORM_M(glUniformMatrix4x3fv, 12)

#define ATTRIB_V(name, type, per)                                       \
    static void h_##name(GlCall *c)                                     \
    {                                                                   \
        type *v = gl_in(c, I(1), 4 * per);                              \
        if (v) {                                                        \
            name(I(0), v);                                              \
        }                                                               \
    }
ATTRIB_V(glVertexAttrib1fv, GLfloat, 1)
ATTRIB_V(glVertexAttrib2fv, GLfloat, 2)
ATTRIB_V(glVertexAttrib3fv, GLfloat, 3)
ATTRIB_V(glVertexAttrib4fv, GLfloat, 4)
ATTRIB_V(glVertexAttribI4iv, GLint, 4)
ATTRIB_V(glVertexAttribI4uiv, GLuint, 4)

/*
 * One number or four (a border colour): the name does not say which here,
 * so up to four are read, as many as are there, and one is enough.
 */
#define PARAM_V(name, type)                                             \
    static void h_##name(GlCall *c)                                     \
    {                                                                   \
        type v[4] = { 0 };                                              \
        if (gl_mem(c, I(2), v, 16, false) >= 4) {                       \
            name(I(0), I(1), v);                                        \
        }                                                               \
    }
PARAM_V(glTexParameterfv, GLfloat)
PARAM_V(glTexParameteriv, GLint)
PARAM_V(glSamplerParameterfv, GLfloat)
PARAM_V(glSamplerParameteriv, GLint)

H(glDrawBuffers)
{
    int32_t n = I(0);
    GLenum *v = n > 0 && n <= 16 ? gl_in(c, I(1), 4 * n) : NULL;

    if (v) {
        glDrawBuffers(n, v);
    }
}

#define CLEAR_V(name, type)                                             \
    static void h_##name(GlCall *c)                                     \
    {                                                                   \
        type *v = gl_in(c, I(2), I(0) == GL_COLOR ? 16 : 4);            \
        if (v) {                                                        \
            name(I(0), I(1), v);                                        \
        }                                                               \
    }
CLEAR_V(glClearBufferfv, GLfloat)
CLEAR_V(glClearBufferiv, GLint)
CLEAR_V(glClearBufferuiv, GLuint)

H(glInvalidateFramebuffer)
{
    int32_t n = I(1);
    GLenum *v = n > 0 && n <= 32 ? gl_in(c, I(2), 4 * n) : NULL;

    if (v) {
        glInvalidateFramebuffer(I(0), n, v);
    }
}

H(glInvalidateSubFramebuffer)
{
    int32_t n = I(1);
    GLenum *v = n > 0 && n <= 32 ? gl_in(c, I(2), 4 * n) : NULL;

    if (v) {
        glInvalidateSubFramebuffer(I(0), n, v, I(3), I(4), I(5), I(6));
    }
}

/* ---- questions ---- */

static int gl_count(uint32_t name)
{
    GLint n = 0;

    switch (name) {
    case GL_VIEWPORT: case GL_SCISSOR_BOX: case GL_COLOR_CLEAR_VALUE:
    case GL_BLEND_COLOR: case GL_COLOR_WRITEMASK:
        return 4;
    case GL_MAX_VIEWPORT_DIMS: case GL_DEPTH_RANGE:
    case GL_ALIASED_LINE_WIDTH_RANGE: case GL_ALIASED_POINT_SIZE_RANGE:
        return 2;
    case GL_COMPRESSED_TEXTURE_FORMATS:
        glGetIntegerv(GL_NUM_COMPRESSED_TEXTURE_FORMATS, &n);
        return n;
    case GL_SHADER_BINARY_FORMATS:
        glGetIntegerv(GL_NUM_SHADER_BINARY_FORMATS, &n);
        return n;
    default:
        return 1;
    }
}

/*
 * Answers that are ours, not the PC's: the extensions are the ones named in
 * glGetString, and there is no program binary a program could keep (the
 * PC's would be of no use on a unit, the unit's of none here).
 * 0: the PC answers; 1: *v; 2: nothing is written.
 */
static int gl_own(uint32_t name, uint32_t *v)
{
    switch (name) {
    case GL_NUM_EXTENSIONS:
        *v = gl.n_ext;
        return 1;
    case GL_NUM_COMPRESSED_TEXTURE_FORMATS:
        if (host.strict) {
            *v = ARRAY_SIZE(unit_formats);
            return 1;
        }
        return 0;
    case GL_NUM_PROGRAM_BINARY_FORMATS:
        *v = 0;
        return 1;
    case GL_PROGRAM_BINARY_FORMATS:
        return 2;
    default:
        return 0;
    }
}

H(glGetIntegerv)
{
    GLint v[256] = { 0 };
    uint32_t own = 0;
    int n = gl_own(I(0), &own);

    if (n) {
        if (n == 1) {
            gl_put(c, I(1), own);
        }
        return;
    }
    if (host.strict && I(0) == GL_COMPRESSED_TEXTURE_FORMATS) {
        gl_write(c, I(1), unit_formats, sizeof(unit_formats));
        return;
    }
    n = MIN(gl_count(I(0)), 256);
    glGetIntegerv(I(0), v);
    if (host.strict && (own = gl_unit_limit(I(0)))) {
        int i;

        for (i = 0; i < n; i++) {
            v[i] = MIN(v[i], (GLint)own);
        }
    }
    gl_write(c, I(1), v, 4 * n);
}

H(glGetFloatv)
{
    GLfloat v[256] = { 0 };
    uint32_t own = 0;
    int n = gl_own(I(0), &own);

    if (n) {
        if (n == 1) {
            gl_putf(c, I(1), own);
        }
        return;
    }
    n = MIN(gl_count(I(0)), 256);
    glGetFloatv(I(0), v);
    if (host.strict && (own = gl_unit_limit(I(0)))) {
        int i;

        for (i = 0; i < n; i++) {
            v[i] = MIN(v[i], (GLfloat)own);
        }
    }
    gl_write(c, I(1), v, 4 * n);
}

H(glGetBooleanv)
{
    GLboolean v[256] = { 0 };
    uint32_t own = 0;
    int n = gl_own(I(0), &own);

    if (n) {
        if (n == 1) {
            v[0] = own != 0;
            gl_write(c, I(1), v, 1);
        }
        return;
    }
    n = MIN(gl_count(I(0)), 256);
    glGetBooleanv(I(0), v);
    gl_write(c, I(1), v, n);
}

H(glGetInteger64v)
{
    GLint64 v[256] = { 0 };
    uint32_t own = 0;
    int n = gl_own(I(0), &own);

    if (n) {
        if (n == 1) {
            v[0] = own;
            gl_write(c, I(1), v, 8);
        }
        return;
    }
    n = MIN(gl_count(I(0)), 256);
    glGetInteger64v(I(0), v);
    if (host.strict && (own = gl_unit_limit(I(0)))) {
        int i;

        for (i = 0; i < n; i++) {
            v[i] = MIN(v[i], (GLint64)own);
        }
    }
    gl_write(c, I(1), v, 8 * n);
}

H(glGetIntegeri_v)
{
    GLint v[4] = { 0 };

    glGetIntegeri_v(I(0), I(1), v);
    gl_put(c, I(2), v[0]);
}

H(glGetInteger64i_v)
{
    GLint64 v[4] = { 0 };

    glGetInteger64i_v(I(0), I(1), v);
    gl_write(c, I(2), v, 8);
}

#define GET3(name)                                                      \
    static void h_##name(GlCall *c)                                     \
    {                                                                   \
        GLint v[4] = { 0 };                                             \
        name(I(0), I(1), v);                                            \
        gl_put(c, I(2), v[0]);                                          \
    }
GET3(glGetShaderiv)
GET3(glGetTexParameteriv)
GET3(glGetRenderbufferParameteriv)
GET3(glGetQueryiv)
GET3(glGetSamplerParameteriv)

H(glGetProgramiv)
{
    GLint v[4] = { 0 };

    if (I(1) != GL_PROGRAM_BINARY_LENGTH) {     /* none: see gl_own() */
        glGetProgramiv(I(0), I(1), v);
    }
    gl_put(c, I(2), v[0]);
}

H(glGetQueryObjectuiv)
{
    GLuint v = 0;

    glGetQueryObjectuiv(I(0), I(1), &v);
    gl_put(c, I(2), v);
}

H(glGetTexParameterfv)
{
    GLfloat v[4] = { 0 };

    glGetTexParameterfv(I(0), I(1), v);
    gl_write(c, I(2), v, 4);
}

H(glGetSamplerParameterfv)
{
    GLfloat v[4] = { 0 };

    glGetSamplerParameterfv(I(0), I(1), v);
    gl_write(c, I(2), v, 4);
}

H(glGetFramebufferAttachmentParameteriv)
{
    GLint v = 0;

    glGetFramebufferAttachmentParameteriv(I(0), I(1), I(2), &v);
    gl_put(c, I(3), v);
}

H(glGetInternalformativ)
{
    GLint v[64] = { 0 }, n = 1;
    int32_t size = I(3);

    if (I(2) == GL_SAMPLES) {
        glGetInternalformativ(I(0), I(1), GL_NUM_SAMPLE_COUNTS, 1, &n);
    }
    n = MIN(MIN(MAX(n, 0), 64), MAX(size, 0));
    glGetInternalformativ(I(0), I(1), I(2), n, v);
    gl_write(c, I(4), v, 4 * n);
}

/*
 * A uniform's value: how many numbers it has is not asked for, it is seen.
 * The PC fills two fields that differ everywhere; where they agree
 * afterwards, the PC has written.
 */
#define GET_UNIFORM(name, type)                                         \
    static void h_##name(GlCall *c)                                     \
    {                                                                   \
        type a[16], b[16];                                              \
        int n = 16;                                                     \
        memset(a, 0x00, sizeof(a));                                     \
        memset(b, 0xff, sizeof(b));                                     \
        name(I(0), I(1), a);                                            \
        name(I(0), I(1), b);                                            \
        while (n > 0 && memcmp(&a[n - 1], &b[n - 1], 4)) {              \
            n--;                                                        \
        }                                                               \
        gl_write(c, I(2), a, 4 * n);                                    \
    }
GET_UNIFORM(glGetUniformfv, GLfloat)
GET_UNIFORM(glGetUniformiv, GLint)
GET_UNIFORM(glGetUniformuiv, GLuint)

/* an attribute whose data lies in the program's memory: the PC was not told */
static bool gl_attr_own(GlCall *c, uint32_t i, uint32_t name, uint32_t *v)
{
    GlAttrib *a;

    if (X->vao || i >= GL_NATTR) {
        return false;
    }
    a = &X->attr[i];
    if (a->buffer || !a->ptr) {
        return false;
    }
    switch (name) {
    case GL_VERTEX_ATTRIB_ARRAY_SIZE: *v = a->size; return true;
    case GL_VERTEX_ATTRIB_ARRAY_STRIDE: *v = a->stride; return true;
    case GL_VERTEX_ATTRIB_ARRAY_TYPE: *v = a->type; return true;
    case GL_VERTEX_ATTRIB_ARRAY_NORMALIZED: *v = a->norm; return true;
    case GL_VERTEX_ATTRIB_ARRAY_INTEGER: *v = a->integer; return true;
    case GL_VERTEX_ATTRIB_ARRAY_BUFFER_BINDING: *v = 0; return true;
    default: return false;
    }
}

#define GET_ATTR(name, type)                                            \
    static void h_##name(GlCall *c)                                     \
    {                                                                   \
        type v[4] = { 0 };                                              \
        uint32_t own = 0;                                               \
        if (gl_attr_own(c, I(0), I(1), &own)) {                         \
            v[0] = own;                                                 \
        } else {                                                        \
            name(I(0), I(1), v);                                        \
        }                                                               \
        gl_write(c, I(2), v, I(1) == GL_CURRENT_VERTEX_ATTRIB ? 16 : 4); \
    }
GET_ATTR(glGetVertexAttribiv, GLint)
GET_ATTR(glGetVertexAttribfv, GLfloat)
GET_ATTR(glGetVertexAttribIiv, GLint)
GET_ATTR(glGetVertexAttribIuiv, GLuint)

H(glGetVertexAttribPointerv)
{
    void *p = NULL;

    if (!X->vao && I(0) < GL_NATTR) {
        gl_put(c, I(2), X->attr[I(0)].ptr);     /* a place in a buffer too */
        return;
    }
    glGetVertexAttribPointerv(I(0), I(1), &p);
    gl_put(c, I(2), (uintptr_t)p);
}

static void gl_log_out(GlCall *c, void (*fn)(GLuint, GLsizei, GLsizei *,
                                             GLchar *))
{
    int32_t size = I(1);
    GLsizei len = 0;
    char *s;

    if (size <= 0 || size > 65536 || !(s = gl_tmp(size))) {
        gl_put(c, I(2), 0);
        return;
    }
    fn(I(0), size, &len, s);
    len = MIN(MAX(len, 0), size - 1);
    gl_put(c, I(2), len);
    gl_write(c, I(3), s, len + 1);
}

H(glGetShaderInfoLog) { gl_log_out(c, glGetShaderInfoLog); }
H(glGetProgramInfoLog) { gl_log_out(c, glGetProgramInfoLog); }
H(glGetShaderSource) { gl_log_out(c, glGetShaderSource); }

static void gl_active(GlCall *c, void (*fn)(GLuint, GLuint, GLsizei,
                                            GLsizei *, GLint *, GLenum *,
                                            GLchar *))
{
    int32_t bufsize = MIN(MAX((int32_t)I(2), 0), 1024);
    char *name = gl_tmp(bufsize + 1);
    GLsizei len = 0;
    GLint size = 0;
    GLenum type = 0;

    if (!name) {
        return;
    }
    fn(I(0), I(1), bufsize, &len, &size, &type, name);
    len = MIN(MAX(len, 0), bufsize);
    gl_put(c, I(3), len);
    gl_put(c, I(4), size);
    gl_put(c, I(5), type);
    if (bufsize) {
        gl_write(c, I(6), name, len + 1);
    }
}

H(glGetActiveUniform) { gl_active(c, glGetActiveUniform); }
H(glGetActiveAttrib) { gl_active(c, glGetActiveAttrib); }
H(glGetTransformFeedbackVarying)
{
    gl_active(c, glGetTransformFeedbackVarying);
}
H(glGetUniformLocation) { c->ret = glGetUniformLocation(I(0), gl_str(c, I(1))); }
H(glGetAttribLocation) { c->ret = glGetAttribLocation(I(0), gl_str(c, I(1))); }
H(glGetUniformBlockIndex)
{
    c->ret = glGetUniformBlockIndex(I(0), gl_str(c, I(1)));
}
H(glGetFragDataLocation)
{
    c->ret = glGetFragDataLocation(I(0), gl_str(c, I(1)));
}
H(glBindAttribLocation) { glBindAttribLocation(I(0), I(1), gl_str(c, I(2))); }

H(glGetAttachedShaders)
{
    int32_t max = MIN(MAX((int32_t)I(1), 0), 256);
    GLuint v[256] = { 0 };
    GLsizei n = 0;

    glGetAttachedShaders(I(0), max, &n, v);
    n = MIN(MAX(n, 0), max);
    gl_put(c, I(2), n);
    gl_write(c, I(3), v, 4 * n);
}

H(glGetActiveUniformBlockiv)
{
    GLint n = 1, *v;

    if (I(2) == GL_UNIFORM_BLOCK_ACTIVE_UNIFORM_INDICES) {
        glGetActiveUniformBlockiv(I(0), I(1),
                                  GL_UNIFORM_BLOCK_ACTIVE_UNIFORMS, &n);
        n = MIN(MAX(n, 0), 4096);
    }
    v = gl_tmp(4 * (n + 1));
    if (v) {
        glGetActiveUniformBlockiv(I(0), I(1), I(2), v);
        gl_write(c, I(3), v, 4 * n);
    }
}

H(glGetActiveUniformBlockName)
{
    int32_t size = MIN(MAX((int32_t)I(2), 0), 1024);
    char *name = gl_tmp(size + 1);
    GLsizei len = 0;

    if (!name) {
        return;
    }
    glGetActiveUniformBlockName(I(0), I(1), size, &len, name);
    len = MIN(MAX(len, 0), size);
    gl_put(c, I(3), len);
    if (size) {
        gl_write(c, I(4), name, len + 1);
    }
}

H(glGetActiveUniformsiv)
{
    int32_t n = I(1);
    GLuint *idx = n > 0 && n <= 4096 ? gl_in(c, I(2), 4 * n) : NULL;
    GLint *v = idx ? gl_tmp(4 * n) : NULL;

    if (v) {
        glGetActiveUniformsiv(I(0), n, idx, I(3), v);
        gl_write(c, I(4), v, 4 * n);
    } else if (n > 4096) {
        gl_err(c, GL_INVALID_VALUE);
    }
}

/* count texts of the caller, given as a list of addresses */
static const char **gl_strs(GlCall *c, uint32_t list, int32_t n)
{
    uint32_t *a = gl_in(c, list, 4 * n);
    const char **s = a ? gl_tmp(sizeof(char *) * n) : NULL;
    int32_t i;

    for (i = 0; s && i < n; i++) {
        s[i] = gl_str(c, a[i]);
    }
    return s;
}

H(glGetUniformIndices)
{
    int32_t n = I(1);
    const char **names = n > 0 && n <= 1024 ? gl_strs(c, I(2), n) : NULL;
    GLuint *v = names ? gl_tmp(4 * n) : NULL;

    if (v) {
        glGetUniformIndices(I(0), n, names, v);
        gl_write(c, I(3), v, 4 * n);
    } else if (n > 1024) {
        gl_err(c, GL_INVALID_VALUE);
    }
}

H(glTransformFeedbackVaryings)
{
    int32_t n = I(1);
    const char **names = n > 0 && n <= 64 ? gl_strs(c, I(2), n) : NULL;

    if (names || !n) {
        glTransformFeedbackVaryings(I(0), n, names, I(3));
    } else {
        gl_err(c, GL_INVALID_VALUE);
    }
}

/* ---- sync objects: the PC's are pointers, the program gets a name ---- */

static GLsync gl_sync(GlCall *c, uint32_t name)
{
    return g_hash_table_lookup(X->share->syncs, GUINT_TO_POINTER(name));
}

H(glFenceSync)
{
    GLsync s = glFenceSync(I(0), I(1));

    if (s) {
        c->ret = gl_new();
        g_hash_table_insert(X->share->syncs, GUINT_TO_POINTER(c->ret), s);
    }
}

H(glIsSync) { c->ret = gl_sync(c, I(0)) != NULL; }

H(glDeleteSync)
{
    GLsync s = gl_sync(c, I(0));

    if (s) {
        glDeleteSync(s);
        g_hash_table_remove(X->share->syncs, GUINT_TO_POINTER(I(0)));
    } else if (I(0)) {
        gl_err(c, GL_INVALID_VALUE);
    }
}

/*
 * The time to wait is 64 bits, in the third and fourth register. While the
 * PC waits the whole machine stands still, so a second is the most; every
 * call of every program is done in order anyway, and a fence is passed as
 * soon as the PC has done what came before it.
 */
H(glClientWaitSync)
{
    uint64_t ns = ((uint64_t)I(3) << 32) | I(2);

    c->ret = glClientWaitSync(gl_sync(c, I(0)), I(1),
                              MIN(ns, 1000000000ull));
}

H(glWaitSync)
{
    GLsync s = gl_sync(c, I(0));

    if (s) {
        glWaitSync(s, I(1), GL_TIMEOUT_IGNORED);
    } else {
        gl_err(c, GL_INVALID_VALUE);
    }
}

H(glGetSynciv)
{
    GLsync s = gl_sync(c, I(0));
    GLsizei len = 0;
    GLint v = 0;

    if (!s) {
        gl_err(c, GL_INVALID_VALUE);
        return;
    }
    glGetSynciv(s, I(1), 1, &len, &v);
    gl_put(c, I(3), len > 0 && (int32_t)I(2) > 0);
    if (len > 0 && (int32_t)I(2) > 0) {
        gl_put(c, I(4), v);
    }
}

/* ---- shaders ---- */

static void gl_dump(const char *kind, unsigned id, const char *ext,
                    const void *data, size_t n)
{
    g_autofree char *path = NULL;

    if (!host.dump) {
        return;
    }
    path = g_strdup_printf("%s/%s-%u.%s", host.dump, kind, id, ext);
    g_file_set_contents(path, data, n, NULL);
}

/*
 * A shader's text against what the unit's compiler takes: GLSL ES 1.00 and
 * 3.00, and the extensions its driver names. A later version cannot compile
 * there: the text is replaced by one that fails with the reason. An unknown
 * extension is only said: the compiler may know more than the driver names.
 */
static void gl_shader_strict(GlCall *c, GString *src)
{
    static const char *const known[] = {
        "all", "GL_OES_standard_derivatives", "GL_OES_EGL_image_external",
        "GL_OES_texture_3D", "GL_EXT_shader_texture_lod",
        "GL_OES_fragment_precision_high",
    };
    const char *p = src->str;
    int version = 0;

    if (!host.strict) {
        return;
    }
    while ((p = strchr(p, '#'))) {
        const char *q = p + 1;

        q += strspn(q, " \t");
        if (g_str_has_prefix(q, "version")) {
            version = atoi(q + 7);
        } else if (g_str_has_prefix(q, "extension")) {
            char name[64] = "";
            unsigned i;

            sscanf(q + 9, " %63[A-Za-z0-9_]", name);
            for (i = 0; i < ARRAY_SIZE(known) && strcmp(known[i], name); i++) {
            }
            if (i == ARRAY_SIZE(known) && name[0]) {
                gl_strict(c, "a shader asks for the extension %s, which the "
                          "unit's driver does not name", name);
            }
        }
        p = q;
    }
    if (version > 300) {
        gl_strict(c, "a shader in GLSL ES %d: the unit's compiler has 1.00 "
                  "and 3.00", version);
        g_string_printf(src, "#error GLSL ES %d: the unit has 1.00 and 3.00\n",
                        version);
    }
}

H(glShaderSource)
{
    int32_t n = I(1), i;
    uint32_t *strs = n > 0 && n <= 4096 ? gl_in(c, I(2), 4 * n) : NULL;
    uint32_t *lens = strs && I(3) ? gl_in(c, I(3), 4 * n) : NULL;
    GString *all;
    const char *p;

    if (n > 4096) {
        gl_err(c, GL_INVALID_VALUE);
        return;
    }
    all = g_string_new(NULL);
    for (i = 0; strs && i < n; i++) {
        int32_t len = lens ? (int32_t)lens[i] : -1;
        uint32_t a = strs[i];
        char buf[256];

        /* a text of any length, a piece at a time */
        while (a && len && all->len <= GL_MAX_SRC) {
            unsigned k = sizeof(buf) - (a & 255);

            k = len > 0 ? MIN(k, (unsigned)len) : k;
            k = gl_mem(c, a, buf, k, false);
            if (!k) {
                /* not in memory yet: the caller faults on it and calls again (gl_call) */
                c->fault = a;
                g_string_free(all, true);
                return;
            }
            if (len < 0) {
                unsigned z = strnlen(buf, k);

                g_string_append_len(all, buf, z);
                if (z < k) {
                    break;
                }
            } else {
                g_string_append_len(all, buf, k);
                len -= k;
            }
            a += k;
        }
    }
    if (all->len > GL_MAX_SRC) {
        /* no shader is that long; a text without an end is */
        gl_err(c, GL_INVALID_VALUE);
        gl_warn(c, "a shader source of more than 4 MiB: not taken");
    } else {
        gl_shader_strict(c, all);
        p = all->str;
        glShaderSource(I(0), 1, &p, NULL);
        gl_dump("shader", I(0), "txt", all->str, all->len);
    }
    g_string_free(all, true);
}

/*
 * A shader compiled for the PowerVR chip. It cannot run on the PC and its
 * source is not in it. For now the shader gets a source that compiles and
 * draws nothing, so that the program links; the binary goes to the dump
 * folder. What it should draw has to be written by hand from the names the
 * program asks for.
 */
static void gl_binary_shader(GlCall *c, GLuint shader)
{
    static const char *vs = "void main() { gl_Position = vec4(2.0, 2.0, 2.0, 1.0); }";
    static const char *fs = "void main() { gl_FragColor = vec4(0.0); }";
    GLint type = 0;

    glGetShaderiv(shader, GL_SHADER_TYPE, &type);
    glShaderSource(shader, 1, type == GL_VERTEX_SHADER ? &vs : &fs, NULL);
    glCompileShader(shader);
    g_hash_table_insert(X->share->binary, GUINT_TO_POINTER(shader),
                        GUINT_TO_POINTER(1));
}

H(glShaderBinary)
{
    int32_t n = I(0), len = I(4), i;
    GLuint *ids = n > 0 && n < 16 ? gl_in(c, I(1), 4 * n) : NULL;
    void *bin = len > 0 && len < (16 << 20) ? gl_in(c, I(3), len) : NULL;

    for (i = 0; ids && i < n; i++) {
        if (bin) {
            gl_dump("shader", ids[i], "bin", bin, len);
        }
        gl_binary_shader(c, ids[i]);
    }
    gl_warn(c, "a shader compiled for the PowerVR chip: replaced by one "
               "that draws nothing");
}

/* no binary of a program is handed out (gl_own), so none can come back */
H(glGetProgramBinary)
{
    gl_put(c, I(2), 0);
    gl_err(c, GL_INVALID_OPERATION);
}

H(glProgramBinary) { gl_err(c, GL_INVALID_OPERATION); }

/* ---- buffers ---- */

/* the buffer bound to a target: the ones that matter are known, the PC knows the rest */
static uint32_t gl_bound(GlCall *c, uint32_t target)
{
    GLenum q;
    GLint v = 0;

    switch (target) {
    case GL_ARRAY_BUFFER: return X->array_buffer;
    case GL_ELEMENT_ARRAY_BUFFER: return X->element_buffer;
    case GL_PIXEL_PACK_BUFFER: return X->pack_buffer;
    case GL_PIXEL_UNPACK_BUFFER: return X->unpack_buffer;
    case GL_COPY_READ_BUFFER: q = GL_COPY_READ_BUFFER_BINDING; break;
    case GL_COPY_WRITE_BUFFER: q = GL_COPY_WRITE_BUFFER_BINDING; break;
    case GL_TRANSFORM_FEEDBACK_BUFFER:
        q = GL_TRANSFORM_FEEDBACK_BUFFER_BINDING;
        break;
    case GL_UNIFORM_BUFFER: q = GL_UNIFORM_BUFFER_BINDING; break;
    default: return 0;
    }
    glGetIntegerv(q, &v);
    return v;
}

static GlBuf *gl_buf(GlCall *c, uint32_t target, bool make)
{
    uint32_t name = gl_bound(c, target);
    GlBuf *b;

    if (!name) {
        return NULL;
    }
    b = g_hash_table_lookup(X->share->bufs, GUINT_TO_POINTER(name));
    if (!b && make) {
        GLint size = 0;

        /* one that got its data where we did not see it */
        glGetBufferParameteriv(target, GL_BUFFER_SIZE, &size);
        b = g_new0(GlBuf, 1);
        b->size = MAX(size, 0);
        g_hash_table_insert(X->share->bufs, GUINT_TO_POINTER(name), b);
    }
    return b;
}

/*
 * The buffer's content on our side, for looking at indices and for what a
 * mapping starts with. Fetched from the PC once if it was not kept from the
 * start; kept up to date from then on.
 */
static bool gl_buf_copy(GlCall *c, uint32_t target, GlBuf *b)
{
    uint8_t *p;

    if (b->copy_ok) {
        return true;
    }
    if (!b->size || b->size > GL_MAX_COPY || !(p = g_try_malloc(b->size))) {
        return false;
    }
    if (b->fresh) {
        memset(p, 0, b->size);
    } else {
        void *m = glMapBufferRange(target, 0, b->size, GL_MAP_READ_BIT);

        if (!m) {
            g_free(p);
            return false;
        }
        memcpy(p, m, b->size);
        glUnmapBuffer(target);
    }
    g_free(b->copy);
    b->copy = p;
    b->copy_ok = b->keep = true;
    return true;
}

H(glBindBuffer)
{
    switch (I(0)) {
    case GL_ARRAY_BUFFER: X->array_buffer = I(1); break;
    case GL_ELEMENT_ARRAY_BUFFER: X->element_buffer = I(1); break;
    case GL_PIXEL_PACK_BUFFER: X->pack_buffer = I(1); break;
    case GL_PIXEL_UNPACK_BUFFER: X->unpack_buffer = I(1); break;
    }
    glBindBuffer(I(0), I(1));
}

H(glBufferData)
{
    int32_t size = I(1);
    void *data = NULL;
    GlBuf *b;

    if (size < 0) {
        glBufferData(I(0), size, NULL, I(3));   /* the PC says what is wrong */
        return;
    }
    if ((uint32_t)size > GL_MAX_BUF) {
        gl_err(c, GL_OUT_OF_MEMORY);
        return;
    }
    if (I(2)) {
        data = gl_in(c, I(2), size);
    }
    glBufferData(I(0), size, data, I(3));
    c->t->buf_size = size;
    b = gl_buf(c, I(0), true);
    if (!b) {
        return;
    }
    b->size = size;
    b->mapped = false;          /* new data ends a mapping */
    b->fresh = !I(2);
    if (I(0) == GL_ELEMENT_ARRAY_BUFFER) {
        b->keep = true;
    }
    b->copy_ok = false;
    if (b->keep && (uint32_t)size <= GL_MAX_COPY) {
        uint8_t *p = g_try_realloc(b->copy, MAX(size, 1));

        if (p) {
            b->copy = p;
            if (data) {
                memcpy(p, data, size);
            } else {
                memset(p, 0, size);
            }
            /* data that could not be read is not what the PC has */
            b->copy_ok = data || !I(2);
        }
    }
    if (!b->copy_ok) {
        g_free(b->copy);
        b->copy = NULL;
    }
}

static void gl_sub_data(GlCall *c, uint32_t target, uint32_t off,
                        uint32_t size, const void *data)
{
    GlBuf *b = gl_buf(c, target, false);

    glBufferSubData(target, (int32_t)off, (int32_t)size, data);
    if (!b) {
        return;
    }
    if (b->copy_ok && (uint64_t)off + size <= b->size) {
        memcpy(b->copy + off, data, size);
    }
    b->fresh = b->fresh && b->copy_ok;
}

H(glBufferSubData)
{
    uint32_t size = I(2);
    void *data = size <= GL_MAX_BUF ? gl_in(c, I(3), size) : NULL;

    if (data) {
        gl_sub_data(c, I(0), I(1), size, data);
    } else if (size > GL_MAX_BUF) {
        gl_err(c, GL_INVALID_VALUE);
    }
}

H(glCopyBufferSubData)
{
    GlBuf *b = gl_buf(c, I(1), false);

    glCopyBufferSubData(I(0), I(1), (int32_t)I(2), (int32_t)I(3),
                        (int32_t)I(4));
    if (b) {
        /* written where we do not see: the copy is fetched again when needed */
        b->copy_ok = b->fresh = false;
    }
}

/*
 * glMapBuffer*. The program writes into memory of its own (its malloc);
 * glUnmapBuffer brings it over and frees it. The memory starts with what
 * the buffer holds unless the program says it will write all of it anyway,
 * because a program may change a part and expect the rest to stay.
 */
static void gl_map(GlCall *c, uint32_t target, uint32_t off, uint32_t len,
                   uint32_t access)
{
    GlBuf *b = gl_buf(c, target, true);
    GlThread *t = c->t;

    if (!b || b->mapped || !(access & (GL_MAP_READ_BIT | GL_MAP_WRITE_BIT))) {
        gl_err(c, GL_INVALID_OPERATION);
        return;
    }
    if (!len || len > GL_MAX_BUF || (uint64_t)off + len > b->size) {
        gl_err(c, GL_INVALID_VALUE);
        return;
    }
    g_free(t->fill);
    t->fill = NULL;
    t->fill_len = len;
    if (!(access & (GL_MAP_INVALIDATE_RANGE_BIT |
                    GL_MAP_INVALIDATE_BUFFER_BIT))) {
        t->fill = g_try_malloc(len);
        if (t->fill && gl_buf_copy(c, target, b)) {
            memcpy(t->fill, b->copy + off, len);
        } else if (t->fill) {
            /* too large to keep a copy of: this part from the PC */
            void *m = glMapBufferRange(target, (int32_t)off, (int32_t)len,
                                       GL_MAP_READ_BIT);

            if (m) {
                memcpy(t->fill, m, len);
                glUnmapBuffer(target);
            } else {
                memset(t->fill, 0, len);
            }
        }
    }
    b->mapped = true;
    b->map_ptr = 0;
    b->map_off = off;
    b->map_len = len;
    b->map_access = access;
    t->map_ctx = X->handle;
    t->map_buf = gl_bound(c, target);
    gl_guest_call(c, GLTAB_MALLOC, GL_STEP_MAP, 1, MAX(len, 16));
    if (!c->jump) {
        b->mapped = false;
    }
}

/* the program's malloc has returned: its memory gets the buffer's content */
static void gl_map_done(GlCall *c, uint32_t ptr)
{
    GlThread *t = c->t;
    GlCtx *x = host.ok ? g_hash_table_lookup(host.ctx,
                                    GUINT_TO_POINTER(t->map_ctx)) : NULL;
    GlBuf *b = x ? g_hash_table_lookup(x->share->bufs,
                                       GUINT_TO_POINTER(t->map_buf)) : NULL;

    if (b && b->mapped && !b->map_ptr) {
        if (ptr) {
            b->map_ptr = ptr;
            if (t->fill && !gl_write(c, ptr, t->fill, t->fill_len)) {
                gl_warn(c, "cannot fill the memory of a mapped buffer");
            }
        } else {
            b->mapped = false;
            if (!x->err) {
                x->err = GL_OUT_OF_MEMORY;
            }
        }
    }
    g_free(t->fill);
    t->fill = NULL;
    c->ret = ptr;
}

H(glMapBufferRange) { gl_map(c, I(0), I(1), I(2), I(3)); }

H(glMapBufferOES)
{
    GlBuf *b = gl_buf(c, I(0), true);
    uint32_t access = I(1) == 0x88b8 ? GL_MAP_READ_BIT :        /* READ_ONLY */
                      I(1) == 0x88ba ? GL_MAP_READ_BIT | GL_MAP_WRITE_BIT :
                      GL_MAP_WRITE_BIT;

    gl_map(c, I(0), 0, b ? b->size : 0, access);
}

H(glFlushMappedBufferRange)
{
    GlBuf *b = gl_buf(c, I(0), false);
    uint32_t off = I(1), len = I(2);
    void *data;

    if (!b || !b->mapped || !b->map_ptr ||
        !(b->map_access & GL_MAP_FLUSH_EXPLICIT_BIT)) {
        gl_err(c, GL_INVALID_OPERATION);
        return;
    }
    if ((uint64_t)off + len > b->map_len) {
        gl_err(c, GL_INVALID_VALUE);
        return;
    }
    data = len ? gl_in(c, b->map_ptr + off, len) : NULL;
    if (data) {
        gl_sub_data(c, I(0), b->map_off + off, len, data);
    }
}

H(glUnmapBuffer)
{
    GlBuf *b = gl_buf(c, I(0), false);
    uint32_t ptr;

    if (!b || !b->mapped || !b->map_ptr) {
        gl_err(c, GL_INVALID_OPERATION);
        return;
    }
    /* what was flushed by hand is over already; what was only read stays */
    if ((b->map_access & GL_MAP_WRITE_BIT) &&
        !(b->map_access & GL_MAP_FLUSH_EXPLICIT_BIT)) {
        void *data = gl_in(c, b->map_ptr, b->map_len);

        if (data) {
            gl_sub_data(c, I(0), b->map_off, b->map_len, data);
        }
    }
    ptr = b->map_ptr;
    b->mapped = false;
    b->map_ptr = 0;
    c->ret = 1;
    /* the program's memory is given back by its own free() */
    gl_guest_call(c, GLTAB_FREE, GL_STEP_RET1, 1, ptr);
}

H(glGetBufferPointerv)
{
    GlBuf *b = gl_buf(c, I(0), false);

    gl_put(c, I(2), b && b->mapped ? b->map_ptr : 0);
}

/* a mapping is ours, so are the questions about it */
static bool gl_buf_own(GlCall *c, uint32_t target, uint32_t name,
                       uint32_t *v)
{
    GlBuf *b = gl_buf(c, target, false);
    bool m = b && b->mapped;

    switch (name) {
    case GL_BUFFER_MAPPED: *v = m; return true;
    case GL_BUFFER_MAP_LENGTH: *v = m ? b->map_len : 0; return true;
    case GL_BUFFER_MAP_OFFSET: *v = m ? b->map_off : 0; return true;
    case GL_BUFFER_ACCESS_FLAGS: *v = m ? b->map_access : 0; return true;
    case GL_BUFFER_ACCESS_OES: *v = GL_WRITE_ONLY_OES; return true;
    default: return false;
    }
}

H(glGetBufferParameteriv)
{
    GLint v[4] = { 0 };
    uint32_t own = 0;

    if (gl_buf_own(c, I(0), I(1), &own)) {
        v[0] = own;
    } else {
        glGetBufferParameteriv(I(0), I(1), v);
    }
    gl_put(c, I(2), v[0]);
}

H(glGetBufferParameteri64v)
{
    GLint64 v[4] = { 0 };
    uint32_t own = 0;

    if (gl_buf_own(c, I(0), I(1), &own)) {
        v[0] = own;
    } else {
        glGetBufferParameteri64v(I(0), I(1), v);
    }
    gl_write(c, I(2), v, 8);
}

/* ---- textures ---- */

static unsigned gl_pixel_bytes(uint32_t format, uint32_t type)
{
    unsigned n;

    switch (format) {
    case GL_ALPHA: case GL_LUMINANCE: case GL_RED: case GL_RED_INTEGER:
    case GL_DEPTH_COMPONENT:
        n = 1;
        break;
    case GL_LUMINANCE_ALPHA: case GL_RG: case GL_RG_INTEGER:
    case GL_DEPTH_STENCIL:
        n = 2;
        break;
    case GL_RGB: case GL_RGB_INTEGER:
        n = 3;
        break;
    default:
        n = 4;
        break;
    }
    switch (type) {
    case GL_UNSIGNED_BYTE: case GL_BYTE:
        return n;
    case GL_UNSIGNED_SHORT_5_6_5: case GL_UNSIGNED_SHORT_4_4_4_4:
    case GL_UNSIGNED_SHORT_5_5_5_1: case 0x8365: case 0x8366:
        return 2;
    case GL_UNSIGNED_SHORT: case GL_SHORT: case GL_HALF_FLOAT:
    case GL_HALF_FLOAT_OES:
        return 2 * n;
    case GL_UNSIGNED_INT_24_8: case GL_UNSIGNED_INT_2_10_10_10_REV:
    case GL_UNSIGNED_INT_10F_11F_11F_REV: case GL_UNSIGNED_INT_5_9_9_9_REV:
        return 4;
    default:
        return 4 * n;
    }
}

/* sizes come from the program: no sum or product may wrap */
static uint64_t gl_mul(uint64_t a, uint64_t b)
{
    uint64_t r;

    return __builtin_mul_overflow(a, b, &r) ? UINT64_MAX : r;
}

static uint64_t gl_add(uint64_t a, uint64_t b)
{
    uint64_t r;

    return __builtin_add_overflow(a, b, &r) ? UINT64_MAX : r;
}

/*
 * The bytes a picture of w x h x d takes in memory under the pixel store
 * settings s, from the address the call names to the last byte the PC
 * touches: rows can be longer than the picture, rows, pixels and whole
 * pictures can be skipped, and each row starts at a multiple of the
 * alignment.
 */
static uint64_t gl_image_bytes(const GlPix *s, uint64_t w, uint64_t h,
                               uint64_t d, uint64_t bpp, bool three)
{
    uint64_t rl = s->row_length ? s->row_length : w;
    uint64_t ih = three && s->image_height ? s->image_height : h;
    uint64_t row = gl_mul(gl_add(gl_mul(rl, bpp), s->align - 1) / s->align,
                          s->align);
    uint64_t image = gl_mul(ih, row), n;

    if (!w || !h || !d) {
        return 0;
    }
    n = gl_add(gl_mul(s->skip_rows, row), gl_mul(s->skip_pixels, bpp));
    if (three) {
        n = gl_add(n, gl_mul(s->skip_images, image));
    }
    n = gl_add(n, gl_mul(d - 1, image));
    n = gl_add(n, gl_mul(h - 1, row));
    return gl_add(n, gl_mul(w, bpp));
}

static bool gl_dim_ok(uint32_t v)
{
    return v <= (host.max_tex ? host.max_tex : 16384);
}

/*
 * The picture a texture call points at. False: the call must not be made
 * (an error is set). *p stays NULL when there is no data, when the PC will
 * refuse the size before it reads anything, or when the program's memory
 * cannot be read. With a pixel buffer bound the "address" is a place in it.
 */
static bool gl_pixels(GlCall *c, uint32_t a, uint32_t w, uint32_t h,
                      uint32_t d, uint32_t format, uint32_t type, bool three,
                      const void **p)
{
    uint64_t n;

    *p = NULL;
    if (X->unpack_buffer) {
        *p = (void *)(uintptr_t)a;
        return true;
    }
    if (!a || !gl_dim_ok(w) || !gl_dim_ok(h) || !gl_dim_ok(d)) {
        return true;
    }
    n = gl_image_bytes(&X->unpack, w, h, d, gl_pixel_bytes(format, type),
                       three);
    if (n > GL_MAX_IN) {
        gl_err(c, GL_OUT_OF_MEMORY);
        return false;
    }
    if (n) {
        *p = gl_in(c, a, n);
    }
    return true;
}

/*
 * The settings are passed on as they come; ours are changed only by what
 * the PC takes too, so that both always reckon with the same numbers.
 */
H(glPixelStorei)
{
    int32_t v = I(1);
    bool align = v == 1 || v == 2 || v == 4 || v == 8;

    switch (I(0)) {
    case GL_UNPACK_ALIGNMENT:
        if (align) {
            X->unpack.align = v;
        }
        break;
    case GL_PACK_ALIGNMENT:
        if (align) {
            X->pack.align = v;
        }
        break;
#define STORE(name, field)                                              \
    case name:                                                          \
        if (v >= 0) {                                                   \
            field = v;                                                  \
        }                                                               \
        break;
    STORE(GL_UNPACK_ROW_LENGTH, X->unpack.row_length)
    STORE(GL_UNPACK_SKIP_ROWS, X->unpack.skip_rows)
    STORE(GL_UNPACK_SKIP_PIXELS, X->unpack.skip_pixels)
    STORE(GL_UNPACK_IMAGE_HEIGHT, X->unpack.image_height)
    STORE(GL_UNPACK_SKIP_IMAGES, X->unpack.skip_images)
    STORE(GL_PACK_ROW_LENGTH, X->pack.row_length)
    STORE(GL_PACK_SKIP_ROWS, X->pack.skip_rows)
    STORE(GL_PACK_SKIP_PIXELS, X->pack.skip_pixels)
#undef STORE
    }
    glPixelStorei(I(0), I(1));
}

H(glTexImage2D)
{
    const void *p;

    if (gl_size_ok(c, "a texture", I(3), I(4), 0) &&
        gl_pixels(c, I(8), I(3), I(4), 1, I(6), I(7), false, &p)) {
        glTexImage2D(I(0), I(1), I(2), I(3), I(4), I(5), I(6), I(7), p);
    }
}

H(glTexSubImage2D)
{
    const void *p;

    if (gl_pixels(c, I(8), I(4), I(5), 1, I(6), I(7), false, &p) &&
        (p || X->unpack_buffer)) {
        glTexSubImage2D(I(0), I(1), I(2), I(3), I(4), I(5), I(6), I(7), p);
    }
}

H(glTexImage3D)
{
    const void *p;

    if (gl_size_ok(c, "a texture", I(3), I(4), I(5)) &&
        gl_pixels(c, I(9), I(3), I(4), I(5), I(7), I(8), true, &p)) {
        glTexImage3D(I(0), I(1), I(2), I(3), I(4), I(5), I(6), I(7), I(8), p);
    }
}

H(glTexSubImage3D)
{
    const void *p;

    if (gl_pixels(c, I(10), I(5), I(6), I(7), I(8), I(9), true, &p) &&
        (p || X->unpack_buffer)) {
        glTexSubImage3D(I(0), I(1), I(2), I(3), I(4), I(5), I(6), I(7), I(8),
                        I(9), p);
    }
}

/* the chip's own formats: PVRTC 2 and 4 bits, with and without alpha, and PVRTC2 */
static bool gl_pvrtc(uint32_t format)
{
    return (format >= 0x8c00 && format <= 0x8c03) || format == 0x9137 ||
           format == 0x9138;
}

/* a format the PC's driver does not take: a grey picture of that size */
static void gl_grey(GlCall *c, uint32_t target, uint32_t level, uint32_t w,
                    uint32_t h)
{
    static GHashTable *seen;
    uint8_t *p;

    if (!seen) {
        seen = g_hash_table_new(NULL, NULL);
    }
    if (g_hash_table_add(seen, GUINT_TO_POINTER(I(2)))) {
        warn_report("ihu-gl: compressed texture format %#x is the PowerVR "
                    "chip's: grey instead", I(2));
    }
    if (!w || !h || !gl_dim_ok(w) || !gl_dim_ok(h)) {
        gl_err(c, GL_INVALID_VALUE);
        return;
    }
    p = gl_tmp((size_t)w * h * 4);
    if (!p) {
        gl_err(c, GL_OUT_OF_MEMORY);
        return;
    }
    memset(p, 0x60, (size_t)w * h * 4);
    /* our picture, so our settings for the length of the call */
    if (X->unpack_buffer) {
        glBindBuffer(GL_PIXEL_UNPACK_BUFFER, 0);
    }
    glPixelStorei(GL_UNPACK_ALIGNMENT, 1);
    glPixelStorei(GL_UNPACK_ROW_LENGTH, 0);
    glPixelStorei(GL_UNPACK_SKIP_ROWS, 0);
    glPixelStorei(GL_UNPACK_SKIP_PIXELS, 0);
    glTexImage2D(target, level, GL_RGBA, w, h, 0, GL_RGBA, GL_UNSIGNED_BYTE,
                 p);
    glPixelStorei(GL_UNPACK_ALIGNMENT, X->unpack.align);
    glPixelStorei(GL_UNPACK_ROW_LENGTH, X->unpack.row_length);
    glPixelStorei(GL_UNPACK_SKIP_ROWS, X->unpack.skip_rows);
    glPixelStorei(GL_UNPACK_SKIP_PIXELS, X->unpack.skip_pixels);
    if (X->unpack_buffer) {
        glBindBuffer(GL_PIXEL_UNPACK_BUFFER, X->unpack_buffer);
    }
}

/* the data of a compressed picture; false: the call must not be made */
static bool gl_packed(GlCall *c, uint32_t a, int32_t size, const void **p)
{
    *p = NULL;
    if (X->unpack_buffer) {
        *p = (void *)(uintptr_t)a;
    } else if (size > 0) {
        if ((uint32_t)size > GL_MAX_BUF) {
            gl_err(c, GL_OUT_OF_MEMORY);
            return false;
        }
        *p = gl_in(c, a, size);
    }
    return true;
}

/*
 * The program's errors stay as they are: only the chip's own formats, which
 * no PC takes, become grey; another format the PC refuses is the PC's error
 * for the program to see.
 */
H(glCompressedTexImage2D)
{
    const void *p;

    if (!gl_format_ok(c, I(2)) ||
        !gl_size_ok(c, "a texture", I(3), I(4), 0)) {
        return;
    }
    if (gl_pvrtc(I(2))) {
        gl_grey(c, I(0), I(1), I(3), I(4));
    } else if (gl_packed(c, I(7), I(6), &p)) {
        glCompressedTexImage2D(I(0), I(1), I(2), I(3), I(4), I(5), I(6), p);
    }
}

H(glCompressedTexSubImage2D)
{
    const void *p;

    if (gl_pvrtc(I(6)) || !gl_format_ok(c, I(6))) {
        return;             /* into a grey picture: it stays grey */
    }
    if (gl_packed(c, I(8), I(7), &p) && (p || X->unpack_buffer)) {
        glCompressedTexSubImage2D(I(0), I(1), I(2), I(3), I(4), I(5), I(6),
                                  I(7), p);
    }
}

H(glCompressedTexImage3D)
{
    const void *p;

    if (gl_format_ok(c, I(2)) &&
        gl_size_ok(c, "a texture", I(3), I(4), I(5)) &&
        gl_packed(c, I(8), I(7), &p)) {
        glCompressedTexImage3D(I(0), I(1), I(2), I(3), I(4), I(5), I(6), I(7),
                               p);
    }
}

H(glCompressedTexSubImage3D)
{
    const void *p;

    if (gl_format_ok(c, I(8)) && gl_packed(c, I(10), I(9), &p) &&
        (p || X->unpack_buffer)) {
        glCompressedTexSubImage3D(I(0), I(1), I(2), I(3), I(4), I(5), I(6),
                                  I(7), I(8), I(9), p);
    }
}

H(glReadPixels)
{
    uint32_t w = I(2), h = I(3);
    uint64_t n;
    void *p;

    if (X->pack_buffer) {
        /* into a buffer of the PC: the "address" is a place in it */
        glReadPixels(I(0), I(1), w, h, I(4), I(5), (void *)(uintptr_t)I(6));
        return;
    }
    if (!gl_dim_ok(w) || !gl_dim_ok(h)) {
        /* below zero, or more than any picture here has */
        gl_err(c, (int32_t)w < 0 || (int32_t)h < 0 ? GL_INVALID_VALUE :
                                                      GL_OUT_OF_MEMORY);
        return;
    }
    n = gl_image_bytes(&X->pack, w, h, 1, gl_pixel_bytes(I(4), I(5)), false);
    if (!n) {
        return;
    }
    if (n > GL_MAX_BUF) {
        gl_err(c, GL_OUT_OF_MEMORY);
        return;
    }
    /*
     * The PC writes only the pixels; what lies between them (skipped rows,
     * the rest of longer rows) must stay as the program has it, so its
     * memory is taken first.
     */
    p = gl_tmp(n);
    if (!p) {
        gl_err(c, GL_OUT_OF_MEMORY);
        return;
    }
    gl_mem(c, I(6), p, n, false);
    glReadPixels(I(0), I(1), w, h, I(4), I(5), p);
    gl_write(c, I(6), p, n);
}

/* ---- vertex data and drawing ---- */

H(glGenVertexArrays)
{
    int32_t n = I(0), i;
    GLuint *ids;

    if (n <= 0 || n > 65536 || !(ids = gl_tmp(4 * n))) {
        return;
    }
    glGenVertexArrays(n, ids);
    for (i = 0; i < n; i++) {
        if (ids[i]) {
            g_hash_table_insert(X->vaos, GUINT_TO_POINTER(ids[i]), NULL);
        }
    }
    gl_write(c, I(1), ids, 4 * n);
}

/*
 * The index buffer belongs to the vertex array that is bound, the one with
 * no name included: each has its own, and it comes back with the array.
 */
H(glBindVertexArray)
{
    uint32_t v = I(0);

    if (v == X->vao ||
        (v && !g_hash_table_contains(X->vaos, GUINT_TO_POINTER(v)))) {
        glBindVertexArray(v);       /* nothing changes, or the PC refuses */
        return;
    }
    g_hash_table_insert(X->vaos, GUINT_TO_POINTER(X->vao),
                        GUINT_TO_POINTER(X->element_buffer));
    X->vao = v;
    X->element_buffer = GPOINTER_TO_UINT(g_hash_table_lookup(X->vaos,
                                                    GUINT_TO_POINTER(v)));
    glBindVertexArray(v);
}

H(glDeleteVertexArrays)
{
    int32_t n = I(0), i;
    GLuint *ids = n > 0 && n <= 65536 ? gl_in(c, I(1), 4 * n) : NULL;

    if (!ids) {
        return;
    }
    for (i = 0; i < n; i++) {
        if (!ids[i]) {
            continue;
        }
        g_hash_table_remove(X->vaos, GUINT_TO_POINTER(ids[i]));
        if (X->vao == ids[i]) {
            /* the one in use: the array with no name takes its place */
            X->vao = 0;
            X->element_buffer = GPOINTER_TO_UINT(g_hash_table_lookup(X->vaos,
                                                                     NULL));
        }
    }
    glDeleteVertexArrays(n, ids);
}

H(glEnableVertexAttribArray)
{
    if (!X->vao && I(0) < GL_NATTR) {
        X->attr[I(0)].on = true;
    }
    glEnableVertexAttribArray(I(0));
}

H(glDisableVertexAttribArray)
{
    if (!X->vao && I(0) < GL_NATTR) {
        X->attr[I(0)].on = false;
    }
    glDisableVertexAttribArray(I(0));
}

H(glVertexAttribDivisor)
{
    if (!X->vao && I(0) < GL_NATTR) {
        X->attr[I(0)].divisor = I(1);
    }
    glVertexAttribDivisor(I(0), I(1));
}

static void gl_pointer(GlCall *c, bool integer)
{
    uint32_t i = I(0), ptr = integer ? I(4) : I(5);
    int32_t size = I(1), stride = integer ? I(3) : I(4);

    if (!X->array_buffer && ptr) {
        /* data in the program's memory: only the array with no name may */
        if (X->vao) {
            gl_err(c, GL_INVALID_OPERATION);
            return;
        }
        /* and we copy it by these numbers, so they must make sense */
        if (i >= GL_NATTR || size < 1 || size > 4 || stride < 0 ||
            stride > 65536) {
            gl_err(c, GL_INVALID_VALUE);
            return;
        }
    }
    if (!X->vao && i < GL_NATTR) {
        GlAttrib *a = &X->attr[i];

        a->norm = integer ? false : I(3) != 0;
        a->integer = integer;
        a->size = size;
        a->stride = stride;
        a->type = I(2);
        a->ptr = ptr;
        a->buffer = X->array_buffer;
        a->lost = false;
    }
    if (X->array_buffer || !ptr) {
        if (integer) {
            glVertexAttribIPointer(i, size, I(2), stride,
                                   (void *)(uintptr_t)ptr);
        } else {
            glVertexAttribPointer(i, size, I(2), I(3), stride,
                                  (void *)(uintptr_t)ptr);
        }
    }
}

H(glVertexAttribPointer) { gl_pointer(c, false); }
H(glVertexAttribIPointer) { gl_pointer(c, true); }

static unsigned gl_type_bytes(uint32_t type)
{
    switch (type) {
    case GL_BYTE: case GL_UNSIGNED_BYTE:
        return 1;
    case GL_SHORT: case GL_UNSIGNED_SHORT: case GL_HALF_FLOAT:
    case GL_HALF_FLOAT_OES:
        return 2;
    default:
        return 4;
    }
}

/* an attribute that is on and has its data in the program's memory, or none */
static bool gl_client(const GlAttrib *a)
{
    return a->on && !a->buffer && (a->ptr || a->lost);
}

static bool gl_client_arrays(GlCall *c)
{
    int i;

    for (i = 0; !X->vao && i < GL_NATTR; i++) {
        if (gl_client(&X->attr[i])) {
            return true;
        }
    }
    return false;
}

/*
 * The attribute places the program in use reads, as bits. An array that is
 * on but that the program does not read is never looked at by a driver, and
 * programs leave such arrays on with pointers long gone; only what is read
 * has to be there. All bits if it cannot be told.
 */
static uint32_t gl_program_attrs(GlCall *c)
{
    GLint prog = 0, n = 0, i;
    uint32_t mask = 0;
    gpointer v;

    glGetIntegerv(GL_CURRENT_PROGRAM, &prog);
    if (prog <= 0) {
        return 0xffff;
    }
    v = g_hash_table_lookup(X->share->attrs, GUINT_TO_POINTER(prog));
    if (v) {
        return GPOINTER_TO_UINT(v) & 0xffff;
    }
    glGetProgramiv(prog, GL_ACTIVE_ATTRIBUTES, &n);
    for (i = 0; i < n; i++) {
        char name[256] = "";
        GLsizei len = 0;
        GLint size = 0, loc, k, cols;
        GLenum type = 0;

        glGetActiveAttrib(prog, i, sizeof(name), &len, &size, &type, name);
        if (!strncmp(name, "gl_", 3)) {
            continue;
        }
        loc = glGetAttribLocation(prog, name);
        if (loc < 0) {
            mask = 0xffff;
            break;
        }
        switch (type) {
        case GL_FLOAT_MAT2: case GL_FLOAT_MAT2x3: case GL_FLOAT_MAT2x4:
            cols = 2;
            break;
        case GL_FLOAT_MAT3: case GL_FLOAT_MAT3x2: case GL_FLOAT_MAT3x4:
            cols = 3;
            break;
        case GL_FLOAT_MAT4: case GL_FLOAT_MAT4x2: case GL_FLOAT_MAT4x3:
            cols = 4;
            break;
        default:
            cols = 1;
            break;
        }
        for (k = 0; k < cols * MAX(size, 1) && loc + k < GL_NATTR; k++) {
            mask |= 1u << (loc + k);
        }
    }
    g_hash_table_insert(X->share->attrs, GUINT_TO_POINTER(prog),
                        GUINT_TO_POINTER(mask | 0x10000));
    return mask;
}

/* after the draw: the arrays that were switched off for it are on again */
static void gl_arrays_done(uint32_t off)
{
    int i;

    for (i = 0; off && i < GL_NATTR; i++) {
        if (off & (1u << i)) {
            glEnableVertexAttribArray(i);
        }
    }
}

/*
 * Bring over the vertex data that lies in the program's memory: `count`
 * vertices for an array that steps with the vertex, one entry per `divisor`
 * instances for one that steps with the instance. Each array has a buffer
 * of its own here that lives as long as the context, because the PC keeps
 * the pointer after the draw.
 *
 * False: the draw must not be made, an error is set: an array the program
 * reads could not be copied, and the PC would read whatever the pointer of
 * an earlier draw points at. Arrays the program does not read are switched
 * off on the PC for the draw (*off) instead of being copied.
 */
static bool gl_arrays(GlCall *c, uint64_t count, uint32_t instances,
                      uint32_t *off)
{
    bool any = false, ok = true;
    uint32_t used;
    int i;

    *off = 0;
    if (!gl_client_arrays(c)) {
        return true;
    }
    if (count > (16u << 20)) {
        gl_err(c, GL_OUT_OF_MEMORY);
        return false;
    }
    used = gl_program_attrs(c);
    for (i = 0; i < GL_NATTR; i++) {
        GlAttrib *a = &X->attr[i];
        uint64_t one, stride, n, need;

        if (!gl_client(a)) {
            continue;
        }
        if (!(used & (1u << i))) {
            glDisableVertexAttribArray(i);
            *off |= 1u << i;
            continue;
        }
        n = a->divisor ? ((uint64_t)instances + a->divisor - 1) / a->divisor :
            count;
        if (!n) {
            continue;       /* nothing is drawn from it */
        }
        one = a->size * gl_type_bytes(a->type);
        stride = a->stride ? a->stride : one;
        need = (n - 1) * stride + one;
        if (a->lost || need > GL_MAX_BUF) {
            ok = false;
            break;
        }
        if (a->room < need) {
            g_free(a->copy);
            a->copy = g_try_malloc(need);
            a->room = a->copy ? need : 0;
        }
        size_t got = a->copy ? gl_mem(c, a->ptr, a->copy, need, false) : 0;

        if (a->copy && got != need && !c->fault) {
            c->fault = a->ptr + got;    /* as gl_in: fault and call again */
        }
        if (!a->copy || got != need) {
            ok = false;
            break;
        }
        if (!any) {
            glBindBuffer(GL_ARRAY_BUFFER, 0);
            any = true;
        }
        if (a->integer) {
            glVertexAttribIPointer(i, a->size, a->type, a->stride, a->copy);
        } else {
            glVertexAttribPointer(i, a->size, a->type, a->norm, a->stride,
                                  a->copy);
        }
    }
    if (any) {
        glBindBuffer(GL_ARRAY_BUFFER, X->array_buffer);
    }
    if (!ok) {
        gl_arrays_done(*off);
        *off = 0;
        gl_err(c, GL_INVALID_OPERATION);
        gl_warn(c, "a vertex array the program draws from cannot be read: "
                   "nothing drawn");
    }
    return ok;
}

/* the highest index; the one that only restarts a strip is no vertex */
static uint32_t gl_max_index(const void *idx, uint32_t count, uint32_t type,
                             bool restart)
{
    uint32_t skip = type == GL_UNSIGNED_BYTE ? 0xff :
                    type == GL_UNSIGNED_SHORT ? 0xffff : 0xffffffffu;
    uint32_t i, m = 0;

    for (i = 0; i < count; i++) {
        uint32_t v = type == GL_UNSIGNED_BYTE ? ((const uint8_t *)idx)[i] :
                     type == GL_UNSIGNED_SHORT ? ((const uint16_t *)idx)[i] :
                     ((const uint32_t *)idx)[i];

        if (v > m && !(restart && v == skip)) {
            m = v;
        }
    }
    return m;
}

/*
 * The indices for the PC, with the vertices they need brought over. False:
 * the draw must not be made (an error is set).
 */
static bool gl_indices(GlCall *c, int32_t count, uint32_t type,
                       uint32_t where, uint32_t instances, const void **idx,
                       uint32_t *off)
{
    unsigned one = gl_type_bytes(type);
    bool arrays = gl_client_arrays(c);
    const void *data = NULL;

    *off = 0;
    *idx = X->element_buffer ? (void *)(uintptr_t)where : NULL;
    if (count <= 0 || (type != GL_UNSIGNED_BYTE && type != GL_UNSIGNED_SHORT &&
                       type != GL_UNSIGNED_INT)) {
        /* nothing is read: nothing to draw, or the PC refuses the call */
        return true;
    }
    if (count > (16 << 20)) {
        gl_err(c, GL_OUT_OF_MEMORY);
        return false;
    }
    if (!X->element_buffer) {
        data = gl_in(c, where, (size_t)count * one);
        if (!data) {
            gl_err(c, GL_INVALID_OPERATION);
            return false;
        }
        *idx = data;
    } else if (arrays) {
        GlBuf *b = gl_buf(c, GL_ELEMENT_ARRAY_BUFFER, true);

        if (!b || !gl_buf_copy(c, GL_ELEMENT_ARRAY_BUFFER, b) ||
            (uint64_t)where + (uint64_t)count * one > b->size) {
            gl_err(c, GL_INVALID_OPERATION);
            gl_warn(c, "the indices of a draw cannot be looked at: nothing "
                       "drawn");
            return false;
        }
        data = b->copy + where;
    }
    if (arrays) {
        return gl_arrays(c, (uint64_t)gl_max_index(data, count, type,
                                                   X->restart) + 1,
                         instances, off);
    }
    return true;
}

/* first + count vertices; none if either is below zero (the PC refuses) */
static uint64_t gl_vertices(int32_t first, int32_t count)
{
    return first >= 0 && count > 0 ? (uint64_t)first + count : 0;
}

H(glDrawArrays)
{
    uint32_t off;

    if (gl_arrays(c, gl_vertices(I(1), I(2)), 1, &off)) {
        glDrawArrays(I(0), I(1), I(2));
        gl_arrays_done(off);
    }
}

H(glDrawArraysInstanced)
{
    uint32_t off;

    if (gl_arrays(c, gl_vertices(I(1), I(2)), MAX((int32_t)I(3), 0), &off)) {
        glDrawArraysInstanced(I(0), I(1), I(2), I(3));
        gl_arrays_done(off);
    }
}

H(glDrawElements)
{
    const void *idx;
    uint32_t off;

    if (gl_indices(c, I(1), I(2), I(3), 1, &idx, &off)) {
        glDrawElements(I(0), I(1), I(2), idx);
        gl_arrays_done(off);
    }
}

H(glDrawRangeElements)
{
    const void *idx;
    uint32_t off;

    if (gl_indices(c, I(3), I(4), I(5), 1, &idx, &off)) {
        glDrawRangeElements(I(0), I(1), I(2), I(3), I(4), idx);
        gl_arrays_done(off);
    }
}

H(glDrawElementsInstanced)
{
    const void *idx;
    uint32_t off;

    if (gl_indices(c, I(1), I(2), I(3), MAX((int32_t)I(4), 0), &idx, &off)) {
        glDrawElementsInstanced(I(0), I(1), I(2), idx, I(4));
        gl_arrays_done(off);
    }
}

#define E(n) { #n, h_##n }
#define U(n) { #n, h_unhandled }
static const struct { const char *name; GlFn *fn; } gl_host_fns[] = {
    E(glActiveTexture), E(glAttachShader), E(glBeginQuery),
    E(glBeginTransformFeedback), E(glBindBufferBase), E(glBindBufferRange),
    E(glBindFramebuffer), E(glBindRenderbuffer), E(glBindSampler),
    E(glBindTexture), E(glBindTransformFeedback), E(glBlendColor),
    E(glBlendEquation), E(glBlendEquationSeparate), E(glBlendFunc),
    E(glBlendFuncSeparate), E(glBlitFramebuffer), E(glCheckFramebufferStatus),
    E(glClear), E(glClearBufferfi), E(glClearColor), E(glClearDepthf),
    E(glClearStencil), E(glColorMask), E(glCompileShader),
    E(glCopyBufferSubData), E(glCopyTexImage2D), E(glCopyTexSubImage2D),
    E(glCopyTexSubImage3D), E(glCreateProgram), E(glCreateShader),
    E(glCullFace), E(glDeleteProgram), E(glDeleteShader), E(glDepthFunc),
    E(glDepthMask), E(glDepthRangef), E(glDetachShader), E(glDisable),
    E(glEnable), E(glEndQuery), E(glEndTransformFeedback), E(glFinish),
    E(glFlush), E(glFramebufferRenderbuffer), E(glFramebufferTexture2D),
    E(glFramebufferTextureLayer), E(glFrontFace), E(glGenerateMipmap),
    E(glGetError), E(glHint), E(glIsBuffer), E(glIsEnabled),
    E(glIsFramebuffer), E(glIsProgram), E(glIsQuery), E(glIsRenderbuffer),
    E(glIsSampler), E(glIsShader), E(glIsTexture), E(glIsTransformFeedback),
    E(glIsVertexArray), E(glLineWidth), E(glPauseTransformFeedback),
    E(glPolygonOffset), E(glProgramParameteri), E(glReadBuffer),
    E(glReleaseShaderCompiler), E(glRenderbufferStorage),
    E(glRenderbufferStorageMultisample), E(glResumeTransformFeedback),
    E(glSampleCoverage), E(glSamplerParameterf), E(glSamplerParameteri),
    E(glScissor), E(glStencilFunc), E(glStencilFuncSeparate),
    E(glStencilMask), E(glStencilMaskSeparate), E(glStencilOp),
    E(glStencilOpSeparate), E(glTexParameterf), E(glTexParameteri),
    E(glTexStorage2D), E(glTexStorage3D), E(glUniform1f), E(glUniform2f),
    E(glUniform3f), E(glUniform4f), E(glUniform1i), E(glUniform2i),
    E(glUniform3i), E(glUniform4i), E(glUniform1ui), E(glUniform2ui),
    E(glUniform3ui), E(glUniform4ui), E(glUniformBlockBinding),
    E(glUseProgram), E(glValidateProgram), E(glVertexAttrib1f),
    E(glVertexAttrib2f), E(glVertexAttrib3f), E(glVertexAttrib4f),
    E(glVertexAttribDivisor), E(glVertexAttribI4i), E(glVertexAttribI4ui),
    E(glViewport), E(glFramebufferTexture2DMultisampleIMG),
    E(glGenTextures), E(glGenBuffers), E(glGenFramebuffers),
    E(glGenRenderbuffers), E(glGenQueries), E(glGenSamplers),
    E(glGenVertexArrays), E(glGenTransformFeedbacks), E(glDeleteTextures),
    E(glDeleteFramebuffers), E(glDeleteRenderbuffers), E(glDeleteQueries),
    E(glDeleteSamplers), E(glDeleteVertexArrays),
    E(glDeleteTransformFeedbacks), E(glDeleteBuffers),
    E(glUniform1fv), E(glUniform2fv), E(glUniform3fv), E(glUniform4fv),
    E(glUniform1iv), E(glUniform2iv), E(glUniform3iv), E(glUniform4iv),
    E(glUniform1uiv), E(glUniform2uiv), E(glUniform3uiv), E(glUniform4uiv),
    E(glUniformMatrix2fv), E(glUniformMatrix3fv), E(glUniformMatrix4fv),
    E(glUniformMatrix2x3fv), E(glUniformMatrix3x2fv), E(glUniformMatrix2x4fv),
    E(glUniformMatrix4x2fv), E(glUniformMatrix3x4fv), E(glUniformMatrix4x3fv),
    E(glVertexAttrib1fv), E(glVertexAttrib2fv), E(glVertexAttrib3fv),
    E(glVertexAttrib4fv), E(glVertexAttribI4iv), E(glVertexAttribI4uiv),
    E(glTexParameterfv), E(glTexParameteriv), E(glSamplerParameterfv),
    E(glSamplerParameteriv), E(glDrawBuffers), E(glClearBufferfv),
    E(glClearBufferiv), E(glClearBufferuiv), E(glInvalidateFramebuffer),
    E(glInvalidateSubFramebuffer),
    E(glGetIntegerv), E(glGetFloatv), E(glGetBooleanv), E(glGetInteger64v),
    E(glGetIntegeri_v), E(glGetInteger64i_v),
    E(glGetShaderiv), E(glGetProgramiv), E(glGetBufferParameteriv),
    E(glGetBufferParameteri64v), E(glGetBufferPointerv),
    { "glGetBufferPointervOES", h_glGetBufferPointerv },
    E(glGetTexParameteriv), E(glGetRenderbufferParameteriv), E(glGetQueryiv),
    E(glGetSamplerParameteriv), E(glGetSamplerParameterfv),
    E(glGetVertexAttribiv), E(glGetVertexAttribfv), E(glGetVertexAttribIiv),
    E(glGetVertexAttribIuiv), E(glGetVertexAttribPointerv),
    E(glGetQueryObjectuiv), E(glGetTexParameterfv),
    E(glGetFramebufferAttachmentParameteriv), E(glGetInternalformativ),
    E(glGetUniformfv), E(glGetUniformiv), E(glGetUniformuiv),
    E(glGetShaderInfoLog), E(glGetProgramInfoLog), E(glGetShaderSource),
    E(glGetActiveUniform), E(glGetActiveAttrib),
    E(glGetTransformFeedbackVarying), E(glTransformFeedbackVaryings),
    E(glGetUniformLocation), E(glGetAttribLocation),
    E(glGetUniformBlockIndex), E(glGetFragDataLocation),
    E(glGetAttachedShaders), E(glGetActiveUniformBlockiv),
    E(glGetActiveUniformBlockName), E(glGetActiveUniformsiv),
    E(glGetUniformIndices),
    E(glBindAttribLocation), E(glShaderSource), E(glShaderBinary),
    E(glGetProgramBinary), E(glProgramBinary),
    E(glFenceSync), E(glIsSync), E(glDeleteSync), E(glClientWaitSync),
    E(glWaitSync), E(glGetSynciv),
    E(glBindBuffer), E(glBufferData), E(glBufferSubData),
    E(glMapBufferRange), E(glMapBufferOES), E(glUnmapBuffer),
    { "glUnmapBufferOES", h_glUnmapBuffer }, E(glFlushMappedBufferRange),
    E(glPixelStorei), E(glTexImage2D), E(glTexSubImage2D), E(glTexImage3D),
    E(glTexSubImage3D), E(glCompressedTexImage2D),
    E(glCompressedTexSubImage2D), E(glCompressedTexImage3D),
    E(glCompressedTexSubImage3D), E(glReadPixels), E(glBindVertexArray),
    E(glEnableVertexAttribArray), E(glDisableVertexAttribArray),
    E(glVertexAttribPointer), E(glVertexAttribIPointer), E(glDrawArrays),
    E(glDrawArraysInstanced), E(glDrawElements), E(glDrawRangeElements),
    E(glDrawElementsInstanced), E(glLinkProgram),
    /*
     * Separate shader objects: the extension is not named in glGetString,
     * and names made up here would not be the PC's objects. With the other
     * exports that have no function (gl_patch) these give an error.
     */
    U(glCreateShaderProgramvEXT), U(glGenProgramPipelinesEXT),
    U(glGetProgramPipelineInfoLogEXT), U(glGetProgramPipelineivEXT),
};
#undef E
#undef U
