# Who gives the unit its default route

The unit (IHU 3.2) has no default gateway of its own: `CommManager.exe` adds a default route when the car's modem
(VCM) announces itself as the internet gateway with one message of the modem link (`vcm-link.md`). Our stand-in
sends that message from `tool/src/vcm.rs` when the network is `filtered`; `tool/src/gate.rs` then decides what
gets out.

Marks: **read** = worked out from the code of `CommManager.exe` and `Telematics.exe` (one reading); **PC** = seen
in the emulator; **open**.

## Short answer

- `CommManager.exe` adds the route with `CreateIpForwardEntry` and takes it away with `DeleteIpForwardEntry`
  (iphlpapi). No other program of the unit's application side uses these (**read**). The registry gives the unit's
  Ethernet adapter the default gateway 0.0.0.0.
- The trigger is the modem's **A3/0308 InternetGateway set-request with the value "VCM"**: data byte `80`. The
  unit answers with a response `80`; by the code that response is only sent when the route call succeeded or the
  route was already in (**read**).
- **PC**: the unit answers `80` (after 10 ms to 0.5 s), and from then an app's `connect` works, where before it
  failed with 10051. The routing table itself (`route print`) was not looked at.

## The bytes

```
VCM -> IHU  00a3 0308 00000009 a3080254 02 02 00 00 80    set-request, InternetGateway = VCM
IHU -> VCM  00a3 0308 00000008 a3080254 02 70 00 00       acknowledgement
IHU -> VCM  00a3 0308 00000009 a3080254 02 04 00 00 80    response: accepted
VCM -> IHU  00a3 0308 00000008 a3080254 02 70 00 00       the modem's acknowledgement
```

Byte 3 of the handle (`54` here) is the counter. **PC**: exactly this exchange.

The data is **one whole number of 2 bits, with no group bit before it** (range 0..3), in a request (kind 00) or a
set-request (kind 02) (**read**):

| Data | Value | Meaning | Effect in `CommManager.exe` (**read**) |
|---|---|---|---|
| `00` | 0 | none | "disconnect": takes the route away if the Wi-Fi station link is the one in use |
| `40` | 1 | the unit itself | goes to the link in use (Bluetooth or USB) |
| `80` | 2 | VCM | the Wi-Fi station link, next hop the VCM |
| `c0` | 3 | TEM | the PSIM link, next hop the TEM |

## The route (**read**)

One routing object in `CommManager.exe` (class `DM_RoutingTableControl`) does four things:

| Operation | What |
|---|---|
| save | finds the adapter by name (`GetAdaptersAddresses`), deletes every route with destination 0 on it, and keeps the one with the lowest metric as a pattern. None there: makes a pattern (destination 0, mask 0, next hop 0, type 4, protocol 3, metric = the adapter's + 1). Marks the pattern valid |
| delete | deletes every destination-0 route on the adapter |
| add | pattern not valid: error 0x4b0. Route already in: nothing. Else sets the next hop and calls `CreateIpForwardEntry`; failure: error 0x4b5 |
| add / remove a net route | used for 192.168.55.0/28, below |

Links and their adapters:

| Link id | Link | Adapter |
|---|---|---|
| 0x10102 | Bluetooth PAN | `BTCENDIS1` |
| 0x10201, 0x10202 | USB tethering | named at run time |
| 0x10401 | PSIM | `MBRIDGE1` |
| 0x10501 | Wi-Fi station | `MBRIDGE1` |

The PSIM and the Wi-Fi station link share one pattern.

- Next hop: for the Wi-Fi station link the text of `IPAddressVCM`, for the PSIM link `IPAddressTEM`, both from
  `[MAIN_SETTING]` of the unit's `\SD2\APL\RES\Telematics\IPCommandBus.ini`: 198.18.32.1 and 198.18.48.17.
  **No address comes from a message.** DNS is not touched on this path.
- When the Bluetooth or a USB link gets the default route, a route 192.168.55.0 mask 255.255.255.240 for the Wi-Fi
  station link is added too, and removed with it. Guess: the modem's hotspot net, reached through the VCM when the
  phone is the way out.

## From the message to the route (**read**)

1. `Telematics.exe` decodes A3/0308 and passes the value on as 4 bytes.
2. `CommManager.exe` takes it as command 0x308, kind 2: value 2 goes to the Wi-Fi station link, value 3 to the PSIM
   link, any other to the link in use. Then it stores the value. Exception: while apps hold internet requests and
   the value is not 0, nothing is switched: the value already stored is answered as accepted, another one gets
   error 9.
3. The Wi-Fi station link: value 2 makes it the link in use and calls its state's "connect"; value 0 calls
   "disconnect", which deletes the route. "Connect" by state:

   | State | On "connect" |
   |---|---|
   | Init (0) | **nothing, and no answer** |
   | InternetNonConnected (8) | adds the route. Success: answer "ok, 2", state InternetPreparing. Failure: error answer, state stays |
   | InternetPreparing (0x12) | stored value already 2: answer "ok, 2" only. Else as InternetNonConnected |
   | InternetConnected (5) | answer "ok, 2" only |

4. The answer: ok is a response (kind 04) with the value; not ok is kind E0 with 8 bytes from `CommManager.exe`
   (0x20, 0), or with a given code (9 above). How E0 looks on the wire was not read.

After the route is in, the state InternetPreparing starts a connection check of its own (classes named
`...RegionalCheck`, `...NodeCheck`). Guess: this is what asks DNS for `cnep.volvocars.com` right after the Wi-Fi
sequence ends (**PC**: the question comes 0.1 s after the sequence's last answered 0308). A failed check does
not delete the route in the code read.

## What must be true first (**read**, partly guess)

- **The Wi-Fi station link has left Init.** It does so on a broadcast to all four links during the start. Who sends
  the broadcast was not followed. Sent too early, 0308 gets no answer: ask again. The stand-in repeats it every 5 s
  from 45 s on until the response comes.
- **The pattern is valid.** Only the PSIM link makes it: on the same broadcast its Init state calls "save", which
  needs an adapter named `MBRIDGE1`. The Wi-Fi station link never calls "save".
- No registry value, car configuration or "internet source" choice is tested on this path. A3/0310 and 0311
  (InternetSourceCtrl BT/USB), 030A (ConnectivityStatus; the Wi-Fi station link ignores it), 030F
  (CurrentInternetSource) and the Wi-Fi notices are not needed for the route. Car configuration elsewhere in
  `CommManager.exe` was not searched.
- 030F for the record: one number of 8 bits (range 0..255); wire values 0..3 stand for 1..4 inside the unit, which
  also sends it as a set-request. What 1..4 mean was not read.

## Open

- The routing table after the answer: only an app's working `connect` shows the route (**PC**).
- If an answer `80` comes and the route is not there: the state was Preparing or Connected (answer without a call),
  or something deleted it ("save" for another link on `MBRIDGE1`, a later `00`).
- The path of 0308 from `Telematics.exe` into `CommManager.exe` was matched by the data layout and the values, not
  followed call by call.
- The unit's firewall (`DM_FirewallControl`) and its proxy classes were not read: a route alone may not be all for
  the unit's own programs.
