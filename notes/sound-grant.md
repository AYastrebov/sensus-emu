# How an app is given the car's music output

A Qt app plays through the unit's music output only after the unit's sound arbiter (`AMM.exe`) and the vehicle
processor have switched the entertainment source to it. This note follows that path through the unit's programs,
gives the two vehicle-processor messages it needs, and says what an app has to do. The stand-in for the vehicle
processor is `machine/ihu_subcmd.h` (case `0xff01`); the link below it is in `notes/subcpu-link.md`.

Marks: **read** = worked out from the code of the program named; **PC** = seen in the emulator; **open** = not
known, or inferred and not confirmed. Programs: QVIC = `QtVictoriaIF.dll` (the app's side), QtArb =
`QtArbiter.exe`, AMM = `AMM.exe`, TOM = `TOM.exe`. "RN" and "Resona" are the unit's message bus between programs
("parts"); a function id such as `0x09020001` has the receiving part in its top byte.

## Short answer

- `RequestAudioOutputEntertainment` **sends nothing**. It calls the listener at once with "is the entertainment
  output mine" as QVIC has it in memory. **read**
- That value becomes 1 only when QtArb sends the app message OUT 20 or OUT 48. QtArb does so when AMM tells it to
  start the Qt source (`0x92`). QtArb asks AMM for that by itself, when the app's view is activated and the
  manifest has `AudioOutputPriority = 0`. **read**
- AMM does not decide alone: it asks the **vehicle processor** (part 1, "OutputManager") with command `FF01`, and
  goes on only if the answer names the source it asked for. **read**
- The accepted answer only announces the change. The change itself runs when the vehicle processor then **tells**
  AMM "the source is now X" with function `0x09070001`. No program of the unit sends that. **read** (that the
  sender is the vehicle processor is **open**: inferred)
- With both messages from the stand-in, an app is given the sound and plays. **PC** (NES Player)

## What an app has to do

1. Have `AudioOutputPriority = 0` in its manifest (`AudioPriority = 0` in `app.conf`). Without it QtArb never asks.
2. Set a listener and call `RequestAudioOutputEntertainment` after its view is active. The answer comes at once in
   listener method 4 and is only the current state: "no" means that QtArb has not said OUT 20/48 yet.
3. **Ask again later** (for example at each attempt to open the wave device). OUT 20 sets the state without
   calling any listener; only OUT 48 calls listener method 6 with the new value.
4. When it has the output: `QVICIFMedia::GetWaveDeviceId(4)`, then `waveOutOpen`/`waveOutWrite` on that device
   (`notes/sound-chip.md` has what happens below).
5. `ReleaseAudioOutputEntertainment` likewise only reports (listener method 5); `ReportStoppedOutEntertainment`
   does send a message (QtArb's IN 16). When OUT 48 says 0, QVIC reports "stopped" itself.

All **read**. A request that failed once leaves QtArb waiting for good (below): a second opening of the app does
not ask again, only a fresh start of the unit does.

## The path

### In the app: QVIC

| Call or message | What happens | |
|---|---|---|
| `QVICIFResourceStat::RequestAudioOutputEntertainment` | calls listener method 4 with "the stored state is 1"; returns 1 if a listener is set. No message | **read** |
| `ReleaseAudioOutputEntertainment` | listener method 5 with "the stored state is 0". No message | **read** |
| `ReportStoppedOutEntertainment` | sends QtArb's IN 16 | **read** |
| OUT 20 (`0x14`, BOOL) arrives | stores the state, 1 or 0; **calls no listener** | **read** |
| OUT 48 (`0x30`, BOOL) arrives | stores the state; if it changed, listener method 6 with the new value; on 0 it also reports "stopped" | **read** |
| OUT 117 (`0x75`) arrives | as OUT 48, plus the kind of interruption | **read** |

### QtArb asks AMM (no app message involved)

1. When the app's view is activated, QtArb initialises the app's audio output. It goes on only with
   `AudioOutputPriority == 0` and for a view. The kind of start (plain, resume, restart) chooses the branch; only
   the plain one was followed. **read**
2. With its entertainment state 1 (idle) it stores the app as the output's owner and sends
   `RN_AudioModeManager_DirectSourceChange`: **RN function `0x09020001`, bytes position 1, source 0x92, uint 0, to
   part 9 (AMM)**. State becomes **2** (waiting). From state 2 it does not ask again. **read**

### AMM asks the vehicle processor

- AMM takes `0x09020001` only for a source in its table (0x92 is) and, in its steady state, sends **Resona
  `0x01000001`, four bytes (position, source, kind, flag), to part 1** and starts an 800 ms timer. Kind: 1 a plain
  change, 3 while a temporary source is on, 4 "the stored one" (the unit's start), 5 "none", 7. **read**
- Part 1 is `RN_OutputManager`, and its site is the vehicle processor, so the message leaves as sub-CPU command
  `FF01`. The same site has part 0, part 2 `RN_TinyAudioModeManager` (`FF02`) and part 0x28 `RN_TinyTerrRadio`
  (`FF28`). **read**
- The timer resends up to 3 times, 800 ms apart, then gives up and takes the old source back as current. **Nobody
  is told**: QtArb stays in state 2. **read**; **PC**: one request and three repeats when the answer named another
  source.

### The answer, and the message that starts the change

- Answer: Resona **`0x01010000`**: a uint count, then per record 3 bytes (the source's name) and 3 more bytes. AMM
  uses record 0 only, maps the name to a source, and needs it to be **the source it asked for**. If not, it does
  nothing and the timer goes on. If equal: it stores the source as current, stops the timer, sends itself
  `0x09180000` and `0x09100000(1, source, x)` (or `0x09120000` / `0x09130000`, by the kind) and the multicast
  `0x090c0000(1, source)`, which Radio, DTV and Android Auto log as `NotifyRequestSourceChange`. **read**; **PC**:
  with the right name `FF01` comes once, and the three programs log the notice for source 0x92.
- Those self-calls only post chart events for the screens (`AudioSourceStartChanging`, `AudioSourceOn`,
  `AudioSourceChanged`). No state changes, nothing is sent to TOM or to a source: AMM is steady again with nothing
  pending and no timer. **read**; **PC**: with the answer alone nothing more happens and the app is never given
  the output.
- The change runs from RN function **`0x09070001`** to part 9. Arguments: uint count, per record 3 name bytes + 2
  bytes, then kind and flag. Record 0's name must be a valid source and the kind 1..7; the records' two extra
  bytes are not used. No program of the unit sends it: the others have the id with no handler, QtArb has a sender
  that nothing calls. Its records are the vehicle processor's 3-byte source names. **read**; the sender **open**
  (inferred).
- Then, for kinds 1, 4, 5 and 7 (2 and 3 have branches of their own, 6 does nothing; not followed to the end):

  | Step | Timer | |
  |---|---|---|
  | the old source is told to end (FM: a message to Radio, part 7); skipped if it has nothing to end | 10 s, then on as if answered | **read** |
  | RN **`0x1b000000(position, source)` to part 0x1b** `RN_TinyOutputManager` = TOM, a program; it answers at once with result 0 and logs `RequestChangeInputSource`; no vehicle processor in it | 5 s | **read** |
  | the audio path is changed (TOM again, `RequestChangeAudioPath`) | 5 s | **read** |
  | the new source is started | 10 s | **read** |

  A `0x09070001` that comes while a change runs is kept and replayed at its end. **read**
- Start of the Qt source: if QtArb has reported "communication enabled" to AMM (RN `0x09000000` with byte 5), AMM
  sends **RN `0x3c000000(1, 0x92)` to part 0x3c (`RN_UI_QT`, QtArb)**; else AMM answers itself and QtArb hears
  nothing. **read**
- QtArb, in state 2: **OUT 20 with BOOL 1 to the app**, then RN `0x3c010000(1, 0x92)` multicast ("started");
  state 5. OUT 48 is used in the other branches, and with 0 when the source is taken away
  (`RequestEndAudioSource`). **read**

## `FF01`, its answer and the second message

Bytes as `machine/ihu_sub.h` passes them (`p[0..2]` command and flags).

Request, from the unit:

```
ff 01 44  09 01 24 00 00 SL SH  01 00 01 00  PP SS KK FF
```

| Bytes | Meaning |
|---|---|
| `09` | from part 9 (AMM) |
| `01` | to part 1 (OutputManager) |
| `24` | version |
| `SL SH` | sequence (`p[8]`, `p[9]`) |
| `01 00 01 00` | function `0x01000001` |
| `PP` | position (`p[14]`): 1 = entertainment |
| `SS` | source (`p[15]`) |
| `KK` | kind (`p[16]`): 1 change, 3 change under a temporary source, 4 the stored one, 5 none, 7 |
| `FF` | flag (`p[17]`) |

Answer that lets it through (`0x01010000`; the name must map to the source asked for):

```
ff 09 28  01 09 24 00 00 SL SH  01 01 00 00  01 00 00 00  N0 N1 N2  00 00 00
                                             count = 1    name      three more bytes (not used by AMM)
```

The unasked message that starts the change (`0x09070001`), sent after the answer:

```
ff 09 28  01 09 24 00 00 SL SH  09 07 01 00  01 00 00 00  N0 N1 N2 00 00  KK FF
          |  |           seq    function     count = 1    name     2 more  kind, flag of the request
          |  to part 9 (AMM)
          from part 1 (not checked by the unit)
```

The order matters only in that the answer stops AMM's 800 ms repeats. On the way in, the unit checks the version
byte `0x24`, the part and the function number, not the sequence bytes. **read**

Names by source (**read** from `AMM.exe`; bytes not given are not looked at, 0 is fine):

| Source | Name | | Source | Name | | Source | Name |
|---|---|---|---|---|---|---|---|
| 0x00 | `00` | | 0x21 | `12 11` | | 0x55 | `1b 11` |
| 0x01 | `01` | | 0x22 | `12 12` | | 0x5b | `1b 12` |
| 0x11 FM | `11 01` | | 0x24 | `12 21` | | 0x5d DiPO | `1b 13` |
| 0x13 | `11 11` | | 0x59 | `12 31` | | 0x56 | `1c 11` |
| 0x16 | `11 21` | | 0x53 | `14 11` | | 0x5c | `1c 12` |
| 0x17 | `11 31` | | 0x5a | `14 12` | | 0x81 | `1e 11` |
| 0x18 | `11 41` | | 0x54 | `15 11` | | 0x82 | `1e 12` |
| 0x1b | `11 61` | | 0x42 | `17` | | 0x91 | `20` |
| 0x19 | `11 71` | | 0x51 | `18` | | **0x92 Qt** | **`21`** |
| 0x1c, 0x1d, 0x71, 0xa1..0xbd | `11 f2..f6 nn` (not tabled) | | 0x57 | `1a` | | 0xc1 | `22` |
| | | | | | | 0x86 Android Auto | `23` |

Only FM, Qt, DiPO and Android Auto were matched to a source id by name.

## What the stand-in does today (`machine/ihu_subcmd.h`)

- `FF01` with function `0x01000001`: answers `0x01010000` with the name of the source asked for (`p[15]`). A
  source the table above does not have is answered as FM (`11 01`).
- Then, if the kind is 1..7 and **not 4**, it sends the unasked `0x09070001` with the same name and the request's
  kind and flag. Kind 4 is the unit's start: it is left alone, and the start works without. The environment
  variable `IHU_NOSRC` turns the second message off.
- `FF02` ("where to start the sound") is answered with function `0x02010000` and source 0x11 (FM).
- **PC**: an app with `AudioPriority = 0` that asks again after its start is given the output and its sound is
  heard (NES Player). When the app's view goes, AMM asks for the old source; the same rule answers it.
- Not done: a refusal, mute, volume, anything of the amplifier. AMM's other calls to part 1 (`0x01020003`,
  answers `0x01030001`, `0x01040000`, `0x01050000`) are not read and not answered.

## After the grant

- `GetWaveDeviceId(4)`: type 4 is asked of the sound handler in `NEventWatcher.exe`, which finds the device **by
  its name**, `Compress Audio Output` (`wavedevCA1.dll`). The number is the wave API's index of that device, not a
  constant in the code. **read**; the number itself is **open**.
- Nothing more asks the vehicle processor on the app's way: `waveOutOpen` and `waveOutWrite` go to the driver,
  which reads no status of the amplifier side. **read**

## Open

- The name of `0x09070001`, whether a real vehicle processor sends it from part 1 or part 2, whether it ever sends
  another source than the one asked for (a refusal), and its timing against mute.
- The three bytes after the name in an answer's record, and whether a real vehicle processor sends more than one
  record.
- The kind and flag in an app's `FF01` (expected 1 and 0; the bytes were not captured).
- The start kind for a resumed or restarted app, and QtArb's branches other than state 2.
- Whether Radio answers "end" in the emulator: if not, 10 s pass before TOM is asked.
- Whether the unit's start (kind 4) would run cleanly with `0x09070001` too; a real unit presumably gets it.
- The wave device number of `Compress Audio Output`.
