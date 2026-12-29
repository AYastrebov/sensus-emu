#!/bin/sh
# pgo.sh : build QEMU once more with what two starts of the unit teach the compiler about it (profile-guided
# optimisation). The start of the unit then takes about a seventh less time. Needs a unit (./ihu import DUMP) and
# a finished build (setup.sh, ninja); takes about ten minutes, in which the emulator must not be used.
# Again after a change to the machine or to QEMU: the old lesson still fits most of it, a new one fits all.
set -e
M=$(cd "$(dirname "$0")" && pwd); D=$(dirname "$M"); B=$D/build
cd "$B"
find . -name '*.gcda' -delete
./pyvenv/bin/meson configure -Db_pgo=generate
ninja qemu-system-arm
cd "$D"
# the lessons: a start with one processor, then one with four that runs on for a while. The measuring build is
# four times slower, so bench gives up before the start is over: that is expected.
./ihu bench || true
./ihu run 240 --smp 4 -o out/pgo > /dev/null 2>&1 || true
cd "$B"
./pyvenv/bin/meson configure -Db_pgo=use
ninja qemu-system-arm
echo "done: ./ihu bench shows the gain"
