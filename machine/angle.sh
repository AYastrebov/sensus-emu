#!/bin/sh
# angle.sh : ANGLE for a Mac and for Windows, into angle/ one folder up: OpenGL ES 3 and EGL drawn through Metal or Direct3D 11,
# which neither system has itself. setup.sh runs it there. The two libraries are taken out of a release of Electron, which carries Chromium's build of
# them (BSD licence; the texts are put beside them); 43 is the last series that has them as files of their own. The headers
# are Khronos'. Every download is a fixed version, checked against the sum below.
set -e
D=$(cd "$(dirname "$0")/.." && pwd); A=$D/angle
V=43.10.1
EGL=aa39a34729e6d20b0b982e279c351976a5c91075
GL=6af574a14089ccfee87efe230ebcdd8742859813
OS=darwin; LIBS="*/libEGL.dylib */libGLESv2.dylib"
case "$(uname -s) $(uname -m)" in
MINGW*|MSYS*|UCRT*) OS=win32; LIBS="libEGL.dll libGLESv2.dll d3dcompiler_47.dll"
  ARCH=x64; SUM=ff9986831bf094c492caa2cfc34c0a8a769841f0973866f23f24388b8041c15a ;;
*arm64) ARCH=arm64; SUM=6f5c559b4ff713dbb87b38c28b128a2f26b824041bf1188ea8fa41f5188598ba ;;
*) ARCH=x64; SUM=e858eedb493d9280a51c17bfb29c37416a22a702d61519adce85d3bd0ead6089 ;;
esac
STAMP="electron $V $ARCH, EGL $EGL, GL $GL"; [ $OS = darwin ] || STAMP="$OS $STAMP"
# macOS has shasum, MSYS2 sha256sum
if command -v shasum > /dev/null 2>&1; then SHA="shasum -a 256"; else SHA=sha256sum; fi
[ "$(cat "$A/version" 2>/dev/null)" = "$STAMP" ] && exit 0
T=$(mktemp -d); trap 'rm -rf "$T"' EXIT
get() { curl -fsSL --retry 3 -o "$2" "$1"; }
get "https://github.com/electron/electron/releases/download/v$V/electron-v$V-$OS-$ARCH.zip" "$T/e.zip"
echo "$SUM  $T/e.zip" | $SHA -c - > /dev/null || { echo "angle.sh: the download is not the expected file" >&2; exit 1; }
mkdir -p "$T/a/lib" "$T/a/include/EGL" "$T/a/include/KHR" "$T/a/include/GLES2" "$T/a/include/GLES3"
set -f; unzip -q -j "$T/e.zip" $LIBS LICENSE LICENSES.chromium.html -d "$T/a/lib"; set +f
R=https://raw.githubusercontent.com/KhronosGroup
for f in EGL/egl.h EGL/eglext.h EGL/eglplatform.h KHR/khrplatform.h; do get "$R/EGL-Registry/$EGL/api/$f" "$T/a/include/$f"; done
for f in GLES2/gl2ext.h GLES2/gl2platform.h GLES3/gl3.h GLES3/gl3platform.h; do get "$R/OpenGL-Registry/$GL/api/$f" "$T/a/include/$f"; done
(cd "$T/a/include" && $SHA -c - > /dev/null) <<'S' || { echo "angle.sh: a header is not the expected file" >&2; exit 1; }
a7c24c828bf2e1a4dfe6511b4f4812b948a285eb54787074015896976d4da076  EGL/egl.h
210064270c19924a15452287a005d59a8af8b4414d22957c04b80649c1466d33  EGL/eglext.h
25b5391655effcf363a38fa00c3154f356a3eab3d35dc067847875513cf1e441  EGL/eglplatform.h
9afc725e9dda7c8b476e7337e75b22fa660ed462c169e203ec28c10e62f91f4c  GLES2/gl2ext.h
f5da0747540a50be5f44aad264aae45bdf157a192c40f17487dd9a2f99c71b6c  GLES2/gl2platform.h
a0e4880142bd059bd4d7446f257920b5020b8bbb0a86eb0149cbd1ea2fcf8cb0  GLES3/gl3.h
a9e060dae5a2b11c5a889b679692b7089a10a7e03ebfbb6cf28217f6e322fb08  GLES3/gl3platform.h
7b1e01aaa7ad8f6fc34b5c7bdf79ebf5189bb09e2c4d2e79fc5d350623d11e83  KHR/khrplatform.h
S
# found beside the program, wherever this folder is; a changed library has to be signed again
[ $OS = win32 ] || for l in libEGL libGLESv2; do
  chmod u+w "$T/a/lib/$l.dylib"
  install_name_tool -id "@rpath/$l.dylib" "$T/a/lib/$l.dylib" 2> /dev/null
  codesign -f -s - "$T/a/lib/$l.dylib" 2> /dev/null
done
echo "$STAMP" > "$T/a/version"
rm -rf "$A"; mv "$T/a" "$A"
echo "ANGLE is in $A ($STAMP)"
