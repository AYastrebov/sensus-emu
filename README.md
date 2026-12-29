# ihu-h2: the Sensus head unit on a PC

An emulator for the centre display of Volvo's SPA/CMA cars (the "IHU 3.2": Renesas R-Car H2, Windows CE 7, Qt 5.1,
768x1024). It starts the unit's **own, unchanged software** from a dump of a unit's eMMC, in QEMU, with stand-ins of
ours for the hardware around the processor and for the car around the unit. The home screen comes up in about 33 s,
takes touches, and runs sideloaded apps.

It is made for two things: **testing apps** without a car, and **exploring what the unit does**.

Everything it shows is **PC** evidence: what the unit's software does on this machine, not what a car does.

> **No firmware is included, and none may be added.** You bring the eMMC dump of a unit you own; it is only read.
> A dump is a copy of a real car's unit: keep it, `units/`, `out/` and your disk files to yourself, and keep the
> unit's network closed unless you mean to let that copy reach its maker's servers (`docs/guide.md`, "Network").
> Not affiliated with Volvo Cars. GPL-2.0-or-later; see `CREDITS.md`.

## A built package

Each release has a package for Linux x86_64 with the three programs built (`.github/workflows/build.yml` makes it):
unpack it and go on at `./ihu import` below. It needs no Rust and no compiler; it does need GTK 3, libepoxy, Mesa,
libslirp, PipeWire's library and `mtools`. Built on Ubuntu 24.04, not tried on other systems.

## In six commands

```sh
git clone --depth 1 -b v11.1.0 https://gitlab.com/qemu-project/qemu.git qemu-src
machine/setup.sh && ninja -C build qemu-system-arm   # once: the machine into QEMU 11.1.0, about 5 min (docs/development.md)
./ihu import /path/to/emmc-dump                      # once: a unit from your own eMMC dump; the dump is only read
./ihu doctor                                         # is everything there and fitting together
./ihu panel                                          # the window: Start, the unit's screen, the driver display, settings, tools
./ihu try path/to/your-app --window                  # sideload an app and open it, in one step
```

`./ihu help` lists every command; `./ihu check` (54 PASS lines, 2 min) says whether a change broke the start.

## What is in it

| Part | What it does | Where |
|---|---|---|
| The machine | the main board for QEMU: memory, eMMC, hard disk, display unit, Ethernet, USB, sound, touch link | `machine/` (C) |
| Graphics | the unit's OpenGL ES calls run on the PC's | `machine/ihu_gl.h`, `ihu_gles.h` |
| The car | stand-ins for the vehicle processor (speed, night, doors, clock) and the car's modem (position, Wi-Fi) | `machine/ihu_sub*.h`, `tool/src/vcm.rs`, `drive.rs`, `car.rs` |
| The driver display | what the unit sends it as texts and as video; drawn in the display's real look from its own assets | `tool/src/dim.rs`, `dim/` (`./ihu-dim`) |
| The tool | one program for all of it: run, check, sideload, disks, USB sticks, console, panel, MCP server | `./ihu`, `tool/` (Rust) |

## The documents

| For | Read |
|---|---|
| Using it: every task, by example | [`docs/guide.md`](docs/guide.md) |
| What works, what does not, how sure each statement is | [`docs/status.md`](docs/status.md) |
| How it is built: the machine, the stand-ins, the data that flows between them | [`docs/architecture.md`](docs/architecture.md) |
| Changing it: build, checks, debugging, adding a device or a car signal | [`docs/development.md`](docs/development.md) |
| macOS: what is prepared for it and what is left to do there (it runs on Linux only) | [`docs/macos.md`](docs/macos.md) |
| Coding agents | [`AGENTS.md`](AGENTS.md); the MCP server: [`notes/mcp.md`](notes/mcp.md) |
| The driver display re-created | [`dim/README.md`](dim/README.md) |
| The protocols, as read from the unit's code | [`notes/`](notes/) (list in `docs/architecture.md`) |
| Who made what, and the licences | [`CREDITS.md`](CREDITS.md) |

## What the PC needs

Linux with an OpenGL ES 3 driver that has EGL's surfaceless platform (Mesa), Rust, a C compiler and ninja for QEMU,
and `mtools`. For single features: `passt` (filtered internet), PipeWire (sound on the PC),
ImageMagick (pictures as PNG), clang and lld with the SDK of [sensus-kit](https://github.com/AYastrebov/sensus-kit)
(the console agent and the test programs). Apps also need two libraries that are not included: `libs/README.md`.
`./ihu doctor` names what is missing.

## State

One board (IHU 3.2), one dump, one author's PC. It was never started from another unit's dump, and nothing here was
compared with a car. `docs/status.md` says what was tried.
