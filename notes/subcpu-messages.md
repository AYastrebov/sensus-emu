# Vehicle-processor messages: layout, routing, the first commands, clock, speed and gear

What travels in the frames of the head unit's serial link to its vehicle processor ("sub-CPU"): the message
layout, how `NEventWatcher.exe` routes a message to the unit's programs, what the unit sends first, and the
messages for the clock, the speed and the gear. The link below is in `subcpu-link.md`; the stand-in's answers
are in `machine/ihu_subcmd.h`, its unasked messages in `machine/ihu_sub.h`.

Marks: **read** = from the unit's code (`NEventWatcher.exe` unless a program is named), **PC** = seen in the
emulator, **inferred** = fits what was read but no code says it, **open**.

## 1. Who reads the link

`NEventWatcher.exe` creates one handler (`NSubCpuHandlerSPA`) with six threads `NSubCpuComThread_nn` (**read**):

| nn | Device | Device no | Bit | Note |
|---|---|---|---|---|
| 00 | `SUB2:` | 1 | 0x1 (also 0x80) | the vehicle processor |
| 01 | `LVS1:` | 3 | 0x10 | display diagnosis; on read `d7 81 68` is put in front, on write 3 bytes are stripped |
| 02 | `BAR1:` | 4 | 0x20 | does not open in the emulator (**PC**) |
| 03, 04, 05 | `IPC1:` port 5, 1, 2 | 7, 8, 9 | 0x100, 0x200, 0x400 | a shared-memory link, not the serial port |

The unit's log prints every message as `NSUB(nn)S` (sent) or `NSUB(nn)R` (received) with `L:` = length of the
whole payload, `C:` = bytes 0 and 1 (as in `C:D801`), and the data from byte 3. `nn` is the thread index.

## 2. Message layout

Both directions: `b0 b1 b2 data…`. No length, counter or checksum at this level (**read**).

| Byte | Meaning |
|---|---|
| `b0`, `b1` | group and id; the 16-bit command is `b0<<8 \| b1` |
| `b2` | route and flags, below |
| from 3 | data; "data byte 0" or `[0]` in these notes is payload byte 3 |

**`b2` when the unit sends**: `0x40 | N<<2 | f`, N from the device (1 `SUB2:`, 3 `LVS1:`, 7 `BAR1:` and
`IPC1:`), f = 0 whole message, 2 a piece, 3 the last piece. So the unit sends **`0x44`** on this link. That
bits 7-5 are the sender (2 = main processor) and bits 4-2 the receiver is **inferred**.

**`b2` when the unit receives** from `SUB2:` (**read**):

- Fewer than 3 bytes: logged and dropped.
- `b2 & 2`: a piece of a long message (below).
- Else `b2 >> 5` picks the device number: 1 → device 1, 7 → device 4, anything else → 0. Bits 4-2 are not
  looked at. What clients do with device 0 is **open**.
- The stand-in sends **`0x28`** (the inferred mirror of 0x44); the unit takes it (**PC**). 0x20 to 0x3c without
  bit 1 pass the same check.

**Then**, for a received message (**read**):

1. Five commands are renamed: 1284→1204, 128a→120a, 128c→120c, 128d→120d, 128e→120e.
2. The command is looked up in a receive table (in `NSystemInfoLib.dll`): group, id → a 32-bit mask of
   programs. Each program whose bit is set gets an event with the device, the command, the data length
   (payload length − 3) and the data.
3. **A command that is not in the table is logged and dropped. No NAK, no answer.**
4. A fixed list of commands also goes to callbacks inside `NEventWatcher` (1200-1204, 1207-1212, 1280-1282,
   1301, 5903…, 7e00, 7fxx, 858e, 9b84 among them).
5. Four commands the handler answers itself:

| Received | The unit then |
|---|---|
| `b4 81` | sends `b4 01` + `00 00 00 00` + its tick count, 4 bytes big-endian |
| `71 88` | sends `71 08`, no data |
| `71 c2` | sends `71 42 d0 00` (so never answer `71 42` with `71 c2`) |
| `71 c4` | **switches off all sending on thread 00**: never send it |

