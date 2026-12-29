/* tone.exe : a sound test for the unit, and so for the emulator's sound. It lists the wave outputs, opens one
 * (the name given, or "Compress Audio Output", the music output our apps use), and plays two seconds of a square
 * wave: 440 Hz left, 880 Hz right, 48 kHz, 16 bits. What it did goes to tone.txt beside it. No car is asked for
 * its sound: on a unit in a car another source may hold the output. Build: ./build.sh */
#include <ihu/ihu.h>

typedef struct { WORD tag, channels; DWORD rate, bytes_per_second; WORD block, bits, extra; } Format;
typedef struct Header { char *data; DWORD length, recorded, user; volatile DWORD flags; DWORD loops; struct Header *next; DWORD reserved; } Header;
typedef struct { WORD mid, pid; DWORD version; wchar_t name[32]; DWORD formats; WORD channels, reserved; DWORD support; } Caps;
enum { FRAMES = 512, BUFFERS = 4, RATE = 48000, SECONDS = 2, DONE = 1 };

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
static void wide(const wchar_t *s) { while (*s && at < 250) line[at++] = (char)*s++; }
static void end(void) { DWORD n; line[at++] = '\r'; line[at++] = '\n'; WriteFile(logfile, line, at, &n, 0); at = 0; }

static short samples[BUFFERS][FRAMES * 2];
static Header header[BUFFERS];

static int same(const wchar_t *a, const wchar_t *b) { while (*a && *a == *b) a++, b++; return *a == *b; }

int ihu_main(void)
{
  wchar_t path[260], want[64] = L"Compress Audio Output";
  DWORD n = GetModuleFileNameW(0, path, 250);
  while (n && path[n - 1] != L'\\') n--;
  const wchar_t *name = L"tone.txt";
  for (int i = 0; i < 9; i++) path[n + i] = name[i];
  logfile = CreateFileW(path, 0x40000000, 1, 0, 2, 0x80, 0);

  HANDLE m = LoadLibraryW(L"coredll.dll");
  DWORD (*devs)(void) = GetProcAddressW(m, L"waveOutGetNumDevs");
  int (*caps)(DWORD, Caps *, DWORD) = GetProcAddressW(m, L"waveOutGetDevCaps");
  int (*open)(HANDLE *, DWORD, const Format *, DWORD, DWORD, DWORD) = GetProcAddressW(m, L"waveOutOpen");
  int (*close)(HANDLE) = GetProcAddressW(m, L"waveOutClose");
  int (*prepare)(HANDLE, Header *, unsigned) = GetProcAddressW(m, L"waveOutPrepareHeader");
  int (*unprepare)(HANDLE, Header *, unsigned) = GetProcAddressW(m, L"waveOutUnprepareHeader");
  int (*write)(HANDLE, Header *, unsigned) = GetProcAddressW(m, L"waveOutWrite");
  if (!devs || !caps || !open || !close || !prepare || !unprepare || !write) { put("no waveOut calls in coredll"); end(); return 1; }

  DWORD count = devs(), id = 0xffffffff;
  put("outputs: "); num(count); end();
  for (DWORD i = 0; i < count; i++) {
    Caps c; for (unsigned k = 0; k < sizeof c; k++) ((char *)&c)[k] = 0;
    int r = caps(i, &c, sizeof c);
    put("  "); num(i); put(": "); wide(c.name); put(r ? "  (caps error " : ""); if (r) { num(r); put(")"); } end();
    if (!r && same(c.name, want)) id = i;
  }
  if (id == 0xffffffff) { put("no output of the wanted name"); end(); return 2; }

  Format f = { 1, 2, RATE, RATE * 4, 4, 16, 0 };
  HANDLE out = 0;
  int r = open(&out, id, &f, 0, 0, 0);
  put("open output "); num(id); put(": "); num(r); end();
  if (r) return 3;

  for (int i = 0; i < BUFFERS; i++) {
    header[i].data = (char *)samples[i]; header[i].length = sizeof samples[i]; header[i].flags = 0;
    if ((r = prepare(out, &header[i], sizeof(Header)))) { put("prepare: "); num(r); end(); return 4; }
    header[i].flags |= DONE;
  }
  DWORD left = 0, right = 0, total = 188 /* two seconds */, began = GetTickCount(), stuck = 0;
  for (DWORD b = 0; b < total && !stuck; b++) {
    Header *h = &header[b % BUFFERS];
    for (DWORD t = GetTickCount(); !(h->flags & DONE); Sleep(1))
      if (GetTickCount() - t > 3000) { stuck = b; break; }
    if (stuck) break;
    short *s = samples[b % BUFFERS];
    for (int i = 0; i < FRAMES; i++) {
      s[2 * i] = left & 0x80000000u ? -6000 : 6000;      left += 39370534u;      /* 440 Hz: 440 * 2^32 / 48000 */
      s[2 * i + 1] = right & 0x80000000u ? -6000 : 6000;  right += 78741068u;     /* 880 Hz */
    }
    h->flags &= ~DONE;
    if ((r = write(out, h, sizeof(Header)))) { put("write: "); num(r); put(" at buffer "); num(b); end(); break; }
  }
  for (int i = 0; i < BUFFERS && !stuck; i++)
    for (DWORD t = GetTickCount(); !(header[i].flags & DONE); Sleep(1))
      if (GetTickCount() - t > 3000) { stuck = total; break; }
  DWORD took = GetTickCount() - began;
  if (stuck) { put("stuck: no buffer came back for 3 s, at buffer "); num(stuck); end(); }
  put("played "); num(total); put(" buffers of "); num(FRAMES); put(" frames in "); num(took); put(" ms (2000 is right)"); end();
  for (int i = 0; i < BUFFERS; i++) unprepare(out, &header[i], sizeof(Header));
  put("close: "); num(stuck ? 0 : close(out)); end();
  CloseHandle(logfile);
  return stuck ? 5 : 0;
}
