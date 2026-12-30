# macOS

It runs on a Mac, drawn by the Mac's GPU through Metal. Run on 2026-12-29 and 30 on one: Apple M2 Max, macOS 27.3, Xcode
27.3's clang 21, Rust 1.99.1. An Intel Mac was not tried (`machine/angle.sh` has its download, unused so far).

## Set up

Needs about 10 GB free, most of it for the dump (7 GB); QEMU's source and build take 0.6 GB.

1. **Apple's compiler**: `xcode-select --install`.
2. **Homebrew's packages**:
   `brew install ninja meson pkg-config glib pixman libslirp dtc mtools imagemagick`
3. **Rust 1.95 or newer** (Slint asks for it): `rustup toolchain install stable`, then `rustc --version` in this
   folder. If it still names an older one: `rustup override set stable`.
4. **The source**:

   ```sh
   git clone https://github.com/AYastrebov/sensus-emu.git && cd sensus-emu
   git clone --depth 1 -b v11.1.0 https://gitlab.com/qemu-project/qemu.git qemu-src
   ```

5. **The machine**: `machine/setup.sh && ninja -C build qemu-system-arm`. The script patches QEMU, puts ANGLE into
   `angle/` (121 MB download, 26 MB kept) and runs configure; the build took 1.5 min on that Mac. Then
   `build/qemu-system-arm -M help` lists `ihu-h2`.
6. **The two libraries for apps** into `libs/`, if you have them ([`libs/README.md`](../libs/README.md)). Do it
   before the first run: they are copied onto the hard disk when it is made (later: `./ihu essential`).
7. **Your unit**: `./ihu import /path/to/emmc-dump`. The first `./ihu` builds the tool, silently, for a minute or
   two. Then `./ihu doctor` names what is missing.
8. **Try it**: `./ihu check` (55 PASS; without the libraries of step 6 one point fails), then `./ihu panel`.
9. **Faster**, if you like: `machine/pgo.sh`, about five minutes in which the emulator must not be used. The start
   then takes about 33 s instead of 45. Again after each `ninja` that built something.

After a `git pull`: `machine/setup.sh && ninja -C build qemu-system-arm` again, and `machine/pgo.sh` if you use it; the
tool rebuilds itself.

