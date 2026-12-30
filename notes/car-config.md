# The car configuration: what the unit believes the car has

Marks: **read** (from the unit's programs), **PC** (seen in the emulator), **open**. Nothing here is from a car.

## What it is

- A block of 2048 bytes: 256 records of 8 bytes, each an id (record number + 1) and seven parameters. Record `r`,
  byte `p` (1..7) is car configuration parameter `7r + p` (**read**). Example: parameter 158, the head-up display,
  is byte 4 of record 22, offset 180 of the block.
- The unit's programs ask a settings library for single values (vehicle type, steering wheel side, gearbox,
  head-up display, ...). It reads them from shared memory at every call (**read**).
- The unit keeps the block **twice** (**PC**): one copy is filled at the start from the settings it saved at an
  earlier run, and that is the one its programs read; the other takes what the vehicle processor sends.

## Message `0281`: the car's block, from the vehicle processor

| Byte of the data | Meaning |
|---|---|
| 0 | frame number, from 1 |
| 1 | number of frames; the block is complete when byte 0 equals byte 1 |
| 2 | number of 8-byte records in this frame |
| 3.. | the records, in order, from record 0 |

- The unit does not ask for it (**read**: no request found). It takes it once per start; later frames are logged
  as not set (**read**).
- The frames must carry the block from its first record: the unit starts from zeros and replaces all of its copy
  (**read**; **PC**: one late frame alone left that copy with eight records).
- The unit logs each frame and then the applied block (**PC**): `SetRcvCarConfigParameter(FrameNo:.., TotalNo:..,
  RcvSize:...)`, `SetCarConfig ...`.
- **It does not change what the programs read in the same run (PC).** Sent right after the system parameters, six
  frames were taken and applied, and the driver display's manager still read the old head-up display value 13 s
  later; after a reset of the machine too, since the emulated unit saves nothing. In a car the received block is
  presumably saved and counts from the next start (**read**: the save copies it; **open**: when it saves).

## What the emulator does

- `ihu carconfig read` finds the unit's own block in the memory of a running unit, by the four parts of it that
  the unit prints at its start (`CarConfigParameter 000-007[...]`), and keeps it in the unit's folder. It is the
  configuration of the car the dump came from, so it is as private as the dump.
- The setting `car_config = "PARAMETER=VALUE ..."` (flag `--car-config`) changes values at each start. The tool
  writes the whole changed block as `0281` frames of 31 records, and the vehicle-processor stand-in sends them
  right after the unit got its system parameters (`968A`).
- Because the unit reads its saved copy, the stand-in also changes that copy in the unit's memory at the same
  moment. A copy is found by its content, record by record: a record that changes, with the records beside it as
  far as 64 bytes each way and as far as its memory page goes (a copy may lie in pages that are not neighbours).
  If nothing is found it looks again every half second, 20 times, and then warns. This stands in for "saved, and
  started again"; no address of the unit's programs is used. `ihu carconfig` says how many bytes were changed in
  the running unit.
- `ihu carconfig read` refuses a unit that is still starting, one started with `car_config`, one that remembers
  (`--keep`), another unit than the one named, and a block that differs from the one on file.
- `./ihu check` ignores `car_config`.
- **Limit**: the copy the programs read differed from the other from record 161 on (**PC**, one unit), so a
  parameter above 1127 may be sent and yet not be seen by the programs.

## Parameter 158: the head-up display

- 2, 4 or 5 is a car with one (**read**: the unit's HUD senders test for these). 4 and 5 pick the turn-symbol set
  the driver display's manager loads for the HUD (**read**).
- With `car_config = "158=4"` (**PC**; the first three points in six runs, the menu in one): the display manager logs `Set_HUDStatus : m_HUDStatus = 4`; the
  unit sends `B600`, `B601`, `B602` and `B603` to the vehicle processor at its start; Settings, My Car, Displays
  gains "Head-up display options" with four switches (navigation, road sign information, driver support, phone)
  and a greyed calibration entry; unticking the first switch sent `B603` once more with a changed byte.
- Without it none of these appear (**PC**, one run).
- **Open**: what `B600`..`B603` carry byte by byte (the stand-in does not answer them); what makes the calibration
  entry active (the HUD's status message `B680`, by the reading); what the values 2, 4 and 5 mean in a car.

## Other parameters

Known by name from the settings library's getters (**read**, not tried): 1 vehicle type, 8 steering wheel
position, 9 gearbox, 155 speed warning, 156 outer rear-view mirrors, 157 combined instrument (the driver display),
159 safety belt reminder, 160 instrument cluster calibration, 161 unit settings. A wrong value can take a menu or
a function away: change one at a time.
