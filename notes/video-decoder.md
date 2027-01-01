# The unit's video decoder in the emulator

The unit (IHU 3.2) decodes H.264 in the R-Car H2's own decoder. An app reaches it through Renesas' OpenMAX
component (`libomxr_core.dll` and the `libomxr_mc_*` libraries). In the emulator that path gives pictures through
three stand-ins of ours: a library in the unit, a small model in the machine, and a decoder on the PC.

Marks: **read** = worked out from the unit's libraries and drivers (one reading); **PC** = seen in the emulator;
**open**. Tried with one app, Android Auto+ 3.8.31, and two phones.

## 1. Why the stock path fails here

1. **The decoder's drivers are never loaded.** Four drivers of the video path stand in the registry outside the
   built-in list: the decoder's (`uvcs_cmn.dll`, device `VCP`), the memory manager's (`MmngrDrv.dll`, `MEM`), the
   scaler manager's (`VspmDrv.dll`, `VSM`) and the converter manager's (`FdpmDrv.dll`, `FDM`). Only `MON.dll` loads
   them, from its camera thread, and that thread first waits for the driver's PowerUp. The emulator starts the unit
   without a snapshot, so no driver gets a PowerUp (**read**, **PC**; the same gap as in `lvs-link.md`). An app then
   fails at its first buffer: the memory manager's device cannot be opened (**PC**).
2. **Behind the drivers there was no decoder.** Loaded by hand (`test/drivers`), the memory, scaler and converter
   managers load and open at once. The decoder's driver gives up: it reads the first register of each decoder part
   (`fe900000`, `fe900200`, `fe910000`, `fe910200`) and wants `0x55f4` in the low 16 bits (**read**, **PC**).
3. **With that identity answered** all four load. The component then fails at the first data with `8000100b`. Its own
   log calls that a corrupt stream, but it says so for any failure of the decoder library's memory-size call, and
   the cause here is the hardware version, which the driver reads from register `+4` of the part: 0 is refused
   (**read**; **PC** with a made-up version, `IHU_VCPVER`: the error is gone). The real value is **open**.
4. **After that** the library reads the stream's header in software and hands the first picture to the chip:
   register writes to the first part and a start bit. Everything from the slice data on is the chip's, in two
   stages, each started by a register write and finished by an interrupt (**read**, **PC**).

## 2. The stand-ins

| Part | What it does |
|---|---|
| `standin/uvcs_dec/` | our own `uvcs_dec.dll`, the decoder library the component calls. It decodes nothing: it reads the picture size from the sequence header, and for each access unit uses the component's ordinary "work for the hardware" event to have the unit's driver write a request into the decoder's registers |
| `machine/ihu_vcp.h` | the identity of the four parts, and the first part's registers as far as that request needs them: it sends the stream to the tool, writes the picture (two planes, NV12) into the frame memory, sets "done" and raises the decoder's interrupt (line 258) |
| `tool/src/vdec.rs` | decodes on the PC with OpenH264 (feature `video` of `./ihu`, on by default). The machine finds it at the port in `IHU_VDEC`; its log is `OUT/vdec.txt` |
| `machine/ihu_fdp.h` | the picture converter behind the decoder (FDP1, three of them, lines 262 to 264). The component sends every decoded picture through one; the model copies two planes from one row length to another. Register names as in Linux's `rcar_fdp1.c` |

Nothing on the unit's disk is changed. The library takes the unit's place because the program that uses the
decoder loads `uvcs_dec.dll` from its own folder before it loads `libomxr_core.dll`; the component's import then
finds the one already loaded (**PC**). The four drivers must be loaded before that: `ActivateDeviceEx` for the keys
`Drivers\UVCSCMN`, `Drivers\MMNGR`, `Drivers\VSPM`, `Drivers\FDPM`, in that order, as `test/drivers` does.

