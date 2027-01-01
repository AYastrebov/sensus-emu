/* drivers.c : loads the four drivers of the unit's video path, which here nobody loads (notes/video-decoder.md), in
 * the order the unit's camera driver does it, and says how far each gets. Run in the unit by
 * `ihu cmd --put test/drivers/build/drivers.exe '\HDD3\Qt\0x000000B7\app\drivers.exe'`; writes drivers.txt beside
 * itself and the same lines to the debug port. Build: ./build.sh */
#include <ihu/ihu.h>

/* not in the SDK's list of coredll: taken by its number there, 1494, which is what the unit's camera driver imports for it */
typedef HANDLE (*activate)(const wchar_t *key, const void *reg, DWORD count, void *param);
static activate ActivateDeviceEx;

static HANDLE out;
static char line[400];
static int at;
static void put(const char *s) { while (*s && at < 380) line[at++] = *s++; }
static void wide(const wchar_t *s) { while (*s && at < 380) line[at++] = (char)*s++; }
static void num(DWORD v)
{
  static const DWORD ten[] = { 1000000000u, 100000000u, 10000000u, 1000000u, 100000u, 10000u, 1000u, 100u, 10u, 1u };
  int any = 0;
  for (int i = 0; i < 10; i++) { int d = 0; while (v >= ten[i]) v -= ten[i], d++; if (d || any || i == 9) line[at++] = '0' + d, any = 1; }
}
static void hex(DWORD v) { for (int i = 28; i >= 0; i -= 4) line[at++] = "0123456789abcdef"[v >> i & 15]; }
static void end(void)
{
  DWORD n; wchar_t w[400]; int i;
  for (i = 0; i < at; i++) w[i] = (wchar_t)line[i];
  w[i++] = L'\r'; w[i++] = L'\n'; w[i] = 0;
  OutputDebugStringW(w);
  line[at++] = '\r'; line[at++] = '\n'; WriteFile(out, line, at, &n, 0); FlushFileBuffers(out); at = 0;
}

static void open_it(const wchar_t *name)
{
  HANDLE h;
  SetLastError(0);
  h = CreateFileW(name, 0xC0000000u, 3, 0, 3, 0, 0);
  put("[drivers]   "); wide(name); put(h == (HANDLE)-1 ? " does not open, error " : " opens, error "); num(GetLastError()); end();
  if (h != (HANDLE)-1) CloseHandle(h);
}

int ihu_main(void)
{
  static const struct { const wchar_t *key, *device; } all[] = {
    { L"Drivers\\UVCSCMN", L"VCP1:" }, { L"Drivers\\MMNGR", L"MEM0:" }, { L"Drivers\\VSPM", L"VSM0:" }, { L"Drivers\\FDPM", L"FDM0:" } };
  wchar_t self[260], *p;
  const wchar_t *name = L"drivers.txt";
  GetModuleFileNameW(0, self, 260);
  for (p = self; *p; p++) {}
  while (p > self && p[-1] != L'\\') p--;
  while ((*p++ = *name++)) {}
  out = CreateFileW(self, 0x40000000u, 1, 0, 2, 0x80, 0);
  ActivateDeviceEx = (activate)GetProcAddressW(LoadLibraryW(L"coredll.dll"), (const wchar_t *)1494);
  if (!ActivateDeviceEx) { put("[drivers] coredll has no function 1494"); end(); return 1; }
  put("[drivers] before:"); end();
  for (int i = 0; i < 4; i++) open_it(all[i].device);
  for (int i = 0; i < 4; i++) {
    HANDLE h;
    DWORD t = GetTickCount();
    put("[drivers] loading "); wide(all[i].key); end();
    SetLastError(0);
    h = ActivateDeviceEx(all[i].key, 0, 0, 0);
    put("[drivers] "); wide(all[i].key); put(h && h != (HANDLE)-1 ? ": loaded, handle " : ": NOT loaded, handle "); hex((DWORD)h);
    put(", error "); num(GetLastError()); put(", after ms "); num(GetTickCount() - t); end();
    open_it(all[i].device);
  }
  put("[drivers] done"); end();
  CloseHandle(out);
  return 0;
}
