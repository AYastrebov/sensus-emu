# The unit and the car's modem (VCM): the protocol on UDP port 50000

What `Telematics.exe` of an IHU 3.2 sends to and accepts from the car's modem, the VCM, over the unit's Ethernet,
and what our stand-in answers. The stand-in is `tool/src/vcm.rs`. How the unit gets its default route from this
link is in `vcm-route.md`.

Marks: **read** = worked out from the code of `Telematics.exe`, one reading, not checked again unless **PC** stands
beside it; **PC** = seen in the emulator; **open** = not known. The Wi-Fi sequence follows sls13n's vcm-simulator
(github.com/sls13n/vcm-simulator; captures from a car, by its author); here it runs to "connected" (**PC**).

## Addresses

| Address | Who | |
|---|---|---|
| 198.18.34.1/16 | the unit | **PC** |
| 198.18.32.1 | the VCM, UDP 50000 | **PC**: the unit sends there |
| 198.18.48.17 | a second sender in the unit's table, the TEM | **read**, the address inferred from the order in which settings are loaded; **PC**: the unit looks for it by ARP 100 s after the start |

`UGW.exe` also opens TCP to 198.18.32.1:13400, 25 s after the start (**PC**). It is diagnostics over IP, with a
prepared routing request, source address 0x0E80 (**read**). The stand-in does not answer it.

## A message

All numbers big-endian.

| Bytes | What |
|---|---|
| 0-1 | service: 0xA0 + the operation's high byte (A1..AC), or FFFF |
| 2-3 | operation |
| 4-7 | length of all that follows byte 7 |
| 8-11 | handle: service's low byte, operation's low byte, kind, a counter. A response repeats the request's handle |
| 12 | protocol version, 2 |
| 13 | kind: 00 request, 01 set-request with no answer wanted, 02 set-request, 03 request for notices, 04 response, 05 notice, 06 cyclic notice, 70 acknowledgement, E0 error |
| 14 | data type: 0 = packed as below, 1 = plain bytes |
| 15 | 0 |
| 16.. | data |

Packed data is written bit by bit, highest bit first, with no padding between fields (like ASN.1 unaligned PER).
Each group starts with one bit that the unit reads and ignores (it writes 0 there itself). A whole number from lo to
hi takes as many bits as hi - lo needs and holds value - lo (**read**).

The names of kinds 01 and 03 are the usual ones of this protocol, not read in the unit; the unit was not seen to
send either.

## Rules (**read**, timing **PC**)

- The unit acknowledges (kind 70) every message it accepts, responses and notices too, except kinds 70, 06 and E0.
  **PC**.
- It waits 500 ms x 1.5^n for an acknowledgement and repeats seven times, then gives up. The settings are in the
  unit's `\SD2\APL\RES\Telematics\IPCommandBus.ini`. **PC**: repeats after 0.5, 1.5, 1.1, 1.8, 2.6, 3.8, 5.8 s.
- For the response it waits 500 ms x 2^n and asks twice more.
- **An acknowledgement with no response after it is worse than silence** (**PC**): with the download status request
  only acknowledged, `OTAManager.exe` stopped answering the unit's watchdog 173 s after the start (log token
  `ProcSanity Err: OTAMANAGER.EXE`). With no acknowledgement, or with a response, a run of five minutes has none.
- Dropped by the unit: a length under 4, a datagram shorter than its length says.
- Errors the unit answers (kind E0), by code: 1 an unknown service, 2 an unknown operation or sender, 3 a kind not
  allowed for the operation, 4 a protocol version over 2, 9 more than ten commands open.
- The "I am here" message (FFFF/FF01, kind 06, data type 1, 4 data bytes) goes out every second. Of the other
  side's the unit reads only data byte 0 (a mask of groups) and byte 1 (a state); the counter in byte 11 need not
  count. If it stays away, the unit marks that sender as gone and tells its programs; no restart follows.

What the stand-in makes of these rules: it acknowledges only what it also answers. Kind 01 wants no answer, so its
acknowledgement is the whole reply and is sent. Kind 03 wants notices the stand-in does not have: like an unknown
request it gets nothing. Errors (E0) are never acknowledged.

## What the unit asks at its start, and the stand-in's answers (**PC**)

| After | The unit sends | The stand-in answers | The unit then |
|---|---|---|---|
| 37 s | A9/0902 request: position | response, then the same as a notice each second | acknowledges every one |
| 76 s | A4/0400 request: Wi-Fi mode | response, data `00` | logs `OnResponseWlanMode`, `ApMode [0]`, `StaMode [0]` |
| 80 s | AB/0B04 notice, data `60 00 00 00`: install state, nothing in progress | acknowledgement | - |
| 80 s | AB/0B01 request: download status | response, data `00` | logs `downloadstatus : status[0] listcount[0]` |

