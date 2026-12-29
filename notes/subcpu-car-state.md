# The car's state from the vehicle processor: night, modes, values, climate

The messages by which the head unit's vehicle processor ("sub-CPU") tells the unit about the car: day and
night, dimmer, the modes, tyres, range, doors, and what the climate bar depends on. The stand-in sends them
from `machine/ihu_sub.h` (the modes also from `machine/ihu_subcmd.h`); `tool/src/car.rs` makes the messages for
`ihu car …`. Framing: `subcpu-link.md`; layout and routing: `subcpu-messages.md`; speed, gear and clock are
there too.

Marks: **read** = from the code of the program named (sections 3 and 4 rest on one reading each), **PC** = seen
in the emulator, **guess**, **open**. All messages go from the vehicle processor to the unit unless a direction
is given. Examples are whole payloads from the stand-in: command, `b2` = `28`, data; `[n]` counts data bytes.
"Routed to" is the unit's receive table; a command not in it is dropped.

## Summary

| What | Message | Example |
|---|---|---|
| Night for apps, brightness, Android Auto, CarPlay | `AD96`, 1 byte: **0 = night, 1 = day** | night `AD 96 28 00` |
| Night for the unit's own look and `GetNightMode` | `B281`, 1 byte: **1 = night, 0 = day** | night `B2 81 28 01` |
| Dimmer step | `AD97`, 1 byte, 0..15 | `AD 97 28 0A` |
| Modes | `8585` (and `968F` at the start); usage mode in `[4]`: **0..4, 4 = driving** | `85 85 28 01 01 01 01 04 00 00 00` |
| Tyre pressures | `AE86`..`AE89`, raw × 2.5 = kPa | 240 kPa front left `AE 86 28 60 00 00` |
| Distance to empty | `B38E`, u16 big-endian + unit | 520 `B3 8E 28 02 08 00` |
| Average speed | `1290`, u16 big-endian + unit | 60 `12 90 28 00 3C 00` |
| Doors | `5386`, 3 bytes of nibbles | `53 86 28 00 00 00` |
| Climate bar | no message fills it; it depends on the usage mode | section 4 |
| Fuel level, outside temperature, odometer | not found here; `ihu32-messages.md` has an odometer message from another author's list | |

## 1. Night and day, brightness

There are **two** night messages with opposite sense, for two sets of programs. Send both.

### `AD96`: day or night (0 = night, 1 = day)

Routed to QtArbiter, VehicleFunction, Navi, DiPO, AndroidAuto; **not** HMIManager. (**read**)

- **`VehicleFunction.exe`**: needs ≥ 1 byte; stores any value, acts only on 0 or 1. It then works out four
  on/off flags from day/night, usage mode and power level and sends each **to** the vehicle processor when it
  changes (`AE0B`, `AE0D`, `AE0C`, `AF14`, one byte each), sends **`AF16` + the day/night byte back**, and sets
  the display's brightness. With 1 the brightness is the user's day setting (0..100, else 50); with any other
  value it comes from the dimmer step. The start value is 1. So 1 = day. (**read**) An `AF16` in the unit's
  sent messages is the sign that VehicleFunction took an `AD96`.
- **`QtArbiter.exe`**: needs ≥ 1 byte. Byte 0 → mode 1, byte 1 → mode 0, anything else is refused. It logs
  `OnSubCPU_NotifyNightMode mode=`, stores the mode and sends `notifyNightMode` (message 15) to the apps, every
  time. This also fills the night field of the car-signal block apps can read. (**read**)
- Navi, DiPO, AndroidAuto: handlers not read. **PC**: Android Auto's program logs `nightMode=1` after it.

### `B281`: night for the unit itself (1 = night, 0 = day)

Routed to HMIManager and Navi. (**read**)

- **`HMIManager.exe`**: needs ≥ 1 byte, does not check it; stores it as the night mode and logs
  `SetNightModeType NightMode[..]` (**PC**). This is the only writer of the value `GetNightMode` returns
  (AppSettingLib); until the first `B281` it is `0xff`, and Android Auto then logs that the night mode is
  invalid. (**read**, **PC**)
- **Only if the unit's display-mode setting is 2** does HMIManager then post `DISPLAY_MODE_UPDATED_EVENT` with
  the byte, and the unit's own look changes. With display mode 0 or 1 the look is fixed (day, night). (**read**)
  **PC**: the launcher's look did not change in the unit image tried.
