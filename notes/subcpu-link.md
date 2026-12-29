# The serial link to the vehicle processor: port, framing, timing

The head unit's main processor talks to its vehicle processor ("sub-CPU") over one serial port, HSCIF0, with
ENQ/ACK and framed messages. This note has the port's registers as the unit uses them, the bytes on the wire, the
time-outs and the driver's states. The stand-in for the port and the link is `machine/ihu_sub.h`; what goes in a
frame's payload is in `subcpu-messages.md`.

Everything is **read** from the code of `SUBCPU_SCIF.dll` (the driver, device `SUB2:`) and of the kernel
`nk.exe` (its interrupt routine), unless marked otherwise. **PC**: the stand-in built from this note exchanges
messages with the unchanged unit in both directions; the single time-outs and error paths below were not each
provoked.

## 1. The port: HSCIF0 at `0xe62c0000`

16-bit registers, 8-bit data registers. 1 Mbit/s, 8 data bits, even parity, 1 stop bit. Interrupt 186 (`0xba`;
shared interrupt 154).

| Offset | Usual name | Use by the unit |
|---|---|---|
| `0x00` | SMR | init `0x20` (parity on, even) |
| `0x08` | SCR | init `0`, then `2`, at the end `0x32` (TE, RE, clock select 2). Bit `0x40` (RIE) is set when the driver's thread starts; bit `0x80` (TIE) is set to send a frame and cleared by the kernel |
| `0x0c` | FTDR | byte to send |
| `0x10` | FSR | status, see below |
| `0x14` | FRDR | received byte |
| `0x18` | FCR | init `6` (both FIFOs in reset), then `0`. Later only bit 1 (receive FIFO reset) is pulsed |
| `0x1c` | FDR | only `(FDR & 0xff00) == 0` is tested: send FIFO empty. The receive count is never read |
| `0x24` | LSR | cleared to 0; the kernel clears bits 0 and 2 after each byte |
| `0x30` | DL | init `260000000 / (1000000 << 4)` = 16 (that the operation is this division is **inferred**; 16 fits 1 Mbit/s at 16 samples) |
| `0x34` | CKS | init `0x4000` (clock source behind it: **open**) |
| `0x40` | SRR | init `0`, then a 1 ms pause |
| `0x50` | name **open** | init `0x0f` |
| `0x54` | receive trigger | init `1` |
| `0x58` | send trigger | init `8` |
| `0x04`, `0x20`, `0x44` | | mapped, never written |

Order of the init (at driver load and at power-up): SCR=0, FCR=6, FSR=0, LSR=0, DL, CKS, SCR=2, SMR=0x20, SRR=0,
pause, `0x50`=0xf, `0x54`=1, `0x58`=8, FCR=0, SCR=0x32.

**The driver does not move the frame bytes itself.** The kernel's interrupt routine does, one byte per
interrupt, through memory it shares with the driver; the driver itself writes only single bytes (ENQ, ACK, NAK).

- Per interrupt the kernel reads FSR. `(FSR & 0x9f) != 0` is a receive, else a send.
- Receive: it stores the low byte of FSR and FRDR, then `FSR &= 0xff60`, `LSR &= 0xfffa`, and sets a "stop
  sending" word. A stored status with any of `0x9c` (ER, BRK, FER, PER) is a line error for the driver.
- Send: if "stop sending" is 0 and FSR bit `0x20` (TDFE) is set, it writes one byte of the frame to FTDR. While
  bytes remain TIE stays on, else it is cleared (also when "stop sending" is set). Then `FSR &= 0xff9f`.
- The kernel finds a frame's length itself and wakes the driver only when the frame is complete: byte 1 must be
  `02` (if not: wake at once); byte 2 gives the length (`FE` = extended, then bytes 6 to 8 are the length, high
  first). When no frame is expected, every single byte wakes the driver. A send does not wake it.
