# How the emulator is built

One idea runs through all of it: **the unit's software is never changed.** The OS image starts as it lies in the
dump. Everything it expects around it is given by a **stand-in**: a model of ours that answers as the real part
would, as far as the unit asks. A stand-in is built from what the unit's own code does with the part (read from the
decompiled firmware), then corrected by what the running unit logs.

```
                         PC
 ┌───────────────────────────────────────────────────────────────────────┐
 │  ./ihu (tool/, Rust)                                                  │
 │   run · check · try · panel · mcp · console · disks · usb             │
 │   stand-ins on the unit's network:                                    │
 │     modem (VCM) 198.18.32.1  ·  driver display (DIM) 198.18.24.1      │
 │     gate to the internet (filtered)            ·  console port       │
 │        ▲ Ethernet frames (a socket)        ▲ files in the run folder  │
 │  ┌─────┴──────────────────────────────────┴────────────────────────┐  │
 │  │ QEMU 11.1, machine "ihu-h2" (machine/, C)                       │  │
 │  │  R-Car H2: 4 x Cortex-A15, RAM, GIC, timers, serial ports       │  │
 │  │  eMMC (the dump, read-only) · SATA disk (hdd.img) · serial flash│  │
 │  │  display unit · Ethernet + switch + PHY · 3 USB hosts · sound   │  │
 │  │  stand-ins inside: vehicle processor · touch link · video link  │  │
 │  │  graphics: the unit's OpenGL ES calls ──► the PC's OpenGL ES    │  │
 │  │  ┌───────────────────────────────────────────────────────────┐  │  │
 │  │  │ the unit's own Windows CE 7 image, unchanged              │  │  │
 │  │  │ kernel, drivers, HMIManager, QtArbiter, Navi, 39 processes│  │  │
 │  │  └───────────────────────────────────────────────────────────┘  │  │
 │  └─────────────────────────────────────────────────────────────────┘  │
 │  ./ihu-dim (dim/, Rust): the driver display drawn from its own assets │
 └───────────────────────────────────────────────────────────────────────┘
```

## The machine (`machine/`)

`setup.sh` links these files into `qemu-src/hw/arm`, adds one line each to QEMU's `meson.build` and `Kconfig`, and
applies nine small patches to QEMU itself. Each file's head comment says what the part is and how the unit uses it.

| File | The part | Notes |
|---|---|---|
| `ihu_h2.c` | the board: memory map (RAM at `0x40000000`, devices from `0xe6000000`, board logic at `0x18000000`), interrupt controller, clocks, eMMC, serial flash, DMA, the RAM disk, the boot hand-over, four processors | includes all the others |
| `ihu_tab.h` | reads a unit's `image.tab`: the addresses inside the one OS image that the machine must know | so that no address of any image is compiled in |
| `ihu_gl.h`, `ihu_gles.h` | graphics: traps at the entry points of the unit's EGL and OpenGL ES libraries; each call runs on the PC's OpenGL ES 3 | the unit's GPU (PowerVR G6400) is not modelled at all |
| `ihu_du.h` | the display unit: planes to two QEMU screens (768x1024 centre, 640x480 for the driver display) | repaints only on a new frame |
| `ihu_lvs.h` | the serial link to the centre display: where touches come from | `notes/lvs-link.md` |
| `ihu_bt.h` | the Bluetooth chip on a serial port: healthy, and no phone near | `notes/bluetooth.md` |
| `ihu_sub.h`, `ihu_subcmd.h` | the vehicle processor ("sub-CPU") on a serial port: link, answers to the unit's commands, and what the car reports unasked (speed, gear, clock, night, doors, trip counters, odometer), the shutdown | `notes/subcpu-*.md`, `notes/car-config.md` |
| `ihu_sata.h` | the SATA controller and one ATA disk | the unit sets an ATA password; it is kept and checked |
| `ihu_eth.h` | Ethernet: controller, PHY, and the switch chip the unit sets up over I2C | frames go to the tool through a socket |
| `ihu_vcp.h` | the chip's video decoder: its identity, so that its driver loads, and the requests of our stand-in for the decoder library (`standin/uvcs_dec`) | the stream goes to the tool (`vdec.rs`) over a local port, the picture comes back into the unit's memory; `notes/video-decoder.md` |
| `ihu_fdp.h` | the chip's picture converters (FDP1): a copy of a picture of two planes | the unit's decoder component sends every picture through one |
| `ihu_usb.h` | three USB hosts (QEMU's EHCI and OHCI behind the chip's bridge) | a stick on the first |
| `ihu_pad.h` | an Xbox One S pad on the first host's OHCI, following a pad of the PC or driven by a script | what `ihu pad` puts in |
| `ihu_snd.h` | sound out: three wave outputs through the audio DMA; the music output is taken | `notes/sound-chip.md` |
| `ihu_apix.h` | the video link chip to the driver display: reports "locked" | the unit asks it before it connects to the display |

