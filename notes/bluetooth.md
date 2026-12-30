# The Bluetooth chip's serial link

The unit (IHU 3.2) has a Bluetooth chip of CSR's on a serial port of the R-Car H2, HSCIF1. Without an answer from it
the driver retries for ever, and two tiles of the home screen stay at "Loading...": Phone, and the one for phones on
the cable (CarPlay). Our stand-in is `machine/ihu_bt.h`; the settings' EEPROM is on the I2C bus in `machine/ihu_eth.h`.

Marks: **read** = worked out from the code of the driver, `XBD.dll` (one reading); **PC** = seen in the emulator;
**open**.

## The port

- HSCIF1 at `0xe62c8000`, interrupt 187. The unit sends by DMA (SYS-DMAC channel 5, interrupt 237, request `0x4d`).
  An answer's first bytes (type, code, length) come by the port's interrupt, the rest by DMA on the same channel
  (request `0x4e`) (**read**, **PC**).
- The bytes are the UART transport of the Bluetooth specification: 1 command, 2 data, 3 voice, 4 event, then the packet.

## The start

1. The chip's reset pin goes low and high. The driver sends a 12-byte packet that is no HCI packet (type `0x81`) until
   the chip answers with an empty "command status" (event `0x0f`, status 0, command 0): 40 times, 100 ms apart, then
   it gives up and the stack starts it all again (**read**, **PC**: this loop was all there was without the stand-in).
2. HCI Reset.
3. The chip's settings are read from an EEPROM on I2C bus 2 at address `0x55`: start, end, records, and a CRC-32 (in
   words whose bytes are swapped in pairs). The stand-in's holds no records and a good CRC (**PC**: taken).
4. Read Local Version, then settings by vendor command `0xfc00` (CSR's BCCMD: `c2`, then words: type, length, number,
   variable, status, value). An answer has type 1, the same number and status 0. For some chip revisions the
   driver also loads patches; the stand-in's revision, 1, is none of them (**read**, **PC**).
5. A warm reset, also by BCCMD, answered by the empty "command status" again; the line's speed changes here, which the
   stand-in need not know. Then the sound link's settings.
6. The stack above asks and sets the usual things: buffers, features, address, name, class, visibility (**PC**).

## What it sets free: CarPlay

With Bluetooth up, the unit's CarPlay program goes on with its start and asks the chip that holds the certificate for
phones (I2C bus 1, address `0x10`) for its length. With nobody there it tried 50 times, 100 ms of busy waiting each, and
the unit's start took 7 s longer. `machine/ihu_eth.h` has a chip that answers "length 0", and the program goes on
without a certificate (**PC**). So CarPlay itself cannot work here.

The start is still about 3 s longer than without Bluetooth (Mac, three starts each, in turn: 32.9 s and 35.8 s on
average). The stand-in's own part is 0.2 s of the unit's time; the rest is put down to CarPlay's start, which did not
happen before (inferred).

## What the stand-in says

A healthy chip and nobody near: a search takes the time it was given and finds nothing, a call to a known phone ends
with "page timeout" after 5 s. Commands about a link are answered "unknown connection". What it has no answer of its
own for gets "done"; `IHU_BTLOG=1` in the environment lists every command in `io.txt`.

**PC**, 2026-12-30: Phone says that no phone is connected, the CarPlay tile asks for a device; Phone, "add phone"
searches and then says that no device was found.

**Open**: a phone. There is no radio, no pairing and no link; a call to a paired phone was not seen. Whether a real chip's
EEPROM holds what the unit needs for its sound is not known here.
