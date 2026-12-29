# The centre display's serial link (touch)

The unit (IHU 3.2) talks to its centre display over a serial port of the R-Car H2, SCIFA1: brightness goes out,
status and touches come back, always on the unit's request. The driver is `LVS.dll`; the kernel moves the bytes.
Our stand-in for the port and the display behind it is `machine/ihu_lvs.h`.

Marks: **read** = worked out from the code of `LVS.dll`, the kernel, `NEventWatcher.exe`, `GestureLib.dll` and
`ssbmode.exe` (one reading); **PC** = seen in the emulator; **open**. "Inferred" marks a conclusion no code states.

## 1. The driver waits for a wake-up

- `LVS_Init` creates three threads (the port's, the state machine's, a worker). All three first wait, looking every
  100 ms, for a flag that **only the driver's `LVS_PowerUp` sets**. Until then the driver touches no register and
  no pin and logs nothing (**read**, **PC**).
- `XXX_PowerUp` is what Windows CE calls in every driver after a suspend. On this unit the suspend is the making of
  the start snapshot: `ssbmode.exe` asks for the boot loader's flag. With `0x202` ("take a snapshot") it starts the
  applications, waits 20 s and suspends the system; every driver then gets its PowerDown and, on resume or on a
  later start from the snapshot, its PowerUp. With `0x206` ("normal boot") it only starts the applications: no
  suspend, so no PowerUp (**read**). That a car's drivers get their PowerUp from the snapshot resume is inferred.
- The emulator starts with `0x206`. So the stand-in sets the driver's flag itself, 20 s after the start (the flag's
  address is read from the unit's image at import, not compiled in); `LVS_PowerUp` does nothing else that matters
  (**read**; **PC**: the link runs from then).
- After the flag is set the driver (**read**):
  1. sets up SCIFA1: SCASCR = 0, SCAFCR = 6, reads SCASSR and writes 0, SCASMR = `0x20`, SCABRR = 7, waits 1 ms,
     SCAFCR = `0x30`, SCASCR = `0x770`; then hooks interrupt 177;
  2. asks the system driver for hardware information, which picks the "data ready" pin: `0x82`, or `0xb3` if one
     field of the answer is 0 (which field: **open**; the stand-in drives both pins);
  3. goes to state 10, sets GPIO 208 low, and reaches the normal state; the first frames follow within 20 ms.

## 2. SCIFA1 as the unit uses it (base `0xe6c50000`, interrupt 177 = SPI 145)

Registers: SCASMR `0x00`, SCABRR `0x04`, SCASCR `0x08`, SCASSR `0x14`, SCAFCR `0x18`, SCAFDR `0x1c`, SCAFTDR `0x20`,
SCAFRDR `0x24`. 16-bit except SCABRR, SCAFTDR, SCAFRDR (8-bit).

The kernel's interrupt routine moves the bytes and does **not** mask the interrupt: the line must go down when the
cause is cleared. Per interrupt, in this order (**read**):

1. **Send**, if SCASCR bit 7 (TIE) and SCASSR bit 5 (TDFE): if bytes are left, write **one** byte to SCAFTDR; else
   clear TIE and wake the driver ("send done"). SCASSR bit 5 is cleared after either. So TDFE must come back by
   itself and the interrupt fire again while TIE is set, one byte each time.
2. **Error**, if SCASSR & `0x29c`: the driver is told (it logs code `0x604`), the receive FIFO is reset, the bits
   cleared. A model keeps these bits 0.