- 1 = night: `DiPO.exe` sets its start parameter only for `GetNightMode() == 1` (**read**). That 0 is day and
  not "unknown" is a **guess**.
- No request for it was found in HMIManager, VehicleFunction or Navi: it is pushed.

What an app reads: `GetNightMode` follows `B281`; the car-signal block and `notifyNightMode` follow `AD96`.

### `AD97`, `AD98`, `AD99`

| Message | Data | Who (**read**) |
|---|---|---|
| `AD97` symbol illumination level | 1 byte, 0..15 for VehicleFunction, any for QtArbiter | VehicleFunction stores it, sends `AF15` + the step back, and **when it is not day** sets the brightness from the table below. QtArbiter: `notifyIlluminationlevel` (message 14) to apps, log `OnSubCPU_NotifyIlluminationlevel level=` |
| `AD98` display illumination transition | 1 byte, 0 or 1 | VehicleFunction stores it; use **open** |
| `AD99` power level | 2 bytes: level = `[0] << 4 \| [1] & 15`, taken below 0x20 | VehicleFunction. A level of 0x10..0x1f outside usage mode 4 switches the four flags off. Meaning of the levels **open** |

Brightness at night in percent, by step 0..15: 6, 7, 9, 11, 13, 15, 18, 22, 27, 32, 39, 47, 57, 69, 83, 100. In
one state a low step is raised to a floor that depends on the display type. Nothing repeats; one message per
change.

Example, night with the dimmer at step 10: `AD 96 28 00`, `B2 81 28 01`, `AD 97 28 0A`; the unit then sends
`AF16 00` and `AF15 0A`.

## 2. The modes: `8585`, `968F`, `969F`, `A981`, `8185`

`8585` data: `[0]` On/Off, `[1]` ignition, `[2]` back light, `[3]` infotainment mode, `[4]` usage mode, `[5]`
car mode, `[6]` EEL, `[7]` EPL. Send 8 bytes: HMIManager needs ≥ 4, VehicleFunction and its climate part ≥ 6.
Routed to 14 programs. `968F` and `969F`: `subcpu-start.md`.

### Usage mode `[4]`: 0..4, and 4 behaves as driving

- VehicleFunction takes only 0..4 and ignores anything else; its own start value is 1. (**read**; **PC**: with
  `0d` it stayed in 1, while HMIManager logged `VMM UM:0Dh`.)
- Per value (**read**):
  - **4**: HMIManager stops the display's switch-off timer (it runs only while the usage mode is not 4; **PC**:
    with another value the log has `DisplayOnSetTimer TimerRestart[165:sec]`) and gives no energy-saving
    warning. VehicleFunction restores the climate settings only in 4.
  - **3 or 4**: by day the display's illumination flag is on only in these; the step from 0..2 to 3 or 4
    starts things in VehicleFunction. The drive-mode choice needs 2, 3 or 4.
  - **0**: all illumination flags off, also at night.
- Names are a **guess**: 0 abandoned, 1 inactive, 2 convenience, 3 active, 4 driving. No text in the unit names
  them. That the vehicle processor translates the car's own numbers into 0..4 is part of the guess.

### Infotainment mode `[3]`: 0 off, 1 on, 3 partial (**read**)

- HMIManager's task manager: 0 = no programs, 1 = the full table, 3 = the "partial" table; other values are
  refused (`ERROR IM_MODE`). A change between 1 and 3 goes through its shutdown manager.
- QtArbiter takes `[3]` and on a change logs `OnSubCPU_NotifyInteraction mode=` and sends
  `notifyVehiclePowerMode` (message 11) to the apps that asked for it.
- VehicleFunction's climate part ignores values above 3.

### On/Off `[0]`, ignition `[1]`, EEL `[6]`, car mode

- `[0]`: 0 or 1; nothing else is taken (HMIManager, AMM). A change posts `NotifyUserONOFFChange`; going to 0
  calls into the device manager. (**read**)
- `[1]`: HMIManager only compares it with the last value (start value 5) and posts `NotifyIgnitionChange` to
  the interface's scripts. No code that was read acts on a value: which number is "off" is **open**; 1 = on is
  the stand-in's guess, which the unit accepted (**PC**).
- `[6]` EEL 0x10 or 0x11, with infotainment mode 1 or 3 and usage mode ≠ 4: `WarnEnergySaving`, a warning with
  a countdown. With infotainment mode 0 instead: the unit sends `9D09 01`. Leaving 0x10/0x11:
  `WarnEnergySavingRecovery`. (**read**)
