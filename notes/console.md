# The console into the running unit

`./ihu console` runs Windows CE console commands in the unit that is running, in a second or two each (`./ihu cmd`
starts a unit of its own for every call, about 100 s). It is a small agent of ours inside the unit
(`console/ihucon.c`) that asks the tool for commands over UDP (`tool/src/console.rs`).

## What it needs

- **`cmd.exe` and `console.dll`** from github.com/sls13n/sensus-ihu. That repository has no licence, so the two
  files are not shipped here: clone it yourself and set the environment variable `IHU_SENSUS_IHU` to its folder.
- **The agent**, built for ARM by `console/build.sh` with the SDK of github.com/AYastrebov/sensus-kit: set
  `IHU_KIT` to that folder.

## Parts

- `console/ihucon.c` is in the package twice. As `ihucon.exe`, the tile's program, it starts `ihuserve.exe` beside
  it and ends. As `ihuserve.exe` it copies `console.dll` to `\Windows`, adds a firewall permit for UDP to port
  50023 (without it nothing leaves the program: **PC**), and then asks once a second.
- The package is "Console", PackageID `0xB7` (sensus-kit's id for trial apps, never published), with the
  Stopwatch app's icons and manifest. `ihu console install` puts it on the unit's hard disk.
- The other end is the modem stand-in (`tool/src/vcm.rs`), at 198.18.32.1, UDP port 50023.

## Messages (UDP, numbers big-endian)

| From | Bytes | Meaning |
|---|---|---|
| unit | `H` id(4) | "I am here"; id is the last command done (0: none) |
| stand-in | `C` id(4) text | the command to run; sent in answer to every `H` until an `H` names its id |
| unit | `O` id(4) piece(2) last(1) text | a piece of what the command wrote (up to 1000 bytes); the last one is empty |

A command is `cmd.exe /C <line> > \HDD3\ihucon.txt`; the file is then sent. Each line is a command of its own, so
`cd` does not last. After 60 s a command is stopped. At most 256 KiB of an answer are sent.

## Files in the run's folder

| File | Holds |
|---|---|
| `console.ask` | lines to run, appended; the stand-in takes the file away before reading it |
| `console.txt` | commands and answers |
| `console.state` | when the agent was last heard, commands taken, commands done |

## Tried (**PC**)

On a fresh disk with only the console on it: `ihu console open` tapped the tile, the agent answered, and
`dir \HDD3\Qt`, `ipconfig` and `dir \Windows\*.exe` came back in under 2 s each. From the panel: "Open console",
then "Run", with the answer in the log "Console".

Not tried: a disk with other apps on it (the taps open the first Qt app of the apps view, which is then not the
console: tap its tile yourself), four processors, a run of hours.
