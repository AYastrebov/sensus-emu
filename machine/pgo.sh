#!/bin/sh
# pgo.sh : build QEMU once more with what two starts of the unit teach the compiler about it (profile-guided
# optimisation). The start of the unit then takes about a seventh less time. Needs a unit (./ihu import DUMP) and
# a finished build (setup.sh, ninja); takes about ten minutes (a Mac: about five), in which the emulator must not be used.
# Again after a change to the machine or to QEMU: the old lesson still fits most of it, a new one fits all.
set -e
M=$(cd "$(dirname "$0")" && pwd); D=$(dirname "$M"); B=$D/build
cd "$B"
if [ "$(uname)" = Darwin ]; then
  # clang: each run leaves a file of counts, llvm-profdata (Xcode's) makes one of them, and the build reads that
  P=$B/pgo-runs; rm -rf "$P"; mkdir "$P"
  ls -d "$D"/units/*/ > /dev/null 2>&1 || { echo "no unit yet: ./ihu import DUMP first (nothing was changed)"; exit 1; }
  # whatever goes wrong from here: not the slow measuring build is left, but one with the last lesson, or with none
  back() {
    trap - EXIT; unset LLVM_PROFILE_FILE; cd "$B"
    if [ -f default.profdata ]; then to=use; else to=off; fi
    echo "pgo.sh did not get to its end: building again as before (b_pgo=$to)"
    ./pyvenv/bin/meson configure -Db_pgo=$to && ninja qemu-system-arm ||
      echo "that failed too: build/ holds a slow build; run machine/setup.sh && ninja -C build qemu-system-arm"
    exit 1
  }
  trap back EXIT
  ./pyvenv/bin/meson configure -Db_pgo=generate
  ninja qemu-system-arm
  cd "$D"
  export LLVM_PROFILE_FILE="$P/%p.profraw"
  ./ihu run 110 -o out/pgo1 > /dev/null 2>&1 & one=$!
  ./ihu run 110 --smp 4 -o out/pgo > /dev/null 2>&1 & four=$!
  wait $one || true; wait $four || true
  unset LLVM_PROFILE_FILE
  cd "$B"
  n=$(ls "$P" | wc -l)
  [ "$n" -ge 2 ] || { echo "a start left no counts (see out/pgo1, out/pgo)"; exit 1; }
  xcrun llvm-profdata merge -o new.profdata "$P"/*.profraw
  mv new.profdata default.profdata
  rm -rf "$P"
  ./pyvenv/bin/meson configure -Db_pgo=use
  ninja qemu-system-arm
  trap - EXIT
  echo "done: ./ihu bench shows the gain"
  exit 0
fi
# the program has another name on Windows
case "$(uname -s)" in MINGW*|MSYS*|UCRT*) E=.exe ;; *) E= ;; esac
find . -name '*.gcda' -delete
./pyvenv/bin/meson configure -Db_pgo=generate
ninja qemu-system-arm$E
cd "$D"
# the lessons: a start with one processor, then one with four that runs on for a while. The measuring build is
# four times slower, so bench gives up before the start is over: that is expected.
./ihu bench || true
./ihu run 240 --smp 4 -o out/pgo > /dev/null 2>&1 || true
cd "$B"
./pyvenv/bin/meson configure -Db_pgo=use
ninja qemu-system-arm$E
echo "done: ./ihu bench shows the gain"
