# macOS: what is prepared, and what is left to do on a Mac

State of 2026-12-29: **nothing here was run on a Mac.** The emulator runs on Linux. This page says what was changed
so that a port is a short job, what was checked on Linux and how, and the steps left for whoever sits at a Mac.
An Apple-silicon Mac gets no shortcut from its ARM processor: the unit is 32-bit ARMv7 with devices we model, and
that runs translated everywhere.

## Prepared, and checked on Linux

| What | Before | Now | How it was checked on Linux |
|---|---|---|---|
| Partition tables | `sfdisk` (Linux only) | own code, `tool/src/mbr.rs` | a test compares its bytes with `sfdisk`'s for the hard disk's layout; `./ihu check` 54 of 54 on a disk made so; all nine volumes mount |
| File systems | `mkfs.vfat` (Linux only) | `mformat` of mtools (Homebrew has it) | the same check; Stopwatch installed and opened on such a disk; a stick made so mounts as `\UH10` |
| Copying a disk or a dump | GNU `cp --reflink`, `chmod`, `truncate` | Rust (`sys::copy` keeps empty stretches empty on any file system) | a test: same bytes, a 64 MiB file with two words in it takes under 8 MiB |
| A started machine ends with the tool | `prctl`, Linux only | where there is no `prctl`: a small shell guard beside the two (`sys::guard`) | `IHU_GUARD=1` uses the guard **instead of** `prctl`: the tool was killed with `kill -9`, the machine ended within 4 s and the guard after it; no guard is left after a normal end |
| Finding a running machine | `/proc/PID/cmdline` | elsewhere `ps -o command= -p PID` | a test runs both ways on Linux and compares |
| The PC's graphics | Mesa's display without a window system | without it, or with `IHU_EGL=default`: the EGL library's default display; drawing goes to pbuffers either way | `IHU_EGL=default ./ihu check`: 54 of 54, and a 3D app ran. On Linux that is still Mesa, so it shows the code path, not ANGLE |
| Window, sound | GTK, PipeWire | on a Mac: `cocoa`, `coreaudio` (`sys::WINDOW`, `sys::sound`) | only that Linux still gets what it had |
| Set-up script | GNU `sed -i`; GTK and GCC flags fixed | `awk`; window toolkit and flags by `uname` | run on a new QEMU clone on Linux, also on a tree set up before the USB hosts: same configuration as before |
| `ihu-dim` launcher | `readlink -f` | `cd` and `pwd` | run on Linux |
| Rust code for macOS | never compiled | type-checks for `aarch64-apple-darwin` | `cargo check --target aarch64-apple-darwin --no-default-features` in `tool/` and `dim/`: no error. That leaves out the panel, the MCP server and `ihu-dim`'s window, whose C parts need a Mac's compiler |

## Left to do, on a Mac

In this order; each step says what success looks like.

1. **Tools.** Xcode's command-line tools, Homebrew: `ninja meson pkg-config glib pixman libepoxy libslirp mtools
   imagemagick llvm rust`. `llvm` gives `clang` with the Windows target, `ld.lld` and `llvm-objcopy` for
   `console/build.sh` and `test/*/build.sh`.
2. **QEMU without graphics.** `machine/setup.sh && ninja -C build qemu-system-arm`. The script takes Cocoa and plain
   `-O3` on a Mac. Then `./ihu import DUMP` and `IHU_GL=off ./ihu run 120`: the unit must reach
   `<Startup> WinMain End` in `out/ser0.txt`. This proves machine, tool, disk code and stand-ins, with a black screen.
   Likely first trouble: `--disable-pie` and `--enable-lto` are left to configure's defaults there; a flag that
   clang refuses goes into the `Darwin)` branch of `setup.sh`.
3. **`./ihu check`.** Expect the graphics points to fail and the rest to pass. A failure elsewhere is a real
   difference: the guard, `ps`, mtools' version.
4. **Graphics: ANGLE.** macOS has no EGL and no OpenGL ES. ANGLE gives both (ES 3.0 over Metal), as `libEGL.dylib`
   and `libGLESv2.dylib`. Open questions, none looked into:
   - where the libraries come from (no Homebrew formula known; a Chromium build has them, or ANGLE built from source);
   - whether Homebrew's `libepoxy` has EGL in it on a Mac (`machine/ihu_gles.h` includes `epoxy/egl.h`); if not,
     build libepoxy with `-Degl=yes` against ANGLE's headers, or include ANGLE's `EGL/egl.h` and `GLES3/gl3.h`
     directly in place of epoxy in that one file;
   - how QEMU's build finds them (`--extra-cflags`, `--extra-ldflags` in `setup.sh`).
   `host_init()` in `machine/ihu_gles.h` already takes the default display when Mesa's is not there. Success: the
   home screen in `./ihu shot`, then `./ihu check` 54 of 54.
   Expect differences in what the unit's programs may use: extensions and texture formats ANGLE lacks
   (`./ihu run` with `IHU_GLLOG=2000` names the calls), and speed, as every frame is read back.
5. **Window and sound.** `./ihu run 300 --window`: touches must land where they are made (Cocoa scales on Retina
   screens). `./ihu tone --sound on`: CoreAudio. `IHU_SOUND_SINK` has no meaning there.
6. **The parts with C in them.** `cargo build --release` in `tool/` (the panel: Slint; the MCP server: QuickJS) and
   `dim/` (the window: minifb). All three name macOS as supported; none was built there.
7. **Filtered internet.** `passt` is a Linux program, so `--net filtered` answers with an error on a Mac. A
   replacement has to carry TCP for the gate in `tool/src/gate.rs`: QEMU's own user network behind the gate, or a
   relay in the tool. Not designed.
8. **Speed.** `machine/pgo.sh` is GCC's profile-guided build; clang's works differently (`-fprofile-generate`,
   `llvm-profdata merge`, `-fprofile-use`). How much it gains on a Mac is unknown.

## For whoever does it

- Everything that differs between systems is in `tool/src/sys.rs`; a new difference goes there, with `cfg!` and a
  note "not run" until it was.
- `IHU_GUARD=1` and `IHU_EGL=default` exist so that the second way of each can be run on Linux. Keep them working.
- Check from Linux that the Mac side still compiles: `rustup target add aarch64-apple-darwin`, then
  `cargo check --release --target aarch64-apple-darwin --no-default-features` in `tool/` and in `dim/`.
- When a step above is done, say so here and in `docs/status.md`, with what was run.