That Wi-Fi mode 0 means "off" and download status 0 "nothing" is a guess from those log lines. What a real VCM
answers to these three is **open**; the stand-in's answers are the smallest the unit's decoder takes.

## Wi-Fi, by taps in the unit (**PC**, `./ihu wifi`)

The answers are those of vcm-simulator's state machine, ported into the stand-in (`tool/src/vcm.rs`, module `wifi`).

| Step in the unit | The unit sends | The stand-in | The unit shows |
|---|---|---|---|
| Settings > Communication > Wi-Fi opened | A4/040D and A3/030F requests | responses (`0000`, `00`): state "handshake" | the page, box empty |
| the box ticked | A4/0400 set-request, data `20` | asks A3/0311, 0310, 0308 (twice) in turn, the unit answers each; then the response `20`: state "scanning" | a spinner, then the box ticked |
| | | notice A4/040D every 5 s with a network | "Available networks" with the stand-in's test network `testas`, WPA2 AES |
| the network tapped, 8 letters typed, Confirm | A4/0408 set-request, 16 data bytes with the password | acknowledgement, kind E0 `48`, response, notices, a request A3/0308 that the unit answers: state "connected" | the network marked, the Wi-Fi sign in the top bar; logs `Notify Connection Status[1]` |

Right after "connected" the unit asks the VCM's address for the name `cnep.volvocars.com` by DNS. With the network
closed this is not answered; no exception and no watchdog error followed in 2.5 min (**PC**).

What the stand-in does beyond vcm-simulator's state machine. **None of this is from a capture or was seen with the
unit: guesses**, each with a unit test in `vcm.rs`:

- **The box unticked** (A4/0400 set-request, data `00`, taken to be the opposite of `20`): acknowledgement, response
  `00`, back to "handshake" (Wi-Fi off, the page open), no more network notices. What a real VCM sends then, and
  whether the unit wants notices too (A4/0400 `00`, A3/030A), is **open**.
- **The Wi-Fi mode asked** (A4/0400 request): `00` while off, and while on the byte the unit set itself (`20`). `00`
  decodes as ApMode 0, StaMode 0; that `20` reads back as "station on" was not checked.
- **Switching on that does not end**: if the unit answers one of the stand-in's requests (A3/0311, 0310, 0308) with
  an error, or with nothing for 30 s of the PC's time, the sequence is given up and the unit's set-request,
  acknowledged at the start, gets the response `00`: no acknowledgement is left without its answer.
- **A connection that is not confirmed** (no response, or an error, to the last A3/0308 within 30 s): back to
  "scanning", the network is offered again.
- **Repeated answers**: a response of the unit moves the sequence on only if it carries the counter of the request
  that is open; any other is acknowledged and no more. A repeated set-request `20` during setup is acknowledged
  again.

Not tried: a wrong password, disconnect, the box unticked with the unit, the saved networks, the car's own access
point ("hotspot") and the modem sharing pages.

## The way out (`network = "filtered"`, **PC**)

From 45 s on the stand-in sends `00a3 0308 00000009 a3080230 02 02 00 00 80` (A3/0308 set-request, data `80`: the
VCM is the internet gateway) every 5 s, until the unit's response with the same handle and `80` comes. The unit
acknowledges at once and answers 10 ms later; from then an app's `connect` works (before: error 10051). Who adds
the route: `vcm-route.md`.

DNS questions to 198.18.32.1 port 53 are answered by the stand-in: a name on the allow list gets A records with
60 s to live, any other gets code 3. TCP to the addresses so named is carried by `passt`, or by a second QEMU where that is not installed (`tool/src/gate.rs`).

## Position (A9/0902), 344 bits with no receiver channels

| Bit | Bits | Field | Range, unit |
|---|---|---|---|
| 0, 1, 2 | 1 each | group bits | 0 |
| 3 | 7, 4, 5, 5, 6, 6 | year, month, day, hour, minute, second (UTC) | 2000..2127, 1..12, 1..31, 0..23, 0..59, 0..59 |
| 36 | 1, 10, 30 | group bit, GPS week, time of week | 0..1023, 0..604799999 ms (not used) |
| 77 | 1, 1, 32, 32 | two group bits, longitude, latitude | -2^31..2^31-1 and -2^30..2^30, in 360/2^32 degrees |
| 143 | 16 | altitude | -1000..60000, 0.1 m |
| 159 | 1, 17, 17, 18, 16 | group bit, speed, horizontal speed, vertical speed, heading | 0..100000, 0..100000, -100000..100000 (unit: guess mm/s), 0..35999 in 0.01 degree |
| 228 | 1, 6 x 1 | group bit; GPS, GLONASS, Galileo, SBAS, QZSS L1, QZSS L1 SAIF used | |
| 235 | 1, 3, 1, 1 | group bit, fix (2 = 2D, 3 = 3D, 4 = start-up), DGPS used, own ephemeris | |
| 241 | 1, 1 + 6 x 5, 1 + 6 x 5 | group bit; satellites in view, satellites used, per system | 0..31 |
| 304 | 1, 4 x 8 | group bit; four DOP values | 0..255, 255 = not valid |
| 337 | 7 | number of receiver channels (their layout was not read) | 0..127 |

