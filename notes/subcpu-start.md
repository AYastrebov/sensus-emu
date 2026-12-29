# What the vehicle processor must say for the unit's start to complete

The head unit's programs wait at the start for a chain of answers from the vehicle processor ("sub-CPU") before
they report ready; without them the sound arbiter (`AMM.exe`) never does. This note has the chain, the layout
of each message in it, and the answers of the stand-in, which are in `machine/ihu_subcmd.h`. Framing is in
`subcpu-link.md`, the message layout and routing in `subcpu-messages.md`; payloads here are `command b2 data`,
with `b2` = `44` from the unit and `28` from the stand-in, and `[n]` counts data bytes.

Marks: **read** = from the code of the program named, **PC** = seen in the emulator, **guess**, **open**.

## 1. The chain

```
8585 (modes)  →  unit: 85 02  →  968A (system parameters)  ┐
unit: b5 03   →  B583 (profile id 1..0x0d)                 ┴→  HMIManager tells every program "settings ready"
   →  Player and Radio tell AMM "communication enabled"
   →  unit: ff 02  →  FF09 (start info)  →  AMM reports ready
```

- `HMIManager.exe` sends `85 02 [01]` from its handler of `8585`, if it has not asked yet. The answer is `968A`.
  (**read**)
- Its `968A` handler marks "system set" done and would send `AppSettingLibStatus` to every registered program.
  It sends to a program only when three things hold: the program has reported its own start, `968A` came, and
  **the user profile is set**. (**read**)
- The profile: `B583` `[0]` is the profile id. HMIManager passes it to `VehicleFunction.exe` only when it is not
  0, and VehicleFunction takes only **1..0x0d**; it then sends the "user profile set" event that HMIManager
  waits for. The order of `B583` and VehicleFunction's own start does not matter. (**read**) **PC**: with id 0
  `968A` was taken, but no program got its status and AMM never sent `ff 02`; with `0d` the chain runs through.
- Player sends AMM "communication enabled" the first time it gets `AppSettingLibStatus`, whatever the value.
  (**read**) Radio sends it (log token `SendEnableCommunication`) from a callback for a "backup finished" event
  of type 3; where that event comes from is **open** (**guess**: its profile data being loaded). No answer of
  the vehicle processor was found on Radio's path.
- AMM waits for five "communication enabled" reports, sent program to program as Resona function `0x09000000`
  with one byte: 1 Player, 2 Radio, 3 DTV, 4, 5 QtArbiter. Three of them count as given from the start, so it
  waits for **Player and Radio**. Then it checks playability (all reports in, or 6000 ms) and sends its
  "start info" request. (**read**)
- The request is Resona function `0x02000000`, which travels as command `FF02`; AMM repeats it every 3000 ms
  until the answer, function `0x02010000`, comes as `FF09`. A late answer is fine. On it AMM reports ready to
  HMIManager and tells the others (function `0x090d0000`). (**read**)
- **PC**: with the answers of section 4 the unit's start completes (HMIManager's check that all programs are up
  turns true) and the home screen shows.

Log tokens that show the steps, in order: `SystemSetNotification`, `NotifyProfileID`,
`OnIPI_HMINotifyUserProfileSetFinEvent`, `AppSettingLibStatus Send`, `SendEnableCommunication`. AMM logs
nothing of this.

## 2. The messages

### Requests of `HMIManager.exe` and their time-outs (**read**)

| Unit sends | Answer | Timer | Without an answer |
|---|---|---|---|
| `85 04` (no data) | `8585` | none | 3 tries only if the send itself fails |
| `85 02 [01]` | `968A` | 1000 ms | 3 resends, then `OnTimer Send NG` and a system error |
| `96 0f` (HU status), once at its start | `968F` | 500 or 1000 ms | 3 resends (4 sends in all, **PC**) |
| `b5 03` (profile id), once at its start | `B583` | 500 or 1000 ms | 3 resends; the time-out is fatal |
| `91 18` (volume compensation), `a4 06` (driver position), once at its start | `9198`, `A486` | 500 or 1000 ms | 3 resends |
| `96 14`, after `968A` | `9694` | a timer, length not read | |
| `96 0d` (system set) | `968D` | 4000 ms | fatal; `[0]` = 0 in the answer makes it send again |
| `9d 03` (infotainment mode → on), `9d 04` (→ partial) | `9D83`, `9D84` | 10 s | |
| `9d 05 [v]` | none read | | sent on entering a display state: 0, 2 or 1 |

Other answers that stop a timer in the same handler: `9581`, `9582`, `9585`, `AA81`; their requests were not
read.

### `8585`, the car's modes ("Interaction")

At least 4 data bytes, 8 are read: `[0]` On/Off, `[1]` ignition, `[2]` back light, `[3]` infotainment mode,
`[4]` usage mode, `[5]` car mode, `[6]` EEL, `[7]` EPL. Values and who reads them: `subcpu-car-state.md`.
Unsolicited on a change, and the answer to `85 04`.

### `968F`, HU status; `969F`, HU status changed

| Data byte | Content (**read**) |
|---|---|
| 0 | On/Off |
| 1 | ignition |
| 2 | start |
| 3 | infotainment mode: 0 off, 1 on, 3 partial; 5 takes a reset path |
| 4 | usage mode |
| 5 … 9 | **open** |

