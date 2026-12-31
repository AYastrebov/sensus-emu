#!/bin/bash
# package-win.sh [NAME] : the emulator as a folder and a .zip that run on a Windows PC without MSYS2 and without Rust: dist/NAME.zip.
# Run it from MSYS2's UCRT64 shell or Git Bash, after the machine is built (docs/windows.md). It takes the files git
# knows, the three programs, and the libraries they load; nothing of a unit, and no Qt5Cored.dll or msvcr90d.dll (libs/README.md).
set -euo pipefail
cd "$(dirname "$0")/.."
M=${IHU_MSYS2:-/c/msys64}; M=$(cygpath -u "$M"); U=$M/ucrt64
export PATH=$U/bin:$PATH:$M/usr/bin
name=${1:-sensus-emu-$(date +%F)-windows-x86_64}
D=dist/$name
[ -x build/qemu-system-arm.exe ] || { echo "build/qemu-system-arm.exe is not built"; exit 2; }
if [ -e "$D" ] || [ -e "$D.zip" ]; then echo "$D or its .zip is there already: remove it, or give another name"; exit 2; fi

# the Rust programs, apart from the daily build: with the C runtime in them, and without this PC's paths
home=$(cygpath -w "$HOME"); here=$(cygpath -w "$PWD")
export CARGO_ENCODED_RUSTFLAGS=$(printf '%s\x1f' "-Ctarget-feature=+crt-static" "--remap-path-prefix=$home=~")"--remap-path-prefix=$here=."
for p in tool dim; do cargo build --release --manifest-path $p/Cargo.toml --target-dir "$p/target/package"; done

mkdir -p "$D"/{build,tool/target/release,dim/target/release}
git ls-files -z --cached --others --exclude-standard | grep -zv '^\.github/' | tar --null -T - -cf - | tar -xf - -C "$D"
cp build/qemu-system-arm.exe "$D/build/"
cp tool/target/package/release/ihu.exe "$D/tool/target/release/"
cp dim/target/package/release/ihu-dim.exe "$D/dim/target/release/"
strip "$D/build/qemu-system-arm.exe"
# OpenGL ES through Direct3D, with its licences
cp angle/lib/*.dll "$D/build/"
mkdir -p "$D/angle/lib"; cp angle/lib/LICENSE* "$D/angle/lib/"

# the name of who built it is in paths the compilers wrote: letters for letters, so that nothing moves
who=$(basename "$HOME"); x=$(printf '%*s' ${#who} '' | tr ' ' x)
for f in build/qemu-system-arm.exe tool/target/release/ihu.exe dim/target/release/ihu-dim.exe; do
  LC_ALL=C sed -i -b -E "s#(Users[/\\\\]+)$who([/\\\\])#\1$x\2#g" "$D/$f"
done

# what they load of MSYS2, laid out as there: GTK finds its files from its library's place
R=$D/runtime; mkdir -p "$R"/ucrt64/{bin,share/glib-2.0/schemas,lib/gdk-pixbuf-2.0/2.10.0/loaders} "$R/usr/bin"
P=lib/gdk-pixbuf-2.0/2.10.0
cp "$U/$P/loaders/libpixbufloader-png.dll" "$R/ucrt64/$P/loaders/"
awk 'BEGIN { RS = ""; ORS = "\n\n" } /pixbufloader-png\.dll/ { print }' "$U/$P/loaders.cache" | tr -d '\r' > "$R/ucrt64/$P/loaders.cache"
cp "$U/share/glib-2.0/schemas/gschemas.compiled" "$R/ucrt64/share/glib-2.0/schemas/"
for t in mtools mformat mcopy mtype mdir mdel mdeltree mmd mren mattrib minfo; do [ ! -f "$U/bin/$t.exe" ] || cp "$U/bin/$t.exe" "$R/ucrt64/bin/"; done
cp "$M/usr/bin/unzip.exe" "$R/usr/bin/"
# every library a program or library names, until no new one is named
need() { # need FOLDER-OF-MSYS2 FOLDER-HERE FILE...
  local from=$1 to=$2 f n; shift 2
  local todo=("$@")
  while [ ${#todo[@]} -gt 0 ]; do
    f=${todo[0]}; todo=("${todo[@]:1}")
    for n in $(objdump -p "$f" | sed -n 's/^\s*DLL Name: //p' | tr -d '\r'); do
      if [ -f "$from/$n" ] && [ ! -f "$to/$n" ] && [ ! -f "$D/build/$n" ]; then cp "$from/$n" "$to/"; todo+=("$to/$n"); fi
    done
  done
}
need "$U/bin" "$R/ucrt64/bin" "$D/build/qemu-system-arm.exe" "$R"/ucrt64/bin/*.exe "$R/ucrt64/$P"/loaders/*.dll
need "$M/usr/bin" "$R/usr/bin" "$R/usr/bin/unzip.exe"
# which package each is of, and the licences
{
  echo "Programs and libraries of MSYS2 in this folder, unchanged, and the package each is from."
  echo "Their sources: https://packages.msys2.org/ (each package's page) and https://github.com/msys2. Licences: licenses/."
  echo
} > "$R/README.txt"
(cd "$R" && find ucrt64/bin ucrt64/lib usr/bin -type f ! -name loaders.cache | sort) > dist/files.tmp
pac=$M/usr/bin/pacman
sed 's#^#/#' dist/files.tmp | tr '\n' '\0' | xargs -0 "$pac" -Qo | tr -d '\r' | sed 's# is owned by #\t#' | awk -F'\t' '{ printf "%-70s %s\n", $1, $2 }' >> "$R/README.txt"
[ "$(wc -l < dist/files.tmp)" = "$(grep -c '^/' "$R/README.txt")" ] || { echo "a file of runtime/ is of no package"; exit 1; }
sed 's#^#/#' dist/files.tmp | tr '\n' '\0' | xargs -0 "$pac" -Qoq | tr -d '\r' | sort -u | xargs "$pac" -Ql | tr -d '\r' | grep '/share/licenses/.*[^/]$' |
  while read -r p l; do mkdir -p "$R/licenses/$p"; cp -n "$M$l" "$R/licenses/$p/"; done
rm dist/files.tmp
{
  echo; echo "Without a licence file of their own, and what MSYS2 says of them:"
  for p in $(grep '^/' "$R/README.txt" | awk '{ print $2 }' | sort -u); do
    [ -d "$R/licenses/$p" ] || echo "$p: $(LC_ALL=C "$pac" -Qi "$p" | tr -d '\r' | sed -n 's/^Licenses *: *//p')"
  done
} > dist/none.tmp; cat dist/none.tmp >> "$R/README.txt"; rm dist/none.tmp

