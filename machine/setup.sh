#!/bin/sh
# setup.sh : put our machine (the files beside this one) into the QEMU source one folder up (qemu-src), and configure a build of the ARM emulator only.
# Again after a new clone of qemu-src (v11.1.0). Build: ninja -C build qemu-system-arm, in the folder above
set -e
M=$(cd "$(dirname "$0")" && pwd); D=$(dirname "$M"); S=$D/qemu-src
case "$(uname -s)" in
MINGW*|MSYS*|UCRT*)
  # links need a right on Windows that few have (MSYS2 copies instead, and an edit in machine/ would not be seen): one
  # line that takes the file in from here; its own headers are then found beside it
  rm -f "$S/hw/arm/ihu_h2.c"; echo '#include "../../../machine/ihu_h2.c"' > "$S/hw/arm/ihu_h2.c" ;;
*)
for f in ihu_h2.c ihu_gl.h ihu_map.h ihu_gles.h ihu_tab.h ihu_du.h ihu_lvs.h ihu_bt.h ihu_sub.h ihu_subcmd.h ihu_sata.h ihu_eth.h ihu_apix.h ihu_usb.h ihu_pad.h ihu_snd.h ihu_vcp.h ihu_fdp.h; do ln -sf ../../../machine/$f "$S/hw/arm/$f"; done ;;
esac
grep -q ihu_h2 "$S/hw/arm/meson.build" || echo "arm_common_ss.add(when: 'CONFIG_IHU_H2', if_true: files('ihu_h2.c'))" >> "$S/hw/arm/meson.build"
grep -q IHU_H2 "$S/hw/arm/Kconfig" || cat >> "$S/hw/arm/Kconfig" <<'K'

config IHU_H2
    bool
    default y
    depends on TCG && ARM
    select ARM_GIC
    select SH_TIMER
    select SERIAL_MM
    select SD
    select UNIMP
    select USB_EHCI_SYSBUS
    select USB_OHCI_SYSBUS
K
# a tree set up before the USB hosts came: add their three lines
sed -n '/^config IHU_H2$/,$p' "$S/hw/arm/Kconfig" | grep -q USB_EHCI_SYSBUS || {
  awk '/^config IHU_H2$/ { ours = 1 } { print } ours && /^    select UNIMP$/ { print "    select USB_EHCI_SYSBUS"; print "    select USB_OHCI_SYSBUS" }' "$S/hw/arm/Kconfig" > "$S/hw/arm/Kconfig.new" && mv "$S/hw/arm/Kconfig.new" "$S/hw/arm/Kconfig"
}
# change MARKER FILE PATCH: a patch goes in whole or not at all; FILE holding MARKER says that it is in
change() {
  grep -q "$1" "$S/$2" && return 0
  patch -d "$S" -p1 -N --dry-run < "$M/$3" > /dev/null || { echo "$3 does not fit $S (QEMU 11.1.0 without other changes?); nothing of it was applied"; exit 1; }
  patch -d "$S" -p1 -N < "$M/$3"
}
# one change to QEMU itself: an event sent to a sleeping processor could be lost, and one sent to a running one
# stopped it (docs/development.md)
change "IHU:" target/arm/tcg/op_helper.c qemu-sev.patch
# and what that one missed on a processor that orders its memory more loosely than x86 (a file of its own, so that a
# tree set up before gets it too)
change "IHU, order:" target/arm/tcg/op_helper.c qemu-wfe-order.patch
# a second one: the emulated USB stick takes a moment after a port reset, as a real one (docs/development.md)
change "IHU:" hw/usb/dev-storage.c qemu-usb-settle.patch
# a third: speed (docs/architecture.md, "Speed"): a larger cache of translated code that a TLB flush does not empty, and a TLB
# flush for all processors that does not stop them all
change "IHU:" accel/tcg/cputlb.c qemu-speed.patch
# a fourth: a full speed device's short packet was not counted, so a driver in the unit read 0 bytes (docs/development.md)
change "IHU:" hw/usb/hcd-ohci.c qemu-ohci-short.patch
# a fifth, in code that only a Mac builds: macOS does not slow the unit down when its window is not in front
change "IHU:" ui/cocoa.m qemu-cocoa-nap.patch
# a sixth, also for a Mac only: a taken lock is tried for a moment before macOS puts the thread to sleep
change "IHU:" util/qemu-thread-posix.c qemu-mac-lock.patch
# and one more for speed: after a flush, the block found before is checked instead of searched for; on a Mac, the switch between
# writing and running translated code is made only when needed
change "IHU, again:" accel/tcg/tb-maint.c qemu-lookup.patch
# for Windows only: configure makes links to QEMU's data files, a right few have there; a copy does as well
change "IHU:" scripts/symlink-install-tree.py qemu-win-links.patch
mkdir -p "$D/build" && cd "$D/build"
LEAN=""
# built for speed: whole-program optimisation, no position-independent code, no plugins (a sixth off the start).
# The last three flags only matter to machine/pgo.sh, which makes it faster again; they are GCC's.
case "$(uname -s)" in
Darwin)
  # Cocoa for the window, the system's clang, no profile flags; OpenGL ES comes from ANGLE (docs/macos.md)
  "$M/angle.sh"
  # configure fetches two Python packages, so it needs a Python with TLS; one of pyenv's may have none
  if [ -z "$PYTHON" ] && ! python3 -c 'import ssl' 2> /dev/null; then
    for p in "$(brew --prefix)"/bin/python3 "$(brew --prefix)"/bin/python3.[0-9]* /usr/bin/python3; do
      if "$p" -c 'import ssl' 2> /dev/null; then PYTHON=$p; export PYTHON; break; fi
    done
  fi
  # QEMU takes every library it finds; what nothing here uses stays out, so that the program needs the same few of
  # Homebrew's (glib, pixman, libslirp) wherever it was built
  for l in capstone gnutls nettle gcrypt libssh libusb usb-redir smartcard zstd lzo snappy png curses curl \
    libnfs libiscsi dbus-display spice opengl virglrenderer jack pa pipewire; do LEAN="$LEAN --disable-$l"; done
  # two places to look for it: beside the program, for a moved folder; and this one, for configure's own test programs
  WINDOW=--enable-cocoa; SPEED="-O3 -I$D/angle/include"
  MORE="--extra-ldflags=-L$D/angle/lib -lEGL -lGLESv2 -Wl,-rpath,@executable_path/../angle/lib -Wl,-rpath,$D/angle/lib" ;;
