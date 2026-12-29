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
# a second one: the emulated USB stick takes a moment after a port reset, as a real one (docs/development.md)
grep -q "IHU:" "$S/hw/usb/dev-storage.c" || patch -d "$S" -p1 < "$M/qemu-usb-settle.patch"
# a third: speed (docs/architecture.md, "Speed"): a larger cache of translated code that a TLB flush does not empty, and a TLB
# flush for all processors that does not stop them all
grep -q "IHU:" "$S/accel/tcg/cputlb.c" || patch -d "$S" -p1 < "$M/qemu-speed.patch"
mkdir -p "$D/build" && cd "$D/build"
# built for speed: whole-program optimisation, no position-independent code, no plugins (a sixth off the start).
# The last three flags only matter to machine/pgo.sh, which makes it faster again; they are GCC's.
case "$(uname -s)" in
Darwin)
  # not run (docs/macos.md): Cocoa for the window, the system's clang, no profile flags
  WINDOW=--enable-cocoa; SPEED="-O3"; MORE="" ;;
*)
  WINDOW=--enable-gtk; SPEED="-O3 -fno-semantic-interposition -fprofile-partial-training -Wno-missing-profile -Wno-coverage-mismatch"; MORE="--disable-pie"
  # a compiler that makes position-independent programs by itself (Debian's, Ubuntu's) cannot link QEMU without
  # them when the whole program is optimised: there the program stays position-independent, a little slower
  if ${CC:-cc} -v 2>&1 | grep -q -- --enable-default-pie; then MORE=""; fi ;;
esac
# no bzip2: nothing here reads such disk images, and its library has another name on Debian than elsewhere, so a
# program built there would not start on Fedora
"$S/configure" --target-list=arm-softmmu --disable-docs --disable-werror --disable-guest-agent --disable-tools \
  --disable-user $WINDOW --disable-sdl --disable-vnc --disable-bzip2 --enable-slirp --enable-lto $MORE --disable-plugins \
  --extra-cflags="$SPEED" 2>&1 | tail -25