**No request/reply pairing in the handler**: a send is one write, with no wait, retry, sequence number or
"busy". Waiting and time-outs, where they exist, are in the program that asked (`subcpu-repeats.md`). By the
tables a reply is usually the request's id with bit 7 set, same group (8504→8585, 53xx→538x, da03→da83,
7108↔7188, b401↔b481, 960f→968f, 9118→9198, a406→a486, b503→b583, 960d→968d, 9614→9694). Exceptions:
`8502`→`968a`, `5302`→`5384`, `d301`→`d382`, and the groups 0x12, 0x59, 0xff (**inferred** from the tables,
except where a handler was read).

**Long messages** (**read**): data over 0x400 bytes go as pieces
`b0 b1 b2|2 seq_hi seq_lo total_hi total_lo data…` (seq from 1; the last piece has `b2|3` and seq = total).

**Where the unit's sends go** (**read**): every command to `SUB2:`, except d201, d202, d801 (IPC port 2) and
d701 (`LVS1:`).

### The receive table

506 rows. Bit numbers of the mask: 0 HMIManager, 2 AMM, 4 DIMManager, 7 QtArbiter, 10 Diag, 11 VehicleFunction,
12 Navi, 19 UGW, 25 CamEvRecv, 28 DiPO, 31 AndroidAuto; the mask has 32 bits and cannot route to anything else.
The rows met so far (**read**; "nobody" = known, mask 0):

| Group | id → programs |
|---|---|
| 12 | 04, 0a, 0c, 0d, 0e → Navi · 90 → QtArbiter |
| 53 | 80, 81, 82 → nobody · 83 → HMIManager, Navi, CamEvRecv, AndroidAuto · 84 → HMIManager, CamEvRecv · 85 → HMIManager, Diag, CamEvRecv · 86 → HMIManager, QtArbiter · 87-89, 8c, 8d, 8f, 90 → HMIManager · 8a → HMIManager, VehicleFunction, CamEvRecv |
| 54 | 80, 81, 83, 90, 92, 93, 94 → HMIManager · 95 → HMIManager, VehicleFunction |
| 59 | 03, 07, 0b → Navi |
| 81 | 83, 85, 86, 8c, 8e, 8f, 91 → HMIManager |
| 85 | 84 → HMIManager, CamEvRecv · **85 → mask `0x0391dc95`: 14 programs, HMIManager, AMM, DIMManager, QtArbiter, Diag, VehicleFunction, Navi, CamEvRecv among them** · 86, 8b, 8d → HMIManager |
| 91, 9d, b5 | 9198, 9d83, 9d84, b583 → HMIManager |
| 96 | 8a → HMIManager · 8f, 94 → HMIManager and one more · 89 → Navi |
| a4 | 86 → HMIManager, VehicleFunction |
| a9 | 81 → HMIManager, VehicleFunction |
| ad | 96 → QtArbiter, VehicleFunction, Navi, DiPO, AndroidAuto · 97 → QtArbiter, VehicleFunction |
| ae | 86-89 → VehicleFunction, QtArbiter |
| b2 | 81 → HMIManager, Navi |
| b3 | 8e → QtArbiter, Navi · 81, 83, 84, 87, 88, 8a, 8b, 8d → Navi |
| b4, d7, d8 | b481 → nobody (the handler answers) · d781, d881, d882 → UGW |
| da | 81 → nobody · 83 → HMIManager |
| ff | 09 → AMM · 3b → HMIManager |

No rows: groups 0x13, 0x71 (`1301` reaches only the in-process callback), `B8xx`, `D283`, `9D91`, `8587`.
All that QtArbiter (and so an app) can hear: `1290`, `5386`, `8382`, `8585`, `A288`, `A395`-`A397`, `A899`,
`A89A`, `AD96`, `AD97`, `AE86`-`AE89`, `B38E`, and the Resona ones `FF3C`, `FF83`, `FF86`-`FF88`.
A second lookup that the code can switch to was not read; "not routed" rests on the main table.

