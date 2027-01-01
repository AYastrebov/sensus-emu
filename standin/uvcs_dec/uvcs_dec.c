/*
 * uvcs_dec.c : a stand-in for the unit's H.264 decoder library, uvcs_dec.dll, for the emulator only.
 *
 * The unit's OpenMAX component (libomxr_mc_vdcmn.dll) stays as it is and calls this instead of the real library,
 * which drives a chip the emulator does not have. This one decodes nothing itself: for each access unit it asks
 * the unit's own driver, by the component's ordinary "work for the hardware" event, to write a request into the
 * decoder's registers; the machine (machine/ihu_vcp.h) sends the stream to the PC and puts the picture into the
 * frame memory. What the component expects of the library is summed up in notes/video-decoder.md.
 *
 * It holds no byte of the unit's software. Not for a car: there the real library and the real chip do this.
 */
typedef unsigned int u32;
typedef unsigned char u8;
typedef unsigned short wchar;

void OutputDebugStringW(const wchar *);

typedef void (*cb_t)(u32 event, void *context, void *udptr, u32 data1, void *data2);

enum { EV_STREAM_FREE, EV_HEADER_DONE, EV_PICTURE_OUT, EV_STOP_DONE, EV_SIZE_CHANGED, EV_FLUSH_DONE, EV_SEQEND, EV_REQ_HW };
enum { CMD_START, CMD_STOP, CMD_INPUT, CMD_RESUME, CMD_RELEASE_PIC, CMD_FLUSH = 7, CMD_HDR_NORMAL, CMD_HDR_SKIP_F, CMD_HW_DONE = 12 };

#define MAGIC   0x49485556u         /* as in machine/ihu_vcp.h */
#define FRAMES  8
#define QUEUE   15
#define STREAM  0x200000u           /* room for one access unit: the size asked for WORK1 */

struct input { u32 id, eos, n; struct { const u8 *at; u32 size; } piece[3]; };

struct ctx {
  struct ctx *self;
  cb_t cb; void *ud;
  u32 running;
  u8 *stream; u32 stream_hw;                        /* WORK1: the access unit, in one piece, where the hardware can read it */
  u32 frames_hw, frames_size, frame_size, row, rows; /* the frame memory, and one frame's size in it */
  u32 w, h, profile_level;
  u32 busy[FRAMES];
  struct input q[QUEUE]; u32 q_at, q_n;
  u32 phase;                                        /* of the input at the head, see below */
  u32 frame;                                        /* the frame its picture goes to */
  u32 found;                                        /* the machine knows where WORK1 lies */
  u32 ending;                                       /* 1: a flush, 2: a stop waits for the hardware */
  u32 pictures;
  u32 pic[0x154 / 4], req[0x210 / 4], sf[3];
};
enum { IDLE, HEADER, FIND, HW, NO_FRAME };           /* waits for: nothing, the header's answer, the hardware (twice), a frame */

/* what the stream said last, kept outside the context because the sizes are asked for before one exists */
static u32 seen_w, seen_h, seen_pl;

static void say(const char *t, u32 a, u32 b)
{
  wchar w[120]; int n = 0;
  const char *head = "[uvcs stand-in] ";
  while (*head) w[n++] = (wchar)*head++;
  for (; *t && n < 90; t++) {
    if (*t != '%') { w[n++] = (wchar)*t; continue; }
    u32 v = a; a = b;
    for (int i = 28; i >= 0; i -= 4) w[n++] = (wchar)"0123456789abcdef"[(v >> i) & 15];
  }
  w[n++] = '\r'; w[n++] = '\n'; w[n] = 0;
  OutputDebugStringW(w);
}

static void copy(void *to, const void *from, u32 n) { u8 *t = to; const u8 *f = from; while (n--) *t++ = *f++; }
static void zero(void *p, u32 n) { u8 *t = p; while (n--) *t++ = 0; }

/* ---- the little of H.264 that is needed: the size in the sequence header, and whether a picture is there ---- */