`968F` needs at least 10 data bytes; HMIManager stores `[0..3]`, resumes the last application and releases a
wait of its own. `969F` has the same first five bytes and comes unasked on a change.

### `968A`, system parameters

Exactly 0x24 = 36 data bytes are read. The handler rejects no value (**read**).

| Data bytes | Content (**read**) |
|---|---|
| 0 | hardware id (5 is stored as 3) |
| 4-7, 0x0a, 0x1e, 0x1f-0x23; u16 at 0x1a and at 0x1c, each × 10 | radio region, band limits, steps |
| 0x13 | resource group member |
| 0x14, 0x15, 0x16, 0x17 | RDS: PTY alarm, TI, PTY news, local interruption |
| 0x19 | bits 0-4: DAB PTY switches |
| 7, 8, 9, 0x0c, 0x0e, 0x0f, 0x11, 0x12 | to the settings object; meanings **open** |

After it HMIManager loads default parameters if no backup was loaded, and sends `96 14`. The real content is
**open**; wrong radio limits should matter only to Radio.

### `B583`, `9198`, `A486`, `9694`, `968D`, `9D83`, `9D84`

- `B583` `[0]`: profile id, 1..0x0d (section 1). 0x0d is handled apart in VehicleFunction (no profile data is
  pushed on); that it is the guest profile is a **guess**.
- `9D83`, `9D84` `[0]`: 0 = ok.
- `9198`, `A486`, `9694`: content **open**; they stop the resends. `968D` `[0]`: not 0.

### `FF02` and `FF09`: Resona calls over the link

Commands of group `FF` carry remote calls between "parts" (`FF00 | destination part`; part 2 is on the vehicle
processor, part 9 is AMM). On receipt the unit wants the group `FF`, at least 11 data bytes and the version
byte 0x24. (**read**, `RNCommLib.dll`)

| Data bytes | Content |
|---|---|
| 0 | source part |
| 1 | destination part |
| 2 | version, `24` |
| 3, 4 | a parameter, 0 |
| 5, 6 | sequence |
| 7-10 | function id as `id>>24`, `id>>16`, `id & ff`, `id>>8` |
| from 11 | the arguments |

- Request (unit): `ff 02 44  09 02 24 00 00 SL SH 02 00 00 00`.
- Answer: `ff 09 28  02 09 24 00 00 SL SH 02 01 00 00  a b c d`. Not checked on this path, as far as read: the
  source part and the sequence (the stand-in copies the sequence).
- The four arguments, as AMM's checks accept them (**read**; names **open**):

| Argument | Accepted |
|---|---|
| a | 0, 1 |
| b | 0, 0x1c, 0x1d, 0x71, 0xa1..0xbd (0 = nothing special) |
| c | 0..4 |
| d | an audio source id, the source to start: 0x11, 0x13, 0x16-0x19, 0x1b, 0x21, 0x22, 0x24, 0x42, 0x51, 0x53-0x57, 0x59-0x5d, 0x81, 0x82, 0x86, 0x91, 0x92, 0xc1 |

## 3. Notes on the surroundings

- HMIManager starts in infotainment mode off (it sends `9d 05 [00]`) and takes the centre display as on when
  `968F`/`8585` say mode 1. "Application settings ready" for its task manager needs both `968A` and the
  profile event; the display-on timer needs that flag. (**read**)
- `96 09` is Navi's, not part of this chain (`subcpu-repeats.md`).
- The unit's time and date come by `A288` (`subcpu-messages.md`); nothing in the start waits for them.

## 4. What the stand-in answers (`machine/ihu_subcmd.h`)

| On | It sends | Values |
|---|---|---|
| `96 0f` | `968F` + `01 01 01 01 04 00 00 00 00 00`; after the first one also `8585` unasked | `[3]` = 1 **read**; `[4]` = 4 (`subcpu-car-state.md`); the rest **guess** |
| `85 04` | `8585` + `01 01 01 01 04 00 00 00` | as above; `ihu car mode N` changes `[4]` in a running unit |
| `85 02` | `968A` + `02` and 35 × `00` | hardware id 2 is what the emulated unit logs as its stored one; zeros because the real content is open |
| `96 14` | `9694 00` | content open |
| `b5 03` | `B583 0d` | range **read**, the choice of 0x0d a **guess** |
| `91 18`, `a4 06` | `9198 00`, `A486 00` | content open |
| `9d 03`, `9d 04` | `9D83 00`, `9D84 00` | 0 = ok, **read** |
| `ff 02` | `FF09` + `02 09 24 00 00 SL SH 02 01 00 00 00 00 00 11` | a, b, c = 0 are valid, **read**; d = 0x11 is a valid source id, which source is **open** |
| `ff 01` | `FF09` with the source that now plays | `sound-grant.md` |

Also answered: `96 09`, `53 02`, `53 03`, `53 05`, `d3 01` (`subcpu-repeats.md`). Everything else the unit
sends, about 180 commands in the first 80 s, gets no answer.

## Open

- What makes Radio send its "communication enabled". The chain runs through in the emulator, so it comes; the cause was not read.
- The real content of `968A`, `9694`, `9198`, `A486`; `968F` bytes 5 to 9.
- The names of the start-info arguments and of the audio source ids.
- What a real vehicle processor puts in `b2`.
