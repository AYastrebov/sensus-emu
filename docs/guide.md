# Using the emulator

Every command runs from the emulator's folder. `./ihu` is a launcher: it rebuilds `tool/` when a source is newer, then runs it.
`./ihu help` is the full list; this guide goes by task. Flags stand before or after the command and change one
setting for that call.

- [First time](#first-time) · [Starting and stopping](#starting-and-stopping) · [The panel](#the-panel)
- [Touch and pictures](#touch-and-pictures) · [Apps](#apps) · [The hard disk](#the-hard-disk) · [USB sticks](#usb-sticks) · [A game pad](#a-game-pad)
- [The car](#the-car) · [The driver display](#the-driver-display) · [Network](#network) · [Sound](#sound)
- [Console and logs](#console-and-logs) · [For agents](#for-agents) · [Settings](#settings) · [When it goes wrong](#when-it-goes-wrong)

## First time

```sh
git clone --depth 1 -b v11.1.0 https://gitlab.com/qemu-project/qemu.git qemu-src
machine/setup.sh && ninja -C build qemu-system-arm     # about 5 min
./ihu import DUMP                                      # DUMP: a whole-eMMC image file, or the folder ihu-dump wrote
./ihu doctor
```

**A unit** is one imported dump: a folder in `units/` with the OS image the machine starts (`image.nb0`), the
addresses in it that the machine needs (`image.tab`), and where the dump lies (`unit.toml`). The emulator holds
nothing of any car by itself.

- A single dump file is used where it lies (`--copy` for a copy). It is opened read-only, and `ihu check` compares
  its hash with the import's.
- `--name NAME` names the unit (default `unit`); `--image A|B|C` takes another of the dump's OS images.
- With several units, `unit = "NAME"` in `ihu.toml` or `--unit NAME` says which one starts. `./ihu units` lists them.
- Only an IHU 3.2 (R-Car H2) dump starts. Only one dump was ever imported.

Apps need two libraries that no eMMC has (`Qt5Cored.dll`, `msvcr90d.dll`); they are in `libs/` and go onto every
disk the tool makes. A disk made before they were there gets them with `./ihu essential` (unit off).

## Starting and stopping

```sh
./ihu run 600                  # 600 s; logs in out/. Ends with a line of health; status 1 if the start failed
./ihu run 600 --window         # the screen in QEMU's window; the mouse is one finger
./ihu run 600 --smp 1          # one processor (four is the default): less of the PC, but sound has gaps and a start can hang on a busy PC
./ihu run 600 --keep my-unit   # a unit that remembers: its own eMMC copy, hard disk and flash in that folder
./ihu run 600 -o /tmp/a        # logs and sockets elsewhere: two units at once need two folders
./ihu stop                     # ends it. A unit that remembers (--keep) is switched off in order first; stop now: the plug pulled
./ihu off                      # switches it off as the car does: it saves and ends in order, about 20 s; 8 PASS lines
```

`ihu off` is the shutdown a car orders (`notes/shutdown.md`). A unit that remembers (`--keep`) knows at its next
start that it was switched off in order.

Without `--keep`, everything the unit writes is forgotten at the end: each start begins from the same state. The
home screen is up after about 33 s. The first screen may ask to update the Gracenote database or show a message;
tap it away.

## The panel

`./ihu panel` is a window for all of it:

- **Left**: the unit's screen (the mouse is the finger, from its press to its release; the picture grows with the window), buttons for the apps view, Back,
  the top view and a screenshot (PNG into `shots/`), and the car's speed.
- **Top right**: the state with the unit, network and other choices as tags, and Start/Stop. Under it the driver
  display card: one line; "Show the contents" opens the display itself, drawn by `./ihu-dim` from your display's
  files (dials, the unit's texts, its app menu), with steering-wheel keys and a Menu key. Without display files
  (tab Unit, "Driver display": its .vbf files, one .zip or a folder) it is our plain view of what the unit sent. "With the map view" switches both to the map
  layout; "In a window" opens the display at full size.
- **Tabs**, each in titled groups: Unit (which dump, import, the driver display's files, processors, window, sound), Network and car (network
  mode, allowed names, position, route; and while the unit runs: night, dimmer, car mode, doors, tyres, range, any
  message), Disks, Apps (sideload, internet for apps, the installed apps each with Remove, USB stick, console), Tools (the checks, what
  is logged), Log (the panel's output, driver display, modem, debug port, console, the boot log, with a filter word).
- **File… and Folder…** beside a path open the desktop's chooser (`zenity` on Linux); a path can always be typed.
- **Compact view** (the button beside Start, or `./ihu panel compact`): only the screen, Start/Stop, the gesture
  buttons and the speed, in a narrow window. "Full view" brings the rest back; the unit runs on.

It writes `ihu.toml`. A network with a way out to the internet is asked for each time and never saved unticked.

## Touch and pictures

```sh
./ihu tap 384 552              # a tap at x y of the 768x1024 screen
./ihu tap 720 700 60 700       # a drag: from a home tile's row, this swipe goes to the apps view
./ihu shot s.ppm               # a picture of the screen
```

Ways around the screen, as taps: open a home tile `tap 400 540`; apps view `tap 720 700 60 700` (after a tile is
open); scroll the apps `tap 400 780 400 250`; top view (settings, manual, profile) `tap 384 5 384 600`. In the apps
view the sideloaded apps stand after the unit's own, in PackageID order (six to a row is a guess: seen with two).

## Apps

An app is named by its package folder (the one with `ManifestFile.ini`), its project folder (`build/pkg` is found),
or a `.zip`.

```sh
./ihu try APP [SECONDS] [--window] [--smp 1]   # a fresh disk with only this app, a unit, a tap on its tile; then the app's log lines
./ihu install APP                              # onto the standing disk, beside the others; not while a unit runs on it
./ihu apps;  ./ihu remove 0xB6                 # what is on the disk; take one off, by PackageID or name
```

`try` is the short loop while developing: its unit and logs are in `out/try`, so `./ihu shot f.ppm -o out/try` and
`./ihu tap X Y -o out/try` reach it while it runs.

**The unit's own installer** takes a USB VBF as a car does: put the `.vbf` on a stick, start with `--keep DIR --usb
FOLDER`, and answer Yes when the unit asks (about 70 s in). The app is in the apps view at the next start.
The VBF is made with a USB packer such as [vbf-usb-pack](https://github.com/madboydwg/vbf-usb-pack).

Tried: Stopwatch, Files, NES Player, Jelly, Boink, the Slint showcase, DIM Test, and a trial app for the driver display.
Android Auto+ 3.8.31 opens and shows its pages, and with `--phone` connects to a real phone; a trial build of it shows the phone's picture (below, and `docs/status.md`).

## The hard disk

The unit has a SATA disk beside its eMMC; installed apps live on it (`\HDD3\Qt\0x<PackageID>\app`). Here it is a
file: by default `hdd.img`, made by the tool with the nine FAT32 partitions the unit mounts as `\HDD` to `\HDD9`.

```sh
./ihu disk                     # which file, its partitions, the apps on it (--disk FILE: a look at another file)
./ihu disk new [FILE]          # a new empty one; with FILE it becomes the unit's disk
./ihu disk attach FILE         # a dump of a real unit's disk: never written, the unit's writes are forgotten
./ihu disk attach FILE --copy  # a working copy of it in disks/, which may be written
./ihu disk default             # back to hdd.img
```

No dump of a real disk was ever tried.

## USB sticks

```sh
./ihu run 300 --usb my-files   # a stick is in from the start, made of that folder's files: \UH10 in the unit
./ihu usb in my-files          # into the running unit;  ./ihu usb in  puts the last one back
./ihu usb out
./ihu usb save back            # the stick's files, with what the unit and its apps wrote, into that folder
```

A folder becomes a FAT32 stick that the unit may write (`OUT/usb.img`). An image file is only read.

## A game pad

```sh
./ihu pad in                    # an Xbox One S pad; it follows the first pad of this PC, if one is plugged in (Linux)
./ihu pad in script             # one that only does what the next commands say
./ihu pad press a right 300     # A and right for 300 ms (150 if no time is named)
./ihu pad hold lx=32767         # until the next word; ./ihu pad hold alone lets go
./ihu pad out
```

The unit has no driver for a pad: its dummy driver takes it, and nothing happens until an app brings one. Buttons:
`a b x y up down left right lb rb ls rs menu view`; triggers `lt= rt=` (0 to 1023), sticks `lx= ly= rx= ry=`
(-32768 to 32767, up and right positive). Following a pad needs no root and leaves the pad with the PC.

## The car

```sh
./ihu speed 80                 # the car gains speed as a car does and drives along its route; 0 stops it
./ihu run 300 --speed 50 --route way.gpx    # from the start; a GPX track, or lines of "lat, lon"
./ihu run 300 --pos 59.33,18.07             # where it stands (default: Gothenburg)
./ihu car night on             # night off | dim 0..15 | mode 0..4 | doors open|shut | tyres KPA [x4]
./ihu car range 520            # distance to empty; `range 300 mi`, `range none`
./ihu car odometer 123456      # km; counts on while the car drives (setting `odometer` for the start)
./ihu car fuel low             # the low-fuel flags: ok | low | warn. The unit gets no fuel level at all
./ihu car average 60           # average speed; `./ihu car trip new` starts a new trip
./ihu car raw AD96 00          # any vehicle-processor message, as hex
./ihu carconfig read           # once, with the unit running: learn what its car has (kept in the unit's folder)
./ihu run 600 --car-config 158=4    # a car with a head-up display (or car_config = "158=4" in ihu.toml)
```

From 7 km/h this unit restricts for driving: tiles grey out and apps are told. The clock arrives 60 s after the
start (`clock_after`), as on a car, where it comes from the vehicle processor. Mode 4 behaves as driving and is the
default: the climate bar is filled with it.

While the car drives, the stand-in counts for the unit's trip computer: metres, fuel (the setting `fuel_use`, 7.0
l/100 km unless set), time and the odometer. The unit works its trip out of these itself; its screen "Driver
performance" in the apps view shows distance and time growing. No message carries a fuel level or the outside
temperature to the unit, so neither can be set (`notes/car-values.md`).

What the car has (a head-up display, the gearbox, the side of the wheel) is its car configuration, which the unit
saved from its own car. `car_config` changes values of it at a start: the vehicle-processor stand-in sends the
whole block with the change, as a car's does. With `158=4` the unit shows "Head-up display options" under
Settings, My Car, Displays, and sends the HUD's settings to the car (`notes/car-config.md`).

## The driver display

The unit feeds the driver display (DIM) two things, and both are visible:

- **Video**: a second output of 640x480, where the navigation draws its map and an app can draw through surface 1.
  `./ihu dim FILE.ppm` copies the picture; the machine keeps it as `OUT/dim.ppm`.
- **Screens and texts** over a network link: what plays, turn-by-turn, the app menu's screens, notifications. Our
  stand-in for the display logs them in `OUT/dim.txt` (pictures in `OUT/dim/`) and keeps the current state in
  `OUT/dim.state`.

```sh
./ihu-dim window --board live --map live    # the display in its real look, beside a running unit
./ihu-dim render out.png --board last       # one picture of what the unit sent last
./ihu dim pick ID APP ROW ACTION            # a choice at the steering wheel: ROW is the row's group, ACTION 0 moved / 1 confirmed
./ihu dim again                             # the display's request to send the screens again
```

The head-up display's picture is the driver display's work too (the HUD unit only projects it), so `ihu-dim` draws
it. In the panel, "Head-up display" in the driver display's row shows it beside the unit's screen, with its three
layouts, "As the glass gets it" (left and right swapped) and "In a window". At the command line:
`./ihu-dim window --hud --board live` beside a running unit, or by hand, `./ihu-dim render OUT.png --hud 2 --speed 87 --hud-turn "300 m|ARROW.png|LANES.png" --hud-cruise 3
--hud-set 110` (`dim/README.md` has every flag). It shows the car's speed; a turn or a call appears when the unit
sends one. For that the unit must know of a HUD: "The car has one" beside the picture (`car_config = "158=4"`,
see "The car"), and a route or a call, which the emulated unit does not have by itself.

In the `ihu-dim` window: M opens the app menu in the right dial, arrows move, Enter confirms and tells the unit.
`ihu-dim` draws nothing of its own: it needs a driver display's asset libraries, which `./ihu-dim import FILE ...`
(.vbf files, a .zip or a folder; or the panel, tab Unit) makes from that display's update files (`dim/README.md`).

What a sideloaded app can put there (`notes/dim-app-api.md`): four "now playing" lines while it
has the car's sound, and its name as a row of the Media menu when its category is 1. An item list of its own is
taken by the unit and shown nowhere.

## Network

The unit's Ethernet goes to a stand-in for the car's modem (VCM) at 198.18.32.1. Four modes (`--net`, or `network`
in `ihu.toml`):

| Mode | The unit reaches |
|---|---|
| `vcm` (default) | the modem and display stand-ins only. Nothing leaves the PC |
| `filtered` | also, by TCP, the names in `allow` (and names below them), through `passt`, or through QEMU's own user network where that is not installed (a Mac). Every other name is refused and logged in `vcm.txt`; the home network and this PC are never reachable |
| `open` | the internet |
| `closed`, `none` | QEMU's own closed network; no cable |

**`open` is a decision for each run, by the person whose dump it is.** The unit boots a real car's dump: its own programs would contact
Volvo's servers as a second copy of that car. `filtered` is the mode for testing an app's internet use.

In the panel: tab Apps, "Internet for apps". Switch it on, open your app, and what it asks for in vain is listed there
with an Allow button. The switch and the names work at once in a running unit, and for Try. The same by command:

```sh
./ihu internet on "example.org api.example.net"   # the running unit, at once; off: nothing leaves this PC
./ihu internet                 # what is so, and which names were asked for and refused
./ihu try path/to/your-app 600 --net filtered
./ihu run 600 --net filtered --allow "example.org api.example.net"
./ihu wifi                     # ticks Wi-Fi in the unit's settings and connects to the stand-in's network: PASS, 3 min
```

### A phone for Android Auto+

`--phone` lets the unit reach one port of this PC: 5277, at the modem's address. That is where Android Auto on a phone
waits for a head unit. Nothing else of this PC can be reached, and it is only for the run that has the flag.

```sh
adb forward tcp:5277 tcp:5277       # the phone on the cable; on it: Android Auto's settings, tap Version ten times, menu: Start head unit server
mkdir -p stick/AAProdigy && printf 'wireless = 1\r\nphone_address = 198.18.32.1\r\ndriver_display_map = 0\r\n' > stick/AAProdigy/settings.txt
./ihu try path/to/AndroidAutoPlus/build/pkg 300 --window --phone --usb stick
```

`vcm.txt` has a line when the unit connects (`phone: ...`); with `IHU_GATELOG=1` every frame. The phone must be
unlocked, or Android Auto waits at "check your phone". `driver_display_map = 0` switches the app's map for the driver
display off: with it on, the app crashed here at the start of two sessions of three.

The stock app connects and says that there is no picture: nobody loads the unit's video decoder drivers here, and its
decoder library drives a chip the machine does not have. A picture needs a build of the app that does two things
before it opens the decoder: load the four drivers, and load our stand-in library from its own folder
(`standin/uvcs_dec/build.sh`, then `build/uvcs_dec.dll` beside the app's program). With that the phone's screen is on
the unit's, 30 pictures a second, and touches reach the phone (PC, a Pixel 10; `notes/video-decoder.md`). The PC
decodes the stream (OpenH264, in `./ihu`).

## Graphics: the unit's limits

A PC's OpenGL takes more than the unit's chip does. So that an app cannot pass here and fail in a car, the
emulator answers and refuses as the unit: textures and renderbuffers up to 8192, 8 samples, the unit's 17
compressed formats (ETC and PVRTC; no S3TC, no ASTC), no anisotropic filtering, shaders up to GLSL ES 3.00. After
each frame the back buffer is wiped to magenta, as a unit's holds nothing an app may count on: an app that shows
magenta does not draw its whole picture every frame.

```sh
./ihu try APP                  # prints what the unit's graphics would refuse, and fails on it
./ihu try APP --pc-limits      # with the PC's limits instead, to compare (setting unit_limits = false)
./ihu limits                   # a test program asks and tries the limits in the unit: 20 PASS lines
```

What is still the PC's: `notes/gles-gaps.md`. The frame rate is the display's rhythm here as in a car (Booboink: 58 fps in both, the car by the owner's word), but an app too heavy for the unit's chip still draws in time on the PC.

## Sound

```sh
./ihu run 300 --sound on       # what the unit plays, on this PC (PipeWire; CoreAudio on a Mac)
./ihu run 300 --sound f.wav    # into a file
./ihu tone                     # a test program plays 2 s in the unit; what came out is compared: 4 PASS lines
./ihu tone one                 # the same with one processor: it shows the gaps (70 to 240 ms of silence in the 2 s)
```

Only the music output is modelled. An app that asks the car for the sound first (as on a car) is given it.

## Console and logs

```sh
./ihu log                      # the unit's boot log (its debug port); -f follows, a WORD keeps lines with it
./ihu console install          # once per disk: a tile "Console" (PackageID 0xB7); needs IHU_SENSUS_IHU, see below
./ihu console open             # after a start: taps that tile
./ihu console 'dir \HDD3\Qt'   # a cmd.exe command in the running unit, answered in about 2 s
./ihu console                  # a prompt. Each line is a command of its own: cd does not last
./ihu cmd 'dir \HDD3' 'ver'    # the same without a running unit: starts one of its own, about 100 s
```

`console` and `cmd` use `cmd.exe` and `console.dll` of [sls13n/sensus-ihu](https://github.com/sls13n/sensus-ihu), which has no
licence and is no part of the emulator: clone it and name its folder in the variable `IHU_SENSUS_IHU`. The console's
agent is built with `console/build.sh`, which needs the SDK of [sensus-kit](https://github.com/AYastrebov/sensus-kit)
(`IHU_KIT`).

The run folder (`out/`, or `-o DIR`) holds: `ser0.txt` the unit's debug port, `io.txt` the machine's own notes,
`vcm.txt` the modem stand-in (names asked, Wi-Fi, console), `dim.txt` the driver display, `console.txt`, `qemu.log`.

## For agents

`./ihu mcp` is an MCP server on stdio with two tools, `read` and `execute`, that run JavaScript against an object
`ihu` (start, touch, pictures, logs, console, car, driver display). `notes/mcp.md`.

```sh
claude mcp add ihu -- "$PWD/ihu" mcp
```

## Settings

`ihu.toml` holds them; `./ihu help settings` explains each, `./ihu settings` shows them. The panel writes the file.
A file that cannot be read, an unknown key, or a value the unit cannot have is an error before anything starts.

## When it goes wrong

| What you see | Look at |
|---|---|
| `the unit stopped in the middle of its start (its log went quiet)` | the rare start in which HMIManager misses Startup's signal (`notes/start-race.md`); with four processors (the default) it was not seen; with one (`--smp 1`) a busy PC brings it. Nothing to do: the tool starts it once more by itself (`ihu run` leaves it: `./ihu stop`, then again). That run's logs are in `stalls/DATE_TIME-stalled/`: they are the evidence, keep them |
| A command refuses to start | `./ihu doctor`; the message names the missing file or the lock ("in use": another unit has that folder or disk) |
| Black screen | wait 35 s; then the last lines of `./ihu log`, and `out/io.txt` for "ihu-gl" warnings |
| The start "did not finish" | `./ihu check`: the first FAIL line is the place; `./ihu log Exception` |
| An app's tile does nothing | `./ihu log 0x000000b6` (its PackageID): QtArbiter says why (a manifest rule broken, a missing program, a refused PackageID) |
| No app opens; `./ihu check` fails "QtArbiter cannot load IVIExtension.dll" | the two libraries are missing on the disk: put them into `libs/`, then `./ihu essential` |
| An app draws wrongly here | `notes/gles-gaps.md`: what the graphics stand-in leaves out |
| The clock shows `--:--` | it comes 60 s after the start |
| Once in many starts the unit stops early in its debugger (JITDbgr) | start again; cause unknown. Keep `out/ser0.txt` of such a start if you can: it is the log that is needed |
| `car_config` is set and the unit shows no change | `./ihu carconfig`: it says whether the unit's saved copy was found and changed |