struct bits { const u8 *p; u32 n, at; };
static u32 bit(struct bits *b) { u32 i = b->at >> 3; if (i >= b->n) return 0; u32 v = (b->p[i] >> (7 - (b->at & 7))) & 1; b->at++; return v; }
static u32 take(struct bits *b, int n) { u32 v = 0; while (n--) v = v << 1 | bit(b); return v; }
static u32 ue(struct bits *b) { int z = 0; while (!bit(b) && z < 32) z++; return z ? ((1u << z) - 1 + take(b, z)) : 0; }
static int se(struct bits *b) { u32 v = ue(b); return v & 1 ? (int)((v + 1) >> 1) : -(int)(v >> 1); }

static void sequence_header(const u8 *nal, u32 n)
{
  u8 raw[256]; u32 k = 0;
  for (u32 i = 1; i < n && k < sizeof raw; i++) {                  /* without the bytes that guard start codes */
    if (i >= 3 && nal[i] == 3 && !nal[i - 1] && !nal[i - 2]) continue;
    raw[k++] = nal[i];
  }
  struct bits b = { raw, k, 0 };
  u32 profile = take(&b, 8); take(&b, 8); u32 level = take(&b, 8);
  ue(&b);
  u32 chroma = 1;
  if (profile == 100 || profile == 110 || profile == 122 || profile == 244 || profile == 44 || profile == 83 || profile == 86 || profile == 118 || profile == 128) {
    chroma = ue(&b);
    if (chroma == 3) bit(&b);
    ue(&b); ue(&b); bit(&b);
    if (bit(&b)) {                                                  /* scaling lists */
      for (int i = 0; i < (chroma != 3 ? 8 : 12); i++) {
        if (!bit(&b)) continue;
        int last = 8, next = 8;
        for (int j = 0; j < (i < 6 ? 16 : 64); j++) { if (next) next = (last + se(&b) + 256) % 256; last = next ? next : last; }
      }
    }
  }
  ue(&b);
  u32 poc = ue(&b);
  if (poc == 0) ue(&b);
  else if (poc == 1) { bit(&b); se(&b); se(&b); u32 c = ue(&b); while (c-- && b.at < b.n * 8) se(&b); }
  ue(&b); bit(&b);
  u32 mbw = ue(&b) + 1, mbh = ue(&b) + 1, frame_only = bit(&b);
  if (!frame_only) bit(&b);
  bit(&b);
  u32 l = 0, r = 0, t = 0, bo = 0;
  if (bit(&b)) { l = ue(&b); r = ue(&b); t = ue(&b); bo = ue(&b); }
  u32 w = mbw * 16 - 2 * (l + r), h = (2 - frame_only) * mbh * 16 - 2 * (2 - frame_only) * (t + bo);
  if (w >= 16 && h >= 16 && w <= 1920 && h <= 1920) { seen_w = w; seen_h = h; seen_pl = profile << 8 | level; }
}

/* looks through Annex B bytes: bit 0 a sequence header was read, bit 1 a picture's slice is there, bit 2 it is a whole one (IDR) */
static u32 look(const u8 *p, u32 n)
{
  u32 r = 0;
  for (u32 i = 0; i + 3 < n; i++) {
    if (p[i] || p[i + 1] || p[i + 2] != 1) continue;
    u32 type = p[i + 3] & 31, end = i + 3;
    if (type == 7) {
      while (end + 2 < n && !(!p[end] && !p[end + 1] && p[end + 2] <= 1)) end++;
      if (end + 2 >= n) end = n;
      sequence_header(p + i + 3, end - i - 3);
      r |= 1;
    }
    if (type == 1) r |= 2;
    if (type == 5) r |= 6;
    i += 2;
  }
  return r;
}