## 3. What the unit sends first

Nothing in `NEventWatcher` blocks on a message from the vehicle processor at the start (**read**).

| Sent | Sender (**read**) | Reply |
|---|---|---|
| `85 07 44` | `NEventWatcher`, just before it reports itself started | none awaited; 8587 is not in the table |
| `71 42 44 01 00` | the handler at thread start | none awaited |
| `59 82 44 03` | `NEventWatcher`'s traffic-message handler | none awaited |
| `13 00 44` + 0x17 bytes | `NEventWatcher`'s sound area, a settings block (class **open**) | `13 01`, taken by a callback; layout **open** |
| `81 04 44` | `NEventWatcher`'s watchdog, every 5000 ms | none |
| `da 03 44` | `HMIManager.exe`, voice | `da 83` + 1 byte = ANC tuning; values **open** |
| `85 04 44` | `HMIManager.exe` | `85 85`, the car's modes (`subcpu-car-state.md`) |
| `96 0f`, `b5 03`, `91 18`, `a4 06` | `HMIManager.exe`, at its start | `subcpu-start.md` |
| `53 xx`, `54 03` | `HMIManager.exe`'s car-status and camera services | 5383…5390, 5480…; `subcpu-repeats.md` has 5302, 5303, 5305; HMIManager has a handler for 5382 (≥ 3 bytes, camera) though the table routes it to nobody; others **open** |
| `9c 01 44 00`, later `9c 01 44 01` | `LVS.dll`, which opens `SUB2:` itself, around the display link's start | none read; "display power off/on" is **inferred** |

Other commands named in `HMIManager.exe` (**read**): `81 85` shutdown order (`subcpu-car-state.md`: do not send
it by accident), 8183, 818e/818f, 8191 (ECU reset backup), 8682 (data reset), 850b (language state), 850c (system
status, 0x80 bytes), 9d09 (shutdown state request).

A timer class in `NEventWatcher` would send `71 07` + a counter (4 bytes big-endian) + `00 00 00 00` every
1000 ms; whether anything starts it is **open**.

**Touch does not come over this link.** It comes from the display over a second serial port, owned by
`LVS.dll` (`lvs-link.md`). A touch class for the sub-CPU exists in `NEventWatcher` but is never created
(**read**).

## 4. Date and time: `A288`

`VehicleFunction.exe` sets the unit's local time from it (**read**, one reading).

| Data byte | Content |
|---|---|
| 0 | year − 2000 |
| 1 … 5 | month, day, hour, minute, second |
| 6 | must be 1 |

