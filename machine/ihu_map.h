/*
 * ihu_map.h : a file in our memory (the hard disk, the serial flash, the
 * screen for the panel). mmap, and on Windows its file mappings.
 */
#ifdef _WIN32
#include <io.h>

/* the C library of Windows has none */
static void *memmem(const void *in, size_t size, const void *what, size_t len)
{
    const uint8_t *p = in, *end = p + size;

    for (; len && (size_t)(end - p) >= len; p++) {
        p = memchr(p, *(const uint8_t *)what, end - p - len + 1);
        if (!p) {
            return NULL;
        }
        if (!memcmp(p, what, len)) {
            return (void *)p;
        }
    }
    return NULL;
}
#else
#include <sys/mman.h>
#endif

/*
 * The first `len` bytes of an open file; NULL if that fails. `own`: what is
 * written stays in this memory and never reaches the file, which may then be
 * open for reading only. The file may be closed afterwards.
 */
static void *ihu_map(int fd, size_t len, bool own)
{
#ifdef _WIN32
    /* a private view counts as a whole against the PC's memory and page file */
    HANDLE m = CreateFileMappingW((HANDLE)_get_osfhandle(fd), NULL,
                                  own ? PAGE_WRITECOPY : PAGE_READWRITE,
                                  0, 0, NULL);
    void *p = m ? MapViewOfFile(m, own ? FILE_MAP_COPY : FILE_MAP_WRITE,
                                0, 0, len) : NULL;

    if (m) {
        CloseHandle(m);                 /* the view stays */
    }
    return p;
#else
    void *p = mmap(NULL, len, PROT_READ | PROT_WRITE,
                   own ? MAP_PRIVATE : MAP_SHARED, fd, 0);

    return p == MAP_FAILED ? NULL : p;
#endif
}

/* zeros in place of a file's private memory; NULL if that fails. On Windows
 * they may lie elsewhere */
static void *ihu_map_zeros(void *at, size_t len)
{
#ifdef _WIN32
    UnmapViewOfFile(at);
    return VirtualAlloc(NULL, len, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE);
#else
    void *p = mmap(at, len, PROT_READ | PROT_WRITE,
                   MAP_PRIVATE | MAP_ANONYMOUS | MAP_FIXED, -1, 0);

    return p == MAP_FAILED ? NULL : p;
#endif
}