/* one frame in the frame memory: rows of a power of two, as the real library has them */
static void geometry(u32 w, u32 h, u32 *row, u32 *rows, u32 *size)
{
  u32 s = 256;
  while (s < w) s *= 2;
  *row = s;
  *rows = ((h + 31) & ~31u) + 64;
  *size = s * *rows * 3 / 2;
}

/* ---- sizes, 3.1 to 3.3 ---- */

static void sizes(u32 *a, u32 w, u32 h)
{
  u32 row, rows, size;
  geometry(w, h, &row, &rows, &size);
  a[1] = 0x1e800; a[2] = STREAM; a[3] = 0x800; a[4] = 0x800; a[5] = 0x800; a[6] = 0x240;
  a[7] = size * FRAMES;
  a[8] = w; a[9] = h;
}

int uvcs_dec_get_memory_size(const u32 *req, u32 *ans)
{
  if (!req || !ans || req[0] < 0x44 || ans[0] < 0x48 || !req[2] || !req[3]) return 3;
  const u32 *list = (const u32 *)req[3];
  u32 got = 0;
  for (u32 i = 0; i < req[2] && i < 3; i++) got |= look((const u8 *)list[i * 3], list[i * 3 + 2]);
  if (!(got & 1) || !seen_w) { say("no sequence header in the first data", 0, 0); return 3; }
  zero(ans, 0x48); ans[0] = 0x48;
  sizes(ans, seen_w, seen_h);
  say("the stream is % by % (hex)", seen_w, seen_h);
  return 0;
}

int uvcs_dec_get_memory_size_dbg(const u32 *req, u32 *ans, void *log) { (void)log; return uvcs_dec_get_memory_size(req, ans); }

int uvcs_dec_get_fixed_memory_size(const u32 *req, u32 *ans)
{
  if (!req || !ans || ans[0] < 0x48 || !req[2] || !req[3]) return 3;
  zero(ans, 0x48); ans[0] = 0x48;
  sizes(ans, req[2], req[3]);
  for (int i = 1; i <= 7; i++) ans[9 + i] = ans[i];
  return 0;
}

/* ---- a context, 3.4 and 3.5 ---- */

int uvcs_dec_create_context(const u32 *prm, void **out)
{
  if (!prm || !out || prm[0] < 0x24 || !prm[1] || prm[2] < sizeof(struct ctx) || !prm[3]) return 3;
  struct ctx *c = (struct ctx *)prm[1];
  zero(c, sizeof *c);
  c->self = c; c->cb = (cb_t)prm[3]; c->ud = (void *)prm[4];
  *out = c;
  return 0;
}

static struct ctx *of(void *context) { struct ctx *c = context; return c && c->self == c ? c : 0; }

int uvcs_dec_destroy_context(void *context)
{
  struct ctx *c = of(context);
  if (!c) return 1;
  say("ended after % pictures", c->pictures, 0);
  c->self = 0;
  return 0;
}

int uvcs_dec_set_config(void *context, const u32 *cfg, const void *codec)
{
  struct ctx *c = of(context);
  (void)codec;
  if (!c) return 1;
  if (!cfg || cfg[0] < 0xd4 || !cfg[0x1c / 4] || !cfg[0x20 / 4] || cfg[0x24 / 4] < STREAM || !cfg[0x50 / 4]) return 3;
  c->stream = (u8 *)cfg[0x1c / 4]; c->stream_hw = cfg[0x20 / 4];
  c->frames_hw = cfg[0x50 / 4]; c->frames_size = cfg[0x54 / 4];
  c->w = cfg[2]; c->h = cfg[3]; c->profile_level = seen_pl;
  geometry(c->w, c->h, &c->row, &c->rows, &c->frame_size);
  say("frame memory at %, % bytes", c->frames_hw, c->frames_size);
  return c->frame_size * FRAMES <= c->frames_size ? 0 : 3;
}

int uvcs_dec_register_dump_callback(void *context, void *dump) { (void)dump; return of(context) ? 0 : 1; }

/* ---- the work ---- */

static struct input *head(struct ctx *c) { return &c->q[c->q_at]; }