- A single byte from the driver waits up to 100 ms for an empty send FIFO.

For a model of the port: the interrupt line is level-like; raise it while `RIE && receive FIFO not empty`, or
`TIE && TDFE`. Give FSR bit 1 (RDF) while the receive FIFO holds a byte, and none of `0x9c`. Writing 0 to RDF or
TDFE must not hide a condition that still holds, or bytes are lost (**inferred** from one byte per interrupt; the
real chip's behaviour here is **open**). FCR bit 1 empties the receive FIFO. FDR bits 8 to 14 read 0 when the send
FIFO is empty.

## 2. Bytes on the wire

Control bytes: ENQ `05`, ACK `06`, NAK `15`, STX `02`, ETX `03`. Whoever wants to send, sends ENQ and waits for ACK.

| Frame | Bytes | Length field | Checksum |
|---|---|---|---|
| Short, payload n = 1..251 | `02 L payload 03 CS` (n + 4 bytes) | `L = n + 2`: itself, the payload, ETX | low 8 bits of the sum from `L` through ETX |
| Extended, n ≥ 252 | `02 FE p0 p1 p2 LEN_hi LEN_mid LEN_lo p3 … p(n-1) 03 CS` (n + 7 bytes) | `LEN = n + 5`: all bytes from `FE` through ETX | low 8 bits of the sum from `FE` through ETX |

In the extended form the first three payload bytes stand before the length. The unit sends extended frames of any
length (it warns above n = 0x403) and reads them only with `LEN <= 0x400` (n ≤ 1019).

Examples. Payload `D8 01 00` from the main processor: `05` / `06` / `02 05 D8 01 00 03 E1` / `06`
(`05+D8+01+00+03 = 0xE1`). Payload `58 01 00` from the sub-CPU: `05` / `06` / `02 05 58 01 00 03 61` / `06`.
Extended, n = 300: `02 FE p0 p1 p2 00 01 31 p3..p299 03 CS`, 307 bytes.

### The main processor sends

| Step | Who | Bytes | Timing |
|---|---|---|---|
| 1 | main | `05` | after emptying its receive FIFO |
| 2 | sub | `06` | within 20 ms of the ENQ |
| 3 | main | the frame | |
| 4 | sub | `06` | within 50 ms, counted from the driver's handling of the first ACK, not from the frame's last byte |

- The sub-CPU must send nothing while the frame runs: any received byte stops the sending (the driver logs
  `Send Data not finished`).
- Answer to ENQ is `15`: the unit waits 10 ms and sends ENQ again; not counted as an error.
- Answer to ENQ is `05` (both want to send): the unit sends `15`, empties its FIFO, waits 5 ms and sends ENQ
  again; not counted. **The main processor never yields.**
- Any other answer to ENQ, no answer in 20 ms, anything but `06` after the frame, or nothing in 50 ms: error
  count N + 1, and the exchange starts again from ENQ at once.
- N = 6: the write fails (`Write Error Event`, `Send Command Error`). With nothing at the other end this is six
  `TimeOut Error [ state 2 ]` in about 120 ms (**PC**).
- A write as a whole waits 10 s at most. Writes are one at a time.

### The sub-CPU sends

| Step | Who | Bytes | Timing |
|---|---|---|---|
| 1 | sub | `05` | |
| 2 | main | `06` | only when the driver is idle |
| 3 | sub | the frame | complete within 50 ms of the driver's ACK |
| 4 | main | `06` or `15` | |

- Wait for the ACK before the frame. On a wake-up the idle driver looks only at the **last** byte received:
  `05` → ACK; `15` → ignored; anything else → the unit sends `15`, error count M + 1.
- The unit sends `15` and counts M + 1 when: the first byte is not `02`, fewer bytes came than the length says,
  no `03` at the end, the checksum is wrong, a line error, or the frame is not complete in 50 ms
  (`TimeOut Error [ state 1 ]`). After any of these the driver is idle: start again with ENQ.
- A good frame that the driver's thread handles more than 30 ms after its last byte is dropped with M + 1 and
  **without** an answer.
- M = 6: `Read Error Event` is logged and the counts are cleared; nothing else happens.
- N and M are cleared by every good frame in either direction.
- After a line error the driver sends `15`, clears FSR and sleeps 20 ms.

## 3. The driver's states

Events: data, line error, time-out, write request. A line error in any state leads to idle.

| State | Wait | Data | Time-out | Write request |
|---|---|---|---|---|
| 0 idle | 20 ms | ENQ → ACK, state 1; else stay | nothing | send ENQ → state 2 |
| 1 receiving a frame | 50 ms | check, ACK or NAK → 0 | NAK, M + 1 → 0 | waits; the ENQ goes out when state 0 is reached |
| 2 ENQ sent | 20 ms | ACK → frame out → 3; else → 0 | N + 1 → 0 | waits |
| 3 frame going out | 50 ms | ACK → done → 0; else N + 1 → 0 | N + 1 → 0 | waits |

The state number is the one in the log's `TimeOut Error [ state N ]`.

**Start-up.** The driver's thread sets RIE, waits 10 ms once, and idles. It needs nothing from the sub-CPU
before it sends: no first ENQ, no ready message, no pin. The first write sends ENQ at once.

## 4. What the driver gives the programs

- **No routing, and no payload byte is looked at.** Every good frame goes into one ring of 0x4000 bytes. Three
  readers each see every frame: the device's read call, and two control calls (8, a "MON" read, and 10, an
  "LVDS" read; `LVS.dll` and `MON.dll` also open `SUB2:`, their use of these was not read).
