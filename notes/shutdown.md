# Switching the unit off: the shutdown the car orders

What a clean shutdown of the unit is, and how the emulator performs one (`ihu off`). The sequence is **read**
from the unit's programs; that the emulated unit goes through it is **PC** (2026-12-30). Not compared with a car.

## The sequence

1. The vehicle processor sends `8185` with one byte, the reason: `00` shutdown, `80` shutdown without restart,
   `81` and `82` resets of settings and user data. No ignition or usage-mode value starts a shutdown.
2. The unit answers at once with `8514` (no data) and starts its shutdown manager, with time-outs of 30 and 40 s.
3. It sends `8103 02` and asks its programs to save.
4. **The vehicle processor must answer `8183`.** It is the only answer the unit waits for.
5. With every program's save answer and `8183`, the unit tells its programs to end.
6. When all have reported, it sends `8106` (no data), its last word.
7. It ends its own services and switches itself off: the kernel sets one bit in a clock register and takes a
   pin of GPIO 4 down. Then it waits for the power to go.

Without `8183` the programs are never told to end; after 40 s the unit forces the rest and its log says
"TimeOut" where it otherwise says "Normal End".

A restart goes through the same kernel routine; the difference is only whether the car powers the unit again.

## What the emulator does

- The stand-in answers `8103` with `8183` and notes `8106`.
- The machine watches for the two writes. After `8106` they end the machine; without it they are a restart, and
  the machine is reset.
- `ihu off` sends `8185 00` to the running unit, waits for the machine to end and prints eight PASS lines: the
  order taken, the save request, the answer, the saves done, the last word, "Normal End", power off, machine gone.

## What was seen (**PC**)

- The whole sequence in 18 to 19 s, three times, ending in "HUShutdown Fin - Normal End" and the machine's end.
- A unit that remembers (`--keep`): at the start after a clean shutdown one of its two "last shutdown failed"
  flags reads 0; after a pulled plug (`ihu stop`, or the run's end) both read 1. That this flag means a clean
  shutdown is an assumption from that.
- Not tried: the other reasons (`80`, `81`, `82`), a shutdown while an app plays or writes, waking the unit
  during a shutdown (`969F`), standby by `8585` with the infotainment mode 0.

## What a shutdown does not do

By the reading of the unit's save paths, a normal shutdown does not write the car configuration that came in
message `0281` into the saved settings. So `car_config` still needs the emulator's change of the saved copy in
memory (`car-config.md`).
