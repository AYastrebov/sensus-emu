# Sound: what the wave drivers do with the R-Car's audio blocks

How the unit's wave output drivers use the R-Car H2's sound blocks (SCU/SRC, SSIU, SSI, ADG, Audio-DMAC): where
the samples are when the hardware takes them, which registers a stream start and stop write, and which interrupt
paces it. The model is `machine/ihu_snd.h`; it models the DMA channels and nothing else of the chain.

Marks: **read** = worked out from the code of the driver named (`wavedevCA1.dll`, music, in full; `wavedevRG1.dll`
and `wavedevRG2.dll` as differences; `wavedevHF.dll` and `wavedev_ho.dll` only skimmed); **PC** = seen in the
emulator; **open** = not known, or inferred and not confirmed (the reason is given). Register names in `code` are
from the drivers' own log texts; the others are Renesas' names for R-Car Gen2 as remembered, not checked against a
manual.

## In short

- **The samples sit in fixed physical memory**: for the music output two pages of `0x1000` bytes at `0x57c00000`.
  **read**
- **The format there is always the same**, whatever the app opened: frames of two little-endian 32-bit words (left,
  right), the 16-bit sample in bits 31..16, bits 15..0 zero. 8 bytes a frame, so a page is **512 frames**. The rate
  is the app's: the chip's converter (SRC1) makes 48 kHz of it afterwards. **read**
- **Audio-DMAC0 channel 0** (`0xec708000`) moves it to the input FIFO of SRC1 (`0xec000400`) in descriptor mode,
  repeating: two descriptors (page 0, page 1) at `0xec70a000`, run round and round until the driver stops the
  channel. A second, fixed link (Audio-DMAC-pp channel 2, `0xec740040`) carries the converter's output to SSI0; it
  needs no model. **read**
- **One interrupt per page**: "descriptor stage end" (`DMACHCR` bit 19, enabled by bit 18), GIC id **352**
  (SPI 320). The kernel's handler clears the bit; the driver's thread then reads which page is next in `DMACHCRB`
  bit 16 and refills that page. No other status is read while playing. **read**
- A machine that only stores register writes plays the first two pages (1024 frames) into nothing and then waits
  for ever: no interrupt, and bit 16 never changes.

## The chain (music output, `wavedevCA1.dll`, device name `Compress Audio Output`)

```
waveOutWrite -> MDD in the same DLL -> PDD "start" (WPDM_START)
  -> pages at 0x57c00000 (2 x 0x1000)
  -> Audio-DMAC0 ch0, descriptors, 4-byte units, DMARS 0x87
  -> SRC1 input FIFO 0xec000400     (rate conversion to 48000)
  -> SRC1 output 0xec304400 -> Audio-DMAC-pp ch2 -> SSI0 BUSIF0 0xec400000
  -> SSI0 (slave, clocks from outside), TDM to the amplifier/DSP       [open: inferred from SSICR]
```

### The buffer

| | | |
|---|---|---|
| Physical address | `0x57c00000`, `0x2000` bytes; page 0 at `+0`, page 1 at `+0x1000`; mapped once, not allocated | **read** |
| In the machine | inside the machine's RAM (`0x40000000` + 2 GiB), above what Windows CE uses as its own | `machine/ihu_h2.c` |
| Frame | 8 bytes: `u16 0, s16 left, u16 0, s16 right` (little-endian; each 32-bit word is the sample << 16) | **read** |
| 16-bit stereo | copied | **read** |
| 16-bit mono | the sample in both words | **read** |
| 8-bit | `byte - 0x80` in the top byte of the word, the other three 0 | **read** |
| 24-bit | made 16 bits (`>> 8`; the dither before it adds nothing) | **read** |
| The app's data ends in the middle of a page | the rest of the page is zeroed; log token "Underflow detected" | **read** |
| A page | always `0x1000` bytes = 512 frames | **read** |

The converter is told the same thing: `SRC1_ADINR` = 2 (24 bits in a 32-bit word, 2 channels).

### Registers the driver maps

