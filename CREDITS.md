# Credits and licences

This emulator is free software under the GNU General Public License, version 2 or (at your option) any later version
(`LICENSE`). `machine/` is built into QEMU and follows QEMU's licence.

It contains no firmware. Volvo, Sensus and the names of the unit's programs belong to their owners; this project is
not affiliated with or endorsed by Volvo Cars. It is for testing your own apps on the software of a unit you own.

| What | From | Terms |
|---|---|---|
| The emulator the machine is built into | [QEMU](https://www.qemu.org) 11.1.0 | GPL-2.0-or-later; not included, cloned at set-up; eight small patches in `machine/*.patch` |
| The Wi-Fi scan-and-connect sequence of the modem stand-in (`tool/src/vcm.rs`, module `wifi`) | a Rust port of the state machine of [sls13n/vcm-simulator](https://github.com/sls13n/vcm-simulator) | that repository states no licence; the port is credited to its author here and will be removed on request |
| `cmd.exe`, `console.dll`, `ProcessRunner.exe`, `CopyFile.exe` for `ihu console` and `ihu cmd` | [sls13n/sensus-ihu](https://github.com/sls13n/sensus-ihu) | no licence stated; **not included**: you clone it yourself (`IHU_SENSUS_IHU`) |
| The SDK for the small programs that run in the unit (`console/`, `test/`) | [AYastrebov/sensus-kit](https://github.com/AYastrebov/sensus-kit), from [OpenIHU](https://github.com/x119/OpenIHU) (MIT) | not included (`IHU_KIT`) |
| A list of vehicle-processor messages compared in `notes/ihu32-messages.md` | [Enzo-Amorim/sensus-apps](https://github.com/Enzo-Amorim/sensus-apps), `docs/ihu32-messages.csv` | MIT |
| The shape of the MCP server (two tools that take code) | Cloudflare's "code mode" | an idea, no code |
| The carrier package's icons and manifest (`console/carrier`) | [AYastrebov/sensus-stopwatch](https://github.com/AYastrebov/sensus-stopwatch) | MIT, the same author |
| On a Mac and on Windows: OpenGL ES through Metal or Direct3D 11 | [ANGLE](https://chromium.googlesource.com/angle/angle), as built by Chromium, out of an [Electron](https://github.com/electron/electron) release; headers of the [Khronos](https://github.com/KhronosGroup) registries | BSD-3-Clause, MIT; Apache-2.0 and MIT; not included, fetched by `machine/angle.sh` |
| H.264 decoding on the PC for the unit's video decoder (`tool/src/vdec.rs`, feature `video`) | [OpenH264](https://github.com/cisco/openh264) by Cisco, through the crate [openh264](https://crates.io/crates/openh264), built from source | BSD-2-Clause |
| The register names of the picture converter (`machine/ihu_fdp.h`) | Linux's driver `rcar_fdp1.c` | names and offsets only, no code |
| Rust crates | `tool/Cargo.lock`, `dim/Cargo.lock` | each its own; Slint is used under GPL-3.0 |
