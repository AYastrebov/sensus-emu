# The commands the unit sends more than once to the vehicle processor

In a 150 s run of the emulated head unit, 17 commands to the vehicle processor ("sub-CPU") appeared several
times. This note says for each who sends it, whether it waits for an answer, and what the answer must look
like. The stand-in's answers are in `machine/ihu_subcmd.h`. Framing: `subcpu-link.md`; message layout and the
receive table: `subcpu-messages.md`.

Marks: **read** = from the code of the program named, **PC** = seen in the emulator, **inferred**, **guess**,
**open**. Answers are payloads from the stand-in: command, `b2` = `28`, data; `[n]` counts data bytes. Counts
(×) are from that one run, before the stand-in answered any of these.

## Summary

Most of them are not retries. Only five wait for an answer, and three of those give up by themselves:

- Retried on a timer: `9609` (Navi, 1 s, 11 times) and `5302`/`5303`/`5305` (HMIManager's camera service, 5 s,
  3 times).
- Asked again whenever a program needs the value: `D301` (Diag keeps no pending state).
- Answer expected, but nothing repeats without it: `B301`, `B303` (Navi's sensor subscriptions).
- Notifications with no answer: `B801`, `D203`, `8104`, `9D11`, `AE0F`, `A801`, `A804`, `A805`, `A103`. They
  repeat because what they report happens again. The receive table has no row for `B8xx`, `D283`, `9D91`: an
  answer could not be delivered.
- `8504` four times: four askers, one question each, all answered.

None of the 17 is Radio's.

| Command | × | Sender | Meaning | Answer | Answer payload | Evidence |
|---|---|---|---|---|---|---|
| `B801 07 01` | 91 | VehicleFunction (89); HMIManager (2, with `31 01`) | "resource group on", after every settings command | none | | **read** |
| `D203 d d d s` | 27 | Diag, Navi, VehicleFunction, CommManager, MapUpdate | DTC report: 3 bytes DTC, high first; s: 1 = set, 2 = cleared | none | | **read**; 1/2 **inferred** |
| `8104` | 27 | NEventWatcher | watchdog kick, every 5000 ms | none | | **read** |
| `B303 id 01/02` | 16 | Navi | start (1) or stop (2) a sensor signal; ids `21`..`28`, `01`..`05` | `B383` | `B3 83 28 id 00` | **read**: `[1]` = 0 ok, else sent again |
| `9609` | 11 | Navi | asks one signed value, meaning **open** | `9689` | `96 89 28 C2 01` | **read**: ≥ 2 bytes, s16 little-endian, 0..900; the value a **guess** |
| `9D11` + 5 | 10 | Diag | temperatures for the fan control, every 10 s | none | | **read** |
| `AE0F 01/00` | 8 | HMIManager | finger down / up on the screen | none | | **read** |
| `A805 v z` | 7 | VehicleFunction, climate | a level for seat or zone z (0..3) | none | | **read** (sender), **inferred** (no wait) |
| `B301 id p 01` | 5 | Navi | period p for sensor id (`22`, `23`: 0x20; `24`, `25`: 0x14; `28`: 100) | `B381` | `B3 81 28 id 00` | **read**: `[1]` = 0 → Navi sends `B303 id 01`; else `B301` again |
| `D301 id` | 4 | Diag (3), CommManager (1, **inferred**) | read a data record of the vehicle processor | `D382` | id `10`: `D3 82 28 10` + 87 × `00`; id `57`: `D3 82 28 57 00` | **read**: sizes exact, `[0]` = id; content of `10` a **guess** |
| `A804 v z` | 4 | VehicleFunction, climate | as `A805`, another function | none | | **read** / **inferred** |
| `A801 v` | 4 | VehicleFunction, climate | one level out of 8 (`07` in the run) | none | | **read** / **inferred** |
| `A103 v f z` | 4 | VehicleFunction, climate | value v (3 → f = 1, 0x19 → f = 2) for zone 2 or 3 | none | | **read** / **inferred** |
| `8504` | 4 | HMIManager: camera service (3), device manager (1) | "give me the car's modes" | `8585` | `subcpu-car-state.md` | **PC**: each got its `8585` |
| `5302` | 3 | HMIManager, camera service | camera system status | `5384` (not `5382`) | `53 84 28 04 00` | **read**: the code's own defaults |
| `5303` | 3 | HMIManager, camera service | shift position | `5383` | `53 83 28 01` | **read**: the code's default |
| `5305` | 3 | HMIManager, camera service | camera view mode | `5385` | `53 85 28 00` | **read**: the code's default |

## Details

### `B801`: resource group, not a request

- `VehicleFunction.exe` sends `B801 07 01` after each settings command it sends, and after each of about
  fifteen settings it writes. (**read**) **PC**: 89 of them within half a second at the start, when it pushes
  all its settings, each behind one settings command (`AD1A`, `B003`, `A805`, `AE15`, `A90B` …).
- `HMIManager.exe` sends `B801 31 01` from its IP-link manager when it sets or releases a wake-up, followed by
  `9D07` (**read**, **PC**). So `B801 [group] [1]` = "resource group wanted" (network kept awake) is
  **inferred**; 7 = VehicleFunction's group, 0x31 = the IP link.
- No answer: no program handles `B881`. (**read**)

### `D203`: DTC reports

Navi sends `91 A3 86` with 1 or 2 when a condition changes. Most of the 27 come within 0.2 s when Diag runs its
checks (**PC**). `D281`, `D282`, `D284` … are diagnostic requests from the car to Diag, not answers.

### `B301`, `B303`: Navi's sensor signals

- The run shows one pass, not a repeat (**PC**): stop `21 22 23 26 24 25`, start `21`, period `22 23`, start
  `26`, period `24 25`, stop `27 28`, start `27`, period `28`, then start `01 02 03 04 05`.
- Answers, `[0]` = id, `[1]` = result (**read**):
  - `B381 id 00` → Navi sends `B303 id 01`, the start. Non-zero → it sends `B301` again.
  - `B383 id 00` → nothing more. Non-zero → it sends the start again.
- So without `B381` the signals 22, 23, 24, 25 and 28 are never started; 21, 26, 27 and 01..05 are started
  without waiting. No timer is on this path.
- After a start the data come as `B384`, `B387`, `B388`, `B38A`, `B38B`, `B38D` (all to Navi). Their layouts,
  and which sensor is which id, are **open**; so is what Navi does when a started signal stays silent.

### `9609`: Navi asks one value

- Navi's car-status part sends `9609` and starts a 1000 ms timer; the timer sends again up to ten times, then
  stops and logs. (**read**; **PC**: 11 sends)
- Answer `9689`: at least 2 data bytes, a signed 16-bit value, low byte first, accepted from 0 to 900. The
  timer is deleted and `value − 450` is stored and passed on if it changed. Out of range: logged and ignored.
  (**read**) `C2 01` (450) stores 0.
- What the value is: **open** (±450 around a middle: a temperature or an angle in tenths is a **guess**).
  Giving up costs nothing visible in the code.

### `9D11`: temperatures for the cooling

Diag's active-cooling service, from its 10 s timer. Five bytes of its periodic record: `[0]` a byte (0x64 the
first time), `[1]` a flag, `[2..3]` a 16-bit value (30 in the run; the disk's temperature is **inferred**),
`[4]` a byte. Nothing waits. `9D92` is another message, to Diag.

### `AE0F`: touch

HMIManager sends `AE0F 01` at a gesture's press and `AE0F 00` at its release. (**read**) `AE8F` exists but is
another message (driver impairment monitor, to VehicleFunction), not an answer.

### `A801`, `A804`, `A805`, `A103`: climate settings

Each is a "set" from VehicleFunction's climate part: `A805 [level] [seat 0..3]`, `A804 [level] [seat]`,
`A801 [code]` (index → code: `07 00 01 04 02 03 05 06`), `A103 [value] [flag] [zone 2/3]`. Several start
routines send them, which is why the same command repeats. Nothing waits. Which function `A804` and `A805`
are (seat heating, ventilation) is **open**.

### `D301`: data records for Diag

- `Diag.exe` looks for a record in its store; if it is not there it sends `D301 [id]` and returns "pending".
  **There is no timer**: the next caller sends again. (**read**)
- Its table has 44 records, all `D301 [id]` → `D382 [id] …`, with a size rule each; a wrong size is logged and
  dropped. (**read**) Sizes read so far, in data bytes of the answer:

| id | Size | id | Size |
|---|---|---|---|
| `02` | ≥ 3 | `2e` | 0x21 |
| `04` | 0x22 | `3d` | 0x41 |
| `06` | ≥ 2 | `47` | 0x4e |
| `08` | 1 | `4b` | 0x85 |
| `10` | 0x58 | `57` | 2 |
| `16` | 0xf1 | `18` | 0xf6 |

- id `10`, 88 bytes: Diag makes its "DiagID" text from `[1]`, `[0x44]`, `[0x45]`; CommManager wants ≥ 0x36
  bytes and takes 14 bytes at `[0x28]`. The rest is **open**. Asked each time Diag is told that the settings
  are ready.
- id `57`, 2 bytes: `[1]` = 1 means engineering mode on, else off. Asked once; until it comes two of Diag's
  start flags stay set. (**read**)

### `8504`: four askers

All in HMIManager at its start, each once: the camera service three times (one for "usage mode known", one
for "car mode known", one more) and the device manager; which of the last two is which is **inferred**. Each
got its `8585` within 3 ms (**PC**).

### `5302`, `5303`, `5305`: the camera service waits

HMIManager's camera service is "ready" only when six things have arrived (**read**):

| It waits for | Content | Asked with |
|---|---|---|
| `8585`, twice counted (usage mode, car mode) | `subcpu-car-state.md` | `8504` |
| `5383` | `[0]` = shift position | `5303` |
| `A985` | the speed | nothing: it must come by itself |
| `5384` | `[0]` status (1..3 and 6 → 1; 4 → 2; 5 → 3), `[1]` communication (1, 2, else 0) | `5302` |
| `5385` | `[0]` = view mode | `5305` |

- **`5302` is answered by `5384`**: `5382` is routed to no program. (**read**)
- Retry: a repeating 5000 ms timer sends again whatever is still missing. (**read**) Three sends, then
  nothing (**PC**; the count itself was not read).
- Giving up: the service plays the missing answers to itself: `8585` with usage mode 1 and car mode 2,
  `5383 [01]`, `A985 [00 00]`, `5384 [04 00]`, `5385 [00]`. (**read**; that this runs on the last timer tick is
  **inferred**.) So without answers it becomes ready about 15 s late, with these defaults.
- `5384` also goes to `CamEvRecv.exe`: exactly 2 bytes, "AvailableStatus" and "CommunicationState"; whether a
  state is an error there depends on the car's configuration. What it makes of `04 00` is **open**.

## What the stand-in does

| On | It sends | Values |
|---|---|---|
| `53 02` | `53 84 28 04 00` | the unit's own defaults (**read**) |
| `53 03` | `53 83 28 01` | the unit's own default; `ihu32-messages.md` has a reason to try `00` |
| `53 05` | `53 85 28 00` | the unit's own default |
| (start) | `A9 85 28 00 00` once, with the gear and `B389` (`subcpu-messages.md`) | the camera service cannot ask for it |
| `96 09` | `96 89 28 C2 01` | accepted (**read**), the value a **guess** |
| `d3 01 57` | `D3 82 28 57 00` | engineering mode off (**read**) |
| `d3 01 10` | `D3 82 28 10` + 87 × `00` | size and first byte **read**, the rest a **guess** |

**PC**: with these `9609`, `5302`, `5303` and `5305` are sent once each. Not answered on purpose: other `D301` ids; `B301` and
`B303` (an answer starts signals whose data the stand-in cannot give); the notifications.

## Open

- The meaning of the `9689` value; the content of the `D382` record `10`; the ids of Navi's sensors and the
  layout of their data.
- The retry count of the camera timer; what `CamEvRecv.exe` makes of `5384 04 00`.
- `B801`: the name "resource group" and the meaning of group 7 are inferred from HMIManager's use.
- `A804` against `A805`, and the value codes of `A801` and `A103`.
- Radio: what it asks its tuner for does not show on this link at all, so it goes another way (not read).
- Whether a home-screen tile that stays at its "loading" text waits for the vehicle processor: if so, for one
  of the messages QtArbiter is routed (`subcpu-messages.md`), and none of those answers a repeated command.