**Graphics, in three steps.** (1) The unit's programs call `libEGL.dll` and `libGLESv2.dll`; the machine puts a trap
at each of their 318 entry points (from `image.tab`) and runs the call on a PC context instead: arguments are read
from the unit's memory, results written back. (2) At a swap, the finished frame is read back from the PC and written
into the window's buffer in the unit's memory. (3) The unit's own display driver shows that buffer through the
display unit, whose model composes the planes onto a QEMU screen. So the unit's window system, layers and display
driver all run for real; only the GPU is replaced.

Memory the unit has not loaded yet (Windows CE loads pages on first touch) cannot be read from outside: the trap
then makes the unit touch the page and repeats the call.

**Speed.** Windows CE switches address spaces very often, which empties QEMU's caches each time.
`qemu-speed.patch` keeps translated code across those switches (one cache per address space) and halves the flushes;
`machine/pgo.sh` rebuilds QEMU with profile data of a real start. Together: 58 s to 33 s.
`qemu-lookup.patch`: the unit also invalidates the whole TLB for single pages, some thousand times a second. A block
found before such a flush is now checked by its physical address instead of searched for. The debug ports' output goes
out by the line. Measured on a Mac only, together with one saving that is the Mac's alone: 36 s to 33 s.

## The tool (`tool/`)

One Rust program, `ihu`; `ui/panel.slint` is the panel. Every module's first comment says what it is.

| Module | What |
|---|---|
| `main.rs` | commands and flags; `ihu help` is written here |
| `conf.rs` | where things are, `ihu.toml`, validation, lock files |
| `unit.rs`, `rom.rs` | import: find the OS images in a dump, unpack (LZX), read the addresses the machine needs into `image.tab` |
| `qemu.rs` | start the machine with the right devices and variables; talk to a running one (touch, pictures, monitor) |
| `ops.rs` | check, bench, try, cmd, wifi, tone, doctor |
| `disk.rs` | the hard disk file: make it, put and remove packages, the two libraries |
| `usb.rs` | a USB stick from a folder, in and out of a running unit |
| `pad.rs` | the pad: in, out, press, hold |
| `vcm.rs` | the unit's network: an Ethernet endpoint in user space (ARP, ping, UDP, a small TCP), and on it the **modem stand-in** (the VCM protocol on UDP 50000: position, Wi-Fi sequence, gateway announcement) |
| `dim.rs` | the **driver display stand-in**: takes `DIMManager`'s TCP connection, reads every message, answers, keeps the state |
| `vdec.rs` | the PC's side of the video decoder: H.264 to pictures with OpenH264 (feature `video`) | the machine asks it through the port in `IHU_VDEC` |
| `sys.rs` | everything that differs between operating systems, and the only file that calls `libc` or `windows-sys` or names a system: the local lines to QEMU (sockets with a file's name; on Windows ports of 127.0.0.1), other programs by their number, signals, file locks, the shared screen file, the window and sound names for QEMU, file choosers (`docs/macos.md`, `docs/windows.md`) |
| `mbr.rs` | the partition table of a disk file, read and written by our own code |
| `gate.rs` | `filtered`: name lookups against the allow list, and TCP out (`passt`, or a second QEMU without a machine) only to addresses such an answer named |
| `drive.rs`, `car.rs` | where the car is and how fast (a route, acceleration); the messages for `ihu car` |
| `carconf.rs` | the car configuration: learned from a running unit's memory, changed values as `0281` frames for the start (`car.start`, `car.block` in the run folder) |
| `console.rs` | the console: commands to a small agent in the unit (`console/ihucon.c`) over UDP 50023 |
| `mcp.rs`, `mcp.js` | the MCP server: QuickJS runs an agent's JavaScript against the tool's functions |
| `panel.rs`, `screen.rs` | the panel's logic; the unit's screen as the machine paints it for the panel |
| `dev.rs` | work on the machine itself: which module holds an address, where the processor spins |

**The tool and the machine talk through the run folder** (`out/`, or `-o DIR`): QEMU's monitor and QMP sockets,
the Ethernet socket, and plain files. A command like `ihu speed 80` writes `speed.now`; the machine's vehicle
processor stand-in and the tool's modem stand-in both read the car's state from there, so speed, gear and position
agree. A lock file makes one unit per folder and one writer per disk.

| File in the run folder | Written by | What |
|---|---|---|
| `ser0.txt` | machine | the unit's debug port: its boot log, every program's lines |
| `io.txt`, `qemu.log` | machine | the machine's own notes: device accesses without a model, graphics warnings |
| `vcm.txt` | tool | the modem stand-in: messages, names asked for and refused, the console |
| `dim.txt`, `dim.state`, `dim/` | tool | the driver display: every message as text, the state now, pictures |
| `dim.ppm` | machine | the 640x480 output for the driver display |
| `screen.map` | machine | the unit's screen for the panel: a file both map into memory, painted at every frame in which a plane changed, only while the panel looks (`machine/ihu_du.h`, `tool/src/screen.rs`) |
| `finger.sock` | machine | a second line of QEMU's machine protocol, the panel's own for a finger that stays down on the screen, so that `ihu tap` and the MCP server still reach the unit meanwhile |
| `speed.now` | tool | the car's speed now, in 1/256 m/s |
| `console.txt`, `console.ask` | tool | console exchange |
| `usb.img`, `hdd.img` (kept or tool-made units) | tool | disks of this run |

## The unit's network

| Address | Who | Port |
|---|---|---|
| 198.18.34.1 | the unit (fixed) | |
| 198.18.32.1 | the car's modem (VCM): our stand-in | UDP 50000 the modem protocol; UDP 50023 our console |
| 198.18.24.1 | the driver display: our stand-in | TCP 50000 |
| 198.18.32.1 | with `--phone`: this PC's own port of the same number | TCP 5277 only (`vcm.rs` `PHONE_PORT`; carried by a `passt` of its own, `gate.rs` `start_to_this_pc`) |

The unit has no default route of its own: it adds one when the modem announces itself as the internet gateway,
which the stand-in does only in `filtered`.

## The driver display (`dim/`)

A separate crate, `ihu-dim`, sharing no code with `tool/`. It reads a driver display's own asset libraries (scene
trees, bitmaps, fonts, animations: Candera CGI Studio data) and draws them in software by rules read from the
display's program: which scenes show for which car state, how needles map to values, how templates are filled.
Beside a running unit it reads `dim.state`, `dim.ppm` and `speed.now` from the run folder and writes choices to
`dim.ask`. `dim/README.md` has its modules and state.