| When this happens | Do this |
|---|---|
| `rustc 1.xx is not supported by the following packages` | step 3 |
| configure: `Could not provide build dependency 'qemu.qmp'`, `SSL module is not available` | your `python3` has no TLS (often one of pyenv's). `setup.sh` takes Homebrew's instead; without one, `brew install python`, or name one: `PYTHON=/path/to/python3 machine/setup.sh` |
| `ninja: error: loading 'build.ninja'` | configure failed: read what `machine/setup.sh` printed last, and `build/meson-logs/meson-log.txt` |
| `... does not fit ... nothing of it was applied` | `qemu-src` is not QEMU 11.1.0, was changed, or holds half of a patch from an older `setup.sh`. If nothing in it is yours: delete `qemu-src`, clone it again (step 4), then step 5 |
| `pgo.sh did not get to its end` | a training start failed: its logs are in `out/pgo1` and `out/pgo`. The script has built the emulator again as it was before; a last line that says `that failed too` means it has not: do step 5 again |
| `angle.sh: the download is not the expected file` | an incomplete download or a proxy's page: run `machine/setup.sh` again |
| `... has files and is no folder of logs of ours` | give the run a folder of its own: `-o out/NAME` |

## How it differs from Linux

| What | On a Mac | Where |
|---|---|---|
| Graphics | macOS has no OpenGL ES and Homebrew's libepoxy no EGL. ANGLE gives both and draws through Metal; the unit's shaders are translated by it. Its Metal way is asked for by name; `IHU_EGL=default` leaves the choice to ANGLE. `IHU_GLLOG=5` prints who draws: `ANGLE Metal Renderer: ...` | `machine/ihu_gles.h`, `machine/angle.sh`, `setup.sh` |
| Where ANGLE comes from | Electron 43.10.1, checked by SHA-256: Chromium's build. Electron 44 and later have no separate libraries any more | `machine/angle.sh` |
| App Nap | macOS put the emulator on background priority once its window had not been in front for half a minute (thread priority 31 to 4; the home screen after more than 80 s). A patch opts out: 49 s in the same run | `machine/qemu-cocoa-nap.patch` |
| Four processors | the start took far longer than with one, and about every second one hung for ever after `NEventWatcher ... Suspend for Snapshot`. Most time went to threads that macOS puts to sleep at once on a taken lock, and the wait before a sleep in `WFE` was counted in `cpu_relax()`, which is far shorter on ARM than on x86. Both now wait a moment first. That the hang is the unit's own programs missing each other when it is too slow is read from the order in the logs, not proven | `machine/qemu-mac-lock.patch`, `qemu-wfe-order.patch` |
| An event between processors | a missing memory barrier in our `WFE`/`SEV` change could lose one on any ARM host; x86 orders it by itself. Found by reading, it was not the cause of the hang | `machine/qemu-wfe-order.patch` (applied on Linux too) |
| The network's local sockets | hold 4 KB, and a full one is an error at once (`ENOBUFS`) where Linux waits: we wait ourselves, and make our own socket larger | `sys::send_frame`, `sys::roomy` |
| Running translated code | macOS lets a thread either write such memory or run it, and QEMU switched before every block. Now only when it is needed | `machine/qemu-lookup.patch` (the rest of it is for Linux too) |
| The profile-guided build | clang's: Xcode's `llvm-profdata` puts the counts of two starts together | `machine/pgo.sh` |
| Homebrew's libraries | QEMU takes what it finds. `setup.sh` switches off what nothing here uses, so that the program needs glib, pixman and libslirp only; the workflow checks it | `machine/setup.sh` |
| Python for QEMU's configure | needs TLS; `setup.sh` looks for another one when `python3` has none (pyenv) | `machine/setup.sh` |
| Ending with the tool, finding a running unit | a guard shell, `ps` | `tool/src/sys.rs` |

## What was run

The first three rows, and `tool/`'s tests, again on 2026-12-30 with the faster build. The others were run the day before,
on the build without `qemu-lookup.patch` and `pgo.sh`, and not since.

| What | Result |
|---|---|
| `./ihu check`, and with `--smp 4` | 54 PASS each |
| eight starts with `--smp 4`, two at a time | all reached `WinMain End`, in 51 to 56 s; four more after `pgo.sh`, one at a time: 39 to 42 s |
| `./ihu bench` on an M2 Max | `WinMain End` after 32.5 and 34.3 s with `pgo.sh`; 45 to 46 s before that and `qemu-lookup.patch` (Linux: about 33 s with `pgo.sh`, 40 s without, on another PC) |
| `cargo test --release` in `tool/` and `dim/` | 83 and 10 passed |
| `./ihu try` with Stopwatch 0.1.7-beta | installed, opened, first frame, picture right |
| `./ihu run --window` | opens at 384x512 points, 768x1024 pixels on a Retina screen; the picture is right |
| the panel's screen, measured from outside it (2026-12-30) | a tap's first change 205 to 240 ms after the press, 15 to 18 pictures while a tile opens; about 25 a second in a swipe. Before: one picture a second, and a swipe sent at its end |
| `./ihu-dim import`, `render` | the display's own look |
| `./ihu panel`, `./ihu mcp` | the panel opens and is drawn right, no button was pressed; the server answers `initialize` and `tools/list` |

## Open

1. **A click in QEMU's own window.** Only clicks made by a program were tried and none arrived, which says nothing
   about real ones: Cocoa takes a click after it has seen the pointer enter the window. `./ihu tap` works.
2. **Sound.** `--sound on` starts with CoreAudio and reports nothing wrong; nobody listened, and `./ihu tone` was not
   run (it needs sensus-kit, sensus-ihu, clang and lld).
3. **Filtered internet** works without `passt`, a Linux program: a second QEMU without a machine carries the packets
   (`tool/src/gate.rs`). Tried with the Slint showcase's internet test: refused, then both sites reached after their
   names were allowed in the running unit. Long downloads were not tried.
4. **Not tried**: the panel's Start and file buttons, `ihu-dim window`, USB sticks, `ihu cmd` and `console`, 3D apps.
5. **Speed.** What is left at the top is the search for the next block of translated code (`helper_lookup_tb_ptr`) and
   reading each finished picture back from Metal (about 7 % of the processor's thread). Tried, no gain: keeping
   global pages over a change of address space (most flushes are the unit's own `TLBIALLIS`), and QEMU without
   `-fzero-call-used-regs` once `pgo.sh` has run.
6. **The package** (`.github/workflows/build.yml`, job `macos`): its steps were run by hand on this Mac on 2026-12-30 and
   the result, unpacked in another folder, passed `./ihu check`. The job itself has not run at GitHub yet, so macOS 15
   and its older clang are not tried.

A new difference between the systems goes into `tool/src/sys.rs`. `IHU_GUARD=1` and `IHU_EGL=default` run the second
way of each on Linux. `IHU_GL=off` in the environment is not passed on by `ihu`; the setting is `graphics = false`,
and the unit then stops early in its start.
