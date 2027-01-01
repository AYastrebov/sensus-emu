# sensus-emu: the Sensus head unit on a PC

An emulator for the centre display of Volvo's SPA/CMA cars (the "IHU 3.2": Renesas R-Car H2, Windows CE 7, Qt 5.1,
768x1024). It starts the unit's **own, unchanged software** from a dump of a unit's eMMC, in QEMU (machine
`ihu-h2`), with stand-ins of ours for the hardware around the processor and for the car around the unit. The home
screen comes up in about 33 s, takes touches, and runs sideloaded apps.

![The panel: the unit's screen, the driver display and the settings](docs/img/panel.png)

It is made for two things: **testing apps** without a car, and **exploring what the unit does**.

> **No firmware is included, and none may be added.** You bring the eMMC dump of a unit you own; it is only read.
> A dump is a copy of a real car's unit: keep it, `units/`, `out/` and your disk files to yourself, and keep the
> unit's network closed unless you mean to let that copy reach its maker's servers (`docs/guide.md`, "Network").
> Not affiliated with Volvo Cars. GPL-2.0-or-later; see `CREDITS.md`. The pictures here show the unit's and the
> display's own software running in the emulator; that software is its makers'.

## What you can do with it

- **Sideload an app and see it run**: `./ihu try APPFOLDER` installs it, opens it and prints its log lines. Or
  install a VBF from an emulated USB stick, through the unit's own updater.
- **Test against the unit's graphics limits**: the emulator refuses what the unit's chip refuses (texture sizes
  and formats, samples, GLSL version) and wipes the back buffer after each frame, so an app does not pass here
  and fail in a car for those reasons.
- **Drive**: a speed and a route, so the unit restricts for driving and the position moves; its trip computer
  counts distance, fuel and time. Night, car mode, doors, tyres, range, odometer, low fuel and any other message
  of the vehicle processor.
- **Switch it off as the car does**: `ihu off` orders the unit's own shutdown; it saves, ends in order and
  switches itself off.
- **Change what the car has**: the unit's car configuration, one value at a time. With a head-up display set, the
  unit shows its head-up display options and sends that display's settings to the car.
- **See the driver display**: what the unit sends it (texts, pictures, the 640x480 map output), drawn in the
  display's own look from a display's update files, with the steering-wheel keys. The head-up display's picture,
  which the driver display makes too, is drawn the same way.
- **Plug things in**: a USB stick, in and out while the unit runs; an Xbox pad for an app that brings its driver.
- **Hear it**: the music output, granted by the unit's sound arbiter as on a car.
- **Let an app reach the internet, and nothing else**: a filtered network where only the names you list resolve.
- **Look inside**: a console in the running unit, the boot log, screenshots, logs of every stand-in.
- **Hand it to a coding agent**: an MCP server with two tools (`./ihu mcp`).

| Sideloaded apps | The compact view | The driver display's app menu |
|---|---|---|
| ![Two sideloaded apps in the unit](docs/img/apps.png) | ![The compact view](docs/img/panel-compact.png) | ![The driver display with its menu open](docs/img/driver-display.png) |

![The head-up display's picture in the panel, following the car's speed](docs/img/panel-hud.png)

Everything it shows is **PC** evidence: what the unit's software does on this machine, not what a car does. An app
that runs here can still fail in a car: [`docs/status.md`](docs/status.md) says what differs.

## Start

**From a release** (the three programs built; needs no Rust and no compiler). Take the `.zip` for your system from
the [releases](https://github.com/AYastrebov/sensus-emu/releases); each has a `START-….txt` with its steps:

| System | Package | Needs |
|---|---|---|
| Linux, x86-64 | `sensus-emu-…-linux-x86_64.zip` | Ubuntu 24.04 or a system as new (glibc 2.39); the packages below |
| macOS, Apple silicon | `sensus-emu-…-macos-arm64.zip` | macOS 15 or newer; `brew install glib pixman libslirp mtools` |
| Windows 11, x86-64 | `sensus-emu-…-windows-x86_64.zip` | nothing more: its libraries are in it |

```sh
unzip sensus-emu-*.zip && cd sensus-emu-*/
./ihu import /path/to/emmc-dump      # once: a unit from your own eMMC dump; the dump is only read
./ihu mkhdd                          # once: an empty hard disk, for apps
./ihu doctor                         # is everything there and fitting together
./ihu panel                          # the window: Start, the unit's screen, the driver display, settings, tools
```

**Linux**: the helper programs and libraries, most of which a desktop already has:

```sh
# Ubuntu 24.04 or newer:
sudo apt install mtools unzip zenity libglib2.0-0t64 libpixman-1-0 libfdt1 libepoxy0 libegl1 libgles2 libgbm1 \
  libgtk-3-0t64 libslirp0 libpipewire-0.3-0t64 libusb-1.0-0 libfontconfig1 libgl1-mesa-dri
# Fedora:
sudo dnf install mtools unzip zenity
```

The package is built in an Ubuntu 24.04 container (`.github/workflows/build.yml` does the same). One built that way
passed `./ihu check` 56 of 56 in a clean Ubuntu 24.04 container and on Fedora 45; it was not tried on an Ubuntu
desktop, nor on any other system. Its unit starts in about 34 s when the package was made with the speed build
(`machine/pgo.sh`, as the one of release 0.1.0 was), in about 36 s otherwise.

**macOS**: the package is not notarised by Apple: once, `xattr -dr com.apple.quarantine .` in its folder. Keep the
folder's path short (macOS refuses socket paths of more than about 75 characters). Its unit starts in about 35 s.

**Windows**: the commands are `.\ihu` and `.\ihu-dim`, from PowerShell or cmd; the unit starts in 42 to 45 s.
More: [`docs/windows.md`](docs/windows.md).

**From source on Linux**:

```sh
git clone --depth 1 -b v11.1.0 https://gitlab.com/qemu-project/qemu.git qemu-src
machine/setup.sh && ninja -C build qemu-system-arm   # once: the machine into QEMU 11.1.0, about 5 min (docs/development.md)
./ihu import /path/to/emmc-dump
./ihu doctor
./ihu panel
```

**On a Mac** (Apple silicon) from source, with [Homebrew](https://brew.sh) and
[rustup](https://rustup.rs) installed:

```sh
xcode-select --install               # Apple's compiler, if it is not there yet
brew install ninja meson pkg-config glib pixman libslirp dtc mtools imagemagick
rustup toolchain install stable      # Rust 1.95 or newer
git clone https://github.com/AYastrebov/sensus-emu.git && cd sensus-emu
git clone --depth 1 -b v11.1.0 https://gitlab.com/qemu-project/qemu.git qemu-src
machine/setup.sh && ninja -C build qemu-system-arm   # once; also downloads ANGLE (OpenGL ES through Metal)
./ihu import /path/to/emmc-dump
./ihu doctor
machine/pgo.sh                       # optional, 5 min: the start takes 33 s instead of about 45
./ihu panel
```

What to do when a step fails, and what does not work on a Mac: [`docs/macos.md`](docs/macos.md).

**On Windows 11** from source, with MSYS2 and Rust: [`docs/windows.md`](docs/windows.md).

Then, on all:

```sh
./ihu try path/to/your-app --window  # sideload an app and open it, in one step
./ihu-dim import /path/to/*.vbf      # once, if you have a driver display's update files (or a .zip): its own look; also in the panel
./ihu help                           # every command
./ihu check                          # 56 PASS lines, 2 min: did a change break the start
```

Apps need two libraries that are not included: [`libs/README.md`](libs/README.md).

## What is in it

| Part | What it does | Where |
|---|---|---|
| The machine | the main board for QEMU: memory, eMMC, hard disk, display unit, Ethernet, USB, sound, touch link | `machine/` (C) |
| Graphics | the unit's OpenGL ES calls run on the PC's | `machine/ihu_gl.h`, `ihu_gles.h` |
| The car | stand-ins for the vehicle processor (speed, night, doors, clock, the car configuration) and the car's modem (position, Wi-Fi) | `machine/ihu_sub*.h`, `tool/src/vcm.rs`, `drive.rs`, `car.rs`, `carconf.rs` |
| The driver display | what the unit sends it as texts and as video; drawn in the display's real look from its own assets, the head-up display's picture too | `tool/src/dim.rs`, `dim/` (`./ihu-dim`) |
| The tool | one program for all of it: run, check, sideload, disks, USB sticks, console, panel, MCP server | `./ihu`, `tool/` (Rust) |

## The documents

| For | Read |
|---|---|
| Using it: every task, by example | [`docs/guide.md`](docs/guide.md) |
| What works, what does not, how sure each statement is | [`docs/status.md`](docs/status.md) |
| How it is built: the machine, the stand-ins, the data that flows between them | [`docs/architecture.md`](docs/architecture.md) |
| Changing it: build, checks, debugging, adding a device or a car signal | [`docs/development.md`](docs/development.md) |
| macOS: how to build it there, what was run, what is open | [`docs/macos.md`](docs/macos.md) |
| Windows: how to build it there, what was run, what is open | [`docs/windows.md`](docs/windows.md) |
| Coding agents | [`AGENTS.md`](AGENTS.md); the MCP server: [`notes/mcp.md`](notes/mcp.md) |
| The driver display re-created | [`dim/README.md`](dim/README.md) |
| The protocols, as read from the unit's code | [`notes/`](notes/) (list in `docs/architecture.md`) |
| Who made what, and the licences | [`CREDITS.md`](CREDITS.md) |

## What the PC needs

A Mac: [`docs/macos.md`](docs/macos.md). Windows 11: [`docs/windows.md`](docs/windows.md). Otherwise Linux with an OpenGL ES 3 driver that has EGL's surfaceless platform (Mesa), Rust, a C compiler and ninja for QEMU,
and `mtools`. For single features: PipeWire (sound on the PC),
ImageMagick (pictures as PNG), clang and lld with the SDK of [sensus-kit](https://github.com/AYastrebov/sensus-kit)
(the console agent and the test programs). Apps also need two libraries that are not included: `libs/README.md`.
`./ihu doctor` names what is missing.

## State

One board (IHU 3.2), one dump, one author's three machines (Linux, a Mac, Windows). It was never started from another unit's dump, and nothing here was
compared with a car. Not modelled: phones (the Bluetooth chip answers, but there is no radio, and no CarPlay or
Android Auto by cable), the tuner, cameras; the navigation's own map is not drawn. `docs/status.md` says what was tried.

If you have an IHU 3.2 dump and try it, an issue with what happened is the most useful thing you can send: a second
dump is the test it needs most. Never attach a dump, a log of your unit or anything from `units/` to an issue.
