/* limits.exe : asks the unit's OpenGL ES for its limits and tries what the unit's chip refuses, in a context of
 * its own without a window. What it got goes to limits.txt beside it, one "name value" a line. On a unit (and in
 * the emulator with its limits on) the refusals are errors; on a PC's wider OpenGL they would pass, and an app
 * that needs them would fail in a car only. `ihu limits` runs it. Build: ./build.sh
 *
 * With the word "wipe" after its name it also draws into a window surface, swaps and reads the back buffer: the
 * unit keeps nothing there after a swap, and the emulator wipes it to magenta to show that. FOR THE EMULATOR ONLY:
 * the window it names is four numbers of its own (width, height, two buffers), which is what the emulator reads
 * of a window; a real unit's libraries expect a window of the unit's window system there. */
#include <ihu/ihu.h>

static HANDLE logfile;
static char line[256];
static int at;
static void put(const char *s) { while (*s && at < 250) line[at++] = *s++; }
/* decimal without a division: the 3.0's processor has none, and this program has no library for it */
static void num(DWORD v)
{
  static const DWORD ten[] = { 1000000000u, 100000000u, 10000000u, 1000000u, 100000u, 10000u, 1000u, 100u, 10u, 1u };
  int any = 0;
  for (int i = 0; i < 10; i++) { int d = 0; while (v >= ten[i]) v -= ten[i], d++; if (d || any || i == 9) line[at++] = '0' + d, any = 1; }
}
static void end(void) { DWORD n; line[at++] = '\r'; line[at++] = '\n'; WriteFile(logfile, line, at, &n, 0); at = 0; }
static void say(const char *name, DWORD v) { put(name); put(" "); num(v); end(); }
static int has(const char *text, const char *word)
{
  for (; text && *text; text++) { const char *a = text, *b = word; while (*b && *a == *b) a++, b++; if (!*b) return 1; }
  return 0;
}

enum { NONE = 0x3038, RGBA = 0x1908, UBYTE = 0x1401, TEX2D = 0x0de1, RB = 0x8d41 };