MINGW*|MSYS*|UCRT*)
  # MSYS2's UCRT64 shell (docs/windows.md): GTK for the window, DirectSound; OpenGL ES comes from ANGLE, as on a Mac, here
  # over Direct3D 11. The programs here are Windows' own and want its form of a path.
  "$M/angle.sh"
  for l in capstone gnutls nettle gcrypt libssh libusb usb-redir smartcard zstd lzo snappy png curses curl \
    libnfs libiscsi dbus-display spice opengl virglrenderer jack pa pipewire whpx; do LEAN="$LEAN --disable-$l"; done
  A=$(cygpath -m "$D/angle"); cp -p "$D"/angle/lib/*.dll "$D/build/"
  WINDOW=--enable-gtk; SPEED="-O3 -fprofile-partial-training -Wno-missing-profile -Wno-coverage-mismatch -I$A/include"
  MORE="--extra-ldflags=-L$A/lib -l:libEGL.dll -l:libGLESv2.dll" ;;
*)
  WINDOW=--enable-gtk; SPEED="-O3 -fno-semantic-interposition -fprofile-partial-training -Wno-missing-profile -Wno-coverage-mismatch"; MORE="--disable-pie"
  # a compiler that makes position-independent programs by itself (Debian's, Ubuntu's) cannot link QEMU without
  # them when the whole program is optimised: there the program stays position-independent, a little slower
  if ${CC:-cc} -v 2>&1 | grep -q -- --enable-default-pie; then MORE=""; fi ;;
esac
# no bzip2: nothing here reads such disk images, and its library has another name on Debian than elsewhere, so a
# program built there would not start on Fedora
"$S/configure" --target-list=arm-softmmu --disable-docs --disable-werror --disable-guest-agent --disable-tools \
  --disable-user $WINDOW --disable-sdl --disable-vnc --disable-bzip2 --enable-slirp --enable-lto ${MORE:+"$MORE"} $LEAN --disable-plugins \
  --extra-cflags="$SPEED" 2>&1 | tail -25
