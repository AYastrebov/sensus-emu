# What works, and how sure we are

State of 2026-12-30. All of it is **PC**: seen in this emulator with one IHU 3.2 dump (its OS image C).
None of it says what a car does. Where a statement rests on reading the firmware and not on a run, it says **read**;
many of those readings were done once, by one reader.

Checks that pass on the current build, on Linux, 2026-12-31: `./ihu check` 56 of 56 (with four processors, the default, and with one), `cargo test` 96 in `tool/`
and 11 in `dim/`, `./ihu limits` 20 of 20, `./ihu off` 8 of 8, `./ihu tone` 4 of 4, `./ihu wifi` connected; `./ihu bench`: a start in 30 s with four processors, after a fresh speed build
(`machine/pgo.sh`). These were run with the Windows port's changes in (PR #6); the panel was not opened again.
On a Mac, before those two came in: `./ihu check` 55 of 55 (one processor, and four) and 83 tests of `tool/`; `tone` and `wifi` were not run there.

## The unit itself

| Area | Works | Missing or unsure |
|---|---|---|
| Start | the whole of `Startup.exe`: 31 programs, 39 processes; home screen in 33 s with four processors, the default since 2026-12-31 (31 s with one); no exception in 5 min | one start in many stops early in the unit's debugger (seen three times; in the one log that was kept `NEventWatcher.exe` raises an exception before that; cause unknown). **The tool now notices it**: a start whose debug log stays as it is for 20 s (a healthy one never paused longer than 1 s in three measured starts) is stopped, its logs are copied to `stalls/`, and the unit is started once more; `ihu run` says it and leaves the unit. Tried with a machine frozen by hand 14 s into its start: `ihu check` then passed 56 of 56 at the second start. **It caught a real one** on 2026-12-31 (not a run of the test; logs in `stalls/2026-12-31_102106-stalled`): `HMIManager.exe` is created 5 s into the start, the unit's own watchdog (`NEventWatcher.exe`) reports its event queue unserved for 30 s at 0:59 and raises the exception, and the debugger stops the unit. **Why** (`notes/start-race.md`): HMIManager waits without a time limit for a named event that Startup sets and closes at once; when Startup gets there first, the signal is lost. With one processor HMIManager is ready only about 85 ms before the signal, and a busy PC tips it (2 of 8 starts hung under a load of 24 busy programs); with four processors the margin is 0.5 to 1.1 s and none of 10 starts hung |
| Screen and touch | home screen, apps view, top view, settings, keyboard; taps and swipes | one home tile says "Navigation not available" |
| Graphics | Qt and OpenGL ES apps at 58 fps; 245 calls passed to the PC. **The unit's limits** are kept (sizes, samples, compressed formats, GLSL version, the back buffer wiped after a swap): `./ihu limits` 20 of 20 in the unit, 10 of them different with the PC's limits; the unit's own screens and Jelly, Boink, NES Player and Stopwatch cause no refusal | `notes/gles-gaps.md`: what a shader may do beyond its version, depth after a swap and the cost of drawing are still the PC's (58 fps is the display's rhythm, and Booboink has 58 fps in a car too, the owner's word; a heavier app could be slower there only); the wipe was never seen at work; PVRTC textures grey; 31 extension calls unanswered; camera/video textures empty |
| Navigation map | the program runs | its shaders are PowerVR binaries, replaced by empty ones: no map, here or on the driver display |
| Storage | eMMC (read-only dump), a hard disk of ours with nine partitions, serial flash, RAM disk | the disk is empty: no maps, speech, Gracenote or the apps the dumped unit had; no real disk dump was tried |
| USB | three hosts; a stick as `\UH10`, readable and writable; in and out while running; an Xbox One S pad (`ihu pad`), for an app that brings a driver | the pad following a real one with buttons pressed; phones (CarPlay, Android Auto over cable); exFAT and NTFS sticks |
| Sound | the music output, to the PC or a file; the car's grant to an app | phone and speech outputs, microphone, volume; gaps with one processor (`./ihu tone one`: 6 to 21 of 188 pages silent in three runs; none with four) |
| Bluetooth | the unit sets its chip up, says that no phone is connected, searches and finds none (`notes/bluetooth.md`; on a Mac and on Linux; the search was tried on a Mac only) | phones: no radio, no pairing |
| Tuner, MOST, cameras | | no models |
| Shutdown and reset | every device is reset. `./ihu off`: the car's shutdown order, the unit saves, ends in order ("Normal End") and switches itself off, the machine ends, 18 to 19 s (three runs); a kept unit knows it at its next start | the other reasons (reset of settings, of user data), a wake-up during a shutdown, standby: not tried |

