# The unit and the driver display (DIM): the protocol on TCP port 50000

What `DIMManager.exe` of an IHU 3.2 (version text `06.06.01.01.065`) sends to the driver display and accepts from
it, and what a display does with it. Our stand-in for the display is `tool/src/dim.rs`; the video link chip the unit
asks before it connects is modelled in `machine/ihu_apix.h`. What an app can put on the display is in
`dim-app-api.md`; how the display is drawn is in `dim/README.md`.

Marks: **read** = worked out from the code of `DIMManager.exe` (or of the program named); **read** (display) =
worked out from the program of a driver display, one software version, one reading, never run, and not known to be
the version in any given car; **PC** = seen in the emulator; **open**. "Inferred" marks a conclusion that no code
states.

## In short

- The message head is the **same "IP command" head as on the modem link** (`vcm-link.md`): service, operation,
  length, handle, version 2, kind, data type. Service is **`0x00BA`**, operations `0x0A01`..`0x0A08`.
- Three differences from the modem link: **TCP** not UDP; the data is **plain bytes** (data type 1), not bit-packed;
  and there are **no acknowledgements** (kind `70` is never sent or expected). Only the "full app screen" message
  gets an answer, an ordinary message `0A07`.
- The unit is the TCP client, the display the server.
- **PC**: in the emulator the unit connects to the stand-in. The layouts of `0A01`, `0A05` and `0A06` below
  read the unit's messages to their last byte, and a hiding `0A04` was seen; the unit takes the `0A07` answer (log token `RequestCode:170`) and an `0A03` choice
  (`SendNotificationKeyEvent`). `0A02` and `0A08` were not seen from the unit.

## Transport

| | | |
|---|---|---|
| Display | `198.18.24.1/16`, listens on TCP 50000 on any address; host name `INTEGRITY1` | **read**, both sides |
| Unit | `198.18.34.1`, connects without `bind`, so from any source port | **read** |
| Socket | `socket(AF_INET, SOCK_STREAM, TCP)`, blocking | **read** |
| Keep-alive | TCP keep-alive (`SIO_KEEPALIVE_VALS`): on, first probe after 10 s idle, then every 2 s. Both numbers come from the unit's local configuration; 0 means 10 and 2 | **read**; **PC**: `KeepAliveTime = 10`, `KeepAliveInterval = 2` |
| No keep-alive message | nothing like the modem's `FFFF/FF01`: the TCP probes are all | **read** |
| Connect | `connect`, then `select` for writing with 3 s. Error 10035 from `connect` is tolerated | **read** |
| After accept | the display sends nothing; no version exchange, no hello from either side | **read**, both sides |

The unit's thread `TCPMessageThread` (**read**):

1. Until it succeeds once: the video link chip must report a lock (below). If not: wait 3 s and ask again. After
   six failures with ignition state 4: one message `0xd203`, data `93 a3 00 01`, to the vehicle processor, then 30 s
   between tries.
2. No socket: socket, keep-alive, connect. Failure: close, wait **5 s**, again. With ignition state 4, six failures
   in a row are counted in an error file of the unit.
3. Connected: every **200 ms** (a) read one message if one is there, (b) send one message of the ordinary queue,
   (c) send one of the full-app queue. So at most five of each kind in a second.
4. Any failure in step 3 (read error, the other side closed, send error): `shutdown`, `closesocket`, the queues are
   emptied, wait **30 s**, connect again.

How the unit reads (**read**): `recv` of exactly 8 bytes, the length from bytes 4-7, then `recv` of exactly that
many.

- Each `recv` must return the whole count asked for in one call: a short read (`RECV_PACKET_LEN_ERROR`) ends the
  connection. **A stand-in sends every message with one `send`.** Two messages in the buffer are fine by the code;
  not sending two faster than the unit reads (200 ms) is the safe side.
- The unit's buffer is 1024 bytes and the length is **not checked**: never send more than 1016 bytes after the
  head. Real messages from the display have 11 to 14.