- Car mode: VehicleFunction takes it from **`A981`** (1 byte; 0, 1, 2, 3, 5 valid; 0 is what its climate code
  calls normal), not from `8585 [5]`, which HMIManager only stores. Names (0 normal, 1 transport, 2 factory,
  3 crash, 5 dyno) are a **guess**. `A981` is routed to HMIManager and VehicleFunction.

### When the ignition goes off

**The unit runs no countdown of its own from the ignition** (**read**, `HMIManager.exe`). It does what the
vehicle processor says:

1. `8585` with new values: events to the interface, a mode change in the task manager, the power mode to apps.
2. `969F`: only does something while a shutdown or restart is under way.
3. **`8185` + reason is the shutdown order**: `00` shutdown, `80` no restart, `81` "IniShutdown", `82` user
   data reset (log `OnSubCpuCmdEvent_Shutdown`). The unit then sends `8514` and stops its programs; QtArbiter
   ends the apps. **Do not send it to test an app's reaction to "ignition off": it ends the run.**
4. The only countdowns are the energy-saving warning and the display's switch-off timer.

Which sequence a real vehicle processor sends after the key is taken is **open**.

Examples (usage-mode names and ignition 0 are guesses):

| State | Payload |
|---|---|
| driving | `85 85 28 01 01 01 01 04 00 00 00` |
| active, standing | `85 85 28 01 01 01 01 03 00 00 00` |
| convenience | `85 85 28 01 00 01 01 02 00 00 00` |
| partial infotainment | `85 85 28 01 00 01 03 01 00 00 00` |
| energy-saving warning | `85 85 28 01 00 01 01 02 00 10 00` |
| answer to `96 0F` | `96 8F 28 01 01 01 01 04 00 00 00 00 00` |

## 3. Values

All are pushed; no timer in the unit waits for a repeat, one message per change is enough. (**read**)

