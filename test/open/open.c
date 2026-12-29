/* open.c : which ways of opening a file work on which volume. Run in the unit by `ihu cmd` with a stick in;
 * writes open.txt beside itself. For the question why the unit's Qt cannot open a picture on a USB stick
 * (docs/status.md, Files). Build: ./build.sh */
#include <ihu/ihu.h>

typedef struct { DWORD length; void *descriptor; BOOL inherit; } Security;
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
static void end(void) { DWORD n; line[at++] = '\r'; line[at++] = '\n'; WriteFile(out, line, at, &n, 0); at = 0; }

static void try_open(const char *what, const wchar_t *path, DWORD share, int sec, DWORD flags)
{
  Security sa = { sizeof(sa), 0, 0 };
  HANDLE h;
  SetLastError(0);
  h = CreateFileW(path, 0x80000000u, share, sec ? (void *)&sa : 0, 3, flags, 0);
  wide(path); put(" | "); put(what); put(h == (HANDLE)-1 ? " : FAILED, error " : " : ok, error "); num(GetLastError());
  if (h != (HANDLE)-1) {
    char b[8]; DWORD n = 0; BOOL r = ReadFile(h, b, 8, &n, 0);
    put("; read "); num(r); put(", bytes "); num(n);
    CloseHandle(h);
  }
  end();
}

int ihu_main(void)
{
  static const wchar_t *files[] = { L"\\UH10\\Photos\\GRADIENT.PNG", L"/UH10/Photos/GRADIENT.PNG", L"\\UH10/Photos/GRADIENT.PNG",
                                    L"\\HDD3\\Qt\\0x000000B6\\app\\icon.png", L"/HDD3/Qt/0x000000B6/app/icon.png", L"\\HDD3/Qt/0x000000B6/app/icon.png" };
  wchar_t self[260], *p;
  const wchar_t *name = L"open.txt";
  GetModuleFileNameW(0, self, 260);
  for (p = self; *p; p++) {}
  while (p > self && p[-1] != L'\\') p--;
  while ((*p++ = *name++)) {}
  out = CreateFileW(self, 0x40000000u, 0, 0, 2, 0x80, 0);
  for (int i = 0; i < 6; i++) {
    try_open("share read", files[i], 1, 0, 0x80);
    try_open("as Qt: share read+write, security attributes given", files[i], 3, 1, 0x80);
    try_open("share read+write", files[i], 3, 0, 0x80);
    try_open("no sharing", files[i], 0, 0, 0x80);
  }
  CloseHandle(out);
  return 0;
}
