# Car values: range, odometer, low fuel, average speed, and the trip computer

How the unit learns what a car counts, as far as the vehicle processor's messages carry it, and what the
emulator's stand-in sends. Layouts are **read** from the unit's programs; what the emulated unit did with them is
**PC** (2026-12-30). Nothing here was compared with a car.

## What the unit gets, and what it does not

| Value | Carried? | Message |
|---|---|---|
| Fuel level | **no number**: two flags only | `AE99` low-fuel indication, `AE9A` low-fuel warning, one byte 0 or 1 |
| Outside temperature | **not found** in any program of the unit; the driver display has a message of its own for it | none |
| Odometer | yes | `AD94`, pushed: 3 bytes, low byte first. `9784`, the answer to the unit's `9704`: 3 bytes, six decimal digits, two to a byte |
| Distance to empty | yes | `B38E`: u16 big-endian, then the unit (0 km, else miles); `FFFF` is "no value" |
| Average speed | yes | `1290`: u16 big-endian, then a unit byte (0 taken for km/h) |
| Trip distance, time, fuel use | **worked out by the unit** from counters | below |

Km as the unit of the odometer is an assumption; nothing in the unit scales it.

## The trip computer's inputs

The unit's vehicle-function program adds up rolling counters. Each is one byte; the unit takes the difference to
the last value, modulo 256.

| Message | What |
|---|---|
| `AF84` | distance, one count a metre |
| `AF80`, `AF81` | fuel, raw and filtered, one count 0.2 ml; which of the two is used depends on a mode of the car |
| `AF85`, `AF86` | electric energy used and regained |
| `AF87 01` | a new trip: the sums are cleared |
| `A28B` | the car's clock, 4 bytes big-endian in 0.1 s; the trip's time is counted from its differences |

Time and the "now" value run only while the usage mode (message `8585`) is 4, driving. The trip computer exists
when the car configuration says so (parameter "trip computer and statistics" 3 or 4).

The scale of a count (1 m, 0.2 ml, 0.1 s) is from Enzo Amorim's list of messages; the emulated unit's own screen
agrees with the first and the third (below).

## What the stand-in sends

From the car's first movement on, once a second, from the speed it already has: `A28B`, `AF84`, `AF80`, `AF81`;
every ten seconds `1290`; `AD94` at the start and at every new kilometre. The fuel is the setting `fuel_use`
(l/100 km), and about 0.7 l an hour while the car stands. The odometer starts at the setting `odometer`. A car
that never moved sends none of this. The unit's request `9704` is answered with the odometer.

```
ihu car odometer 123456      # AD94; the stand-in counts on from it
ihu car range 520            # B38E, km; `range 300 mi`, `range none`
ihu car fuel low             # AE99 1, AE9A 0; `warn` sets both, `ok` clears both
ihu car average 60           # 1290
ihu car trip new             # AF87 01
```

## What the emulated unit did (**PC**)

- With the car driven for a minute at up to 144 km/h, the unit's own screen "Driver performance" went from
  10435.7 km and 235 h 19 min to 10438.0 km and 235 h 20 min: 2.3 km and a minute more, as driven. (The large
  figures are the trip the dumped unit had saved.) The average on that screen did not move in that minute.
- The unit's log has no line for any of these messages, so the low-fuel flags, the average speed, the odometer
  and the range in miles were sent and not seen to arrive.
- Not tried: a new trip, what an app gets from the unit's trip notification, the answer to `9704` (the unit asks
  only when a service call is prepared).
