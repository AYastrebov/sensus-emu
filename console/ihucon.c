/* ihucon.c : a console into the emulated unit. Runs inside the unit; asks our modem stand-in (198.18.32.1, UDP
 * 50023) once a second for a command, runs it with cmd.exe, and sends back what it wrote.
 * Two names, one program: as the tile's program (ihucon.exe) it only starts ihuserve.exe beside it and ends, so
 * the launcher has nothing to wait for; as ihuserve.exe it serves. Build: ./build.sh. Protocol: notes/console.md */
#include <ihu/ihu.h>

typedef struct { short family; unsigned short port; DWORD addr; char zero[8]; } Addr;
typedef struct { DWORD count; DWORD s[64]; } Set;
static int (*p_startup)(int, void *), (*p_socket)(int, int, int), (*p_sendto)(DWORD, const void *, int, int, const Addr *, int),
           (*p_recvfrom)(DWORD, void *, int, int, Addr *, int *), (*p_select)(int, Set *, Set *, Set *, long *);
static DWORD sock;
static const Addr peer = { 2, 0x67c3 /* 50023 */, 0x012012c6 /* 198.18.32.1 */, { 0 } };
static wchar_t dir[260];

static void wcat(wchar_t *to, const wchar_t *s) { while (*to) to++; while ((*to++ = *s++)) {} }
static void beside(wchar_t *to, const wchar_t *name) { to[0] = 0; wcat(to, dir); wcat(to, name); }
static void put32(unsigned char *p, DWORD v) { p[0] = v >> 24; p[1] = v >> 16; p[2] = v >> 8; p[3] = v; }
static void say(const unsigned char *b, int n) { p_sendto(sock, b, n, 0, &peer, sizeof peer); }

static void answer(DWORD id, const wchar_t *file, const char *note)
{
  static unsigned char b[1100];
  HANDLE h = CreateFileW(file, 0x80000000u, 3, 0, 3, 0x80, 0);
  DWORD n = 0, seq = 0, sent = 0;
  for (;;) {
    n = 0;
    if (h != (HANDLE)-1 && sent < (256u << 10)) ReadFile(h, b + 8, 1000, &n, 0);
    if (!n && note) { while (note[n]) b[8 + n] = note[n], n++; note = 0; }
    b[0] = 'O'; put32(b + 1, id); b[5] = seq >> 8; b[6] = seq; b[7] = n == 0;
    say(b, 8 + n);
    if (!n) break;
    sent += n; seq++;
    Sleep(4);
  }
  if (h != (HANDLE)-1) CloseHandle(h);
}

static void run(DWORD id, const unsigned char *text, int n)
{
  static wchar_t args[1400];
  wchar_t cmd[260];
  const wchar_t *out = L"\\HDD3\\ihucon.txt";
  PROCESS_INFORMATION pi;
  int i = 0;
  beside(cmd, L"cmd.exe");
  args[0] = 0; wcat(args, L"/C ");
  for (i = 0; i < n && i < 1000; i++) args[3 + i] = text[i];
  args[3 + i] = 0;
  wcat(args, L" > "); wcat(args, out);
  DeleteFileW(out);
  if (!CreateProcessW(cmd, args, 0, 0, 0, 0, 0, 0, 0, &pi)) return answer(id, out, "(cmd.exe did not start)\r\n");
  if (WaitForSingleObject(pi.hProcess, 60000) != 0) {
    TerminateProcess(pi.hProcess, 1);
    answer(id, out, "(stopped after 60 s)\r\n");
  } else {
    answer(id, out, 0);
  }
  CloseHandle(pi.hProcess); CloseHandle(pi.hThread);
}

/* The unit's firewall lets nothing out that has no rule. A permit for UDP to port 50023, in a dynamic session: it
 * goes with this program. The way and the layouts (fwpmtypes.h) are those of our showcase's host/net/net.c. */