## Apps

| | Result |
|---|---|
| Sideload (`ihu try`, `ihu install`) | the tile appears, QtArbiter starts the program, it draws, takes touches, goes full screen |
| The unit's own installer | installs a USB VBF (DATA-pack shape) with `--keep`; the app is there at the next start. The "deployment" shape reported from real 3.2 cars, and a repeat with the same version letters: not tried |
| Stopwatch, Jelly, Boink, NES Player (picture and tone), DIM Test, the Slint showcase (internet test passes in `filtered`) | run |
| Files | runs: browsing, copying, folders, an inventory of the unit. Pictures on a stick are refused by the unit's own Qt (a rule on allowed folders, **read**), so a car should do the same |
| Android Auto+ | 3.8.31 (aaayd's `beta` `4ec5e53`, `build.py package`) opens with `./ihu try`: its first page, Settings and Log pages draw and take touches, and it asks the car for the driver display, the sound and calls (**PC**, 2027-01-01, one run). With `--phone` (below) it connects to a real phone's head unit server and goes through all seven steps of its first page (**PC**, 2027-01-01, one run, a Xiaomi MI 6 with Android Auto 18.1 on the cable): the page then says "Connected, but there is no picture". The unit's video decoder takes the port settings and fails at its first buffer (`[video] buffer 0 of port 0: 80001001`, then error `8000100a`): because the decoder's drivers are never loaded here: the unit's camera driver loads them after a PowerUp that a start without snapshot does not give, and behind them the decoder's hardware has no model (`notes/video-decoder.md`). Loaded by hand (`test/drivers`) all four load, since the machine answers the decoder's identity; the decoder then starts and reports `8000100b` at the first data, because the hardware version it reads is 0; with a made-up version (`IHU_VCPVER`) it reads the stream's header and hands the first picture to the hardware, which does not answer. **With our stand-in for the decoder library (`standin/uvcs_dec`) the phone's picture is on the unit's screen** (PC, a trial build of the app that loads the drivers and the library; `notes/video-decoder.md`, "A picture"); sound, turns and the driver display's map with a phone: not tried |
| A phone for Android Auto+ (`--phone`) | the unit reaches, at the modem's address 198.18.32.1, this PC's port 5277 and no other; `adb forward tcp:5277 tcp:5277` leads on to a phone on the cable. The app needs `wireless = 1` and `phone_address = 198.18.32.1` (a stick with `AAProdigy/settings.txt`). Linux with `passt` only; not in the settings file, the panel or the MCP server. With a Pixel 10 (Android 17, Android Auto 18.2, unlocked) and the trial build: Google Maps on the unit's screen, 30 pictures a second, a touch followed within 20 ms at the decoder (**PC**, measured with taps; sound, the microphone and the driver display's map not tried). The app's setting `driver_display_map = 0` is needed: with that map on the app crashed at the start of two sessions of three. A locked phone (an MI 6) stays at "check your phone". | over the cable as a car does it (USB): no pass-through |
| The two libraries apps need | the real ones, in `libs/`; where they lie on a real unit was never seen |

## The car around it