| Physical | What | Used for |
|---|---|---|
| `0xec5a0000` | ADG | clock choice for SRC1 |
| `0xec740040` | Audio-DMAC-pp channel 2: `PDMASAR` +0, `PDMADAR` +4, `PDMACHCR` +0xc | SRC1 out -> SSI0 |
| `0xec500020` | SRC1, first block: `SRCin_BUSIF_MODE` +0, `SRCout_BUSIF_MODE` +4, `SRC_BUSIF_DALIGN` +8, `SRC_MODE` +0xc, SRC_CTRL +0x10 | route, start |
| `0xec500240` | SRC1, second block: SRCIR +4, `SRC_ADINR` +0x14, `SRC_IFSCR` +0x1c, `SRC1_IFSVR` +0x20, `SRC1_SRC_SRCCR` +0x24, `SRC_BSDSR` +0x2c, `SRC_BSISR` +0x38 | rate |
| `0xec541000` | SSI0: `SSICR0` +0, SSISR +4, SSIWSR +0x20 | output |
| `0xec540000` | SSIU: SSI0 BUSIF_MODE +0, BUSIF_ADINR +4, BUSIF_DALIGN +8, SSI_MODE +0xc, SSI_CTRL +0x10, SSI_MODE0 +0x800 | SSI0's four inputs |
| `0xec708000` | Audio-DMAC0 channel 0: DMASAR +0, DMADAR +4, `DMATCR` +8, DMACHCR +0xc, DMACHCRB +0x1c, DMARS +0x40 (16 bits), DMADPBASE +0x50 | **the samples** |
| `0xec700000` | Audio-DMAC0 common: DMAOR +0x60 (16 bits), DMACHCLR +0x80 | |
| `0xec70a000`, `0xec70a010` | descriptor 0 and 1: source +0, destination +4, count +8 (16 bytes each) | |
| `0xe6150000` | CPG: SMSTPCR10 at +0x998 | module clocks |
| `0xe6060000` | PFC | mapped, not used in what was read |

### Audio-DMAC0 channel 0, bit by bit

| Register | Value the driver writes | Meaning (bit names as remembered) |
|---|---|---|
| DMADPBASE `0xec708050` | `0xec70a001` | descriptors at `0xec70a000`; bit 0 = use them |
| DMACHCRB `0xec70801c` | `(old & 0xff7eff) \| 0x01008000`, then `0x0100800f` | bits 31..24 = 1: two descriptors (count - 1); bit 15 DRST: descriptor pointer back to 0 (self-clearing on hardware); low `f` not identified. **Bits 23..16 (DPTR) are the hardware's and are read back.** |
| DMACHCR `0xec70800c` | `0x2e441810` | bits 29..28 = 2: descriptor mode, repeat; 27, 26, 25: reload source, destination, count; 22 DPB; **18 DSIE: interrupt at each descriptor's end**; 13..12 = 1: source counts up, destination fixed; 11..8 = 8: request by DMARS; 4..3 = 2: 4-byte units; bit 0 DE off |
| DMARS `0xec708040` | `0x87` | the request line of SRC1's input |
| DMAOR `0xec700060` | `0x301` | DMAC on |
| DMACHCLR `0xec700080` | `\|= 1` | clear channel 0 (write-only on hardware; a stored 1 hurts nothing) |
| descriptor 0 | `0x57c00000`, `0xec000400`, `0x400` | 0x400 units of 4 bytes = one page |
| descriptor 1 | `0x57c01000`, `0xec000400`, `0x400` | |

**read**; **PC**: the writes `0xec708050 <- 0xec70a001`, `0xec70800c <- 0x2e441810`, `0xec700060 <- 0x0301`,
`0xec708040 <- 0x0087` are seen at the unit's start.

## Start and stop of a stream