- A received message is used only if byte 14 (data type) is not 0. Service, version and length are not checked. It
  is told apart by its whole size: 22 bytes is `0A03`, 21 is `0A07`, 19 is an error; anything else is logged and
  dropped.

How the display reads (**read**, display): it joins partial reads, takes lengths under 3,356,000, and forgets all
stored screens when the connection ends.

## A message

All numbers big-endian. **read**, both sides.

| Bytes | What | Unit sends | Display sends |
|---|---|---|---|
| 0-1 | service | `00 BA` | `00 BA` |
| 2-3 | operation | `0A01`, `0A02`, `0A04`, `0A05`, `0A06`, `0A08` | `0A03`, `0A07` |
| 4-7 | length of all that follows byte 7 | | |
| 8 | handle: `BA` | | |
| 9 | handle: the operation's low byte | | |
| 10 | handle: `01` (`E0` in the unit's error message) | | |
| 11 | handle: a number, see below | fixed per area | `00` |
| 12 | protocol version | `02` | `02` |
| 13 | kind | `01` (set-request, no answer wanted); `E0` in its error message | `01`; `E0` in an error |
| 14 | data type | `01` plain bytes | `01` |
| 15 | | `00` | `FF` (an error message copies the byte it got) |
| 16.. | data | | |

Byte 11 from the unit is **not a counter**:

| Message | Byte 11 |
|---|---|
| `0A01` | app 1 `46`, app 2 `32`, app 3 `3C` |
| `0A02` | for a full app `47` / `33` / `3D`; target address `0x146` gives `07`; `0x13f`..`0x15e` give the low byte of address + `0xC1` |
| `0A04`, `0A08` | the notification number's low byte |
| `0A05` | `50` |
| `0A06` | `5A` |
| the unit's error message | counts 0..255 |

What the display checks in the head (**read**, display): service `00BA` (else error 1), one of the six operations
(else error 2), kind 0, 1 or 2 (else error 3). Handle, version, data type and byte 15 are not checked. A message of
16 bytes or fewer is error 6.

### Fields

- A number of 1, 2 or 4 bytes.
- **A text or a picture: 4 bytes length, then the bytes** (length 0 = nothing follows). Texts are UTF-8, in the
  unit's set language. The display needs no closing zero, except in the main title of `0A08` (**read**, display);
  whether the unit's count includes one is **open**. Pictures are **PNG, inline**: the unit converts BMP or JPEG
  from a file path to PNG, and an icon name gives a stored icon.
- A "link" (item types 3 and 5, and the two icons of a hit list): a short decimal text is turned into a number and
  sent as length `00 00 00 02` and 2 bytes.

Limits in the unit (**read**):

| What | Limit |
|---|---|
| a title | under 150 bytes |
| any other text or picture | under 204800 bytes |
| a whole message | under 409600 bytes |
| items | `0A01` at most 64, `0A02` at most 84, `0A04` at most 64, `0A05` and `0A06` under 16 |

Limits in the display (**read**, display; error `23` for a value, `24` for a count or length):

| What | Limit |
|---|---|
| app screens in a `0A01` | at most 10 |
| items | 20 in all in a `0A01`, 10 in a `0A04`, 8 in a `0A05`, 12 in a `0A06` |
| item id | 1..10, picks the slot |
| groups | 20 |
| hit lists in a `0A08` | 2 |
| turn activation | 0..2 |
| alignment, truncation, selectable, item type | 0..2, 0..1, 0..3, 0..7 |
| title length | 151 |
| icon length, item data | 32768 each |
| a "big item" | 102400 |
| notification ids | 1..31, six slots |
| largest pictures | cover 100x100, turn arrow 112x112, lanes 417x48 |

What the display does with the common fields (**read**, display): item type 1 = UTF-8 text, 0 = PNG, 3 and 5 =
speech-state marks; selectable 2 = the focused button; alignment 0/1/2 goes straight to the text widget (left,
centre, right: inferred). Truncation, update type, `appSetFocus`, key binding and the six key bytes are stored and
never read. There is no priority field.

## Messages from the unit

Message names follow the unit's log; field names in quotes are from its log formats, the longer ones from the names
its script side uses. **read** unless marked.

### `0A01` full app screen

| Bytes | Field |
|---|---|
| 1 | `versionNr` |
| 2 | `notificationID` ("ID") |
| 1 | `numberOfScreens` ("num") |
| 1 | `templateIdentifier` ("tmp") |
| 1 | `appIdentifier` ("app": 1, 2 or 3) |
| 4 + n | active icon, PNG |
| 4 + n | inactive icon, PNG |
| 1, 1 | title alignment, title truncation |
| 4 + n | title |
| 1 | last position ("pos") |
| 2 | `totNumGrItems` ("totnum") |
| 2 | `numberOfItems` ("num"), at most 64 |
| per item | 2 item id, 2 group, 1 type, 1 alignment, 1 truncation, 1 selectable, 4 + n data |

- Item types inside the unit: 1 = text; `FF` = an icon by name, sent as type 0 with a PNG; any other = a picture
  from a path.
- The display accepts several screens in one `0A01` (**read**, display); the unit's builder writes one screen's
  block, so it always sends one (inferred).
- No reader of the template byte was found in the display (**read**, display).
- **PC**: every screen the emulated unit sends carries the id 31 (`0x1F`); the screens differ by app number: 1
  media, 2 phone, 3 navigation.
- This is the only message with an answer: see "The full-app answer".

### `0A02` item update

1 `sessionCounter`, 2 `targetAddress`, 1 `appIdentifier`, 1 `appSetFocus`, 1 `updateType`, 1 title alignment,
1 title truncation, 4 + n title, 2 `totNumGrItems`, 2 number of items (at most 84); items as in `0A01` (the unit's
log calls the eighth byte "Foucus" here); types 3 and 5 are links.

Targets the display takes (**read**, display): `0x1F` or `0xA01` = the app screen; 7, 8 or `0xA08` = the hit list;
any other is dropped.

### `0A04` notification

2 activation id ("act"), 2 deactivation id ("deact"), 1 template ("tmp"), 1 `keyBindingCheck` ("bind"), 1 each:
right, left, up, down, select, clear button; 1 title alignment, 1 title truncation, 4 + n title, 1 number of items
(at most 64). Items: **1** item id, **1** group, 1 type, 1 alignment, 1 truncation, 1 selectable, 4 + n data.
Types `50` and `51` inside the unit are a map symbol by its number, sent as type 0 with a PNG.

- **Hiding** one: activation 0, deactivation = its id, everything else 0, no title, no items (35 bytes in all).
- Deactivation `0x1F` closes the app screen (**read**, display).
- Templates (**read**, display; the numbers are those in the display's scene names):

| No. | Scene | No. | Scene |
|---|---|---|---|
| 1 | IncomingCall | 15 | VICS_level1 |
| 4 | SpeechHelpList | 16 | VICS_level2 |
| 5 | SpeechPickList | 17 | OngoingCall |
| 6 | SpeechDialNumber | 18 | OutgoingCall |
| 7 | SpeechActivation | 19 | SMS |
| 8 | SpeechClimate | 20 | UnableToAvoid |
| 9 | TrafficInterrupt | 21 | SimpleText |
| 13 | SpeechRepeat | 22 | RouteProposal |
| 14 | ReRoute | 23 | Siri |

  2, 3, 10, 11 and 12 show nothing through `0A04`.

### `0A05` sound area: "now playing"

1 template ("tmp"), 1 number of items (under 16). Items: 1 item id, 1 type, 1 alignment, 1 truncation,
1 selectable, 4 + n data. Type `60` inside the unit = a picture from shared memory (the cover), sent as type 0.

- A newer `0A05` replaces one still waiting in the unit's queue.
- The display ignores the template byte: it shows scene 3 NowPlaying or 2 NextSong (**read**, display).
- **PC**: the unit builds one at its start (three texts and a picture, all empty in the emulator).

### `0A06` turn-by-turn area

1, 1: two bytes, inferred to be `tbtTypeActivationIdentifier` and `tbtTypeDeActivationIdentifier`; 1 number of
items (under 16). Items as in `0A05`; types `21`..`2F` inside the unit are turn pictures drawn from the
navigation's symbol files.

- Activation 1 or 2 gives scene 11 NavRteSet, 0 gives 12 NavRteNotSet (**read**, display).
- **PC**: built at the start, too.

### `0A08` hit list

2 activation id, 2 deactivation id, 1 template, 1 title alignment, 1 title truncation, 4 + n title, 1 key binding,
1 each: right, left, up, down, select, clear; 1 number of lists (1 or 2). Per list: 1 `listIdentifier`, active icon
and inactive icon as links, 1 alignment, 1 truncation, 4 + n title, 2 total, 2 number of items; items as in `0A01`
(type `51` a map symbol). Hiding: activation 0, deactivation = the id, the rest 0.

The display wants template 5 (**read**, display).

### The unit's error message

Kind `E0`, operation `0A01` or `0A07`, data `32 00 03` (19 bytes in all). Sent when a full app screen got no answer
after all tries (`0A01`), or was refused each time (`0A07`).

## Messages from the display

### `0A07` answer and requests, 21 bytes

| Byte | Field | |
|---|---|---|
| 16 | "ver" | the display sends `12` |
| 17-18 | "n_Id" | the notification id of the full app screen it answers |
| 19 | "req" | `AA` = accepted, `55` = refused, `01` = "send the full app screens again", `02` = cancel speech |
| 20 | "pre" | `00` |

- The display sends `AA` after every valid `0A01`, with the id from that message. It never sends `01` over TCP
  (only over the car's FlexRay bus), and has no way to send `55` or `02` (**read**, display).
- In the unit (**read**): `AA` stops the timer and raises the script event `FullAppAck`; `55` sends the same screen
  again; `01` empties the full-app queue and raises `DIMNotifyFullAppAgain`; `02` raises `DIMCancelSpeech`;
  anything else raises `DIMResponseEvent` with the text `2,<n_Id>,<kind>`. `AA` and `55` count only while an answer
  is awaited. With kind `05` in byte 13 the value "pre" is also raised as an event.

### `0A03` steering-wheel choice, 22 bytes

| Byte | Field | |
|---|---|---|
| 16 | "cnt" | the display sends 0 |
| 17-18 | "n_Id" | the target address minus `0x13f`; `001F` when there is none |
| 19 | "a_Id" | app screen id (1 when unknown) |
| 20 | "i_Id" | the row: the display reports the row's group number (**read**, display) |
| 21 | "act" | 1 = confirmed, 0 = focus moved; no other value (**read**, display) |

The unit raises a script event with the text `6,<byte 11>,<cnt>,<n_Id>,<a_Id>,<i_Id>,<act>`. Which event name that
is (`NotifyDataUpdate` or `DIMResponseKey`) is **open**.

**PC** (one run): a confirmed choice (act 1) for the row "FM radio" of the media screen is answered by the unit
0.55 s later with a `0A04` that only deactivates 31, which a display takes as "close the app screen". A focus move
(act 0) gets no answer.

### Error, 19 bytes

The first 16 bytes of the refused message with length `0B`, kind `E0`, data type 1; then 1 byte error and 2 bytes
more. Errors: 1 service, 2 operation, 3 kind, 6 too short, `23` a value out of range, `24` a count or length out of
range; the display also has a code `E0`, whose cause was not read. The unit only logs an error (`SendErrorEvent`).

## The full-app answer (**read**)

- `0A01` goes to a queue of its own; one is under way at a time.
- When it has been sent, a timer starts. **PC**: the unit logs `cnt = 3, time = 800`, taken as 3 tries and 800 ms.
  With time 0 the unit does not wait and takes the screen as accepted.
- No answer in time, or `55`: sent again, at most 3 times; then the error message above, the script events
  `FullAppNack` and `DIMNotificationCenter` with the text `00478`, and the next screen.
- Every other message is sent once and forgotten. The script is told "sent" or "not sent" per notification id
  (`DIMShowDisplayNotificationID` / `DIMHideDisplayNotificationID`, text `2,<id>,<0 ok, 1 not connected, 2 queue
  full>`).

## Before it connects: what the unit needs

1. **The video link chip must report a lock** (**read**, **PC**). The thread asks `NEventWatcher.exe`
   (`NDiagSystem::DiagControlSync(0x14000206)`, which must return 1 with the value 1), which asks the driver
   `SYS.dll` (ioctl `0xf60000b1`, `DevIoGetINAP375TStat`). The driver sets up its SPI once and then reads
   **register `0x50` of the INAP375T (APIX2): bit 1 set = locked**.
   - **The SPI is board logic on the expansion bus, at `0x18000d00`**, none of the R-Car's own controllers and no
     GPIO (**read**; **PC** by the register log). The register names are inferred:

     | Offset | Width | Use |
     |---|---|---|
     | `d00` | 32 | control: gets `0x00290001` once |
     | `d04` | 32 | clear: `0x100` before each transfer |
     | `d14` | 32 | status: bit 1 busy, bit 0 received |
     | `d20` | 16 | received word; the low byte is the value |
     | `d30` | 16 | word to send |

   - One transfer: write `0x100` to `d04`; wait while `d14` bit 1, then while bit 0; write the word to `d30`; wait
     while `d14` bit 1, then until bit 0; read `d20`. Each wait ends after 300 ms, three tries.
   - **A read is the word `(reg & 0x7f) << 8`**: `0x4A00`, `0x5000`.
   - **The set-up reads register `0x4a` and wants bit 1**, once. What that bit is in the chip is **open**.
   - The driver reads nothing else and writes nothing to the chip. A second way to read is in the code and never
     called: word `0xfe00 | reg`, then register `0x71` must have bit 4, then the value is register `0x24`.
   - Without a model the wait for a received word runs out, and the unit logs `Spi is not Init` and every 3 s
     `DiagControlSync blRet=0 dwRet=-1` (**PC**). With `machine/ihu_apix.h`: `DiagControlSync blRet=1 dwRet=1`,
     and the unit connects to 198.18.24.1:50000 (**PC**). The chip was asked once in 120 s: after a lock the thread
     does not ask again while it is connected (inferred from that run).
2. The display's state inside `DIMManager.exe` must be 2 (**read**). It is 2 from the start; the vehicle
   processor's messages `0xdc83` / `0xdc86` with a first byte other than 1 set it to 1. The thread is only started
   when it is 2. **PC**: the thread starts; the unit then sends `0xdc06` with one byte 1 to the vehicle processor.
3. The car's instrument type is only logged (`m_DIM_Screen_Inch = 2`, **PC**); it does not gate the connection.

Until connected, every message the script side makes is dropped (log token `UIDIMMANAGER_CONNECT_STATE_DEAD`,
**PC**).

## What a stand-in must do

1. In the machine: the SPI at `0x18000d00` and the chip behind it (`machine/ihu_apix.h`, **PC**): a word written to
   `d30` is answered at once in `d20` with bit 0 of `d14` set; registers `0x4a` and `0x50` read `0x02`.
   `IHU_APIXLOG=1` lists the words. A link that is not locked, or that loses its lock, is not played: what the unit
   does then beyond not connecting is **open**.
2. Listen on **198.18.24.1, TCP 50000** on the unit's network and accept one connection; answer keep-alive probes
   (any TCP stack does).
3. Read: 8 bytes, the length, the rest. Messages can be large (pictures): up to 409600 bytes.
4. **For every `0A01`: within 800 ms send, in one piece,**
   `00 BA 0A 07 00 00 00 0D BA 07 01 00 02 01 01 FF 12 hh ll AA 00` with `hh ll` = bytes 17-18 of that `0A01`.
   Without it the unit sends the screen four times and then gives up with error `00478`.
5. Send nothing else unasked. Never data type 0, never more than 1016 bytes after the head, never a split message.
6. To play a steering-wheel choice: `00 BA 0A 03 00 00 00 0E BA 03 01 00 02 01 01 FF 00 nn nn aa ii cc`
   (n_Id, a_Id, i_Id, act).
7. If the stand-in closes the connection, the unit comes back after 30 s; if nothing listens, it tries every 5 s
   (plus 3 s for the connect).

Tokens in the unit's serial log when it is content: `DiagControlSync blRet=1 dwRet=1`, `TCP Keep Alive return=0`,
`WINSOCK_CONNECT_SELECT`, then `TCPStatusAlive` (it raises `ReLoadingDimDisplay`, so the script side sends its
screens again: inferred from the name); per message sent `WINSOCK_SEND_SUCCESS`; per message received
`TCPRecvBlock: DATA Complete` and the message in hex; for an accepted screen `RequestCode:170`. The hex of what the
unit sends is not printed there.

Bad signs: `TCP CONNECT ERROR`, `WINSOCK_CONNECT_TIMEOUT`, `RECV_PACKET_LEN_ERROR`, `ResponseNackRetry`,
`ResponseTimeOut`.

## What the stand-in does today (`tool/src/dim.rs`)

- It reads every message, answers each `0A01` with `AA`, keeps the state (`dim.state`) and writes every message as
  text to `dim.txt`. It is a reader: it accepts also what a display would refuse.
- The log marks what a display would refuse or not show: too many items (20 / 10 / 8 / 12), a title of 150 bytes
  or more, a picture larger than its area takes, a notification template that shows nothing. `0A05`'s template byte
  is logged as not read.
- A row of an app screen is named by its **group**: the panel's keys and `./ihu dim pick ID APP ROW ACTION` send
  that in an `0A03`; action is 0 or 1.
- The turn area's activation is kept (`turnon` in `dim.state`): 0 no route, 1 or 2 a route.
- An item update (`0A02`) is taken only for the targets `0x1F` and `0xA01` and for an app that has a screen; items
  merge by group and id.
- A `0A04` that deactivates 31 is counted as a closing of the app screen (`closes` in `dim.state`); `./ihu-dim`'s
  menu closes on it.
- `./ihu dim again` sends `0A07` with `req = 01`. A real display asks that over the car's other bus, not over TCP.

## The map and the video input

- Nothing in this protocol switches the display to its video input: the six operations are all there are, and none
  carries such a flag (**read**, both sides). The map is a display plane of the unit, sent over the video link.
- The display shows it in one layout: 640x480 unscaled at x 400, y 28 of its 1440x540, in front of the dials'
  window, while its Map state is active. That state is set by the car's background-mode signal, not by this link.
  The input is not measured: other timing would shift the picture, not scale it (**read**, display).
- Where things sit, from the display's scenes (**read**, display): app-screen templates draw into 771x464 at
  323,76; NowPlaying is 659x272 at 391,155 with its text column at 586,161.
- That `0A06` with a turn makes the display show its navigation view is a guess.

## How content reaches `DIMManager.exe` (**read**, briefly)

- `DIMManager.exe` is an application of the unit's HMI framework with a script side. The script calls native
  functions with arrays of numbers and texts; those are the builders of the messages above. The other way it gets
  events by name: `FullAppAck`, `FullAppNack`, `DIMResponseKey`, `DIMResponseEvent`, `NotifyDataUpdate`,
  `ReLoadingDimDisplay`, `CommunicationResult`, `DIMTbTPicFin`, `NotifyDIMScreenSize` and others.
- From outside it has the IPI interface `IPI_DIMExtIF` / `IPI_DIMRequestEventReceiver`; only housekeeping handlers
  were found there (start, shutdown, language, a diagnosis command). The screens' content comes from the driver
  display scripts of `HMIManager.exe` (`dim-app-api.md`).
- A Qt app has only `QVICIFBuiltInDIM` of `QtVictoriaIF.dll`: `dim-app-api.md`.

## Open

- Whether the unit's count of a text includes a closing zero; the unit-side meaning of truncation, selectable and
  update type.
- The number of items each of the display's templates takes.
- A second number beside 50000 in the unit's data, 50010: no code was found that uses it.
- The display also has a task for the same commands over FlexRay (inferred: for displays without this link).
- Whether a given car's display runs the software version that was read.
- What the unit does when the video link loses its lock.
