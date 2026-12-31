# Gaps of the OpenGL ES stand-in

`machine/ihu_gl.h` and `machine/ihu_gles.h` answer the 318 functions that the unit's `libEGL.dll` and
`libGLESv2.dll` export, by running each call on the PC's OpenGL ES 3 (`docs/architecture.md`, "Graphics"). This
note lists what they do not do as the unit does, ranked by how likely an app meets it.

Marks: **read** = from a count of the export list against the code and one reading of both files against
OpenGL ES 3.0 (not checked a second time, except where a line says PC); **PC** = seen with apps run in the
emulated unit.

## The unit's limits (2026-12-30)

A PC's OpenGL takes more than the unit's chip: an app could pass here and fail in a car. With the setting
`unit_limits` (on unless `--pc-limits` or `unit_limits = false`) the stand-in answers and refuses as the unit,
and says each refusal in a line "ihu-strict:" of `io.txt`; `ihu try` prints these lines and fails on them, and
`ihu check` has a line that the unit's own programs cause none.

| What | With the unit's limits |
|---|---|
| `glGet*` of the limits (texture, cube, renderbuffer and viewport size 8192; 3D depth and layers 2048; 16 attributes and texture units a stage, 32 together; uniform vectors 256 and 224, components 1024 and 896; 8 draw buffers, colour attachments and samples) | the unit's, or the PC's where that is less |
| Compressed texture formats | the unit's 17 (ETC1, ETC2/EAC, PVRTC, PVRTC2) are listed; any other (S3TC, ASTC, ...) is `GL_INVALID_ENUM` |
| A texture or renderbuffer wider or higher than 8192, deeper than 2048 | `GL_INVALID_VALUE` |
| A renderbuffer with more than 8 samples | `GL_INVALID_OPERATION` |
| Anisotropic filtering (`GL_TEXTURE_MAX_ANISOTROPY_EXT`) | `GL_INVALID_ENUM`: the unit's driver has no such extension |
| A shader with `#version` above 300 | does not compile; its log says why |
| A shader's `#extension` that the unit's driver does not name | a line only: the unit's compiler may know more than the driver names |
| A window's back buffer after `eglSwapBuffers` | wiped to magenta: a program that draws only what changed shows it |

`./ihu limits` runs a program in the unit that asks and tries all of this (`test/limits`): 20 PASS lines, two of them for the back buffer (green before a swap, magenta after; with the PC's limits it stays green). With
`--pc-limits` 9 of the 18 answers differed from the unit's on the PC it was written on (**PC**): largest texture
65536, 51 compressed formats with S3TC, S3TC and a texture 16384 wide taken, anisotropic filtering taken, GLSL ES
3.10 compiled. The unit's own start, home screen, apps view and top view cause no refusal and show no magenta
(**PC**).

Still the PC's, also with the limits on: what a shader may do beyond its version (loop forms, precision, the
number of uniforms really used), float textures filtered linearly, depth and stencil after a swap (kept here,
undefined on the unit), window multisampling (row 2), and the cost of drawing. The 58 fps seen here is the
display's own rhythm, which the unit's flip sets in the emulator as in a car: Booboink shows 58 fps in a real car
too, full screen and smooth (**car**, the owner's word, 2026-12-30; here it was measured on its tile). So a light app's rate here is the car's. What the emulator cannot
show is an app heavy enough to fall below that on the unit's chip: the PC draws it in time all the same. The wipe was not seen at work: no program of ours leaves pixels
undrawn.

## Gaps

| # | Gap | What an app sees | Evidence | Fix |
|---|---|---|---|---|
| 1 | Results written to a page the app never touched (`gl_write` is unchecked: `glGen*` into untouched `.bss`, `glReadPixels` and mapped buffers into fresh `malloc` memory) are lost | a name of 0, an empty read-back | **read**; whether Windows CE leaves such pages unmapped is a suspicion | small: a write fault, as reads have |
| 2 | Window multisampling: `eglChooseConfig` takes the wish, the PC surface has none, `EGL_SAMPLES` answers 0 | an app with its own EGL window has jagged edges here only (the unit offers 0, 2, 4, 8). Framebuffer multisampling works | **read** | medium |
| 3 | (closed 2026-12-30: "The unit's limits" above) | | | |
| 4 | (closed 2026-12-30: the back buffer is wiped after a swap, "The unit's limits" above) | | | |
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