So an app shows a picture here when its build does those two things before it opens the decoder. A stock app does
neither, and the unit's own programs (CarPlay's decoder runs in `NEventWatcher.exe`) get nothing of this.

## 3. What the component expects of the library (**read**; as far as the stand-in uses it)

The H.264 component imports eight functions: `uvcs_dec_get_memory_size` and its `_dbg` twin,
`uvcs_dec_get_fixed_memory_size`, `uvcs_dec_create_context`, `uvcs_dec_destroy_context`, `uvcs_dec_set_config`,
`uvcs_dec_register_dump_callback` and `uvcs_dec_send_command`. (The MPEG-4 component wants
`uvcs_dec_get_syntax_param` too; ours lacks it, so that component does not load.) The library answers through one callback, called from inside `send_command`.

| Command | Number | | Event | Number |
|---|---|---|---|---|
| start | 0 | | stream free | 0 |
| stop | 1 | | header done | 1 |
| input | 2 | | picture out | 2 |
| resume | 3 | | stop done | 3 |
| release picture | 4 | | size changed | 4 |
| flush | 7 | | flush done | 5 |
| header: decode | 8 | | end of sequence | 6 |
| header: skip the picture | 9 | | work for the hardware | 7 |
| hardware work done | 12 | | | |

- The order for one access unit: input; "header done" from the library; "header: decode" from the component; "work
  for the hardware" with a request block; the component passes the block to the driver and, at the interrupt, the
  result back with "hardware work done"; then "picture out" and "stream free".
- The component gives the library its work memory and the frame memory (virtual and hardware address of each) with
  `set_config`, sized by what `get_memory_size` answered.
- A request block is 0x210 bytes. The driver writes ten of its words to the first part's registers (`+0x60`, `+0x64`,
  `+0x68`, `+0x84`, `+0x88`, `+0x8c`, `+0x10`, `+0x1c`, `+0x0c` and last `+0x08`, the start) and after the interrupt
  returns four registers (`+0xc4`, `+0xd0`, `+0xd8`, `+0xb0`). It reads the status at `+0x14` (bit 0: done) and
  writes its complement back. The stand-in puts a mark in the word for `+0x0c`, so the model acts only on its own
  requests.
- The memory manager's "hardware" addresses are the processor's own here (**PC**, found by a mark the library writes
  and the machine looks for once).

## 4. What was seen (**PC**)

- A Pixel 10 (Android 17, Android Auto 18.2) through `--phone` (`docs/guide.md`, "A phone for Android Auto+"): the phone's screen on the unit's at
  720x1280, 30 pictures a second; the first new picture about 20 ms after a tap; 1 to 2 ms a picture in the PC's
  decoder, during which the unit stands still.
- A locked phone stays at Android Auto's "check your phone" screen.
- With the app's map for the driver display on, the app crashed at the start of two sessions of three; with
  `driver_display_map = 0` in none of five. **Open** why.
- The frames of the relay go to the unit no faster than one full frame a millisecond. At a cable's pace the unit
  refused runs of 15 to 35 frames of each burst, although its network card had stored them all, in order, with good
  checksums and room to spare; each run cost the picture seconds. Where behind the card they are lost is **open**.

To look closer: `IHU_VDECDUMP=1` (the stream as `OUT/vdec.h264`, and a line for each picture in `vdec.txt`),
`IHU_ETHSEQ=1` (each TCP frame the card stores, in `io.txt`), `IHU_GATELOG=1` (each frame of the relay, in
`vcm.txt`), `IHU_VCPLOG=N` (the first N accesses to the decoder's and converters' registers, in `io.txt`).

## 5. Not done, not tried

More than one decoder at a time; a change of size within a stream; pictures that need reordering (the library gives
them out in the order decoded); the end of a stream; other formats than two planes in the converter; scaling; the
second decoder block; sound and the microphone with a phone. The relay needs `passt`, so a phone is Linux only; the
decoder parts were never built on macOS or Windows.