typedef unsigned long long u64;
typedef struct { unsigned a; unsigned short b, c; BYTE d[8]; } Guid;
typedef struct { const wchar_t *name, *description; } Display;
typedef struct { unsigned size; BYTE *data; } Blob;
typedef struct { int type; union { unsigned char u8; unsigned short u16; unsigned u32; u64 *u64p; Blob *blob; }; } Value;
typedef struct { Guid key; Display display; unsigned flags, wait; DWORD process; void *sid; wchar_t *user; BOOL kernel; } Session;
typedef struct { Guid key; Display display; unsigned short flags; Guid *provider; Blob data; unsigned short weight; } SubLayer;
typedef struct { Guid field; int match; Value value; } Condition;
typedef struct {
  Guid key; Display display; unsigned flags; Guid *provider; Blob data; Guid layer, sublayer; Value weight; unsigned n; Condition *conditions;
  struct { unsigned type; Guid callout; } action; union { u64 context; Guid context_key; }; Guid *reserved; u64 id; Value effective;
} Filter;
_Static_assert(sizeof(Session) == 48 && sizeof(SubLayer) == 44 && sizeof(Condition) == 28 && sizeof(Filter) == 152, "as in fwpmtypes.h");
static int firewall(void)
{
  static const Guid layer = { 0xc38d57d1, 0x05a7, 0x4c33, { 0x90, 0x4f, 0x7f, 0xbc, 0xee, 0xe6, 0x0e, 0x82 } };   /* ALE_AUTH_CONNECT_V4 */
  static const Guid protocol = { 0x3971ef2b, 0x623e, 0x4f9a, { 0x8c, 0xb1, 0x6e, 0x79, 0xb8, 0x06, 0xb9, 0xa7 } };
  static const Guid port = { 0xc35a604d, 0xd22b, 0x4e1a, { 0x91, 0xb4, 0x68, 0xf6, 0x74, 0xee, 0x67, 0x4b } };
  static const Guid ours = { 0x5e1a7b52, 0x90c4, 0x4d0e, { 0xa3, 0x1f, 0x6b, 0x28, 0xd4, 0x77, 0x0c, 0xb7 } };
  static u64 most = ~0ull;
  static HANDLE engine;
  DWORD (*open)(const wchar_t *, unsigned, void *, const Session *, HANDLE *), (*sublayer)(HANDLE, const SubLayer *, void *), (*add)(HANDLE, const Filter *, void *, u64 *);
  HANDLE m = LoadLibraryW(L"fwpuclnt.dll");
  Display name = { L"IHU console", L"to the emulator" };
  Session s = { .display = name, .flags = 1 };
  SubLayer l = { .key = ours, .display = name, .weight = 0xffff };
  Condition c[2] = { { protocol, 0, { .type = 1, .u8 = 17 } }, { port, 0, { .type = 2, .u16 = 50023 } } };
  Filter f = { .display = name, .flags = 8, .layer = layer, .sublayer = ours, .weight = { .type = 4, .u64p = &most }, .n = 2, .conditions = c, .action = { .type = 0x1002 } };
  u64 number = 0;
  int e;
  if (!m) return -1;
  *(void **)&open = GetProcAddressW(m, L"FwpmEngineOpen0");
  *(void **)&sublayer = GetProcAddressW(m, L"FwpmSubLayerAdd0");
  *(void **)&add = GetProcAddressW(m, L"FwpmFilterAdd0");
  if (!open || !sublayer || !add) return -1;
  e = (int)open(0, 10, 0, &s, &engine);
  if (!e) e = (int)sublayer(engine, &l, 0);
  if (!e) e = (int)add(engine, &f, 0, &number);
  return e;                                            /* the engine stays open: the rule lives as long as we do */
}

static void copy(const wchar_t *from, const wchar_t *to)
{
  static unsigned char b[4096];
  HANDLE i = CreateFileW(from, 0x80000000u, 1, 0, 3, 0x80, 0), o;
  DWORD n, w;
  if (i == (HANDLE)-1) return;
  o = CreateFileW(to, 0x40000000u, 0, 0, 2, 0x80, 0);
  if (o != (HANDLE)-1) {
    while (ReadFile(i, b, sizeof b, &n, 0) && n) WriteFile(o, b, n, &w, 0);
    CloseHandle(o);
  }
  CloseHandle(i);
}

static int serve(void)
{
  static unsigned char in[1500], ws[512];
  unsigned char hello[5];
  wchar_t from[260];
  HANDLE ws2 = LoadLibraryW(L"ws2.dll");
  DWORD done = 0;
  if (!ws2) return 2;
  p_startup = GetProcAddressW(ws2, L"WSAStartup"); p_socket = GetProcAddressW(ws2, L"socket"); p_sendto = GetProcAddressW(ws2, L"sendto");
  p_recvfrom = GetProcAddressW(ws2, L"recvfrom"); p_select = GetProcAddressW(ws2, L"select");
  if (!p_startup || !p_socket || !p_sendto || !p_recvfrom || !p_select) return 3;
  p_startup(0x0202, ws);
  sock = p_socket(2, 2, 17);
  if (sock == (DWORD)-1) return 4;
  firewall();
  beside(from, L"console.dll");                       /* cmd.exe's console device */
  copy(from, L"\\Windows\\console.dll");
  for (;;) {
    Set set = { 1, { sock } };
    long wait[2] = { 1, 0 };
    hello[0] = 'H'; put32(hello + 1, done);
    say(hello, 5);
    if (p_select(0, &set, 0, 0, wait) > 0) {
      int n = p_recvfrom(sock, in, sizeof in, 0, 0, 0);
      if (n > 5 && in[0] == 'C') {
        DWORD id = (DWORD)in[1] << 24 | in[2] << 16 | in[3] << 8 | in[4];
        if (id != done) { run(id, in + 5, n - 5); done = id; }
      }
    } else {
      Sleep(200);
    }
  }
}

int ihu_main(void)
{
  wchar_t self[260], *p, *name;
  PROCESS_INFORMATION pi;
  GetModuleFileNameW(0, self, 260);
  for (p = self; *p; p++) {}
  while (p > self && p[-1] != L'\\') p--;
  name = p;
  { int i = 0; wchar_t *q; for (q = self; q < p; q++) dir[i++] = *q; dir[i] = 0; }
  if (name[3] == L's' || name[3] == L'S') return serve();        /* ihuserve.exe */
  beside(self, L"ihuserve.exe");
  if (CreateProcessW(self, L"", 0, 0, 0, 0, 0, 0, 0, &pi)) { CloseHandle(pi.hProcess); CloseHandle(pi.hThread); }
  return 0;
}
