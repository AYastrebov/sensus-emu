# Enzo Amorim's list of vehicle-processor messages, against ours

Enzo Amorim published a list of 224 messages that an IHU 3.2 gets from its vehicle processor ("sub-CPU"):
`docs/ihu32-messages.csv` in the repository `Enzo-Amorim/sensus-apps` (MIT; commit `f14ea5e`). This note
compares it with what the notes here have (`subcpu-messages.md`, `subcpu-car-state.md`, `subcpu-repeats.md`)
and says what it would add to the stand-in in `machine/ihu_sub.h`, `machine/ihu_subcmd.h` and
`tool/src/car.rs`. None of the additions was run.

Marks: **car** = the CSV's author reports it from a real car (one car, a hybrid without tyre pressure sensors,
IHU 3.2; how it was recorded is not said); **read** = seen by us in the unit's code or tables; **csv** = the
CSV says it, not checked by us; **guess**; **open**. Examples are payloads from the stand-in: command, `b2` =
`28`, data; `[n]` and `b0` count data bytes.

## 1. The CSV

One row per command **from the vehicle processor to the unit**; nothing the unit sends. The command numbers
are the same 16-bit ones as ours (group, id).

| Column | Meaning |
|---|---|
| `id` | the command, hex |
| `name`, `name_from` | a name and its origin: `handler class` (124 rows: the class name in the unit), `read in code` (84: the author's name for what the code does), empty (16) |
| `meaning`, `values` | plain words; layout by data byte, scale, valid range; the author's guesses carry the word "guess" |
| `bytes` | data length, or `variable` |
| `receiver` | the programs it is routed to |
| `state` | `code only` (136), `arrives in my car` (83), `watched live in my car` (5: `5383`, `AE9E`, `AF80`, `AF85`, `AF86`) |

By group: `AD` 32, `AF` 31, `AE` 25, `B0` 21, `A8` 18, `A9` 14, `53` 13, `A4` 12, `B3` 9, `54` 8, `AC` 8, `12` 6,
`A2` 5, `DB` 5, the rest 1 to 3. By receiver: VehicleFunction 165, HMIManager 32, Navi 17, QtArbiter 16.

**How reliable:**

- The routing is exact: 221 of 224 receiver cells equal the receive table of the unit image we read
  (**read**). The three that differ: `8585` lacks OTAManager, `B281` lacks Navi, and `A28C` is not in our table
  at all (the CSV says its handler is empty). So it comes from the same table, in the same or a near build.
- The names are exact: of the 141 commands we find in `VehicleFunction.exe`'s two dispatchers, 139 are in the
  CSV, all with the same class name (three shortened) (**read**).
- "arrives in my car" has no method beside it; wording in the cells points to the unit's own logs (**guess**).
  Values the author did not see change are marked as guesses there.
- It is not the whole table: ours has 506 rows, 283 of them not in the CSV (`A1xx`, `A3xx`, `A6xx`, `ABxx` to
  VehicleFunction; `82`-`84`, `D2`, `D3` to Diag; `96xx`, `9Dxx`, `81xx` to HMIManager; `C2xx` to DIMManager;
  the Resona `FFxx`). Of VehicleFunction's dispatch it lacks `A980` (passive arming reset) and `DB82` (VIN).

## 2. Spot checks (**read**)

| Row | CSV says | Held? |
|---|---|---|
| all | receivers | 221 of 224 |
| VehicleFunction rows | handler class names | 139 of 139 |
| `AE84` | u16 big-endian / 16 = 1..399 | yes; 150 takes a branch of its own |
| `A985` | raw × 391 / 100000 = m/s, over 125 dropped | yes, to the letter |
| `AE9E` | 13 states | the range (< 13) yes; the meaning of each not checked |
| `AD92` | 0..3 | the range yes; which side not checked |
| `AF80` | 1 count = 200 microlitre | the factor 200 yes; the unit of measure is the author's |
| `AD94` | TotalDistance, to DLNA | name and route yes; layout not (`DLNA.exe` was not read) |
| `B38C` | distance unit, to HMIManager | the branch exists; values not checked |
| `5481` | "parking sensors active", 2 bytes | 2 bytes yes; the name is not what HMIManager does with it, section 3 |

`DLNA.exe`, by its texts, is the client of a TV tuner: it passes the odometer, the supply voltage, the usage
mode and the time on to that box (**read**, texts only).

## 3. Against what we have

83 of the 224 ids are in our notes or stand-in already; 141 are not.

### New to us (**csv** unless marked)

| What | Row data |
|---|---|
| **Odometer** | `AD94` TotalDistance, 3 bytes, low byte first, 1 km per count (guess), to DLNA only; **car**: arrives. Ours had none |
| Supply voltage | `AD95`, 1 byte, above 0xFA not valid, 0.1 V per count (guess), to DLNA only |
| Running time | `A28B`, 4 bytes big-endian, 0.1 s, FFFFFFFF not valid, to DLNA and VehicleFunction |
| **Counter sizes of the trip computer** | `AF80`/`AF81`/`AF82` 0.2 ml per count; `AF84` 1 m per count; `AF85`/`AF86` 0.5 Wh per count by the code (the author's OBD comparison says nearer 1 kJ: open); all modulo 256; `AF87` = 1 sets the trip to zero; `AF8C`/`AF8D` 0 good, 1 timeout |
| Car's messages | `AE84` NotificationNumber, (u16 big-endian) / 16 = 1..399, FFFF none; **car**: arrives |
| Turn signal | `AD92` 0 off, 1 and 2 a side, 3 both (guess); follows each blink (**car**) |
| Hybrid power flow | `AE9E` 0..12, each state named (**car**, watched live) |
| Gear | `5383` 0 and 3 = P or N, 1 = D, 2 = R (**car**, watched live); `538A` direction 0..7, 3 parked, 5 driving (**car**), 1..3 allow tyre calibration |
| Usage mode by itself | `A982`, 0..4, to HMIManager and DLNA, handed on as 00 10 20 30 40 |
| Units | `B38C` 0 km, 1 miles; `B38E` b2 0 km else miles, FFFF or b2 = FF not valid; `B389` b2 1 = miles |
| Indirect tyre system | `B08E` 0 good, 1 all, 2 FL, 3 FR, 4 RL, 5 RR low, 6 and 7 not available; `AF8A` `[0]` 0..9 |
| Parking | `5480` 17 bytes and `5483` 29 bytes (12 distances of 2 bytes), `5495` cross traffic, `5490`..`5494` park pilot, `5387` mirrors, `5389` trailer |
| Driver aids | `A987` ACC (1, 2 off; 3..5 active), `B089` cruise (3 active), `B08A` limiter, `A99B`/`A99C`/`A99F` (5 = fault), `B086`..`B088`, `A984` ESC sport (4 = on), and some 40 "signal missing" flags, all 0/1 |
| Drive mode, climate, seats | `AD80`..`AD86`, `AD90`, `AE92` (0 = may be chosen, 1..7 a reason), `B090`..`B092` hold and charge; `A880`..`A898` values; `AC80`..`AC87` rear climate; `A485`..`A494` seats; `B680`/`B681` head-up display |
| Navi's sensors | `1204` wheel pulses (kind in the high half of b0; kind 4: time 4 bytes, state, 4 wheels, FF not valid), `120A` gyro (layout 1: time 4, value 2, second value 2), `120E` steering, 10 samples; `B381`/`B383` b0 = channel 0x21..0x28, b1 state. Partial: not enough to feed Navi |
| Other | `AD8F` vehicle motion 0..7, `AD93` doors locked (2 bytes), `AD9A` wipers in service position, `AD91` airbag switch, `AE95` start/stop reasons (24 bits), `B094`..`B096` AdBlue, `C380` wireless charger, `9D8B` low 12 V battery, `A289`, `A290`, `DB83`..`DB88` Telematics |

### Confirms ours

Two readings of the same code; **car** where the author's car adds to it.

- `8585` layout, all eight bytes; usage mode 0..4 with 4 = driving (a guess on both sides); **car**: arrives.
- `AD96` 1 = day (**car**: 1 in a morning record, 0 at night); `AD97` 0..15; `AD98`, `AD99` as ours.
- `A985` scale; `B389` 0.1 km/h (inferred in ours, code only in the CSV); `A288` seven bytes.
- `AE86`..`AE89` × 2.5 kPa, state 0..3, flag; `AF8A` wheel order RR, RL, FL, FR; `AF8B` raw / 2, capped at 120.
- `AE99`/`AE9A` are flags, no level. **No fuel level in litres or per cent in the CSV either**, and no outside
  temperature under that name: two independent searches found none.
- `A981` 0, 1, 2, 3, 5; `1290`, `B38E`, `5386` layouts; `A899` 16 bits to QtArbiter; `5384`, `5385`, `DC83`,
  `DC86`.

### Differs from ours

| Item | Ours | CSV | Which |
|---|---|---|---|
| Odometer | not found | `AD94` | the CSV; we searched HMIManager, VehicleFunction and QtArbiter, not `DLNA.exe` |
| `5481` | `[0]` = 8 → Shift 0, `[1]` = 1 → Transmission 1; feeds the driving rule | "parking sensors active" | the code is as ours (**read**). The CSV's name may be the message's own, with HMIManager deriving the gear from it: **open** |
| `5383` answer | the stand-in answers `01`, the code's default | 1 = D | if the CSV is right the stand-in tells a parked unit "D". **open**: try `00` |
| Doors closed | example all 0, a guess | 2 per door, a guess from parked records | the CSV has a car behind it: `53 86 28 22 22 02` |
| `A899` | "climate word", bits open | one temperature, 0.1 °C, outside or cabin: the author's guess | **open** |
| `A985` | 1/256 m/s | 391/100000 m/s | the same within 0.1 %; the code has the CSV's numbers |
| Receivers of `8585`, `B281` | with OTAManager; with Navi | without | ours, for the image we read |

pengee's written reference of the unit's architecture (`sensus-ihu-architecture`) has none of the 224 numbers:
it lists the same handler class names and names "the numeric signal ID mapping" as an open question. The CSV
is that mapping. It also says the signals come from the vehicle processor's core over a mailbox; the emulator
feeds them over the `SUB2:` serial link and the unit takes them (**PC**).

## 4. What it gives

### Apps

An app hears only what QtArbiter is routed (16 of the 224: `1290`, `5386`, `8585`, `A288`, `A395`..`A397`,
`A899`, `A89A`, `AD96`, `AD97`, `AE86`..`AE89`, `B38E`) and what VehicleFunction stores for the settings
library. The CSV adds no path and nothing an app could send. It adds meaning:

- Doors: a nibble of 2 = closed (guess, **car**). Range: unit byte 0 km, else miles; FFFF = none.
- Tyres: a car with the indirect system sends no pressures (**car**): show "no value", not 0.
- Day/night `AD96` is seen in a car with the sense we use.
- The climate word may be a temperature in 0.1 °C (guess).
- Fuel use from the settings library rests on counters of 0.2 ml and 1 m.
- Odometer, turn signal, gear, power flow, oil level and voltage go to DLNA, VehicleFunction, HMIManager or
  Navi only. The receive table's masks have 32 bits and the slots for external programs sit above them
  (**read**): this table cannot route to an app. No app path: **open**.

### The stand-in

All are single pushes; each can be tried with `ihu car raw`, one at a time. Data from the CSV; none was run.

| # | Add | Send | Expected sign, and what is open |
|---|---|---|---|
| 1 | Gear with the speed | `53 83 28 00` standing, `01` driving, `02` reverse; `53 8A 28 03` / `05` | camera service, Android Auto; whether `00` changes the start |
| 2 | Doors closed | `53 86 28 22 22 02` | `notifyDoorStatus` to apps; nibble values beside 2 unknown |
| 3 | Trip counters | each second while driving: `AF 84 28 nn` with nn += metres driven, `AF 80 28 nn` with nn += ml × 5 (both modulo 256; 7 l/100 km at 72 km/h = 20 and 7 per second); `AF 87 28 01` for a new trip | the fuel-use values, `notifyTripComputer`; whether the unit's car configuration enables it is open |
| 4 | Range and unit | `B3 8E 28 02 08 00` (in the stand-in), `B3 8C 28 00`, `12 90 28 00 3C 00` | as before |
| 5 | Usage mode | `A9 82 28 04` beside `8585` `[4]` = 4 | HMIManager's handler not read by us |
| 6 | Odometer, voltage, running time | `AD 94 28 40 E2 01` (123456 km), `AD 95 28 78` (12.0 V), `A2 8B 28 00 00 8C A0` (1 h) | none expected: DLNA only passes them on |
| 7 | Outside temperature | `A8 99 28 00 D7` (21.5 °C if the guess holds) | log `OnSubCPU_NotifyClimate`, the apps' climate word; no screen of the unit is known to show it |
| 8 | A car message | `AE 84 28 00 50` (number 5) | VehicleFunction stores it; which numbers show a text is open |
| 9 | Turn signal, power flow, oil | `AD 92 28 01`, `AE 9E 28 06`, `AF 8B 28 64` (50) | VehicleFunction's own screens, if the car configuration has them |
| 10 | Tyre warning | `B0 8E 28 02` (front left low), `AF 8A 28 00 00 00 00 00` | the tyre screen; needs car-configuration values |
| 11 | Parking sensors | `54 83 28` + 29 bytes, `54 80 28` + 17 | the park-assist view; byte meanings only outlined |

**Still missing**: fuel level; the ignition numbers of `8585` `[1]` (the CSV has the byte, not the values);
every command the unit sends and its answer (the CSV has one direction); `9689`, `968F`, `D382`. Navi's sensor
layouts are a start, not enough.

## Open

1. How "arrives" and "watched live" were recorded; whether the CSV's build is ours (three table cells differ).
2. `AD94` layout and unit, `AD95`, `A28B`: needs `DLNA.exe` read.
3. `5481`: one message, two readings. `5383` value for a parked car.
4. `A899` as a temperature; door nibbles; the 13 power-flow states: the author's reading, unchecked.
5. Everything in the stand-in table above.