`A28B` is a "global time" message; not read further (`ihu32-messages.md` has another author's layout).

**PC**: the stand-in (`machine/ihu_sub.h`) sends it once, 60 s after the start (`IHU_TIME`; 0 = never), with
the PC's local time. The unit logs a line with `S-Time` and `TimeManager::TimeSetEvent`, and the top bar's
"--:--" becomes the time. Repeats 30 and 60 s later made the unit miss a swipe near them, so it is sent once.
The unit never asks for it; when a real vehicle processor sends it is **open**.

## 5. Speed and gear: `A985`, `B389`, `5481`

Layouts **read** (one reading); **PC** where marked.

| Message | Data | Who takes it |
|---|---|---|
| `A985` | u16 big-endian, 1/256 m/s (the code multiplies by 391/100000; km/h = raw × 0.014076); above 125 m/s dropped | `VehicleFunction.exe`; also HMIManager's camera service and `CamEvRecv.exe`. No text in the log, and `NEventWatcher` leaves it out of its `NSUB(..)R` lines |
| `B389` | u16 big-endian in 0.1 km/h (1..0xffe; 0xfff = not valid, the start value), then a unit byte: 1 = mph, else km/h | `HMIManager.exe` and Navi. Left out of the log too |
| `5481` | `[0]`: 8 → "Shift" 0 (park, **inferred**), else 0xff; `[1]`: 1 → "Transmission" 1 | `HMIManager.exe`; logs a line with `HMI_CMD_ID_NTF_OP_RESTRICTION_SP` (**PC**) |

**The driving restriction** is made in `HMIManager.exe` from `B389` and `5481`, not from `A985` (**read**). A
setting of the unit picks the rule (`SpeedBlockLimitItem2`):

- 1: level 2 when the speed value is at least `SpeedBlockLimitItem1` × 10.
- 2: level 2 when Transmission is 1 and Shift is not 0.

On a change of level HMIManager logs `SetOperationRestrictionStatus Lv[..] .. Spd[..]` and sends the programs
an operation-restriction event (mode, state, level); QtArbiter passes it on to apps.

**PC**, the unit image that was tried: Item2 = 1, Item1 = 7, so the rule is the speed alone. Going up, `Lv[2]`
(mode 1, state 1, level 2) comes at `Spd[70]`; at 5 km/h nothing; coming down, `Lv[0]` (mode 0, state 1,
level 0) came at `Spd[26]`. Android Auto's program logs that it got the event.

**The scale of `B389` is inferred**: 0.1 km/h, so the limit is 7 km/h. For it: the code compares `Item1 × 10`
with the value, the field is 12 bits (409.4 km/h fits), and 7 km/h is a plausible limit. The log cannot tell
0.1 km/h from 1 km/h. **Open**: whether going down has a limit of its own (the speed arrives in steps); what the
stock screens do with level 2; whether VehicleFunction used `A985` (it logs nothing readable).

**The stand-in** (`machine/ihu_sub.h`; the speed comes from `tool/src/drive.rs` through a file, `IHU_SPEED`, one
number in 1/256 m/s): from 45 s after the start it reads the speed four times a second. It sends `5481`
(`08 01` standing, `00 01` moving), `A985` and `B389` (unit byte 0) once at the start for a standing car
(HMIManager's camera service waits for a speed, `subcpu-repeats.md`), then nothing until the car first moves;
from then on at every change and once a second without one.

## Open

1. `13 00` / `13 01` layout and sender; senders and layouts of most `53 xx` and of `54 03`; `da 83` values.
2. Bits 4-2 of `b2` on receive; what clients do with device number 0.
3. Whether the `71 07` timer runs; what `85 07`, `71 42 01 00`, `59 82 03`, `9c 01` mean to the vehicle
   processor.
4. When a real vehicle processor sends `A288`, and how often the speed messages.

## The car configuration and the head-up display's settings (2026-12-30)

- `0281`, to the unit: the car configuration in frames (`frame, frames, records, 8-byte records`); the unit takes
  it once per start. The stand-in sends it at the start when `car_config` is set. Layout, what the unit does with
  it and what it does not: `car-config.md`.
- `B600`, `B601`, `B602`, `B603`, from the unit: the head-up display's settings (on/off and what it shows). Sent
  at the start and at a change in the menu, only when the car configuration has a head-up display (**PC**). The
  stand-in does not answer them; their bytes are **open**. An app must never send them: they change the car's
  settings or start a calibration.

## Car values, trip counters and the shutdown (2026-12-30)

| Command | Direction | Data | Note |
|---|---|---|---|
| `AD94` | to the unit | odometer, 3 bytes low first | `car-values.md` |
| `9704` / `9784` | unit asks / answer | odometer as six digits in 3 bytes | |
| `AE99`, `AE9A` | to the unit | low fuel: indication, warning (0 or 1) | no fuel level exists |
| `1290` | to the unit | average speed, u16 big-endian, unit byte | |
| `B38E` | to the unit | distance to empty, u16 big-endian, 0 km else miles; `FFFF` none | |
| `AF80`, `AF81`, `AF84` | to the unit | rolling counters: fuel raw, fuel filtered, metres | the trip computer |
| `AF87 01` | to the unit | a new trip | |
| `A28B` | to the unit | the car's clock, u32 big-endian, 0.1 s | the trip's time |
| `8185 rr` | to the unit | shutdown order, `rr` the reason | `shutdown.md` |
| `8514`, `8103 02`, `8106` | unit sends | shutdown begun; save request; last word | `8103` wants the answer `8183` |