static void stream_free(struct ctx *c, u32 id, u32 pictures)
{
  c->sf[0] = 0xc; c->sf[1] = pictures; c->sf[2] = pictures;
  c->cb(EV_STREAM_FREE, c, c->ud, id, c->sf);
}

static void done_with_head(struct ctx *c, u32 pictures)
{
  u32 id = head(c)->id;
  c->q_at = (c->q_at + 1) % QUEUE; c->q_n--;
  c->phase = IDLE;
  stream_free(c, id, pictures);
}

/* a request for the decoder's first part; the driver writes these words to its registers */
static void ask(struct ctx *c, u32 what, u32 a60, u32 a64, u32 a68, u32 a84, u32 a88)
{
  u32 *r = c->req;
  zero(r, 0x210);
  r[0] = 0x210; r[1] = 0; r[2] = head(c)->id << 8; r[3] = 0x4e;
  r[0x14 / 4] = 1;          /* +0x08: start */
  r[0x18 / 4] = MAGIC;      /* +0x0c */
  r[0x20 / 4] = what;       /* +0x10 */
  r[0x28 / 4] = a60; r[0x2c / 4] = a64; r[0x30 / 4] = a68;
  r[0x34 / 4] = a84; r[0x38 / 4] = a88;
  c->cb(EV_REQ_HW, c, c->ud, 0, r);
}

static void decode(struct ctx *c)
{
  struct input *in = head(c);
  u32 n = 0;
  for (u32 i = 0; i < in->n; i++) {
    if (n + in->piece[i].size > STREAM) { say("an access unit of more than % bytes is left out", STREAM, 0); n = 0; break; }
    copy(c->stream + n, in->piece[i].at, in->piece[i].size);
    n += in->piece[i].size;
  }
  u32 y = c->frames_hw + c->frame * c->frame_size;
  c->phase = HW;
  ask(c, 2, c->stream_hw, n, c->row, y, y + c->row * c->rows);
}

static void to_hardware(struct ctx *c)
{
  if (!c->found) {                                                  /* once: the machine looks for these 16 bytes */
    u32 *m = (u32 *)c->stream, a = 0x5a17c0deu ^ (u32)c, b = 0x0ddba11u + c->stream_hw;
    m[0] = a; m[1] = b; m[2] = ~a; m[3] = ~b;
    c->phase = FIND;
    ask(c, 1, c->stream_hw, 0, 0, a, b);
    return;
  }
  decode(c);
}

static void picture_param(struct ctx *c, u32 whole)
{
  u32 *p = c->pic;
  zero(p, 0x154);
  p[0] = 0x154;
  p[0x20 / 4] = c->row; p[0x24 / 4] = c->rows;
  p[0x28 / 4] = c->w; p[0x2c / 4] = c->h;
  p[0x40 / 4] = 1; p[0x44 / 4] = 1;
  p[0x6c / 4] = c->w - 1; p[0x74 / 4] = c->h - 1;
  p[0x84 / 4] = whole ? 0 : 1;
  p[0x90 / 4] = 2; p[0x94 / 4] = 2;
  p[0x9c / 4] = c->profile_level;
  p[0xc0 / 4] = 0xffffffff;
  p[0xe8 / 4] = head(c)->id; p[0xec / 4] = head(c)->id;
}

/* goes on with the input at the head of the queue, as far as that is possible without an answer */
static void pump(struct ctx *c)
{
  while (c->running && c->phase == IDLE && c->q_n) {
    struct input *in = head(c);
    if (in->eos) {
      c->cb(EV_SEQEND, c, c->ud, 1, 0);
      done_with_head(c, 0);
      continue;
    }
    u32 got = 0;
    for (u32 i = 0; i < in->n; i++) got |= look(in->piece[i].at, in->piece[i].size);
    if (got & 2) {                                                  /* a picture: the component is asked first, 5.4 */
      picture_param(c, got & 4);
      c->phase = HEADER;
      c->cb(EV_HEADER_DONE, c, c->ud, 0, c->pic);
      return;
    }
    c->frame = 0;                                                   /* headers only: the PC's decoder must still see them */
    to_hardware(c);
    return;
  }
  if (c->running && c->phase == NO_FRAME) {
    for (u32 f = 0; f < FRAMES; f++) {
      if (!c->busy[f]) { c->frame = f; to_hardware(c); return; }
    }
  }
}