- A read returns one frame's payload (without STX, length, ETX, checksum), or 0 if there is none; it never
  waits. If the ring fills up, it is cleared and the next read fails (`WriteBuffer Overflow`).
- An event that a client names is set after every good frame, before the ACK goes out.
- A write takes the payload byte for byte; the driver adds the frame. It returns the length or -1.
- The registry has one driver for the prefix `SUB`, index 2. `NEventWatcher.exe` is the reader
  (`subcpu-messages.md`).

## 5. Other hardware the driver touches at init

None of it waits or decides anything:

- GPIO banks 0 to 5 (`0xe605n004`): the first word of each is read once. The expansion bus at `0x18000700`: the
  same. No pin is read or driven afterwards.
- ADC at `0xe6e52000`: bit 2 of the word at `+4` is set.
- A log device `LGD1:`; if it does not open, logging is skipped.

## 6. The stand-in (`machine/ihu_sub.h`)

- The port: a receive FIFO of any length; RDF while it holds a byte; TDFE and TEND always set. Interrupt 186
  while (RIE and a byte waits) or TIE.
- The link in both directions as above, short and extended frames. A frame from the unit that is too short,
  has no ETX or a wrong sum gets a NAK; a good one longer than the stand-in's buffer is acknowledged and not
  looked at.
- Who has the line: from the unit's ENQ to the end of its frame nothing of ours goes out. An ACK counts only
  when the unit has read every byte it answers; an earlier one belongs to an ENQ that was given up. A frame from
  the unit that stops half way is dropped after 25 ms without a byte; the unit's turn ends 50 ms after our ACK if
  no frame starts.
- Up to 64 messages wait for the unit. A state message (speed, modes) replaces a waiting one of the same command.
- `IHU_SUBLOG=1` prints every message of both directions.
- Not modelled: line errors, and the registers other than SCR, FTDR, FSR, FRDR, FCR and FDR.

## Open

- The real chip's behaviour when RDF or TDFE is cleared while the condition holds; the name of register `0x50`.
- Whether the kernel's time stamp for the 30 ms rule runs on the same clock as the driver's (taken to be so).
- What the two extra readers (calls 8 and 10) are used for.
