# Gaps of the OpenGL ES stand-in

`machine/ihu_gl.h` and `machine/ihu_gles.h` answer the 318 functions that the unit's `libEGL.dll` and
`libGLESv2.dll` export, by running each call on the PC's OpenGL ES 3 (`docs/architecture.md`, "Graphics"). This
note lists what they do not do as the unit does, ranked by how likely an app meets it.

Marks: **read** = from a count of the export list against the code and one reading of both files against
OpenGL ES 3.0 (not checked a second time, except where a line says PC); **PC** = seen with apps run in the
emulated unit.

## Gaps

| # | Gap | What an app sees | Evidence | Fix |
|---|---|---|---|---|
| 1 | Results written to a page the app never touched (`gl_write` is unchecked: `glGen*` into untouched `.bss`, `glReadPixels` and mapped buffers into fresh `malloc` memory) are lost | a name of 0, an empty read-back | **read**; whether Windows CE leaves such pages unmapped is a suspicion | small: a write fault, as reads have |
| 2 | Window multisampling: `eglChooseConfig` takes the wish, the PC surface has none, `EGL_SAMPLES` answers 0 | an app with its own EGL window has jagged edges here only (the unit offers 0, 2, 4, 8). Framebuffer multisampling works | **read** | medium |
| 3 | Limits and format lists are the PC's (`glGetIntegerv`: texture size, samples, uniform vectors; compressed formats list S3TC and take it) | passes here, fails in the car | **read** | small: clamp to the unit's (`gl_integers` has them) |
| 4 | A window's back buffer keeps its content after a swap; the unit's does not (`EGL_BUFFER_DESTROYED` is what is answered) | an app that does not redraw everything looks right here and flickers in the car | **read** | small to medium |
| 5 | `eglSwapInterval` is stored, never waited for | animation counted in frames runs at the emulator's speed (58 fps seen, so near the unit's 60 by the display's flip) | **read**; speed **PC** | small |
| 6 | The 28 functions of separate shader objects (`glProgramUniform*EXT`, pipelines), `glMultiDraw*EXT`, `glGetBufferPointervOES` are not answered at all: the trap returns what was in r0 | wrong drawing, no error | **read** (count) | medium; no app of ours or of Qt uses them |
| 7 | EGL images: `eglCreateImageKHR` gives a handle with nothing behind it, `glEGLImageTarget*OES` do nothing | video or camera pictures as textures stay empty; the unit's launcher calls it at every start | **read** | large |
| 8 | Shaders given as PowerVR binaries (`glShaderBinary`, `glProgramBinary`) are replaced by empty ones | the navigation's map is not drawn; three such shaders at every start | **PC** | not possible in general; per shader by hand |
| 9 | PVRTC textures are grey | eight textures of the launcher | **PC** | medium: a decoder |
| 10 | Reading back a buffer the GPU wrote (`glReadPixels` into a pack buffer, transform feedback) gives zeros or the old copy at the next `glMapBufferRange` | wrong data | **read** | small |
| 11 | Every shown frame is read back from the PC's graphics into the unit's memory | little: 3 to 4 % of the emulator's time by a profile | **PC** | large |
| 12 | A program that ends leaves its objects on the PC | they pile up over many app starts in one run | **read** | medium: needs the program's end |
| 13 | Smaller: `glFramebufferTexture2DMultisampleIMG` drops the samples; packed 2_10_10_10 attributes are over-read; `glDrawBuffers(0)` is not passed on; an enabled attribute with no pointer and no buffer may reach the PC's driver as NULL (could end QEMU, a suspicion); a thread number used again inherits the old context | | **read** | small each |
| 14 | Without OpenGL on the PC (`--graphics off`, `IHU_GL=null`) the answers are constants: sizes 0, `glGetError` always 0, a wait for a query never ends | only for comparison runs | **read** | none wanted |

## What is handled

- **A caller's data on a page Windows CE had not brought in yet** (a shader's text, vertex and index data, buffer
  contents in a program's constants): every read of the caller's memory that comes short makes the caller fault at
  the trap and runs the call again (`gl_call`, `gl_in`, `gl_str`, client arrays in `gl_arrays`). **PC**: without
  it a shader was empty and bodies were not drawn; with it the apps below draw.
- Found right by the reading (**read**): the count, order and kind of every argument (floats, 64-bit values,
  those on the stack), pixel sizes for every format and type with the unpack state and unpack buffers, the pack
  state of `glReadPixels`, the sizes of `glGetUniform*`, the name buffers of `glGetActive*`, instancing with
  client arrays, index buffers per vertex array, sync objects, the order of `glGetError`, share groups.

## Apps in the emulated unit (**PC**, four processors)

| App | Draws | Notes |
|---|---|---|
| Stopwatch (QML) | yes | |
| NES Player (QML + its own picture, ES 2) | yes, 587 of 600 frames in 10 s | sound too |
| Jelly (ES 3, framebuffer multisampling) | yes | 58 fps, full quality |
| Boink (ES 3) | yes | 58 fps, full quality |
| Files (QML) | yes | pictures on a stick are refused by the unit's Qt, not by graphics |
| Slint showcase, Android Auto+ | not tried | |
