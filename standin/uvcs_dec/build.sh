#!/bin/sh
# build.sh : the stand-in for uvcs_dec.dll (uvcs_dec.c), for the unit in the emulator
set -e
cd "$(dirname "$0")"
# the SDK: github.com/AYastrebov/sensus-kit, in IHU_KIT (ihu.env may set it), else beside the emulator's folder
[ -f ../../ihu.env ] && . ../../ihu.env
KIT=${IHU_KIT:-../../../sensus-kit}; SDK=$KIT/OpenIHU/sdk
F="--target=thumbv7-pc-windows-msvc -mcpu=cortex-a9 -mthumb -mfpu=vfpv3-d16 -mno-unaligned-access -fno-vectorize -fno-slp-vectorize -mno-movt -O2 -ffreestanding -fno-builtin -fno-stack-protector -mno-stack-arg-probe -fshort-wchar -Wall -Wextra"
mkdir -p build
clang $F -c uvcs_dec.c -o build/uvcs_dec.o
clang $F -c $KIT/host/rt64.c -o build/rt64.o
clang --target=thumbv7-pc-windows-msvc -c entry.s -o build/entry.o
E=""
for f in get_memory_size get_memory_size_dbg get_fixed_memory_size create_context destroy_context set_config register_dump_callback send_command; do E="$E /export:uvcs_dec_$f"; done
lld-link /machine:arm /dll /filealign:0x1000 /subsystem:windows /entry:standin_entry /nodefaultlib /base:0x10000000 /Brepro /merge:.rdata=.data \
  $E /out:build/uvcs_dec.dll build/uvcs_dec.o build/rt64.o build/entry.o $SDK/lib/libihu_coredll.a $SDK/lib/coredll.lib
python3 $SDK/tools/ihu-cefix.py build/uvcs_dec.dll