3. **Receive**, if SCASCR & `0x140` and SCASSR & 3: if SCAFDR & `0x7f` is 0, nothing. Else, if an answer is
   expected, read **one** byte from SCAFRDR; when the expected count is reached, wake the driver ("answer
   complete"). If no answer is expected the byte is **not read**. SCASSR bits 0-1 are cleared after either. So
   SCAFDR's low 7 bits must be the number of waiting bytes, bit 1 of SCASSR (RDF) must be set again after each
   clear while bytes wait, and a byte that was not asked for would interrupt for ever: never send one.

The driver's side (**read**):

- Before each request it waits until N ms have passed since the last complete answer (4 for the display, 1 for the
  link's chips), clears TIE, sets and clears SCAFCR bit 1 (receive FIFO reset: **a model drops what it still
  holds**), notes the expected answer length, and sets TIE.
- A write to the display goes in two parts: the 4 header bytes, then after "send done" a 1 ms sleep and the rest.
- **An answer is complete by count only**: the expected length comes from the request (section 3). There is no end
  mark and no time-out in the port. A short answer makes the state machine time out (20 ms; 100 ms in link-up;
  500 ms for diagnosis), and the next request resets the FIFO.

The stand-in's model: SCASSR reads `0x60 | (2 if bytes wait)`, SCAFDR reads min(bytes waiting, `0x7f`), the
interrupt is up while TIE is set or while receive is enabled and bytes wait; a write to SCAFTDR feeds the request
parser, a read of SCAFRDR pops a byte, SCAFCR bit 1 empties the queue. The answer is queued when the request's last
byte has arrived (**PC**).

## 3. Frames

The unit asks, the display answers, never the other way round (**read**).

| Request on the wire | Answer expected | Checked by the driver |
|---|---|---|
| `79 6d MSG LEN` (display read) | LEN+1 bytes: `c3`, LEN-4 data bytes, CRC32 big-endian | byte 0 == `c3`, CRC |
| `79 6c MSG LEN data(LEN-4) CRC(4)` (display write, LEN+4 bytes) | 1 byte: `c3` | byte 0, only logged |
| `79 80 REG 01 VAL` (serializer write) | 1 byte: `c3` | nothing but the count |
| `79 81 REG 01` (serializer read) | 2 bytes: `c3 VAL` | byte 0 == `c3` |
| `79 90 REG 01 VAL`, `79 91 REG 01` (deserializer) | as `80` / `81` | as `80` / `81` |

Display messages:

| Direction | MSG | LEN | What |
|---|---|---|---|
| read | `0x20` | 5 | what is new: 1 data byte |
| read | `0x11` | `0x2c` | touch: 40 data bytes |
| read | `0x10` | `0x10` | status: 12 data bytes |
| read | `0x12` | `0x84` | version block, on the driver's IOControl `0xfa00000d` |
| read | `0x3d` | `0xff` | diagnosis |
| write | 1 | `0x0d` | brightness: 9 data bytes, brightness as 16 bits, then by default `00 02 00 01 fa 00 00` |
| write | 2 | 5 | not read further |
| write | `0x3c` | `0xff` | diagnosis |

### CRC

The same for both directions: over the data bytes only, seeded with MSG; polynomial `0x04C11DB7`, the result
bit-reversed and inverted. Written out by us (**read**; the test vectors are computed with it, and the unit accepts
the stand-in's answers: **PC**):

```python
def lvs_crc(msg, data):
    t = []
    for i in range(256):
        c, u = 0, i << 24
        for _ in range(8):
            c = ((c << 1) ^ 0x04C11DB7 if (u ^ c) & 0x80000000 else c << 1) & 0xFFFFFFFF
            u = (u << 1) & 0xFFFFFFFF
        t.append(c)
    v = t[~msg & 0xFF] ^ 0xFFFFFF00
    for b in data:
        v = (t[b ^ (v >> 24)] ^ (v << 8)) & 0xFFFFFFFF
    return ~int('{:032b}'.format(v)[::-1], 2) & 0xFFFFFFFF      # bit-reversed, inverted

def answer(msg, data):                                          # data: LEN-4 bytes
    return bytes([0xC3]) + bytes(data) + lvs_crc(msg, data).to_bytes(4, 'big')
```

Test vectors: `lvs_crc(0x11, b'123456789') == 0xe8c9a412`, and

```
answer(0x20,[0])        c3 00 25 b5 d7 fb
answer(0x20,[1])        c3 01 c8 0d 54 db
answer(0x20,[2])        c3 02 53 69 96 6b
answer(0x10,bytes(12))  c3 00x12 55 77 95 ef
the driver's request for the default brightness block:  79 6c 01 0d 03 ff 00 02 00 01 fa 00 00 1e e2 b1 03
```

### The touch answer (MSG `0x11`)

Answer bytes, counted with the `c3` as byte 0 (**read**, in `LVS.dll`, `NEventWatcher.exe` and `GestureLib.dll`):

| Answer byte | Field | Use |
|---|---|---|
| [1..2], [3..4] | panel resolution X, Y | latched by `GestureLib.dll` from the first record where both are non-zero; 0 = no scaling |
| [5..7] | | copied, not read |
| [8] | number of fingers | 1..5 pass `GestureLib.dll`; `NEventWatcher.exe` cuts above 4 |
| [9..10], [11..12] | x, y of the first finger | position |
| [13] | finger id << 2 \| state | id must be 0..4; state 2 = released, 0 and 1 = pressed (treated the same everywhere) |
| [14], [15] | | copied; meaning **open** |
| **[16]** | confidence | **must be >= 50**, else the finger is cut |
| [17..40] | | 0 in the stand-in's answers |
| [41..44] | CRC | |

```python
def touch(x, y, state, fid=0, conf=100):                        # one finger; state 0/1 touching, 2 released
    d = bytearray(0x28)
    d[0:2] = (768).to_bytes(2, 'big'); d[2:4] = (1024).to_bytes(2, 'big')
    d[7] = 1; d[8:10] = x.to_bytes(2, 'big'); d[10:12] = y.to_bytes(2, 'big'); d[12] = fid << 2 | state
    d[15] = conf                                                # answer byte [16]
    return answer(0x11, d)
```

Test vectors with resolution bytes left 0, for (384, 552):

```
confidence 0:    press  c3 00x7 01 01 80 02 28 00 00x27 ac 49 52 74      state 1  ... 76 b7 dc f4      release  ... c1 36 15 34
confidence 100:  press  c3 00x7 01 01 80 02 28 00 00 00 64 00x24 77 bc 70 0e      release  ... 02 00 00 64 00x24 1a c3 37 4e
```

**PC**: with the frame of `touch()` above (resolution 768 x 1024, confidence 100) the unit's home screen takes taps
and swipes.

## 4. The state machine of `LVS.dll` (**read**)

The state thread waits for "answer complete", its own kick or a request, with the time-out the last step returned.

GPIO: pin n is bank n >> 5, bit n & 31. Banks 0-5 are at `0xe6050000 + bank * 0x1000` (direction `+0x04`, read once
at the start; output `+0x08`; input `+0x0c`); bank 6 is board logic at `0x18000700` (direction `+0x00`, output
`+0x10`, input `+0x20`). A pin whose direction bit was 0 is read from the input register.

| Pin | Where | Use |
|---|---|---|
| `0x82` | `0xe605400c` bit 2 | "data ready" from the display (one of the two) |
| `0xb3` | `0xe605500c` bit 19 | "data ready", the other choice |
| 208 | `0x18000710` bit 16 | output, set low at the start |
| 210 | `0x18000710` bit 18 | output |

**Cold start.** State 10: pin 208 low, listeners are told "connected", then reset and the normal state `0x20000`,
**with no byte exchanged**. States 1-9 (9 serializer writes, 18 deserializer writes, a read-back of `81` / `91`)
are never entered: no code sets a state below 10.

**Normal state `0x20000`.** With the pin low and no touch going on:

- every 20 ms one step of a cycle: the brightness write `79 6c 01 0d ...` (only once a brightness is known), the
  status read `79 6d 10 10`, the touch read `79 6d 11 2c` (answer parsed, not stored), and again. A time-out or a
  bad answer here costs nothing. The status answer's 12 data bytes are kept (IOControl `0xfa00000e` returns them);
  if no brightness was set yet, data bytes [2..3] become it (log token `Get brightness value from CSD`). The other
  fields are **open**; all zero is accepted.
- every 100 ms `79 81 08 01`: in the answer `c3 VAL`, bits 3-2 and bits 1-0 of VAL must both be 2, so **`c3 0a`**.
  Three different readings in a row: "disconnected", state `0x40000`. No answer changes nothing.
- **Pin high**: `79 6d 20 05`. The answer's data byte: **1 = touch**, touch mode on. 2 or 3: wait up to 8 s for the
  pin to go low, then touch mode on. Anything else: one touch read, then on (and, the pin still high, the same
  again at once). No answer 10 times (20 ms each): the power-on sequence below.
- **Touch mode**: `79 6d 11 2c` every 4 ms (4..10 by IOControl `0xfa000009`); every good answer becomes one record
  and sets the event `EventObjectTouch`, also when nothing changed. The cycle's touch step is left out. **Pin low
  ends touch mode.** If "a finger has state 0 or 1" differs from "pin high" in two answers in a row, the driver
  writes `79 80 0d 01 VAL` (VAL `0x80` or 0); answer `c3`.
- **There is no "no touch" answer: no touch = pin low, and then no touch poll is sent.**

**Fingers** (`NEventWatcher.exe`): fingers are tracked by id; a new id is "down", a known one "move". A release
must be **count 1 with state 2 for that id**. An id that just vanishes (count 0) is dropped (log token
`TouchInfo Release dropped`) and is never reported as released.

**A tap, as the stand-in plays it** (**PC**): pin high; answer the `0x20` poll with data 1; answer each touch read
with `touch(x, y, 0)` (a move: new x, y); for the release answer one read with `touch(x, y, 2)`; then pin low. A
press and a release each wait until one touch read has carried them: a tap that is over before the driver asks
would otherwise be the release of a finger the unit never saw.

**Power-on sequence.** Entered only from: 10 polls without answer, the pin stuck, IOControl `0xfa00000c` after
`0xfa00000b` (display off), or the link coming back in state `0x40000`. Not at a cold start. `9c 01 44 xx` is a
message to the vehicle processor.

| State | Does |
|---|---|
| `0x10007` | `9c 01 44 00` to the vehicle processor, then `0x10000` |
| `0x10000` | `9c 01 44 01` to the vehicle processor, then `0x10002` |
| `0x10002` | waits up to 8 s for the pin **high** (looks every 10 ms), then `0x10003`; late: the first time `0x10007`, the second `0x30000` |
| `0x10003` | `79 6d 20 05`, then `0x10004` (20 ms; up to 10 tries, then 8 s pause and `0x10007` once, then `0x30000`) |
| `0x10004` | keeps the answer's data byte, then `0x10005` |
| `0x10005` | waits up to 8 s for the pin **low**; then, data byte == 2: 100 ms, "connected", normal state; else `0x10002` |

So a display that powers on raises the pin, answers `c3 02 53 69 96 6b`, and lowers the pin. Display off
(IOControl `0xfa00000b`) sends `9c 01 44 00` and enters `0x30000`. States `0x30000` (off) and `0x40000` (link lost)
only read `79 81 08 01` every 100 ms; `0x40000` goes to `0x10007` when VAL is `0a` again. The stand-in does not
play this sequence: its link is always up.

## 5. From the record to the interface (**read**)

1. `LVS.dll` queues a record per good touch answer and sets `EventObjectTouch`. A thread of `NEventWatcher.exe`
   fetches it (IOControl `0xfa000008`), tracks the fingers and copies the result into the shared memory of **every
   registered client**. There is no enable flag and no check of the display's state on this stretch; the only drop
   is a release for an id that is not tracked. With no client registered the record goes nowhere, silently.
2. A client registers with `NTouchPanelDataAccess::Initialize` of `NDeviceLib.dll` (shared memory
   `TPDataSharedMem<pid>`). `GestureLib.dll` does so in `GestureLib::Initialize`.
3. `GestureLib::Run` waits for records (100 ms), takes up to 10, and per record: three flag bits must be clear and
   the count 1..5; only **ids 0..4** are kept; then the confidence filter. If nothing is left, the record is
   skipped without a log line. Else it asks the interface which component is under a new finger and delivers
   gestures by callbacks.

The confidence filter: confidence >= 50: the finger is kept if it is pressed now or was pressed in the previous
record. Confidence < 50: kept only if the previous record had this finger pressed with confidence >= 50, and then
the **previous** position is used. So with 0 everywhere nothing ever passes: down, moves and release all vanish.
`GestureLib.dll` writes 100 into the releases it makes up itself, so 100 is a safe value.

Coordinates: `x' = x * W / maxX`, `y' = y * H / maxY`, with maxX, maxY the latched resolution and W, H two
parameters that are 0 at the start and then stand for maxX, maxY; nothing in `GestureLib.dll` sets them. So
**raw values are screen pixels, 0..767 and 0..1023, whatever the resolution bytes say**. Two flip flags are 0 by
default; a settings table from `HMIManager.exe` could change them (**open**; nothing read says so).

Timing:

- The record's time is the low 16 bits of the unit's tick count, taken by `LVS.dll`; gestures are timed from it.
- Nothing read asks for a move record between down and release, or for a record rate.
- 500 ms without any record while a finger is down: `GestureLib.dll` makes up the release itself. Two parameters,
  300 and 800, are probably the tap and long-press times (inferred from the values).
- A pressed finger that reports the very same x, y for 60 s is reported as a panel fault.

A log line `NTouchPanelDeviceShMemBase::IOControl :Invalid func inf:1` is a call of
`NRmtCtlSystem::SetTouchPanelMode`, which this device does not implement (it knows 2 register, 3 set interval,
4 get). It refuses that one call and disables nothing. Who calls it is **open**.

Log tokens worth looking for when touch does not arrive: `NotifyGestureStart`, `Too many finger`,
`GestureLib::Run() ERROR or NO DATA!`, `TouchInfo Release dropped`, `max touch num stored`.

## 6. Open

1. The snapshot path (`OEMPowerOff` was not read); whether a real unit shows a picture with boot flag `0x206`;
   what the other drivers' PowerUp work (monitor, system, vehicle processor) would change, which this machine does
   not trigger.
2. Which hardware-information field picks pin `0x82` or `0xb3`.
3. The fields of the status answer (MSG `0x10`) and of the version block (MSG `0x12`); what `HMIManager.exe` does
   with them and with IOControl `0xfa000003` (link state) and `0xfa000017` (listener registration).
4. The meaning of touch answer bytes [14], [15] and of the poll answers 2 and 3.
5. What upper layers do when a finger vanishes without a release.
6. More than one finger: the layout of a second finger's bytes is not in this note, and the stand-in sends one.
