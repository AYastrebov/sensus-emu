# ihu-dim: a stand-in for the driver display, drawn from its own assets

A crate of its own beside the emulator's tool: it uses nothing of `../tool` and changes nothing there. It holds no
picture, font or text of the display: it reads a user's own asset libraries, which `./ihu-dim import` makes from
a driver display's update files. It is a re-creation of what the display shows, by rules read from the display's
program, not that program itself.

```sh
./ihu-dim import /path/to/dim-update/*.vbf    # once: swp5.lib (scenes, pictures) and swp7.lib (fonts) into dim/assets
./ihu-dim import dim-update.zip               # the same from one .zip, or from a folder
```

The files are the VBFs of a driver display's software (ECU `0x1801`; 12.3-inch, 1440x540). All of them can be named:
the two that hold assets are found by their content and checked against every checksum they carry. One set was ever
tried. Libraries that are there already are replaced only when both came out whole. The panel does the same: tab
Unit, "Driver display". `IHU_DIM_ASSETS` names another folder with the two libraries.

```sh
./ihu-dim render OUT.png --speed 80 --rpm 2100 --clock 14:05 --temp 21 --gear D --odo 48213 --range 540
./ihu-dim render OUT.png --speed 118 --right 6 --power 35 --battery 70 --turn left    # a hybrid's power meter
./ihu-dim window --board live       # beside a running unit: its speed (./ihu speed 80) and what it sends the display
./ihu-dim frames OUT.ppm --board live       # no window: each new picture into the file (half size), keys as words on stdin; the panel uses it
./ihu-dim window --board live --map live       # the map view, with the unit's own 640x480 picture between the dials
./ihu-dim window --sweep --mode 3   # the needles' sweep of a start
./ihu-dim window --hud --board live       # the head-up display's picture (480x240, shown twice its size), the unit's speed
./ihu-dim render OUT.png --hud 2 --speed 87 --hud-turn "300 m|ARROW.png|LANES.png" --hud-cruise 3 --hud-set 110 --hud-gap 3
./ihu-dim render OUT.png --hud 3 --speed 30 --mph --hud-call "Name|Answer|Decline"
./ihu-dim window --board live --menu          # with the app menu open; keys: M opens and closes it, arrows, Enter
./ihu-dim render OUT.png --menu 1:2 --apps "Media:FM,TuneIn,Spotify;Phone:Recent,Contacts"   # a menu by hand
./ihu-dim render OUT.png --playing "Title|Artist|Album|Station" --note "Stopwatch|Lap 3: 01:23.4"   # texts by hand
./ihu-dim tree Scene_LeftDial       # a scene as the library has it, with every property and widget
./ihu-dim list scenes|targets|bitmaps
```

What the car reports is given by flags (the head of `src/main.rs` and `model::Car` list all): `--speed`, `--no-speed`,
`--mph`, `--rpm`, `--diesel`, `--fuel`, `--low-fuel`, `--turn left|right|both`, `--right N` (what the right dial holds:
0 a rev counter, 1 the eco guide, 5 a hybrid's rev counter, 6 a hybrid's power meter, 10 nothing), `--power`,
`--battery`, `--ready 12|13`, `--eco`, `--needle 1|2`, `--clock HH:MM`, `--temp`, `--mode N` (6 the full display,
5 reduced, 9 limited, 0 start-up), `--gearbox 0|1|2` with `--gear P|R|N|D|M|B` and `--gear-number N`, `--odo`, `--trip`,
`--consumption`, `--range`, `--drive-mode 1..11`, `--lights 1..7`, `--tell mil,tyre,fogfront,fogrear,abl,escoff,oil,`
`seatbelt,foh,adblue,coolant,malfunction,limited`, `--cruise KMH`, `--crank MS`, `--background 0|1|2`,
`--map FILE.ppm|live`. What the head unit sends: `--board live` (the run folder's `dim.state`, which the emulator's
stand-in for the display writes; its pictures from `dim/`), or by hand `--playing`, `--turn-text`, `--note`.
`--lib FILE` and `--fonts FILE` name the two libraries (default: `dim/assets`, or `IHU_DIM_ASSETS`);
`--board live` is empty unless a unit runs in the run folder with its link to the display up (a display forgets its screens when the link ends); `--board last` shows whatever the folder's file says. A route in the unit switches to the map view by itself. `--raw` draws every window with all the library has switched on; `--target NAME` one render target; `-o FOLDER` the
unit's run folder; `--timing` prints each frame's time. `IHU_DIM_HIDE=node,node` leaves render nodes out.

