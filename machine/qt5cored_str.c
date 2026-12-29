/*
 * qt5cored_str.c : the one function of our Qt5Cored.dll that cannot be passed on to the unit's Qt5Core.dll:
 * QString::toStdString(). IVIExtension.dll is a debug build and expects the string class of the debug C++
 * library (read in its code: a list pointer at +0, the text or its pointer at +8, length at +0x18, room at +0x1c;
 * up to 15 characters lie in the object). The release Qt5Core.dll returns another layout, and IVIExtension then
 * crashes when it frees it. Built as plain ARM code with no fixed address (`ihu essential`); tool/src/disk.rs puts it
 * in the library, with coredll's malloc in the word before it.
 */
__asm__(".arm\n.text\n.global entry\n"
        "iat: .word 0, 0\n"                 /* the loader writes malloc's address here */
        "entry: ldr r2, iat\n b tostd\n");  /* r0: the QString, r1: where the result goes */

struct qdata { int ref, size; unsigned alloc; int offset; };            /* Qt 5.1 QArrayData */
struct dstr { void *iters; int alval; union { char buf[16]; char *ptr; } bx; unsigned size, res; };

static unsigned utf8(const unsigned short *s, int n, char *o)
{
    unsigned len = 0;

    for (int i = 0; i < n; i++) {
        unsigned c = s[i];

        if (c >= 0xd800 && c < 0xdc00 && i + 1 < n && s[i + 1] >= 0xdc00 && s[i + 1] < 0xe000) {
            c = 0x10000 + ((c - 0xd800) << 10) + (s[++i] - 0xdc00);
        }
        if (c < 0x80) {
            if (o) { o[len] = c; }
            len += 1;
        } else if (c < 0x800) {
            if (o) { o[len] = 0xc0 | c >> 6; o[len + 1] = 0x80 | (c & 63); }
            len += 2;
        } else if (c < 0x10000) {
            if (o) { o[len] = 0xe0 | c >> 12; o[len + 1] = 0x80 | (c >> 6 & 63); o[len + 2] = 0x80 | (c & 63); }
            len += 3;
        } else {
            if (o) {
                o[len] = 0xf0 | c >> 18; o[len + 1] = 0x80 | (c >> 12 & 63);
                o[len + 2] = 0x80 | (c >> 6 & 63); o[len + 3] = 0x80 | (c & 63);
            }
            len += 4;
        }
    }
    return len;
}

struct dstr *tostd(const struct qdata *const *self, struct dstr *r, void *(*alloc)(unsigned))
{
    const struct qdata *d = *self;
    const unsigned short *s = (const unsigned short *)((const char *)d + d->offset);
    unsigned len = utf8(s, d->size, 0);
    char *o = r->bx.buf;

    r->iters = 0;
    r->res = 15;
    if (len > 15) {
        char *p = alloc(len + 1);

        if (p) { r->bx.ptr = o = p; r->res = len; } else { len = 0; }
    }
    if (len) { utf8(s, d->size, o); }
    o[len] = 0;
    r->size = len;
    return r;
}
