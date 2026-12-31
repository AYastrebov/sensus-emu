# Why a start sometimes hangs: HMIManager misses Startup's signal

Found 2026-12-31 from the first hung start that the tool set aside, a reading of the
unit's programs, and 150 kept boot logs. Evidence marks: **read** (firmware), **PC** (this emulator).

## What happens

- `AppLoader.exe` creates `HMIManager.exe` about 2.1 s into the start and `Startup.exe` about 4.4 s in (**PC**).
- HMIManager's `WinMain` prints `WinMain Start` and `Suspend`, sets up its device library, then creates the event
  `EVT_WAIT_SNAP_HMI` (manual reset, not set) and waits for it **without a time limit**; after it, `Resume` (**read**).
- Startup, where its table says "start HMIManager", starts nothing: it creates the event of that name, sets it and
  **closes its handle** at once (**read**; the same for `VehicleFunction.exe` with `EVT_WAIT_SNAP_VF`).
- A named event lives as long as somebody holds it. If Startup sets and closes it before HMIManager has created
  its own handle, the event is gone; HMIManager then makes a new one, not set, and waits for ever (**read**, and
  **PC**: below).
- 30 s later the unit's watchdog (`NEventWatcher.exe`) reports `Sanity Error : NEvQueHMIManager.exe ... 30` (its
  event queue was not served), raises an exception, and the unit's own debugger (`JITDbgr`) stops everything. The
  debugger is the end of it, not the cause.

## How close it is (PC)

The time HMIManager waits between `Suspend` and `Resume` is the margin: Startup's signal came that long after
HMIManager was ready.

| Start | Margin |
|---|---|
| one processor, a fresh unit, quiet PC (36 logs since 2026-12-30) | 83 to 90 ms as a rule (median 89) |
| one processor, a unit that remembers, second start on | about 190 ms |
| four processors (4 logs) | 510 to 650 ms |
| four processors, PC under a load of 8 busy programs (6 starts) | 880 to 1130 ms, none hung |
| one processor, the same load (6 starts) | 85 to 580 ms, none hung |
| one processor, PC under a load of 24 busy programs (8 starts) | **2 hung**: Startup's line came 20 and 304 ms *before* HMIManager's first one |

In that hung start, Startup reached its `WinMain` at 5137 ms and signalled by 5172; HMIManager
reached its own only at 5177. In healthy one-processor starts HMIManager is about 50 ms ahead of Startup.

With one processor both programs get to their `WinMain` within 50 ms of each other, after three seconds in which
the one processor is mostly busy with file writes of other programs (samples of the processor in that window:
HMIManager's own code 5%, the kernel, the eMMC driver and the file system most of the rest). With four, Startup's
device-library set-up waits longer (`DeviceLibInitializer wait...` to `end` took 1.3 s in one log), and HMIManager
is long ready when the signal comes.

## What follows

- It is a race in the unit's own start. A car has four processors; whether a real unit ever loses it is **open**.
- In the emulator, one processor makes it tight, and a busy PC tips it. All hung starts on record were one-processor
  starts.
- The tool's answer today: a start whose log goes quiet for 20 s is set aside and made once more (`tool/src/qemu.rs`).
- Four processors widen the margin about tenfold, so they are the default since 2026-12-31 (`processors = 4`; `--smp 1`
  for one). Not tried: many four-processor
  starts under the heaviest load (with 24 busy programs the PC was too slow for them to get that far in time).
- Not looked into: making the signal impossible to lose from the machine's side (it would mean acting inside the
  unit's programs).
