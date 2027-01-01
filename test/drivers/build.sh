#!/bin/sh
# build.sh : drivers.exe, which loads the four drivers of the video path (notes/video-decoder.md)
set -e
cd "$(dirname "$0")"
# the SDK: github.com/AYastrebov/sensus-kit, in IHU_KIT (ihu.env may set it), else beside the emulator's folder
[ -f ../../ihu.env ] && . ../../ihu.env
KIT=${IHU_KIT:-../../../sensus-kit}; SDK=$KIT/OpenIHU/sdk
F="--target=thumbv7-pc-windows-msvc -mcpu=cortex-a9 -mthumb -mfpu=vfpv3-d16 -mno-unaligned-access -fno-vectorize -fno-slp-vectorize -mno-movt -O2 -ffreestanding -fno-builtin -fno-stack-protector -mno-stack-arg-probe -fshort-wchar -Wall -I$SDK/include"
mkdir -p build
for c in drivers.c $SDK/crt/crt0.c $SDK/crt/ihulib.c $KIT/host/rt64.c; do clang $F -c $c -o build/$(basename $c .c).o; done
clang --target=thumbv7-pc-windows-msvc -c $SDK/crt/entry.s -o build/entry.o
lld-link /machine:arm /filealign:0x1000 /subsystem:windows /entry:ihu_arm_entry /nodefaultlib /base:0x10000 /Brepro /merge:.rdata=.data \
  /out:build/drivers.exe build/drivers.o build/crt0.o build/ihulib.o build/rt64.o build/entry.o $SDK/lib/libihu_coredll.a $SDK/lib/coredll.lib
python3 $SDK/tools/ihu-cefix.py build/drivers.exe
python3 $SDK/tools/ihu-check.py build/drivers.exe