| Stand-in | Answers | Does not |
|---|---|---|
| Vehicle processor | the link, the start chain, speed and gear (driving restriction from 7 km/h on this unit), clock, night, dimmer, car mode, doors, tyres, range, the sound-source switch, five requests the unit waits on, the shutdown. **The trip computer's counters** (metres, fuel, time) and the odometer while the car drives: the unit's own "Driver performance" screen counted 2.3 km and a minute as driven (one run). Low-fuel flags, average speed, range in miles: sent, the unit logs nothing of them | most of about 180 commands. **No fuel level and no outside temperature exist as messages** (`notes/car-values.md`, read). A new trip, what an app gets of the trip, the head-up display's settings `B600`..`B603`: not tried or not answered; two of our values disagree with another author's list (gear answer, "doors closed") and were not changed |
| Modem (VCM) | position with heading and speed along a route, Wi-Fi mode, the Wi-Fi scan-and-connect sequence, download status, the gateway announcement | about 85 of 90 operations: SIM and signal, "online" state, Wi-Fi disconnect, hotspot, telematics, diagnostics (TCP 13400). Any Wi-Fi password is accepted |
| Network gate (`filtered`) | names on the allow list; TCP to them; everything else refused and logged. Switched on and off in a running unit (`ihu internet`, the panel's switch), on Linux with `passt` and without it (a second QEMU carries the packets) | a connection to a bare address was never seen refused (the rule is written); long downloads and hours of running not tried; the panel's Allow button on a refused name not clicked |
| The driver display's files, imported | `.vbf` files, one `.zip` or a folder give the same libraries, byte for byte (Linux and a Mac, command line) | the panel's chooser with several files; an import while the display's view is open |

## The driver display

| | Result |
|---|---|
| Video output (640x480) | shown and saved; an app's drawing on surface 1 appears there |
| Messages from the unit | sound area, turn-by-turn, full app screens, notifications: read to the last byte and answered. Item update and hit list were never seen from the unit |
| Steering-wheel choices | reach the unit; choosing a media row launches that app or source |
| An app's own content | four "now playing" lines, only while the app has the car's sound (`AudioPriority = 0`); a row in the Media menu with category 1. An app's item list goes nowhere on this firmware (**read**, and nothing arrived) |
| The real look (`ihu-dim`) | dials, gear, trip, tell-tales, cruise, start-up sweep, what plays, map view, notification template 21, the app menu. Not: other notification templates, fades, languages, the trip tab. **Never compared with a real display**; the asset set and the dump are not known to be of the same car |
| The car configuration (`car_config`, `ihu carconfig`) | the unit's own block is learned from a running unit; changed values go to the unit at each start as message `0281`, and into the copy its programs read. With `158=4` (a head-up display) the unit shows "Head-up display options" under My Car, Displays, sends `B600`..`B603` and its display manager reads 4; without it none of that (**PC**: value and messages in six runs with, the menu in one; one run without). `./ihu check` passes with it. Other parameters: not tried. In a car a new block presumably counts from the next start; here the saved copy is changed in memory instead |
| The head-up display's picture (`ihu-dim --hud`) | the driver display's second screen, 480x240, in its three layouts: speed and unit, a turn with distance and lanes, an incoming call; in layouts 2 and 3 cruise icons, set speed, time gap, distance alert. Beside a running unit the speed is the unit's, in a window and inside the panel (**PC**, one run each). The turn and the call were only given by hand: the emulated unit has no route. Not: road signs, cruise warnings, layout 1's cruise block, the adjust and calibration pictures, fades. Rules from one reading of the display's program; **never compared with a real HUD** |

## The tool

| | Result |
|---|---|
| Commands, panel, console, MCP server | work as described in `guide.md` |
| Panel | typing was driven in two fields only (a name, the minutes), and "Switch off" and "Graphics limits" were clicked, on a hidden screen; the file choosers were never driven; the log filter is unit-tested only |
| MCP | driven through the protocol by a script, and by a real client (the official Python MCP SDK: start, tap, pictures, speed, `waitFor`, stop); not by a coding agent; `console`, `usbIn`, `put`, `pick` not called through it |
| Import | one dump, from one file and from parts; a damaged part and a non-dump are refused. A dump of another software release: never seen |

## Scope

One board (IHU 3.2, R-Car H2), one dump, one OS image. An IHU 3.0 (R-Car H1) is another machine and will not start.

## Systems

| System | State |
|---|---|
| Linux (Fedora 45, x86-64) | everything on this page; home screen in about 30 s after `machine/pgo.sh`, 35 s without |
| macOS (27.3, Apple M2 Max) | `./ihu check` 54 of 54 with one and with four processors, drawn through Metal by ANGLE; home screen in 33 s after `machine/pgo.sh` (39 to 42 s with four processors), 36 s since the Bluetooth chip is there (four: not timed again); an app sideloaded and opened, and its internet test passed in `filtered`; the driver display; panel and MCP server start. Open: a click in QEMU's own window, sound by ear. `docs/macos.md` |
| Windows (11 Pro, Core i5-14600K, Radeon RX 9060 XT) | `ihu check` 56 of 56 with one and with four processors, drawn through Direct3D 11 by ANGLE; home screen in about 42 s after `machine/pgo.sh`, 45 s without; Wi-Fi, a USB stick, a unit that remembers and its shutdown, the panel with its live screen. Open: sound, sideloading an app, traffic in `filtered`. `docs/windows.md` |

## Distribution

| What | State |
|---|---|
| The public copy (`pub/export.sh`) | 124 files, the leak scan passes; on GitHub as AYastrebov/sensus-emu, private; its build job has not run there |
| A copy of it built from nothing (new QEMU clone, set-up, build, import of the one dump, both crates' tests) | **PC**, 2026-12-29, in a temp folder on the author's PC: `./ihu check` 54 of 54 with the two libraries named, 54 of 54 with stand-ins, 53 of 54 with neither |
| `./ihu-dim import` | the one set of display update files: both libraries byte for byte as the earlier tools made them |
| Another PC, another dump, another display's files | never tried |