The head-up display: `--hud [1|2|3]` draws the display's second screen in one of its three layouts (336x112, 436x177,
352x143 inside 480x240; 2 when no number is given) in place of the 12-inch one, with `render`, `window` and `frames`.
By hand: `--hud-turn "TEXT|ARROW.png|LANES.png"` (the pictures as the head unit would send them; the display expects
273x148 without lanes, 273x104 with a 306x44 lane strip in layout 2, logs another size and draws it all the same),
`--hud-call "NAME|LEFT|RIGHT"`, `--hud-cruise STATE` (1 cruise control, 2 limiter, 3, 4, 10, 11 adaptive, 5 traffic
jam, 6..9 and 12..15 Pilot Assist), `--hud-set KMH`, `--hud-gap 1..5`, `--hud-alert 1..100`, `--hud-off`, and
`--hud-mirror` for the picture as the glass gets it (left and right swapped). With `--board live` the turn is the
head unit's items 8, 9, 10 of its turn message and the call its notification of template 1.

## How it is built

| File | What |
|---|---|
| `assetlib.rs`, `bitmap.rs`, `scene.rs` | the library, its pictures, its scene trees with cameras, effects, widgets, layouters and the animations' key frames |
| `render.rs` | the engine's drawing: cameras in the order of their sequence numbers into render targets, a scene's nodes by their order byte, the blend factors, masks, the windows by layer, the video area; a target whose scenes did not change is kept from the last frame |
| `text.rs` | the library's fonts and text styles |
| `anim.rs` | an animation's values at a time (step, linear, Bezier, ease), and the sets the program applies for a display mode |
| `layout.rs` | Candera's layout (stack, overlay, grid, default, text) for the groups of the layout widgets |
| `widgets.rs` | what the widget classes do with a value: telltale, switcher, tube, text, picture, transformation |
| `model.rs` | what shows when: the car's state to the scenes shown and the widgets' values, and the head unit's screens into the templates, rule by rule from the view controllers |
| `hud.rs` | the head-up display: which of its scenes show and their widgets' values, from the display's HUD state machine and view controllers |
| `board.rs` | the reader of the stand-in's `dim.state` |
| `import.rs` | `ihu-dim import`: a display's update files (VBF) to the asset libraries: the VBF's LZSS, the flash container's LZ4, every checksum |

## State (2026-12-29, PC)

- **Drawn**: both dials with scale numbers, needles and lit arcs; the speed in figures; km/h and miles; petrol and
  diesel rev scales; a hybrid's rev counter and power meter with READY, engine-start mark and battery gauge; the eco
  guide; fuel gauge and low-fuel sign; turn arrows; clock and outside temperature; the automatic's P R N D with the
  chosen letter large, manual gear number, drive-mode header; odometer and trip line; consumption and range;
  the tell-tale row (fixed places and the nine free ones); an active cruise control's set speed and sweep; the
  display modes (start-up, reduced without numbers and needles, full, limited); the needles' sweep of a start.
