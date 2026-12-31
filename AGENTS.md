# The Sensus head unit's own software in QEMU

An emulator of the Sensus IHU 3.2: QEMU machine `ihu-h2` (`machine/`, C) starts the unit's unchanged Windows CE 7
image from a user's eMMC dump; `./ihu` (`tool/`, Rust) runs and drives it; `./ihu-dim` (`dim/`, Rust) draws the driver
display. This repository is public and holds no firmware.

## Hard rules

- **Nothing of a unit goes into git**: no dump, no file made from one (`units/`, `out/`, `stalls/`, disk files, `ihu.toml`,
  `shots/`, `dim/assets/`), no decompiled code, no address or byte of an OS image, no excerpt of a unit's log beyond a
  short token, nothing that names one car. `.gitignore` covers the folders; the rule covers what you write.
- **The dump is only read.** Any work that needs the unit to write uses `--keep DIR` or a disk the tool made.
- **The unit's network stays as the settings have it.** `--net open` lets a copy of a real car reach its maker's
  servers: only on the user's word for that run. For an app's internet use, `--net filtered`.
- **Image-specific data lives in `units/NAME/image.tab`**, read at import. `dim/` holds no asset of the display and
  shares no code with `tool/`.
- **Stop only what you started**, by pid or `./ihu stop -o YOUR_FOLDER`. Use `-o DIR` for a unit of your own, so the
  user's unit in `out/` is left alone.
- **Leave `ihu.toml` as it is** in a test: the panel writes it. Run the panel with `IHU_SETTINGS=COPY` (another
  settings file) and `-o DIR`; `ihu mcp -o DIR` and `IHU_OUT=DIR` do the same for the server and for any command.

## Commands

```sh
./ihu help                          # every command and flag
./ihu doctor                        # what is missing
./ihu check                         # after a change to machine/ or tool/: 56 PASS lines, 2 min; also --smp 1 (four processors are the default)
(cd tool && cargo test --release)   # 92 passed;  (cd dim && cargo test --release): 11 passed
ninja -C build qemu-system-arm      # after an edit in machine/ (the files are linked into qemu-src)
./ihu try APP 300 [-o DIR]          # sideload an app and open it; its log lines follow
./ihu run 300 -o DIR                # a unit; then ./ihu tap|shot|log|speed|car|console ... -o DIR
```

Every command runs from this folder. A unit needs about 35 s to its home screen; `./ihu check`, `try` and `cmd` wait
by themselves. Screen coordinates are 768x1024; the taps that reach the apps view are in `docs/guide.md`, "Touch".

If the `ihu` MCP server is connected (`notes/mcp.md`), its `read` and `execute` tools do the same in one call each.

## Where to go

| Task | Start at |
|---|---|
| Use it: run, apps, disks, USB, car, network, sound, console | `docs/guide.md` |
| Is X supported? How sure is a claim? | `docs/status.md` |
| How a part works; which file models what; the run folder's files; the network addresses | `docs/architecture.md` |
| Build, checks, debugging a stop, adding a device, signal, modem answer, MCP method | `docs/development.md` |
| Anything that differs between operating systems; the macOS port; the plan for Windows | `tool/src/sys.rs`, `docs/macos.md`, `docs/windows.md` |
| A link's protocol (vehicle processor, modem, driver display, touch, sound) | the note in `notes/`; the table in `docs/architecture.md` names each |
| The driver display's drawing and rules | `dim/README.md` |
| Licences, and what comes from whom | `CREDITS.md` |

## Conventions

- Mark every claim about the unit: **PC** (seen in this emulator), **read** (from firmware code), **car**, **open**.
  A PC result is never reported as what a car does.
- A stand-in answers only what has a known answer. A guessed acknowledgement can hang the unit: leave the request
  unanswered and note it.
- When behaviour changes, update the place that describes it: `docs/status.md` for what works, the link's note for
  a protocol, `./ihu help` text for a command. 
- Report what was run and what was not; a feature built but not driven end to end is "not tried".