int ihu_main(void)
{
  wchar_t path[260];
  DWORD n = GetModuleFileNameW(0, path, 250);
  while (n && path[n - 1] != L'\\') n--;
  const wchar_t *name = L"limits.txt";
  for (int i = 0; i < 11; i++) path[n + i] = name[i];
  logfile = CreateFileW(path, 0x40000000, 1, 0, 2, 0x80, 0);

  HANDLE e = LoadLibraryW(L"libEGL.dll"), g = LoadLibraryW(L"libGLESv2.dll");
  if (!e || !g) { put("no libEGL.dll or libGLESv2.dll"); end(); return 1; }
  void *(*getDisplay)(void *) = GetProcAddressW(e, L"eglGetDisplay");
  int (*initialize)(void *, int *, int *) = GetProcAddressW(e, L"eglInitialize");
  int (*choose)(void *, const int *, void **, int, int *) = GetProcAddressW(e, L"eglChooseConfig");
  void *(*pbuffer)(void *, void *, const int *) = GetProcAddressW(e, L"eglCreatePbufferSurface");
  int (*bindApi)(unsigned) = GetProcAddressW(e, L"eglBindAPI");
  void *(*context)(void *, void *, void *, const int *) = GetProcAddressW(e, L"eglCreateContext");
  int (*current)(void *, void *, void *, void *) = GetProcAddressW(e, L"eglMakeCurrent");
  int (*eglError)(void) = GetProcAddressW(e, L"eglGetError");

  void (*getInt)(unsigned, int *) = GetProcAddressW(g, L"glGetIntegerv");
  const char *(*getString)(unsigned) = GetProcAddressW(g, L"glGetString");
  unsigned (*getError)(void) = GetProcAddressW(g, L"glGetError");
  void (*genTextures)(int, unsigned *) = GetProcAddressW(g, L"glGenTextures");
  void (*bindTexture)(unsigned, unsigned) = GetProcAddressW(g, L"glBindTexture");
  void (*texImage)(unsigned, int, int, int, int, int, unsigned, unsigned, const void *) = GetProcAddressW(g, L"glTexImage2D");
  void (*compressed)(unsigned, int, unsigned, int, int, int, int, const void *) = GetProcAddressW(g, L"glCompressedTexImage2D");
  void (*texParameteri)(unsigned, unsigned, int) = GetProcAddressW(g, L"glTexParameteri");
  void (*genRenderbuffers)(int, unsigned *) = GetProcAddressW(g, L"glGenRenderbuffers");
  void (*bindRenderbuffer)(unsigned, unsigned) = GetProcAddressW(g, L"glBindRenderbuffer");
  void (*storage)(unsigned, int, unsigned, int, int) = GetProcAddressW(g, L"glRenderbufferStorageMultisample");
  unsigned (*createShader)(unsigned) = GetProcAddressW(g, L"glCreateShader");
  void (*shaderSource)(unsigned, int, const char **, const int *) = GetProcAddressW(g, L"glShaderSource");
  void (*compileShader)(unsigned) = GetProcAddressW(g, L"glCompileShader");
  void (*getShader)(unsigned, unsigned, int *) = GetProcAddressW(g, L"glGetShaderiv");
  void *(*windowSurface)(void *, void *, void *, const int *) = GetProcAddressW(e, L"eglCreateWindowSurface");
  int (*swap)(void *, void *) = GetProcAddressW(e, L"eglSwapBuffers");
  /* the unit's libraries take floats in the integer registers: their bits are passed as numbers */
  void (*clearColor)(unsigned, unsigned, unsigned, unsigned) = GetProcAddressW(g, L"glClearColor");
  void (*clear)(unsigned) = GetProcAddressW(g, L"glClear");
  void (*readPixels)(int, int, int, int, unsigned, unsigned, void *) = GetProcAddressW(g, L"glReadPixels");
  if (!getDisplay || !initialize || !choose || !pbuffer || !bindApi || !context || !current || !eglError || !getInt || !getString || !getError || !genTextures || !bindTexture ||
      !texImage || !compressed || !texParameteri || !genRenderbuffers || !bindRenderbuffer || !storage || !createShader || !shaderSource || !compileShader || !getShader) {
    put("a function is missing in the unit's libraries"); end(); return 2;
  }

  void *dpy = getDisplay(0), *cfg = 0;
  int count = 0;
  const int want[] = { 0x3033, 1, 0x3040, 0x40, NONE }, size[] = { 0x3057, 64, 0x3056, 64, NONE }, version[] = { 0x3098, 3, NONE };
  if (!initialize(dpy, 0, 0) || !choose(dpy, want, &cfg, 1, &count) || count < 1) { say("no-config", eglError()); return 3; }
  void *surface = pbuffer(dpy, cfg, size);
  bindApi(0x30a0);
  void *ctx = context(dpy, cfg, 0, version);
  if (!surface || !ctx || !current(dpy, surface, surface, ctx)) { say("no-context", eglError()); return 4; }

  int v = 0;
  getInt(0x0d33, &v); say("max-texture", v);
  v = 0; getInt(0x84e8, &v); say("max-renderbuffer", v);
  v = 0; getInt(0x8d57, &v); say("max-samples", v);
  v = 0; getInt(0x8b4a, &v); say("vertex-uniform-components", v);
  v = 0; getInt(0x86a2, &v); say("compressed-formats", v);
  int formats[64] = { 0 }, s3tc = 0, etc2 = 0;
  if (v <= 64) getInt(0x86a3, formats);
  for (int i = 0; i < 64; i++) { s3tc |= formats[i] >= 0x83f0 && formats[i] <= 0x83f3; etc2 |= formats[i] == 0x9274; }
  say("lists-s3tc", s3tc); say("lists-etc2", etc2);
  const char *ext = getString(0x1f03);
  say("names-anisotropic", has(ext, "anisotropic")); say("names-s3tc", has(ext, "s3tc") || has(ext, "dxt"));
  while (getError()) { }

  static const unsigned char block[16];
  unsigned tex[4] = { 0 }, rb = 0;
  genTextures(4, tex);
  bindTexture(TEX2D, tex[0]); compressed(TEX2D, 0, 0x83f1, 4, 4, 0, 8, block); say("s3tc-error", getError());
  bindTexture(TEX2D, tex[1]); compressed(TEX2D, 0, 0x9274, 4, 4, 0, 8, block); say("etc2-error", getError());
  bindTexture(TEX2D, tex[2]); texImage(TEX2D, 0, RGBA, 16384, 4, 0, RGBA, UBYTE, 0); say("texture-16384-error", getError());
  texImage(TEX2D, 0, RGBA, 8192, 4, 0, RGBA, UBYTE, 0); say("texture-8192-error", getError());
  bindTexture(TEX2D, tex[3]); texParameteri(TEX2D, 0x84fe, 4); say("anisotropy-error", getError());
  genRenderbuffers(1, &rb); bindRenderbuffer(RB, rb);
  storage(RB, 16, 0x8058, 64, 64); say("samples-16-error", getError());
  storage(RB, 4, 0x8058, 64, 64); say("samples-4-error", getError());

  const char *v300 = "#version 300 es\nprecision mediump float; out vec4 c; void main() { c = vec4(1.0); }\n";
  const char *v310 = "#version 310 es\nprecision mediump float; out vec4 c; void main() { c = vec4(1.0); }\n";
  unsigned a = createShader(0x8b30), b = createShader(0x8b30);
  shaderSource(a, 1, &v300, 0); compileShader(a); v = 0; getShader(a, 0x8b81, &v); say("glsl-300-compiles", v);
  shaderSource(b, 1, &v310, 0); compileShader(b); v = 0; getShader(b, 0x8b81, &v); say("glsl-310-compiles", v);
  int wipe = 0;
  for (const wchar_t *w = ihu_cmdline; w && *w; w++) wipe |= w[0] == L'w' && w[1] == L'i' && w[2] == L'p' && w[3] == L'e';
  if (wipe && windowSurface && swap && clearColor && clear && readPixels) {
    static unsigned shown[2][64 * 64];
    static unsigned window[4];
    unsigned char px[4] = { 1, 2, 3, 4 };
    window[0] = 64; window[1] = 64; window[2] = (unsigned)shown[0]; window[3] = (unsigned)shown[1];
    void *ws = windowSurface(dpy, cfg, window, 0);
    if (ws && current(dpy, ws, ws, ctx)) {
      clearColor(0, 0x3f800000, 0, 0x3f800000); clear(0x4000);
      readPixels(8, 8, 1, 1, RGBA, UBYTE, px); say("before-swap-colour", px[0] << 16 | px[1] << 8 | px[2]);
      swap(dpy, ws);
      px[0] = 1; px[1] = 2; px[2] = 3;
      readPixels(8, 8, 1, 1, RGBA, UBYTE, px); say("after-swap-colour", px[0] << 16 | px[1] << 8 | px[2]);
      current(dpy, surface, surface, ctx);
    } else say("no-window-surface", eglError());
  }
  put("done"); end();
  current(dpy, 0, 0, 0);
  return 0;
}