Calls of the MDD into the PDD (Windows CE's `WPDM_*` numbers): 6 open, 11 start, 2 continue, 3 end of data,
10 standby, 7 pause, 8 restart, 12 stop, 1 close. All of this section is **read**.

### Open (6)

Checks the format, remembers the `WAVEFORMATEX`. No register is touched. Only one stream at a time (a second open
gets error 4).

### Start (11), in this order

Only if the DMA is not running already; if it runs at another rate, "stop" below comes first.

| # | Write |
|---|---|
| 1 | Audio-DMAC: `0xec700080 \|= 1`; `0xec708050 = 0xec70a001`; `0xec70801c` as above; `0xec70800c = 0x2e441810`; `0xec700060 = 0x301`; `0xec708040 = 0x87` |
| 2 | CPG `0xe6150998 &= 0xbffd7fdf` (clocks on: SRC1 bit 30, SCU bit 17, SSI0 bit 15, SSI bit 5) |
| 3 | SSI0: if `0xec541020` bit 0 is 0, write 1; if `(0xec541000 & 0x80f31002) != 0x80f31002`, write `0x80f31002` |
| 4 | ADG `0xec5a0048 = (old & 0xf0e0ffff) \| 0x06000000` (`SRCOUT_TIMSEL0`); `0xec50002c = 0x10001`; `0xec500028 = 0x76543210`; `0xec500020 = 1`; `0xec500024 = 1`; `0xec500254 = 2`; `0xec50025c = 1`; `0xec500260 = IFSVR`; `0xec500264 = 0x11110`; `0xec50026c = 0x00600000`; `0xec500278 = 0x00100020` |
| 5 | SSIU: `0xec54000c` bit 13 off, bit 8 on, bit 0 off (each only if it is not so already); `0xec540008 = 0x76543210`; `0xec540000 = 1`; `0xec540004 = 2`; `0xec540800` bit 0 off |
| 6 | Audio-DMAC-pp: `0xec740040 = 0xec304400`; `0xec740044 = 0xec400000`; `0xec74004c = 0x2e000000` |
| 7 | step 1 once more, without DMACHCLR |
| 8 | ADG `0xec5a0030 \|= 6`; ADG `0xec5a0034`: a code for the rate; `0xec500260 = IFSVR`; `0xec500264 = 0x11110` |
| 9 | descriptors: `0xec70a000 = 0x57c00000`, `0xec70a004 = 0xec000400`, `0xec70a008 = 0x400`, `0xec70a010 = 0x57c01000`, `0xec70a014 = 0xec000400`, `0xec70a018 = 0x400` |
| 10 | both pages zeroed, the driver's "current page" := 1, page 0 filled, then page 1 |
| 11 | `0xec708050 = 0xec70a001`; **`0xec74004c \|= 1`**; `0xec708040 = 0x87`; `0xec70801c \|= 0x8000`; then four separate read-modify-writes of `0xec70800c`: `\|= 0x20000000`, `\|= 0x40000`, `\|= 0x400000`, **`\|= 1`** (the transfer starts here) |
| 12 | SSI0 `0xec541000`: `\|= 0x90000000` if not set, then `\|= 1` if not set; `0xec500244 = 0` (SRC1 out of reset); SSIU `0xec540010 \|= 1` (SSI0's input 0 on); `0xec500030 \|= 0x11` (SRC1 runs) |

After it the driver's state is "playing". At a start while the DMA still runs at the same rate (see "end of
data") **nothing is written**: only the state changes, and the next interrupt takes data again.

**Reads the driver acts on during a start: none that hardware must change.** All are "is my bit already set" tests
before a write (steps 3, 5, 12), satisfied by a store that returns what was written.

### Each interrupt (a driver thread, priority 210)

1. Waits for the interrupt's event, calls `InterruptDone`.
2. Looks at its own state only, never at a status register:
   - playing: marks finished `WAVEHDR`s and calls the app back, then "continue" (2) if a header is queued, else
     "end of data" (3);
   - idle: "standby" (10);
   - before the first start: nothing.
3. Continue, end of data and standby all begin the same way: **read `0xec70801c`; page := bit 16**. If the page is
   the same as last time, a log line with "page mismatched" (no other consequence). Then
   - continue: fill that page from the queue,
   - end of data: zero that page, state := idle,
   - standby: zero that page.

So after the app's data ends **the DMA keeps running and plays zeros**, one interrupt per page, until stop or close.

### Stop (12; also close 1, pause 7, and a changed rate)

| # | Write |
|---|---|
| 1 | `0xec70800c &= ~0x40000`; `&= ~0x20000000`; `&= ~1` (three read-modify-writes) |
| 2 | `0xec74004c &= ~1` |
| 3 | SSIU `0xec540010 &= ~1` |
| 4 | `0xec500030 &= ~0x11`; `0xec500244 = 1` |
| 5 | **poll `0xec70800c` until bit 0 reads 0**, at most 0xffff reads, no sleep; then a log line "polling timeout" and it goes on |

SSI0 itself (`SSICR` bit 0) is left on. Pause (7) sleeps 10 ms first; restart (8) is steps 11 and 12 of the start
again, without refilling.

## The interrupt

| | | |
|---|---|---|
| Number | The driver asks the kernel (`IOCTL_HAL_REQUEST_IRQ`) with the address `0xec540000` as the device location and gets **352**; `IOCTL_HAL_REQUEST_SYSINTR` then gives 23 | **read**, **PC** (IRQ 352, SYSINTR 23 in the driver's log) |
| What 352 is | a GIC interrupt id, so SPI 320: Audio-DMAC0 channel 0. The kernel's handler for it works on `0xec70800c` | **read** (`nk.exe`) |
| The kernel's handler | reads DMACHCR; if bit 1 (TE) is set clears it; **clears bit 19 (DSE)**; writes the value back; returns the SYSINTR. The same for 353 -> `0xec70808c` and 354 -> `0xec70810c` | **read** (`nk.exe`) |
| Who raises it | the DMAC when a descriptor's count has run out, if DSIE (bit 18) is set: bit 19 goes to 1 and stays until 0 is written to it | **open**: inferred (the handler clears exactly this bit, the driver enables exactly bit 18) |
| Which page | DPTR (DMACHCRB bits 23..16) is the descriptor that is loaded *next*. While page 0 is sent it reads 1; at the interrupt for the end of page 0 the DMAC is already sending page 1 and it reads 0. The driver refills the page DPTR names, which is the one just finished | **open**: inferred; it fits the driver's first value (page 1 while page 0 plays) and its "mismatched" test |
| Pace | one page of 512 frames at the **input** rate: 10.67 ms at 48000, 11.61 ms at 44100, 64 ms at 8000 | **open**: inferred (the converter takes input at the rate IFSVR states) |

## Knowing the rate and the format

Format: always as above (2 channels, 16 bits in the upper half of 32-bit words) for anything played with
`waveOutWrite`. `SRC1_ADINR` (`0xec500254`) = 2 says so; `0x80002` is the CD mode below.

Rate: `SRC1_IFSVR` (`0xec500260`) = `floor(2^22 * rate / 48000)` (**read**; **PC**: `0x00400000` for 48000). It is
written before the transfer starts (steps 4 and 8). At the driver's own start, with no stream yet, it is written
as 0 once (**PC**), so a model takes 0 as "not set".

| Rate | IFSVR | ms a page | | Rate | IFSVR | ms a page |
|---:|---|---:|---|---:|---|---:|
| 8000 | `0x0aaaaa` | 64.00 | | 32000 | `0x2aaaaa` | 16.00 |
| 11025 | `0x0eb333` | 46.44 | | 44100 | `0x3acccc` | 11.61 |
| 12000 | `0x100000` | 42.67 | | 48000 | `0x400000` | 10.67 |
| 16000 | `0x155555` | 32.00 | | 64000 | `0x555555` | 8.00 |
| 22050 | `0x1d6666` | 23.22 | | 88200 | `0x759999` | 5.80 |
| 24000 | `0x200000` | 21.33 | | 96000 | `0x800000` | 5.33 |

`rate = round(IFSVR * 48000 / 2^22)`. The ADG code in `0xec5a0034` bits 27..16 (48000 `0x00f`, 44100 `0x10d`,
32000 `0x010`, 24000 `0x011`, 22050 `0x10f`, 16000 `0x012`, 12000 `0x013`, 11025 `0x111`, 8000 `0x014`, 64000
`0x00e`, 88200 `0x10b`, 96000 `0x00d`) says the same but is written with masks that keep some old bits: use IFSVR.

The model receives the samples **before** the converter, at the app's rate: it has to give that rate to the PC's
sound, or convert itself.

## What a model has to do

1. `DMACHCR` write: keep the value, except bit 19 (DSE) and bit 1 (TE): a write can only clear them (new bit = old
   bit AND written bit), only the model sets them. The driver's own read-modify-writes then leave a pending bit
   alone, and the kernel's handler clears it. Bit 0 going 0 -> 1 with bits 29..28 != 0 starts the stream: running
   page := 0, DPTR := 1, timer := one page. Bit 0 going to 0 stops the timer; reads show bit 0 as written (the
   stop poll).
2. `DMACHCRB`: a write with bit 15 sets DPTR := 0 (bit 15 may read back 0 or 1, nobody tests it); reads give the
   stored value with bits 23..16 replaced by DPTR.
3. Timer, every `count * 4 / 8` frames at the IFSVR rate (count from the running descriptor: `0x400`): take the
   running page's `count * 4` bytes from guest memory at the descriptor's source address, hand `(word >> 16)` of
   each word to the sound backend as s16 stereo; DPTR := running page; running page := the other;
   `DMACHCR |= 0x80000`; raise the interrupt while `(DMACHCR & 0xc0000) == 0xc0000`. The level falls when the
   kernel writes bit 19 as 0. (The page could as well be taken at the start of its period, which halves the
   delay: both pages are filled before the start, and a page is refilled during the other's period.)
4. The descriptor memory and everything else (converters, SSI, ADG, clocks): the plain store is enough.

### What the stand-in does today (`machine/ihu_snd.h`)

- Audio-DMAC0 channels 0, 1 and 2 (SPI 320, 321, 322) by the rules above: a timer of one page at the rate in
  `SRCn_IFSVR` (`0xec500260`, `0xec500360`, `0xec5003a0`), the top 16 bits of each word to the PC's sound
  (`--sound on`), and for tests to a file (`IHU_SND_DUMP=PREFIX` writes `PREFIX-chN.s16`: 16 bits, stereo, at the
  stream's rate). Each channel has a voice of its own.
- **PC**: the music output (channel 0) plays what an app writes with `waveOutWrite`; with one processor there are
  gaps, with `--smp 4` none.
- Not modelled: the fourth output (voice) and the microphone (`wavedevHF.dll`: channels 3 and 5 to 8, which also
  reads SSI status), the CD mode, volume, mute and mixing outside the R-Car.
- Its two guesses are the open rows of "The interrupt": that the interrupt comes at a page's end, and that a page
  takes its frames' time at the input rate.

## What would stall a store-only model

| What | Effect |
|---|---|
| No "descriptor end" interrupt | the first 1024 frames are taken, no `WAVEHDR` beyond them is ever returned: `waveOutWrite` users wait for ever |
| DPTR (`0xec70801c` bit 16) never changes | page 0 is refilled every time, page 1 never; the "mismatched" line at every interrupt |
| DSE (`0xec70800c` bit 19) not clearable, or cleared by the model at once | not clearable: the interrupt storms after `InterruptDone`. The kernel clears it, the driver never does |
| The stop poll (`0xec70800c` bit 0 == 0) | fine with a store; 0xffff reads without sleep if it stayed 1 |
| Self-clearing bits written and never tested | `0xec70801c` bit 15, `0xec700080` bit 0: harmless |
| SSI, SRC, ADG status | CA1, RG1 and RG2 read none. No wait for a clock, no FIFO status, no under-run check |
| Position (`waveOutGetPosition`) | computed from the performance counter, not from the DMAC |

## The CD mode of the music driver (not `waveOutWrite`)

Driver messages `0x1fc` "WAVEOUT_CDDA_START" and `0x1fd` "WAVEOUT_CDDA_STOP": the driver starts the same DMA at
44100 with `SRC1_ADINR` = `0x80002` (16 bits) and `SRC_BUSIF_DALIGN` = `0x76543201`, does not fill the pages
itself, and tells another program the page to fill at every interrupt through the named events `CDDA_DMA_EVENT`
(event data = page + 1) and `CDDA_START_DMA` (waited for 2 s at the start). **read**. A page then holds 1024 frames
of 16-bit stereo (**open**: inferred from ADINR). Who fills it: **open**. Other messages: 0
"WAVEOUT_OPERATION_STOP" (the stop above), 1 "WAVEOUT_START_PLAY_WITH_ZERODATA" (starts the DMA on zeroed pages),
2 "WAVEOUT_WAIT_FOR_PLAY_END" (sleeps 128 ms), 500/501 amplifier and source select (answer 3, no hardware).
**read**

## The other drivers

All **read** unless marked; RG1 and RG2 are the same program as CA1 with other numbers.

| | CA1 | RG1 | RG2 |
|---|---|---|---|
| Buffer | `0x57c00000`, 2 x `0x1000` | `0x57c20000`, 2 x `0x2000` (at 24000 Hz: 2 x `0x800`, second page at `+0x800`) | `0x57cc0000`, 2 x `0x2000` |
| Frames a page | 512 | 1024 (256 at 24000 Hz) | 1024 |
| Sample word | 16 bits in bits 31..16 | **24 bits kept**, in bits 31..8 (16-bit input: bits 31..16; 8-bit: top byte) | as RG1 |
| Audio-DMAC0 channel | 0 `0xec708000` | 1 `0xec708080` | 2 `0xec708100` |
| Descriptors, DPBASE | `0xec70a000/010`, `0xec70a001` | `0xec70a020/030`, `0xec70a021` | `0xec70a040/050`, `0xec70a041` |
| Descriptor count | `0x400` | `0x800` (`0x200` at 24000 Hz) | `0x800` |
| DMACHCR, DMACHCRB | `0x2e441810`, `0x0100800f` | the same | the same |
| DMARS | `0x87` | `0x8f` | `0x91` |
| Converter | SRC1 `0xec500020`, `0xec500240`; FIFO `0xec000400` | SRC5 `0xec5000a0`, `0xec500340`; `0xec001400` | SRC6 `0xec5000c0`, `0xec500380`; `0xec001800` |
| Audio-DMAC-pp | ch 2 `0xec740040`: `0xec304400` -> `0xec400000`, `0x2e000000` | ch 3 `0xec740050`: `0xec305400` -> `0xec400800`, `0x32020000` | ch 4 `0xec740060`: `0xec305800` -> `0xec400c00`, `0x33030000` |
| SSI0's input, start bit in `0xec540010` | 0, `0x1` | 2, `0x100` | 3, `0x1000` |
| Clock bit in `0xe6150998` | 30 | 26 | 25 |
| Interrupt (GIC id), address given to the kernel | 352, `0xec540000` | 353, `0xec540040` | 354, `0xec540060` |
| Extra read | none | `DMATCR` (`0xec708088`) at end of data, only to compute how long to wait before close; 0 from a store is harmless | as RG1 |

- **`wavedev_ho.dll`** ("Voice Output"): **no hardware at all**. It writes into a named shared memory
  `AudioBufferName Voice Output` (0x608 bytes) and waits on the named event `ISTEventName Voice Output`; both are
  made by `wavedevHF.dll`, which plays that memory. So speech needs the HF driver's DMA to run.
- **`wavedevHF.dll`** (hands-free; only skimmed): interrupt 355 (Audio-DMAC0 channel 3; asked for with
  `0xec103000`). Uses channels 3, 5, 6, 7, 8 with descriptors at `0xec70a140`, `0xec70a060`, `0xec70a080`,
  `0xec70a0a0`, `0xec70a0c0` and buffers `0x57c50000` (0x2000), `0x57c70000` (0xc00), `0x57c80000`, `0x57c90000`,
  `0x57ca0000`. **PC**: channel 5 sends `0x57c70000`/`0x57c70600`, count `0x180`, to `0xec400400` (SSI0's input 1;
  DMACHCR `0x3e401810`, DMARS `0x35`): the voice output, pages of 0x600 bytes, which is the size of `_ho`'s shared
  memory. Channel 3 brings `0xec004000` (SRC0's output) to `0x57c50000`, channel 6 `0xec005c00` (SRC7's output) to
  `0x57c80000`: recording. Unlike the three above **it does read status**: at stop it polls `SSISR` bit 24 after
  clearing `SSICR` bit 28, and `SSISR` bit 0 after clearing bit 0 (0xffff reads each, then only a log line), and
  it has a check that complains when `DMATCR` did not change within 1 ms or `DMACHCR` bit 31 is set. Formats,
  pacing and which interrupt serves which channel: **open**.
- `wavedev_usbaudio.dll` exists too; not read.

SSI0 is set to `0x80f31002` by every one of them and carries four inputs (BUSIF 0..3: CA1, HF's voice, RG1, RG2) as
one TDM stream (**read**); the mixing and the volume are outside the R-Car (**open**: inferred; the drivers' volume
calls 5 and 9 only write a log record).

## Recording

- CA1, RG1, RG2: **none**. Input calls answer 3 for the capabilities and 8 for open. **read**
- `wavedev_ho.dll`: none seen.
- **`wavedevHF.dll` has it** ("Voice Input"; four digital microphones in TDM slots, SSI7 and SSI8, SRC0/SRC7/SRC8
  as converters, Audio-DMAC channels writing into `0x57c50000` and `0x57c80000`, a shared memory
  `Global\WaveDataBuffer`). No detail read.

## Open

- DPTR's meaning and the moment of the interrupt are inferred from the driver, not from Renesas' manual. If the
  interrupts log "mismatched", DPTR is off by one.
- The low `f` of DMACHCRB, bit 22 of DMACHCR, and what SSICR `0x80f31002` means bit by bit (slave and TDM are a
  reading from memory).
- The CD mode's other program and its data layout.
- `wavedevHF.dll` and `wavedev_ho.dll` beyond the skim above; `wavedev_usbaudio.dll`.
- A register log that shows only the first of two writes in a row to one address misses `0x0100800f` in
  `0xec70801c` (and the second write to `0xec5a0048`): the values here are from the code.
