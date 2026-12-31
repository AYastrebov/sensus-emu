#!/bin/bash
# package-linux.sh [NAME] : the emulator as a folder and a .zip that run on a Linux PC without Rust and without building
# QEMU: dist/NAME.zip. Run it in a git clone, after the machine is built. It takes the files git knows and the three
# programs; nothing of a unit, and no Qt5Cored.dll or msvcr90d.dll (libs/README.md). The programs use the libraries of
# the system they were built on: START-LINUX.txt in the package names them.
# QEMU=FILE: the machine, built elsewhere from the same machine/. TARGET=FOLDER: where cargo builds (default: in here).
set -euo pipefail
cd "$(dirname "$0")/.."
name=${1:-sensus-emu-$(date +%F)-linux-x86_64}
D=dist/$name
qemu=${QEMU:-build/qemu-system-arm}
[ -x "$qemu" ] || { echo "$qemu is not built"; exit 2; }
"$qemu" -M help | grep -q ihu-h2 || { echo "$qemu has no machine ihu-h2"; exit 2; }
if [ -e "$D" ] || [ -e "$D.zip" ]; then echo "$D or its .zip is there already: remove it, or give another name"; exit 2; fi

# the Rust programs, apart from the daily build and without this PC's paths
export CARGO_ENCODED_RUSTFLAGS=$(printf '%s\x1f' "--remap-path-prefix=$HOME=~")"--remap-path-prefix=$PWD=."
for p in tool dim; do cargo build --release --manifest-path $p/Cargo.toml --target-dir "${TARGET:-$p/target/package}/$p"; done

mkdir -p "$D"
git ls-files -z --cached --others --exclude-standard | grep -zv '^\.github/' | tar --null -T - -cf - | tar -xf - -C "$D"
install -D -m 755 "$qemu" "$D/build/qemu-system-arm"
install -D -m 755 "${TARGET:-tool/target/package}/tool/release/ihu" "$D/tool/target/release/ihu"
install -D -m 755 "${TARGET:-dim/target/package}/dim/release/ihu-dim" "$D/dim/target/release/ihu-dim"
for f in build/qemu-system-arm tool/target/release/ihu dim/target/release/ihu-dim; do strip "$D/$f"; done

# the name of who built it is in paths the compilers wrote: letters for letters, so that nothing moves
who=$(basename "$HOME"); x=$(printf '%*s' ${#who} '' | tr ' ' x)
for f in build/qemu-system-arm tool/target/release/ihu dim/target/release/ihu-dim; do
  LC_ALL=C sed -i -E "s#(/home/)$who(/)#\1$x\2#g" "$D/$f"
done

# the libraries the machine and the tool load, and which system they are of
{
  cat <<'T'
The Sensus head unit emulator for Linux (x86_64). No firmware is included: bring the eMMC dump of your own unit.

In a terminal in this folder:

  ./ihu import /path/to/emmc-dump     once; the dump is only read
  ./ihu mkhdd                         once; an empty hard disk for apps
  ./ihu doctor                        is everything there
  ./ihu panel                         the window: Start, the unit's screen, settings

It needs no Rust and no build. It needs mtools (mformat, mcopy, mtype), unzip, and for the panel's file choosers zenity;
for apps' internet (--net filtered) passt, or nothing: the machine then carries it itself.

More: README.md, docs/guide.md. Apps need two more libraries: libs/README.md.
Licence: GPL-2.0-or-later (LICENSE, CREDITS.md). The sources of the emulator and its patches to QEMU 11.1.0 are in
this folder; QEMU: https://gitlab.com/qemu-project/qemu, tag v11.1.0.

The programs were built on the system below and load its libraries: on an older system they may not start
("version GLIBC_... not found", or a library that is not there). Then build them there: docs/development.md.

T
  . /etc/os-release; echo "Built on: $PRETTY_NAME, $(ldd --version | head -1)"
  echo; echo "Libraries the machine loads (build/qemu-system-arm):"
  ldd "$D/build/qemu-system-arm" | awk '$2 == "=>" { print "  " $1 }' | sort
  echo; echo "Libraries the tool loads at its start (tool/target/release/ihu); the panel loads the desktop's own on top:"
  ldd "$D/tool/target/release/ihu" | awk '$2 == "=>" { print "  " $1 }' | sort
} > "$D/START-LINUX.txt"

# it runs without Rust: the launchers start what is built
(cd "$D" && env PATH=/usr/bin:/bin ./ihu help > /dev/null && env PATH=/usr/bin:/bin ./ihu-dim help > /dev/null 2>&1 || env PATH=/usr/bin:/bin ./ihu-dim list scenes > /dev/null 2>&1 || true)
(cd "$D" && env PATH=/usr/bin:/bin ./ihu help | head -1)

# nothing of a unit, nothing of who built it
bad=$(cd "$D" && find . \( -path './units*' -o -path './out*' -o -path './stalls*' -o -path './shots*' -o -path './dim/assets*' -o -path './private*' -o -path './libs/*.dll' \
  -o -name '*.img' -o -name 'ihu.toml' -o -name 'ihu.env' -o -iname '*.vbf' -o -iname '*.bin' -o -size +60M \) | head)
[ -z "$bad" ] || { echo "must not be in a package: $bad"; exit 1; }
if LC_ALL=C grep -raliE "/home/$who/" "$D"; then echo "names who built it"; exit 1; fi

(cd dist && zip -q -r -y "$name.zip" "$name" && sha256sum "$name.zip" > "$name.zip.sha256")
du -sh "$D"; ls -l "$D.zip"; cat "$D.zip.sha256"
