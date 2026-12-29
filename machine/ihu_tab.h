/*
 * What the machine must know about the one OS image it starts: addresses
 * inside it. They differ from one build of the unit's software to the next,
 * so they are no part of this source: `ihu import` reads them out of the
 * user's own image and writes them as text, and IHU_TAB names that file.
 *
 *   image_sha256 HEX, image_size N        the image the lines are for
 *   sleep|malloc|free|createfilew|deviceiocontrol ADDRESS      in coredll.dll
 *   egl_pad|gles_pad ADDRESS PLACE LENGTH  code that no longer runs once the
 *                                          stand-in is in: room for its texts
 *   lvs_awake ADDRESS                      the word LVS.dll's threads wait for
 *   fn NAME ADDRESS PLACE WORD             an export of libEGL or libGLESv2:
 *                                          where it is in memory and in the
 *                                          image file, and its first word
 *
 * Without the file, or with a line that cannot be read, the machine runs
 * with no graphics stand-in and no touch, and says so. The file is read
 * strictly, because the machine writes to the places it names: a line is
 * its key and exactly its numbers, each of 32 bits, no key comes twice, a
 * name is at most 100 characters, and every place lies inside the image of
 * the size the file names. Lines may end in CR LF.
 */
#define TAB_MAXFN   768

struct gltab {
    char *name;
    uint32_t va, off, was;
};

static struct {
    bool ok;
    uint32_t image_size;
    uint32_t sleep, malloc, free, createfilew, deviceiocontrol;
    uint32_t egl_pad[3], gles_pad[3];
    uint32_t lvs_awake;
    struct gltab fn[TAB_MAXFN];
    unsigned n;
} tab;

static void tab_load(void)
{
    static const struct {
        const char *key;
        int words;
        size_t at;
        unsigned bit;
    } known[] = {
        { "image_size", 1, offsetof(typeof(tab), image_size), 1 },
        { "sleep", 1, offsetof(typeof(tab), sleep), 2 },
        { "malloc", 1, offsetof(typeof(tab), malloc), 4 },
        { "free", 1, offsetof(typeof(tab), free), 8 },
        { "createfilew", 1, offsetof(typeof(tab), createfilew), 16 },
        { "deviceiocontrol", 1, offsetof(typeof(tab), deviceiocontrol), 32 },
        { "egl_pad", 3, offsetof(typeof(tab), egl_pad), 64 },
        { "gles_pad", 3, offsetof(typeof(tab), gles_pad), 128 },
        { "lvs_awake", 1, offsetof(typeof(tab), lvs_awake), 0 },
    };
    const char *file = getenv("IHU_TAB");
    const char *why = "is incomplete";
    gchar *text, **lines;
    unsigned i, line_no = 0, have = 0, seen = 0;
    bool bad = false;

    if (!file || !*file) {
        return;
    }
    if (!g_file_get_contents(file, &text, NULL, NULL)) {
        warn_report("ihu: cannot read the image's table %s", file);
        return;
    }
    lines = g_strsplit(text, "\n", -1);
    for (i = 0; lines[i] && !bad; i++) {
        char *line = lines[i];
        char key[64], name[128];
        unsigned long long a = 0, b = 0, c = 0;
        size_t len = strlen(line);
        int end = 0;
        unsigned k;
        bool good = false;

        line_no++;
        if (len && line[len - 1] == '\r') {
            line[len - 1] = 0;
        }
        if (!line[0] || line[0] == '#' ||
            g_str_has_prefix(line, "image_sha256 ")) {
            continue;
        }
        /* %n is reached only if all before it was read; nothing may follow */
        if (g_str_has_prefix(line, "fn ")) {
            if (sscanf(line, "fn %127s %lli %lli %lli %n", name, &a, &b,
                       &c, &end) == 4 && end && !line[end] &&
                strlen(name) <= 100 && a <= UINT32_MAX && b <= UINT32_MAX &&
                c <= UINT32_MAX && !(a & 3) && tab.n < TAB_MAXFN) {
                tab.fn[tab.n].name = g_strdup(name);
                tab.fn[tab.n].va = a;
                tab.fn[tab.n].off = b;
                tab.fn[tab.n].was = c;
                tab.n++;
                good = true;
            }
        } else if (sscanf(line, "%63s", key) == 1) {
            for (k = 0; k < ARRAY_SIZE(known); k++) {
                uint32_t *p = (uint32_t *)((char *)&tab + known[k].at);

                if (strcmp(key, known[k].key) || (seen & (1u << k))) {
                    continue;
                }
                if (known[k].words == 3) {
                    /* a pad: address, place, length; not empty, and its
                     * end is still a place of 32 bits */
                    if (sscanf(line, "%63s %lli %lli %lli %n", key, &a, &b,
                               &c, &end) != 4 || !end || line[end] ||
                        a > UINT32_MAX || b > UINT32_MAX || !c ||
                        c > UINT32_MAX || b + c > UINT32_MAX ||
                        a + c > UINT32_MAX || (a & 3) || (b & 3)) {
                        break;
                    }
                    p[1] = b;
                    p[2] = c;
                } else if (sscanf(line, "%63s %lli %n", key, &a,
                                  &end) != 2 || !end || line[end] ||
                           a > UINT32_MAX) {
                    break;
                }
                p[0] = a;
                seen |= 1u << k;
                have |= known[k].bit;
                good = true;
                break;
            }
        }
        if (!good) {
            warn_report("ihu: %s line %u is not understood; the table is "
                        "not used", file, line_no);
            why = "has a line that cannot be read";
            bad = true;
        }
    }
    g_strfreev(lines);
    g_free(text);
    /* all of it or none: half a table would put traps at wrong places */
    tab.ok = !bad && have == 255 && tab.n > 0;
    if (tab.ok) {
        /* every place the machine will write to lies in the image */
        uint64_t size = tab.image_size;

        if ((uint64_t)tab.egl_pad[1] + tab.egl_pad[2] > size ||
            (uint64_t)tab.gles_pad[1] + tab.gles_pad[2] > size) {
            tab.ok = false;
            why = "names a pad outside the image";
        }
        for (i = 0; i < tab.n && tab.ok; i++) {
            if (tab.fn[i].off + 4ull > size) {
                tab.ok = false;
                why = "names a function outside the image";
            }
        }
    }
    if (!tab.ok) {
        for (i = 0; i < tab.n; i++) {
            g_free(tab.fn[i].name);
            tab.fn[i].name = NULL;
        }
        tab.n = 0;
        tab.lvs_awake = 0;
        warn_report("ihu: the image's table %s %s: no graphics stand-in, "
                    "no touch", file, why);
    }
}