- **The app menu** in the right dial (`--menu [TAB[:ROW]]`, or M in the window): the tabs ("Trip" and one for
  each screen the unit sent), the chosen screen's rows with their pictures, cursor, scroll bar from five rows on, the
  spinner for a screen without rows. The arrow keys move as the steering wheel's right keys do (no wrap, four
  rows in view, one row of look-ahead); beside a running unit every move and Enter is reported to the unit as the
  display does it (screen id, app, the row's group; 0 moved, 1 confirmed), through the stand-in's `dim.ask`.
  Tried with a live unit: it takes the confirmation and closes the app screen, and the menu here closes with it.
  The rows and tabs are the library's composites (a scene piece used many times), which are now put in place of
  their nodes. The "Trip" tab has its title only: its rows are the display's own trip computer, not done.
- **From the head unit**: what plays in template 3 (texts, cover, empty lines closed up); the map view with the
  dials shrunk and moved apart, the unit's picture at 400,28 and the route line of templates 11 and 12; a
  notification of template 21 in its frame, in the middle or low beside the map. With `--board live` these are
  what the emulated unit sends.
- **By the display's rules** (read from its program, one reading each): drawing order, blending, masks, layers, the widget
  classes, text placement, the layout, the animations' format and evaluation, the start-up sets per display mode,
  which scenes show, every value in `model.rs` not marked otherwise, the templates' fields and the frame's end state.
- **Ours or inferred** (marked in the code): a text's box outside layout groups when brush and widget both state
  one; that a widget's sample text is not shown; colour that carries its alpha where a brush adds it in full; that
  a turn arrow among the unit's items means a set route, only for a state file of an older run (new ones keep the unit's flag); the trip tab's title in English; the
  background mode "now playing" when `--board` or `--playing` is given without `--background`.
- **Not done**: the trip tab of the app menu, the menu's slide and scroll in time, its 50-second time-out; the other notification templates
  (calls, SMS, lists) and the hit list; the four-second pop-ups; all fades and timed movement except the start
  sweep (states jump to their end); the shift-by-wire gear patterns; speed limit signs, the dimming of scale
  numbers above a limit, time gap; the belt and door pictures; skins; languages;
  text shaping and cutting; the head-up display.
- **Speed**: the first frame 0.15 s, then about 27 ms when only the needle moves (37 pictures a second), in software.
- **Nothing here was compared with a real display.** `cargo test` in `dim/` has nine tests.

## The head-up display (2026-12-30, PC)

- **Drawn** (`src/hud.rs`): the three layouts; on and off; the mirror; speed in whole figures with km/h or mph, and
  nothing when there is no speed; the turn's distance text, turn picture and lane strip, with the box chosen by
  whether a lane strip came; an incoming call with the chosen button underlined, which hides the turn; in layouts 2
  and 3 the cruise icon of each of the 15 states, the set speed (white, or grey when it stands by), the time gap's
  one to five bars and the distance alert with its strength.
- **Tried**: six states by hand (pictures looked at); beside a running unit the window showed its 64 km/h, and
  the panel's own view followed its speed chips, changed layout and mirrored. The turn and the call never came from a unit.
- **Ours, not the display's**: the cruise icon moves aside when there IS a number (the reading says when there is
  none; only so the two clear each other); the icon is brought in by the end of its "from right" animation; the
  call's button texts stand in the widget's box; the underline's width is estimated from the letters; turn and call
  show whenever the unit sent one (in a car `GHUD_TBTMsg` and `GHUD_PhoneMsg` decide).
- **Not done**: road signs, speed-limit number and the general tell-tales (so the sign beside the set speed too);
  the cruise warnings; layout 1's cruise and distance block; the adjust scale, the calibration and test pictures;
  the collision warning's window; every fade and slide; the steering wheel's keys on the call.
- **Never compared with a real head-up display.**

## After a review of the code (2026-12-29)

Fourteen faults were found and fixed, the first by far the worst: the window read the unit's `speed.now` as km/h, but
the file holds 1/256 m/s, so beside a running unit the needle stood about 71 times too high. The others: the menu's lists were not redrawn in the window (a cache key of a
render target that draws itself); rows past the eleventh; a menu that closed by itself at start; a hidden menu that
still took keys under a notification; a notification drawn over what plays; no map view on a route; the board of an
ended run shown as live; the run folder fixed at build time; a stale picture after a restart of the unit; pictures
larger than their place; the route line under a notification; and a choice that could be lost or sent twice
(`dim.ask` is now appended to, and the stand-in takes the file away before reading it).