| Command | Routed to | Min data | Layout | What the unit does (**read**) |
|---|---|---|---|---|
| `AE86` `AE87` `AE88` `AE89` tyre FL, FR, RL, RR | VehicleFunction, QtArbiter | 3 | `[0]` raw pressure, × 2.5 = kPa (the stock screen's scale); `[1]` 0..3 (3: the pressure is not stored); `[2]` 0..1; out of range: dropped | VehicleFunction stores the raw value per wheel. QtArbiter reads all four back and sends `notifyTirePressure` (44) |
| `AF8A` TPMS state | VehicleFunction | 5 | `[0]` system 0..9; wheel states 0..3: `[3]` FL, `[4]` FR, `[2]` RL, `[1]` RR | its own screen only |
| `B38E` distance to empty | QtArbiter, Navi | 2 checked, 3 read | u16 big-endian, then a unit byte | QtArbiter logs `OnSubCPU_NotifyDistanceToEmpty`, then `notifyTripComputer` (100) |
| `1290` average speed | QtArbiter | 2 checked, 3 read | u16 big-endian, then a unit byte | QtArbiter, then `notifyTripComputer` |
| `5386` doors | HMIManager, QtArbiter | 3 | nibbles `[0]>>4`, `[0]&15`, `[1]>>4`, `[1]&15`, `[2]&15`, which the unit logs as fd, fp, rd, rp, tr (front, rear, tail) | QtArbiter: `notifyDoorStatus` (139), only on a change; HMIManager logs `DoorState` (**PC**) |
| `AE99`, `AE9A` fuel level indication, warning | VehicleFunction | 1 | 0 or 1: a flag, no level | |
| `A395` windows, `A396` sunroof | QtArbiter | 4, 1 | bytes as they are | |

- Tyres: VehicleFunction writes and QtArbiter reads on the same message, in no fixed order, so QtArbiter may
  pass on the value before the new one is stored. Sending each tyre message twice gets round it (**guess**).
  The unit's TPMS screen needs car-configuration values besides.
- Units of `B38E` and `1290`, decimals, the door nibble values: **open** here; `ihu32-messages.md` has another
  author's values (unit byte 0 = km, door nibble 2 = closed).
- The unit sends `53 06` (no data) once at the start and Navi sends `B3 0E 01` once (**PC**). That these ask
  for `5386` and `B38E` is a **guess** from the numbering; nothing that was read waits for the answers.
- **Fuel use, average and current, is not a message.** VehicleFunction works it out from rolling 8-bit
  counters, taking differences modulo 256: `AF80` raw fuel, `AF81`..`AF83`, `AF84` distance, `AF85`/`AF86`
  energy, `AF87` new trip. The car configuration must enable it. The size of one count was not read
  (`ihu32-messages.md` has the other list's sizes).
- Other one-byte messages to VehicleFunction, read only as far as their range: `AE85` TPMS calibration
  progress 0..3; `B08C` 0/1, `B08D` 0..6, `B08E` 0..7, `B093` 0/1 (indirect TPMS); `AE9B`/`AE9C` third-row
  belts 0/1; `AD93` doors locked, 2 bytes.

**Not found** in HMIManager, VehicleFunction or QtArbiter: fuel level in litres or percent; outside
temperature (the one name is a setter for CarPlay in `NDeviceLib.dll`, source not traced); odometer or trip
distance as a value.

## 4. The climate bar

**No message from the vehicle processor carries temperature, fan or AC to the bar.** (**read**)

- The bar is HMIManager's and asks VehicleFunction's climate service. The values are the unit's own
  driver-profile settings: the unit is the master and **sends** them: `A103` (temperature code, LO/HI mark,
  zone), `A105` (fan code), `A800`..`A81F`, `A101`. **PC**: all are sent once at the start. A scale of
  15 + code × 0.5 °C is a **guess**.
- Nothing comes back for it: VehicleFunction's climate part has handlers only for `A880`..`A898`
  (defrosters, parking climate, timers, clean zone), `8585` and `A981`. `A181`..`A19D` are routed to
  VehicleFunction and dropped there.
- **Why it shows OFF**: for usage modes 0..3 VehicleFunction sets every climate value to 0; only usage mode 4
  with a normal car mode restores the profile's values. (**read**) **PC**: with usage mode 4 the bar fills with
  the profile's temperatures and AUTO where it said OFF.
- For apps (**read**, `QtArbiter.exe`): `A899`, ≥ 2 bytes, u16 `[0]<<8 | [1]`, log `OnSubCPU_NotifyClimate`,
  passed on as the climate word of the extended car-signal block; `A89A`, 1 byte, clean zone level. Both are
  routed to QtArbiter only; a value equal to the stored one is not passed on. Bit meanings **open**. Format
  examples: `A8 99 28 00 01`, `A8 9A 28 01`.

## 5. The stand-in

- The modes start as `01 01 01 01 04 00 00 00` (`machine/ihu_subcmd.h`); they answer `85 04` and `96 0f`.
- `ihu car …` (`tool/src/car.rs`) appends messages as hex lines to a file, and the stand-in sends each whole
  line once, unasked (`machine/ihu_sub.h`). An `8585` among them also replaces the stored modes.

| `ihu car` | Sends |
|---|---|
| `night on` / `off` | `AD96 00` + `B281 01` / `AD96 01` + `B281 00` |
| `dim 0..15` | `AD97 nn` |
| `mode 0..4` | `8585 01 01 01 01 nn 00 00 00` |
| `tyres KPA [×4]` | `AE86`..`AE89`, each `round(kPa / 2.5) 00 00` |
| `range N` | `B38E hi lo 00` |
| `doors open` / `shut` | `5386 11 11 00` / `5386 00 00 00` |
| `raw CMD BYTES…` | any message |

**PC**: the unit takes night, dimmer, mode, tyres, range and doors (log lines as named above). Where the tyre
and range values show on the unit's screens was not looked at. Not sent by the stand-in: `A981`, `AD98`, `AD99`,
`1290`, `AF8A`, the trip counters, `A899`, `A89A`, windows, anything at a change of ignition.

## Open

1. Usage-mode names for 0..3; the ignition numbers; car-mode names; what a real vehicle processor sends, and
   in which order, when the car is left.
2. Which display mode a unit has stored (the look follows `B281` only in mode 2); whether 0 in `B281` is "day".
3. What Navi, DiPO and AndroidAuto do with `AD96`; the use of `AD98`; the levels of `AD99`.
4. Units and decimals of `B38E`, `1290`; door, window and climate-word values; tyre bytes `[1]`, `[2]`;
   `AF8A` codes.
5. The counters behind fuel use; fuel level and outside temperature: not found at all.
6. Whether the climate bar needs more than usage mode 4 on other units; the scales of `A103`, `A105`.
7. The `53xx` answers other than `5383`..`5386`.