**read**. Which of the two 32-bit numbers is the longitude is inferred from their ranges; the field names are ours,
not the unit's.

- As a response the data is decoded, logged and dropped. As a notice it goes on to `NSensorSystem::SetGPSData` and
  from there to `NEventWatcher.exe` (**read**). Whether the map then shows that place is **open**.
- The stand-in fills speed, horizontal speed and heading from the car's movement along its route
  (`tool/src/drive.rs`; speed x 1000 on the guess that the unit is mm/s). **PC**: the unit acknowledges these
  messages as before; what it does with speed and heading was not looked at.
- **The position does not set the unit's clock** (**read**; **PC**: with the notices alone the clock stayed
  "--:--"). The clock is set by the vehicle processor's message `A288`: see `subcpu-messages.md` and
  `machine/ihu_sub.h`.

## Operations the unit's table knows (**read**)

"asks": the unit sends the request and takes a response (and, where noted, notices). "answers": the other side
asks. The service byte is 0xA0 + the operation's high byte.

| Operations | Names | Side | From |
|---|---|---|---|
| 0102, 0103, 0107, 010A | SVTStatus, TNStatus, SubscriptionActivation, RescueStatus | asks, notices too | TEM |
| 0104, 0105, 0108, 010E, 0115 | TelematicSettings, PositionData, ServiceActivation, SendToCarConfirmation, EcallSettings | asks | TEM |
| 0106, 010D, 010F, 0114 | TextMessage, SendToCar, ClimateTimers, GenericSettingSynch | answers | TEM |
| 010B | IHUSystemInfo | answers | both |
| 0110, 0113 | ServiceBooking, SoHPackageUploaded | takes notices | VCM |
| 0302..0307, 030D | PSIM data counter, reset, network configuration, connect, connection status, roaming, AccessRightPinCode | asks | TEM |
| 0308, 0310, 0311 | InternetGateway, InternetSourceCtrlBT, InternetSourceCtrlUSB | answers | VCM |
| 030A, 030F | ConnectivityStatus, CurrentInternetSource | asks, notices too | VCM |
| 030B, 030C | ConnectWorkshopWlan, WorkshopWlanDetected | takes notices | VCM |
| 0400, 0406, 0408, 040D | WLANMode, WLANAPConnDev, WLANSTAConnect, WLANSTAStatus | asks, notices too | VCM |
| 0401, 0404, 0405, 0409, 040B, 040E, 040F | WLANFreqBandSelect, WLANAPSSID, WLANAPPasswd, WLANSTADisconnect, WLANAPStatusSettings, WLANSTARememberedNetwks, WLANSTAForgetRememberedNetwk | asks | VCM |
| 0402 | WLANChannelFreqInfo | takes notices | VCM |
| 0501..0509 | PSIM security, enter code, register state, network operators, operator command, state, phone mode, signal strength, USSD | asks | TEM |
| 0702, 0703, 0801, 0803, 0804 | PremiumAudio, CallHandling, TEMIdentification, TEMRadioMode, TunerFrequencies | mixed | TEM |
| 0805 | DLCConnectedSignal | asks, notices too | VCM |
| 0901 | DeadReckonedPosition | answers | TEM |
| 0902, 0903 | GNSSPositionData, GNSSPositionDataAccuracy | asks, notices too | VCM |
| 0A01, 0A02, 0A04..0A07 | RemoteDiagnosticLink, RemoteDiagnosticInfo, TextFromOperatorToUser, CurrentJ2534Session, CurrentDoIPState, CurrentDoIPConnection | takes notices | VCM |
| 0A03 | RequestUserAuthentication | answers | VCM |
| 0B01 | DownloadStatus | asks, notices too | VCM |
| 0B02, 0B03, 0B05 | DownloadSoftware, DeletedSoftware, CancelDownload | asks | VCM |
| 0B04, 0B06 | DeviceInstall, LocalStorage | answers | VCM |

The stand-in answers only the operations named in the sections above; every other request gets nothing.

## Open

- What the VCM really answers to the three start questions.
- What the unit would do with a way out after "connected": it asks for `cnep.volvocars.com` and gets no answer here.
- What the unit does with the position beyond `NEventWatcher.exe`.
- The TEM: whether a car with a VCM has one at all (the unit looks for 198.18.48.17).
