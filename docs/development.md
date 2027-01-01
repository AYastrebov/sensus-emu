# Changing the emulator

## Build

```sh
git clone --depth 1 -b v11.1.0 https://gitlab.com/qemu-project/qemu.git qemu-src
machine/setup.sh                      # links machine/*.{c,h} into qemu-src/hw/arm, adds Kconfig and meson lines, applies 9 patches
ninja -C build qemu-system-arm        # about 5 min the first time; seconds after an edit in machine/
machine/pgo.sh                        # optional, 10 min (a Mac: 5), needs a unit: profile-guided rebuild, the start a seventh faster (a Mac: a fifth)
machine/package-linux.sh               # in a git clone, after the build: dist/sensus-emu-DATE-linux-x86_64.zip, which runs without Rust and holds no firmware (Windows: package-win.sh)
# a package runs on systems as new as the one it was built on, or newer: built in an ubuntu:24.04 container (as the job `linux` of
# .github/workflows/build.yml does: its packages, rustup, then setup.sh, ninja, package-linux.sh) it needs glibc 2.39 and ran `./ihu check` 56 of 56 in a clean Ubuntu 24.04
# container and on Fedora 45 (PC, 2026-12-31). pgo.sh works in the container too, with a dump mounted read-only: a start then takes
# 34 s on this PC (30 s for a build made on Fedora 45, which needs glibc 2.44)
./ihu doctor
```

- `machine/` files are **linked** into the QEMU tree: edit them in `machine/`, then run ninja. After a rebuild
  without `pgo.sh` the start is slower again until `pgo.sh` runs.
- `tool/` builds itself: `./ihu` rebuilds when a source is newer. `cargo build --release --no-default-features` in
  `tool/` leaves the panel (Slint) out and builds in seconds.