static int ended(struct ctx *c)
{
  u32 how = c->ending;
  c->ending = 0; c->phase = IDLE; c->q_n = 0; c->q_at = 0;
  if (how == 2) c->running = 0;
  c->cb(how == 2 ? EV_STOP_DONE : EV_FLUSH_DONE, c, c->ud, 0, 0);
  return 0;
}

int uvcs_dec_send_command(void *context, u32 cmd, u32 p0, void *p1)
{
  struct ctx *c = of(context);
  if (!c) return 1;
  switch (cmd) {
  case CMD_START:
    c->running = 1;
    return 0;

  case CMD_INPUT: {
    const u32 *in = p1;
    if (!in || in[0] < 0x1c || !in[5] || !in[6]) return 3;
    if (c->q_n == QUEUE) return 9;
    struct input *q = &c->q[(c->q_at + c->q_n) % QUEUE];
    const u32 *list = (const u32 *)in[6];
    q->id = in[4]; q->eos = in[3] >> 31; q->n = q->eos ? 0 : in[5] < 3 ? in[5] : 3;
    for (u32 i = 0; i < q->n; i++) { q->piece[i].at = (const u8 *)list[i * 3]; q->piece[i].size = list[i * 3 + 2]; }
    c->q_n++;
    pump(c);
    return 0;
  }

  case CMD_HDR_NORMAL:
  case CMD_HDR_SKIP_F:
    if (c->phase != HEADER) return 0;
    if (cmd == CMD_HDR_SKIP_F) { done_with_head(c, 0); pump(c); return 0; }
    c->phase = NO_FRAME;
    pump(c);
    return 0;

  case CMD_HW_DONE: {
    const u32 *r = p1;
    u32 width = r ? r[0x28 / 4 + 5] : 0, height = r ? r[0x28 / 4 + 6] : 0, came = r ? r[0x28 / 4 + 7] : 0, magic = r ? r[0x28 / 4 + 8] : 0;
    if (c->ending) return ended(c);
    if (c->phase == FIND) {
      if (magic != MAGIC || came != 1) {
        say("the machine did not answer as the emulator's does: % %", magic, came);
        done_with_head(c, 0); pump(c);
        return 0;
      }
      c->found = 1;
      decode(c);
      return 0;
    }
    if (c->phase != HW) return 0;
    if (magic == MAGIC && came == 1 && width == c->w && height == c->h) {
      u32 *p = c->pic, y = c->frames_hw + c->frame * c->frame_size;
      picture_param(c, 0);
      p[0x08 / 4] = y; p[0x0c / 4] = y + c->row * c->rows;
      p[0xc0 / 4] = c->frame;
      c->busy[c->frame] = 1;
      if (!c->pictures++) say("the first picture is out, frame memory at %", y, 0);
      c->cb(EV_PICTURE_OUT, c, c->ud, 0, p);
      done_with_head(c, 1);
    } else {
      if (came) say("no picture: the machine says % for a width of %", came, width);
      done_with_head(c, 0);
    }
    pump(c);
    return 0;
  }

  case CMD_RELEASE_PIC:
    if (p0 < FRAMES) c->busy[p0] = 0;
    pump(c);
    return 0;

  case CMD_FLUSH:
  case CMD_STOP:
    c->ending = cmd == CMD_STOP ? 2 : 1;
    if (c->phase == FIND || c->phase == HW) return 10;              /* the hardware's answer ends it */
    return ended(c);

  case CMD_RESUME:
  default:
    return 0;
  }
}