## The protocols (`notes/`)

Each note is the reading of the unit's code for one link, with what a run confirmed.

| Note | Link |
|---|---|
| `subcpu-link.md`, `subcpu-start.md`, `subcpu-messages.md`, `subcpu-car-state.md`, `subcpu-repeats.md` | the vehicle processor: framing, the start chain, speed and gear, night/mode/doors/tyres, requests the unit repeats |
| `car-values.md`, `shutdown.md` | what a driven car counts (odometer, low fuel, the trip computer's counters) and what it does not send (fuel level, outside temperature); the shutdown the car orders, step by step |
| `start-race.md` | why a start sometimes hangs: HMIManager waits for a one-shot signal of Startup and can miss it; how close it is with one processor and with four |
| `ihu32-messages.md` | another author's list of 224 vehicle-processor messages from a car, compared with ours |
| `lvs-link.md` | the centre display's serial link (touch) |
| `vcm-link.md`, `vcm-route.md` | the modem: message layout, position, Wi-Fi; how the unit gets its default route |
| `dim-link.md`, `dim-app-api.md` | the driver display: the six message types and the answers; what an app can send there |
| `sound-chip.md`, `sound-grant.md` | the sound path in the chip; how an app is given the car's sound |
| `gles-gaps.md` | what the graphics stand-in leaves out, ranked |
| `console.md`, `mcp.md` | our own console agent and MCP server |

They hold layouts and behaviour, not the unit's code: the firmware they were read from is Volvo's and no part of this.

## Why it is safe to run

- The dump is opened read-only by the machine, a kept unit works on a copy, and the tool refuses to open a dump for
  writing whatever it is told.
- Environment variables that could point the machine at a disk or a table are set by `ihu` alone; inherited ones
  are dropped.
- The network is closed unless a setting says otherwise, and the panel and the MCP server never widen it themselves.
- Tools write only disks the tool made (marked), and no command deletes a folder it did not make.