- `dim/` is its own crate; `./ihu-dim` rebuilds it the same way.
- `standin/uvcs_dec/build.sh` builds our `uvcs_dec.dll`, the stand-in for the unit's decoder library; it goes beside the program that uses the decoder (`notes/video-decoder.md`). `IHU_VCPLOG=N` logs the first N accesses to the decoder's and the converters' registers into `io.txt`. `IHU_VDECDUMP=1` keeps the stream the PC's decoder was given as `OUT/vdec.h264` and adds a line for each picture to `vdec.txt`; `IHU_ETHSEQ=1` lists each TCP frame the network card stores, with its checksum and its place in the ring, in `io.txt`.
- `test/drivers` loads the four drivers of the video path by hand and says how far each gets (`notes/video-decoder.md`)
- `console/build.sh` and `test/*/build.sh` build the small ARM programs with the kit's toolchain
  ([sensus-kit](https://github.com/AYastrebov/sensus-kit); name its folder in `IHU_KIT`).

The nine patches to QEMU itself: `qemu-sev.patch` (an event sent to a sleeping processor was lost: needed for four
processors), `qemu-usb-settle.patch` (a stick takes a moment after a port reset), `qemu-speed.patch` (translated
code survives the unit's address-space switches), `qemu-ohci-short.patch` (a full speed device's short packet was not
counted: the driver in the unit read 0 bytes), `qemu-wfe-order.patch` (the first one made right for ARM hosts),
`qemu-lookup.patch` (a block found before a TLB flush is checked, not searched for), `qemu-cocoa-nap.patch` and
`qemu-mac-lock.patch` (Mac only: no App Nap; a taken lock is tried for a moment before the thread sleeps), `qemu-win-links.patch` (Windows only: copies for links).

## After a change

| Changed | Run | Expect |
|---|---|---|
| `machine/` or `tool/` | `./ihu check`, and `./ihu check --smp 1` | 56 PASS lines each, 2 min |
| `tool/` | `(cd tool && cargo test --release)` | 97 passed (96 on Windows, by count; not run there since) |
| anything system-specific in `tool/` (it all goes into `src/sys.rs`: no other file calls `libc`, `windows-sys`, `std::os` or names a system) or `dim/` | `cargo check --release --no-default-features` for `aarch64-apple-darwin` and for `x86_64-pc-windows-gnu` (`rustup target add` once) | no error for either |
| `dim/` | `(cd dim && cargo test --release)` | 11 passed |
| sound | `./ihu tone` | 4 PASS |
| graphics (`machine/ihu_gl.h`, `ihu_gles.h`) | `./ihu limits` | 20 PASS |
| the vehicle processor's stand-in | `./ihu off` on a running unit | 8 PASS |
| network, modem stand-in | `./ihu wifi` | PASS, 3 min |
| speed | `./ihu bench` | about 30 s to the home screen after `pgo.sh` (Linux; a Mac: 33 s); without it 35 s (Linux), about 45 s (a Mac) |
| anything an app touches | `./ihu try` with an app you know, e.g. [sensus-stopwatch](https://github.com/AYastrebov/sensus-stopwatch) | "first frame", no exception |

`ihu check` compares the dump's hash with the import's: it also proves the dump was not written.

A test that changes `ihu.toml` (the panel does) must put it back exactly: keep a copy first.

## Finding out why the unit stops

The loop that built the emulator:

1. `./ihu run 120`, then the last lines of `./ihu log`: which program waits, what it printed last.
2. `./ihu sample`: where the processor spins; `./ihu who ADDRESS`: which module holds an address from the log.
3. Read that module in a disassembler (Ghidra reads the modules of your own unit's image) for what it waits for:
   a register, an answer on a link, a file.
4. Give it that answer in the stand-in; run again.

Tools on the way:

| Want | Use |
|---|---|
| which device addresses have no model | `--log N`, or `IHU_IOLOG=N ./ihu run ...`: the first N accesses of each, in `io.txt` |
| one device's traffic | `IHU_SUBLOG=1` (vehicle processor), `IHU_ETHLOG`, `IHU_HDDLOG`, `IHU_MMCLOG`, `IHU_DULOG`, `IHU_LVSLOG`, `IHU_NORLOG` |
| the graphics calls | `IHU_GLLOG=200` (first 200, and counts); `IHU_GLDUMP=out/gl` (shaders, frames); `IHU_GL=null` answers without drawing |
| a debugger | `./ihu run 100 -- -gdb tcp::1234 -S`, then gdb: `set architecture armv7`, `target remote :1234`, `hbreak` |
| a command in the unit | `./ihu console '...'` (running unit) or `./ihu cmd '...'` (a unit of its own) |
| a second unit beside the first | `-o OTHER_FOLDER` |
| QEMU's own time profile | `perf` on the QEMU process; attach is restricted on this PC, so start it under `perf record`. On a Mac: `sample PID 8 -file FILE` |

The variables a setting stands for (`IHU_HDD`, `IHU_TAB`, `IHU_SPEED`, ...) are set by `ihu`; values in the
environment are dropped. The debug variables above pass through.

## Adding things

**A device.** A new `machine/ihu_NAME.h` included from `ihu_h2.c`, with a head comment saying what the part is and
how the unit's driver uses it; add the file to the list in `setup.sh`. Model what the driver reads, no more. Bound
every size and address the unit names: a faulty or hostile program in the unit must not take QEMU down.

**An answer of the vehicle processor.** `machine/ihu_subcmd.h`: a `case` on the command bytes as the unit's log
prints them ("C:D801"). The layout goes into the matching `notes/subcpu-*.md` with where it was read. A request the
unit only notifies (no answer wanted) must stay unanswered: `notes/subcpu-repeats.md`.

**A car signal for `ihu car`.** `tool/src/car.rs` (the words and the message), and a control in the panel
(`ui/panel.slint`, "Network and car").

**A modem operation.** `tool/src/vcm.rs`. Answer only what has a known answer: an acknowledged but unanswered
request hangs the unit's update program until its watchdog fires. Its messages are tested against recorded exchanges.

**An MCP method.** One line in `METHODS` and one `match` arm in `tool/src/mcp.rs`; mark whether it changes anything.

**A command.** `tool/src/main.rs` (dispatch and the help text), the work in the module it belongs to.

## Rules that must hold

- **No address or byte of any OS image in `machine/` or `tool/`.** What the machine must know about an image is
  read from it at import into `units/NAME/image.tab`.
- **No picture, font or text of the driver display in `dim/`.** It reads a user's own asset libraries.
- **The dump is never written**, by any path; a new feature that needs writes works on a copy.
- **The network is never widened by a tool on its own**: `open` and `filtered` come from the user's settings or flags.
- `dim/` shares no code with `tool/`.
- Evidence marks in every note: **PC** (seen here), **read** (from code), **car**, **open**.
- A change of behaviour is written where it is described: `docs/` here and the note of the link.
