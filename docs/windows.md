# Windows

**Not ported. Nothing here was run on Windows.** This page is the plan, made on Linux on 2026-12-30 from a reading
of the code and one check that could be made here: a type-check of the Rust code for Windows, which the tool
passes since 2026-12-31. The macOS port went
the same way (`macos.md`); what was learned there is used below.

## Two ways

| Way | What it is | State |
|---|---|---|
| **A. WSL 2** | the Linux build as it is, inside Windows 11's Linux subsystem, with its window support (WSLg) | not tried. Nothing to port; the open question is whether WSL's graphics give an OpenGL ES 3 context without a window (Mesa's "surfaceless" display), which the machine asks for. `IHU_EGL=default` is the other way in |
| **B. Native** | QEMU, the machine and the tool built for Windows itself, in MSYS2 | the work this page is about |

Way A is worth an hour first: it gives a working emulator on that PC to compare against while B is made.

## What stands in the way of B (**read**, and one type-check)

### The tool (`tool/`): it compiles, and was never run

`cargo check --release --target x86_64-pc-windows-gnu --no-default-features` passes with no error, on Linux, Rust
1.97 (2026-12-31; it had 37 errors in five files the day before). The display crate (`dim/`) passes it too. Without
the default features means: without the panel and the MCP server, whose C parts need a Windows compiler.

Everything system-specific is in `tool/src/sys.rs`, each Windows branch beside its Unix one. **No Windows branch
was ever run.** What they do:

| What | On Unix | The Windows branch |
|---|---|---|
| The lines to QEMU: its monitor, its control lines (`qmp.sock`, `finger.sock`), the internet gate | sockets with a file's name, as streams | a port of 127.0.0.1 each (`tcp:127.0.0.1:PORT,server,nowait`). The tool takes a free port and writes its number into the file that is the socket on Unix, so that every other command finds the line by the same name |
| The network link between the machine and the modem's stand-in | sockets with a file's name, as single messages (`-netdev dgram`) | UDP on 127.0.0.1, the two ports in the two files (`local.type=inet,...`) |
| File locks | `File::try_lock` of Rust's library, on every system | the same |
| Asking a program to end, ending it, "is it there" | signals | `taskkill`, `tasklist` |
| A program's command line | `/proc`, `ps` | PowerShell (`Get-CimInstance Win32_Process`) |
| A copy's write permission | file modes | the read-only flag |

**Not done on Windows** (the branch compiles and does nothing, or less):

| What | Effect | A way |
|---|---|---|
| "The machine ends when we end" (`guard`) | a killed `ihu` leaves its QEMU running | a job object with "kill on close" |
| Ctrl-C (`note_signals`) | the tool ends at once; the run's files stay, the machine too (see above) | `SetConsoleCtrlHandler`, or the crate `ctrlc` |
| The unit's screen in the panel (`Shared`: a file both programs map) | the panel shows no live screen | `CreateFileMapping`, and the same in `machine/ihu_du.h` |
| Waiting on two lines at once (`wait_either`) | a 2 ms sleep instead: filtered internet works with more idle load | `WSAPoll` |
| This PC's time zone (`utc_offset`) | screenshot names in UTC | |
| File choosers | none: the path is typed | PowerShell's dialog, or the crate `rfd` |

Unix all the same, outside the Rust code:

- **The launchers** `ihu` and `ihu-dim` are `sh` scripts. In MSYS2's shell they run; for `cmd` or PowerShell an
  `ihu.cmd` is needed.
- **Outside programs**: `mtools` (`mformat`, `mcopy`, `mdir`, ...), `magick`, `unzip`, `7z`. `./ihu doctor` names
  what is missing. `passt` does not exist for Windows: filtered internet then goes through a second QEMU, as on a
  Mac.
- **Paths**: the tool hands paths to QEMU inside option strings, where a comma is doubled; a `\` and a drive
  letter's `:` were never in one.
- **Line ends**: with `core.autocrlf` on, git gives the shell scripts and patches `\r\n`, and they fail. Clone with
  `git config --global core.autocrlf false`, or add a `.gitattributes` with `* text=auto eol=lf` (it must
  come from the Linux PC's export to stay).

### The machine (`machine/`, C inside QEMU)

QEMU itself is built for Windows by its own project, in MSYS2 (the UCRT64 environment), with meson and ninja as
here. What is ours:

| What | Where | For Windows |
|---|---|---|
| `machine/setup.sh`: patches QEMU and runs `configure`; branches by `uname -s` (`Darwin`, else Linux) | `setup.sh` | a third branch for `MINGW*`/`MSYS*`: the display (`sdl` or `gtk`), the sound backend (`dsound` or `sdl`), no `-Wl` options of ELF |
| `mmap` of files: the hard disk, the serial flash, the second display's picture | `ihu_sata.h`, `ihu_h2.c` (the NOR), `ihu_du.h` | QEMU's own helpers or glib's (`g_mapped_file_new`), or a view by `CreateFileMapping`; `open`/`ftruncate` have MinGW forms |
| The real game pad (`/dev/input`, `sys/ioctl.h`) | `ihu_pad.h` | already behind a Linux check; stays off |
| OpenGL ES: EGL through `libepoxy` | `ihu_gles.h` | **ANGLE**, as on the Mac, there over Direct3D 11. The Mac's way is in the code (`machine/angle.sh` fetches ANGLE, `IHU_EGL=default` picks the display); what Windows needs is where its `libEGL.dll` and `libGLESv2.dll` come from (MSYS2 has a package of ANGLE; a Chromium or Electron download has them too) and that `libepoxy` finds them |
| Timers, files by `fopen`, environment | everywhere | portable as they are |

The seven patches to QEMU (`machine/*.patch`) touch no system-specific file except the Cocoa one, which is the
Mac's.

### Not looked into

- Whether Slint, QuickJS (the MCP server) and minifb build in MSYS2; all three name Windows as supported.
- The speed build (`machine/pgo.sh`): it is GCC's, and MSYS2's compiler is GCC, so it may work as it is.
- The test programs for the unit (`test/*/build.sh`): clang and lld exist in MSYS2.
- Sound, the window's touches, USB pass-through.

## An order to work in

Each step has a result that can be checked.

1. **Way A**, for a reference: in WSL 2 (Ubuntu 24.04), follow the README's "from source". Result: `./ihu check`,
   or the first FAIL line.
2. **MSYS2, UCRT64**: the compiler, `meson`, `ninja`, `python`, `pkgconf`, `glib2`, `pixman`, `libslirp`,
   `libepoxy`, `SDL2` or `gtk3`, `dtc`, `mtools`, `imagemagick`, `rust`, `git`, `patch`, `diffutils`. The exact
   package names were not checked: `pacman -Ss NAME`.
3. **QEMU with the machine, without graphics**: a `MINGW*` branch in `machine/setup.sh`; the three `mmap` places.
   Result: `build/qemu-system-arm.exe -M help` lists `ihu-h2`.
4. **The tool builds**: on Windows itself, `cargo build --release --no-default-features` in `tool/`. It
   type-checks from Linux; what the first real build and run show is new. A fix goes into `tool/src/sys.rs`, in
   the Windows branch, the Linux and Mac branches unchanged.
5. **A unit**: `ihu import DUMP`. It needs only files and `mtools`. Result: "unit ... is ready: image C built
   2024-02-19, 407 modules".
6. **A start without graphics**: `IHU_GL=off`, 120 s. Result: the line `<Startup> WinMain End` in `out/ser0.txt`.
   This proves machine, tool, sockets, disk code and stand-ins.
7. **`ihu check`**: the graphics points fail, the rest should pass.
8. **Graphics through ANGLE.** Result: the home screen in `ihu shot`, then `ihu check` 56 of 56, `ihu limits` 18.
9. Window and sound, the panel, the MCP server, `ihu-dim` and its window, filtered internet, the speed build.
10. A Windows job in `.github/workflows/build.yml`.

## Getting the work back

As with the Mac: the repository is generated from a working copy on the Linux PC, and the next export overwrites a
change that exists only in the repository. Work on a branch (`git switch -c windows`), push it, open a pull
request; on the Linux PC it is tested (`./ihu check` with one processor and four, the tests, `./ihu limits`,
`./ihu off`), carried into the working copy and exported again. Write into this page what was run on Windows and
what happened; a step that was built but not run is "not tried".
