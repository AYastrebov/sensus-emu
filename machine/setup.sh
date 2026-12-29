#!/bin/sh
# setup.sh : put our machine (the files beside this one) into the QEMU source one folder up (qemu-src), and configure a build of the ARM emulator only.
# Again after a new clone of qemu-src (v11.1.0). Build: ninja -C build qemu-system-arm, in the folder above
set -e
M=$(cd "$(dirname "$0")" && pwd); D=$(dirname "$M"); S=$D/qemu-src
for f in ihu_h2.c ihu_gl.h ihu_gles.h ihu_tab.h ihu_du.h ihu_lvs.h ihu_sub.h ihu_subcmd.h ihu_sata.h ihu_eth.h ihu_apix.h ihu_usb.h ihu_snd.h; do ln -sf ../../../machine/$f "$S/hw/arm/$f"; done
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
# one change to QEMU itself: an event sent to a sleeping processor could be lost, and one sent to a running one
# stopped it (docs/development.md)
grep -q "IHU:" "$S/target/arm/tcg/op_helper.c" || patch -d "$S" -p1 < "$M/qemu-sev.patch"
# and what that one missed on a processor that orders its memory more loosely than x86 (a file of its own, so that a
# tree set up before gets it too)
grep -q "IHU, order:" "$S/target/arm/tcg/op_helper.c" || patch -d "$S" -p1 < "$M/qemu-wfe-order.patch"
# a second one: the emulated USB stick takes a moment after a port reset, as a real one (docs/development.md)
grep -q "IHU:" "$S/hw/usb/dev-storage.c" || patch -d "$S" -p1 < "$M/qemu-usb-settle.patch"
# a third: speed (docs/architecture.md, "Speed"): a larger cache of translated code that a TLB flush does not empty, and a TLB
# flush for all processors that does not stop them all
grep -q "IHU:" "$S/accel/tcg/cputlb.c" || patch -d "$S" -p1 < "$M/qemu-speed.patch"
# a fourth, in code that only a Mac builds: macOS does not slow the unit down when its window is not in front
grep -q "IHU:" "$S/ui/cocoa.m" || patch -d "$S" -p1 < "$M/qemu-cocoa-nap.patch"
# a fifth, also for a Mac only: a taken lock is tried for a moment before macOS puts the thread to sleep
grep -q "IHU:" "$S/util/qemu-thread-posix.c" || patch -d "$S" -p1 < "$M/qemu-mac-lock.patch"
# and one more for speed: after a flush, the block found before is checked instead of searched for; on a Mac, the switch between
# writing and running translated code is made only when needed
grep -q "IHU, again:" "$S/accel/tcg/cpu-exec.c" || patch -d "$S" -p1 < "$M/qemu-lookup.patch"
mkdir -p "$D/build" && cd "$D/build"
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
  # two places to look for it: beside the program, for a moved folder; and this one, for configure's own test programs
  WINDOW=--enable-cocoa; SPEED="-O3 -I$D/angle/include"
  MORE="--extra-ldflags=-L$D/angle/lib -lEGL -lGLESv2 -Wl,-rpath,@executable_path/../angle/lib -Wl,-rpath,$D/angle/lib" ;;
*)
  WINDOW=--enable-gtk; SPEED="-O3 -fno-semantic-interposition -fprofile-partial-training -Wno-missing-profile -Wno-coverage-mismatch"; MORE="--disable-pie"
  # a compiler that makes position-independent programs by itself (Debian's, Ubuntu's) cannot link QEMU without
  # them when the whole program is optimised: there the program stays position-independent, a little slower
  if ${CC:-cc} -v 2>&1 | grep -q -- --enable-default-pie; then MORE=""; fi ;;
esac
# no bzip2: nothing here reads such disk images, and its library has another name on Debian than elsewhere, so a
# program built there would not start on Fedora
"$S/configure" --target-list=arm-softmmu --disable-docs --disable-werror --disable-guest-agent --disable-tools \
  --disable-user $WINDOW --disable-sdl --disable-vnc --disable-bzip2 --enable-slirp --enable-lto ${MORE:+"$MORE"} --disable-plugins \
  --extra-cflags="$SPEED" 2>&1 | tail -25
