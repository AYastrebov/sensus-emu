# Windows

It runs on Windows itself, drawn by the PC's GPU through Direct3D 11. Run on 2026-12-31 on one PC: Windows 11 Pro (build
26300), Intel Core i5-14600K, 32 GB, AMD Radeon RX 9060 XT; MSYS2's GCC 16.2, Rust 1.99.1 (MSVC). WSL 2 was not tried and is
not needed.

## From a package

`sensus-emu-...-windows-x86_64.zip` holds the three programs and the libraries they need: no MSYS2, no Rust. It has no
firmware: you bring the dump of your own head unit. Unpack it to a folder you may write to, with 10 GB free, and in PowerShell there:

```powershell
.\ihu import C:\path\to\emmc-dump
.\ihu mkhdd
.\ihu doctor
.\ihu panel
```

Sideloaded apps need two libraries that are not in it: [`libs/README.md`](../libs/README.md). Put them there before `mkhdd`. The programs are not
signed: Windows may ask once before it runs them. The pictures of `ihu mcp` are attached only if ImageMagick is on the path.

Such a package is made by `machine/package-win.sh`, from a checkout that is set up as below; it goes to `dist/`.

## Set up from source

Needs about 12 GB free: the dump (7 GB), MSYS2 with its packages (2 GB), QEMU's source and build.

1. **MSYS2**: `winget install MSYS2.MSYS2`. It goes to `C:\msys64`; for another place set `IHU_MSYS2` to it.
2. **Its packages**, in the "MSYS2 UCRT64" shell:

   ```sh
   P=mingw-w64-ucrt-x86_64
   pacman -Syu        # again if it closes the shell
   pacman -S --needed git patch diffutils make flex bison unzip $P-gcc $P-pkgconf $P-meson $P-ninja $P-python \
     $P-glib2 $P-pixman $P-libslirp $P-gtk3 $P-dtc $P-mtools $P-imagemagick
   ```
3. **Rust** from [rustup.rs](https://rustup.rs), 1.95 or newer, with the Visual Studio build tools it asks for.
4. **The source**, with `git config --global core.autocrlf false` or not: `.gitattributes` keeps the line ends.

   ```sh
   git clone https://github.com/AYastrebov/sensus-emu.git && cd sensus-emu
   git clone -c core.autocrlf=false --depth 1 -b v11.1.0 https://gitlab.com/qemu-project/qemu.git qemu-src
   ```
5. **The machine**, in the UCRT64 shell: `machine/setup.sh && ninja -C build qemu-system-arm.exe`. **With `.exe`**: ninja knows
   no other name for it here. The script patches QEMU, puts ANGLE into `angle/` (152 MB download) and runs configure.
6. **The rest from PowerShell or cmd**: `.\ihu` and `.\ihu-dim` are `ihu.cmd` and `ihu-dim.cmd`, which build the programs when
   needed (the first time about three minutes).

   ```powershell
   .\ihu import C:\path\to\emmc-dump
   .\ihu doctor
   .\ihu check
   .\ihu panel
   ```
7. **Faster**, if you like: `machine/pgo.sh` in the UCRT64 shell, with `cargo` on its path (`PATH=$PATH:/c/Users/YOU/.cargo/bin`).

| When this happens | Do this |
|---|---|
| `ninja: error: unknown target 'qemu-system-arm'` | add `.exe` |
| `error while loading shared libraries` from `build/qemu-system-arm.exe` | it was started by hand outside the UCRT64 shell. `ihu` puts MSYS2's folders on its own path |
| `IHU_HDD: cannot map ...` | the disk's private copy counts as a whole (8 GB for each running unit) against memory and page file: end another unit, or let Windows manage the page file |

## How it differs from Linux

| What | On Windows | Where |
|---|---|---|
| Graphics | ANGLE as on a Mac, here over Direct3D 11, asked for by name; `IHU_EGL=default` leaves the choice to it. The same Electron release, checked by SHA-256 | `machine/ihu_gles.h`, `machine/angle.sh` |
| Our files in QEMU's tree | links need a right that few have, and MSYS2 would copy: one line there includes `machine/ihu_h2.c` from here | `machine/setup.sh` |
| QEMU's data files | configure makes links to them; a patch copies them | `machine/qemu-win-links.patch` |
| Files in memory | file mappings for `mmap` | `machine/ihu_map.h`, `sys::Shared` |
| The lines to QEMU | ports of 127.0.0.1, their numbers in the files that are sockets on Unix | `tool/src/sys.rs` |
| Asking a program to end | there is no SIGTERM: the machine and `ihu` each wait for an event `Local\ihu-end-PID` | `ihu_end_init` in `machine/ihu_h2.c`, `sys::ask_to_end` |
| Ending with the tool | a job object that ends what is in it when we are gone | `sys::guard` |
| File locks | hold everybody there, QEMU too: ours lies on one byte far behind the file's end | `sys::lock` |
| Disk files | are made sparse by asking for it | `sys::sparse` |
| mtools | refuses an offset near 4 GB in bytes (so it gets sectors) and takes a target `C:\...` for a drive of its own (so it is started in the target folder) | `sys::mtools_at`, `usb::save` |
| Programs of MSYS2 | its `ucrt64\bin` goes to the front of the tool's own path, `usr\bin` to the end | `sys::prepare` |

## What was run

| What | Result |
|---|---|
| `ihu import` | image C built 2024-02-19, 407 modules |
| `ihu check`, and with `--smp 1` | 56 PASS each |
| `ihu bench` | `WinMain End` after 41.2 and 41.9 s with `machine/pgo.sh` (about 20 min here), 44.6 s before it |
| `cargo test --release` | `tool/`: 94 passed, 1 ignored; `dim/`: 11 passed |
| a unit that remembers (`--keep`), started twice; `ihu off` on it | both starts complete; 8 PASS |
| `ihu wifi` | PASS |
| a USB stick from a folder, out, `ihu usb save` | mounted, its files read back |
| `ihu` killed by `taskkill /F` | its machine was gone within a second |
| `ihu` asked to end by its event | status 130, the run's files tidied |
| `ihu run --window` | the picture is right |
| `ihu panel` | Start, the live screen, "Apps view"; closing it ended its machine. The clicks were made by a program |
| the three file choosers | open, and close without a choice |
| `ihu mcp` | answers `initialize` and `tools/list` |
| `ihu-dim import`, `render` | the display's own look |

`IHU_GL=off`, step 6 of the old plan, cannot reach `WinMain End` on any system: without graphics the start stops early.

## Open

1. **Not tried**: sound (it is DirectSound; a start with a `.wav` file made none, the unit had played nothing), a click in QEMU's
   own window, traffic through `--net filtered` (a start with it was complete), `ihu try` with an app, `cmd`, `console`, `limits`
   and `tone` (they need sensus-kit or sensus-ihu), `ihu-dim window`, a choice made in a file chooser, Ctrl-C at a console.
2. **The job `windows`** in `.github/workflows/build.yml` (MSYS2 on the runner, then `machine/package-win.sh`) was written on
   Linux on 2027-01-01 and had not passed a run on GitHub when it was pushed. The package of release 0.1.0 was made by hand;
   it was run on the PC it was made on, with MSYS2 off the path, and on no other.
3. **A real game pad** (`/dev/input`) is Linux's; a scripted one was not tried.
4. After these changes Linux and macOS were **not** built or run again: `./ihu check` there comes first.