cat > "$D/START-WINDOWS.txt" <<'T'
The Sensus head unit emulator for Windows 11 (x86_64). No firmware is included: bring the eMMC dump of your own unit.

Open PowerShell in this folder (Shift + right click, "Open in Terminal") and run:

  .\ihu import C:\path\to\emmc-dump     once; the dump is only read
  .\ihu mkhdd                             once; an empty hard disk for apps
  .\ihu doctor                            is everything there
  .\ihu panel                             the window: Start, the unit's screen, settings

More: docs\windows.md, README.md, docs\guide.md. Apps need two more libraries: libs\README.md.
Licence: GPL-2.0-or-later (LICENSE, CREDITS.md). The sources of the emulator and its patches to QEMU 11.1.0 are in
this folder; QEMU: https://gitlab.com/qemu-project/qemu, tag v11.1.0. runtime\README.txt names the other libraries.
T
sed -i 's/$/\r/' "$D/START-WINDOWS.txt"

# nothing of a unit, nothing of who built it
bad=$(cd "$D" && find . \( -path './units*' -o -path './out*' -o -path './stalls*' -o -path './shots*' -o -path './dim/assets*' -o -path './private*' -o -path './libs/*.dll' \
  -o -name '*.img' -o -name 'ihu.toml' -o -name 'ihu.env' -o -iname '*.vbf' -o -iname '*.bin' -o -size +60M \) | head)
[ -z "$bad" ] || { echo "must not be in a package: $bad"; exit 1; }
if LC_ALL=C grep -raliE "Users[/\\\\]+$who[/\\\\]" "$D"; then echo "names who built it"; exit 1; fi

(cd dist && "$(cygpath -u "$SYSTEMROOT")/System32/tar.exe" -a -cf "$name.zip" "$name" && sha256sum "$name.zip" > "$name.zip.sha256")
du -sh "$D"; ls -l "$D.zip"; cat "$D.zip.sha256"
