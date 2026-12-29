# What a sideloaded app can send to the driver display: `QVICIFBuiltInDIM`

A Qt app on the unit (IHU 3.2) reaches the driver display only through the class `QVICIFBuiltInDIM` of the unit's
`QtVictoriaIF.dll`: "now playing", and an item list. This note gives the item list's API for a C caller and where
the list ends up: **on this firmware nobody reads it**, only now playing and the app's name arrive. The display's
side of the link is in `dim-link.md`; the stand-in that shows what arrives is `tool/src/dim.rs`.

Marks: **read** = worked out from the code of `QtVictoriaIF.dll`, `QtArbiter.exe` and `HMIManager.exe` (one
reading); **PC** = seen in the emulator with a trial app; **open**. "Inferred" marks a conclusion no code states.
Nothing here was tried in a car.

## 1. Exports and C signatures

The DLL's code is ARM, not Thumb; a call through `GetProcAddress` is not affected. `this` goes in r0, the arguments
follow in r1 to r3; a `bool` comes back in r0 (use `& 0xff`). All **read**.

| Export | C signature |
|---|---|
| `?GetInstance@QVICIFBuiltInDIM@@SAPAV1@XZ` | `void *GetInstance(void)` |
| `?Initialize@QVICIFBuiltInDIM@@QAAXXZ` | `void Initialize(void *self)` |
| `?AddEventCallback@QVICIFBuiltInDIM@@QAA_NPBVAbstractQVICIFBuiltInDIMCallBack@@@Z` | `bool AddEventCallback(void *self, const Callback *cb)` |
| `?DeleteEventCallback@QVICIFBuiltInDIM@@QAA_NPBVAbstractQVICIFBuiltInDIMCallBack@@@Z` | `bool DeleteEventCallback(void *self, const Callback *cb)` |
| `?RequestSetAppItemInfoNum@QVICIFBuiltInDIM@@QBA_NII@Z` | `bool SetAppItemInfoNum(void *self, unsigned total, unsigned current)` |
| `?RequestSetAppItemInfo@QVICIFBuiltInDIM@@QBA_NIEPAUQVICIF_BuiltInDIM_APP_Item_Info@@@Z` | `bool SetAppItemInfo(void *self, unsigned start, unsigned char count, Item *items)` |
| `?RequestSetCurrentAppItem@QVICIFBuiltInDIM@@QBA_NI@Z` | `bool SetCurrentAppItem(void *self, unsigned id)` |
| `?RequestAppItemInfoChanged@QVICIFBuiltInDIM@@QBA_NXZ` | `bool AppItemInfoChanged(void *self)` |

- `Initialize` makes the manager once; every call above returns false without it.
- `AddEventCallback` refuses 0 and a pointer already in its list. It keeps the pointer, not a copy: the callback
  object must stay alive.
- `SetAppItemInfoNum(total, current)`: `total` = length of the whole list, `current` = index from 0 of the current
  row. Needs `current <= total-1`. `total == 0` sends an empty list at once and asks for nothing. The DLL checks no
  upper limit on `total`.
- `SetAppItemInfo(start, count, items)`: the answer to one "give me items" call (part 3). Needs `items != 0` and
  `count < 16`: at most 15 items (`QVICIF_DIM_SET_ITEM_NUM_MAX` = 15). `start` = index of the first item given; it
  is used only when the request was not split in two, else the DLL takes the start it remembered. Returns false
  when no request is waiting.
- `SetCurrentAppItem(id)`: one number, sent at once as message 78, no state checked. `QtArbiter.exe` logs it as
  `id`, so it is an item's id, not an index (**read** from the log text; what the display would do with it:
  **open**).
- `AppItemInfoChanged()`: works only after a `SetAppItemInfoNum` with `total != 0`; asks the app again for the range
  last asked for, and the answer goes out as message 80.

## 2. `QVICIF_BuiltInDIM_APP_Item_Info`: 12 bytes (**read**)

```c
struct Item {            /* sizeof 12 */
    unsigned    id;      /* +0  the app's number for the row */
    const char *text;    /* +4  must not be 0, must end in 0 (the DLL copies up to 64 bytes for its log) */
    unsigned    len;     /* +8  byte count; only the low 16 bits are sent */
};
```

- The text goes out as an IPC string with character set 6, by the same call as the five texts of now playing. So
  `len` is counted as there, with the closing 0 (inferred from the same call).
- No text kind, no picture, no title field: an item is an id and one text. The tab title on the display is not set
  through this class.
- One item with `text == 0` makes the whole send fail. In a split answer an item with `len == 0` loses its text
  pointer and fails the same way.

## 3. Call order: the app cannot just push

The DLL keeps a ring of up to 32 waiting requests (`QVICIF_DIM_PROC_INFO_MAX` = 32). `SetAppItemInfo` always answers
the **oldest** one, and the kind of that request decides which message is sent (**read**):

| What opened the request | Message sent by `SetAppItemInfo` | Fields |
|---|---|---|
| `SetAppItemInfoNum` | 79 `requestDIMSetAppItemInfoNum` | total, current, start, count, items |
| `AppItemInfoChanged` | 80 `requestDIMAppItemInfoChanged` | start, count, items |
| the unit's message 60 `REQ_requestDIMSetItemInfo(seq, start, end)` | 81 `responseDIMSetItemInfo` | seq, start, count, items |

Each of the three opens a request and then calls slot 1 of every registered callback with `(first, last)`, both
inclusive. `SetAppItemInfoNum` and `AppItemInfoChanged` call it **before they return**, on the caller's thread
(**read**); message 60 calls it on the receiving thread (inferred).

Ranges asked after `SetAppItemInfoNum(total, current)` (**read**):

| Case | Calls |
|---|---|
| `total < 15`, `current == 0` | `(0, total-1)` |
| `total < 15`, `current != 0` | `(current, total-1)`, then `(0, current-1)` |
| `current + 14 <= total-1` | `(current, current+14)` |
| else | `(current, total-1)`, then `(0, current - total + 14)` |

When two calls were made, answer each with its own `SetAppItemInfo`; the DLL joins them (at most 15 together) and
sends one message. Three rows, shortest form:

```c
self = GetInstance(); Initialize(self); AddEventCallback(self, &cb);
SetAppItemInfoNum(self, 3, 0);          /* cb slot 1 is called with (0, 2) inside this call */
SetAppItemInfo(self, 0, 3, items);      /* in the callback or right after: sends message 79 */
```

- Without a callback the request is still opened, so `SetAppItemInfoNum` followed by `SetAppItemInfo` works
  (**read**). But a message 60 from the unit would then open a request nobody answers, and the next
  `SetAppItemInfo` would be sent as its answer (message 81, old seq). So register a callback and answer **every**
  slot 1 call exactly once (the consequence is inferred).
- `QtArbiter.exe` can ask (**read**): its function `requestAppItemInfo(seq, startIndex, itemNum)` wants
  `1 <= itemNum <= 15` and `start + itemNum <= total`, and when it lacks the items it sends message 60 with
  `end = start + itemNum - 1` to the app that sent the list. The answer must carry the same seq, which the DLL does
  itself. On this firmware nothing calls that function: part 6.
- A message 60 with `start == end` is taken by the DLL as a wrapped range (its test is `start < end`): two calls,
  `(start, total-1)` and `(0, end)`. Answer both.
- A message 60 is ignored when no list is set or `start > total`.

## 4. `AbstractQVICIFBuiltInDIMCallBack`: three slots (**read**)

The class's vtable is exported (`??_7AbstractQVICIFBuiltInDIMCallBack@@6B@`): a destructor and two pure slots. The
pure slots have no names in the export table; the names below are ours. The object holds only the vtable pointer.
The DLL ignores what the slots return.

```c
struct Callback;
struct CallbackVtbl {
    void *(*destroy)(struct Callback *self, unsigned flags);                     /* +0  never called by the DLL */
    void  (*get_items)(struct Callback *self, unsigned first, unsigned last);    /* +4  "give me items" */
    void  (*select_item)(struct Callback *self, unsigned id);                    /* +8  the driver chose a row */
};
struct Callback { const struct CallbackVtbl *vt; };
```

- `select_item` comes from message 59 `NTF_notifyDIMSelectItem`. `QtArbiter.exe` names the value `id` and sends it
  to the app that sent the list. The display itself reports the row's group number (`dim-link.md`); that
  `QtArbiter.exe` turns it into the item's id is inferred from the name.
- Messages 59 and 60 are dropped when the DLL's receiver refuses their header.

## 5. What `QtArbiter.exe` does with the messages (**read**)

- Its handlers for 79, 80, 81 and 78 have **no** check against the four home tiles. Only now playing has one
  (log token `Lost NowPlayingInfo`).
- They store the list in one place for all apps and remember the sender; messages 59 and 60 go to that sender. So
  the last app that sent a list owns it.
- A message 81 with a seq other than the one asked is logged (log id `0x1301d`); whether it is still stored is
  **open**.
- The DLL sends nothing when its IPC link is not up, and nothing for a null text.
- After storing, each handler only raises a script event: `UpdateAppItemNum`, `UpdateAppItemInfo`,
  `UpdateCurrentAppItem`, `GetAppItemInfoFin`; for now playing `UpdateNowPlayingInfo`. There is no condition before
  the event: no audio source kind, no state flag, no category.
- `QtArbiter.exe` has no manifest key for the driver display, and sends nothing to `DIMManager.exe` itself. The
  stored data can leave only through its function table for the HMI's script (function id = `0x1b0000` + index):

  | Index | Function |
  |---|---|
  | 5 | `getNowPlayingInfo` |
  | 6 | `getAppItemNum` |
  | 7 | `getCurrentAppItemId` |
  | 8 | `requestAppItemInfo` (sends message 60) |
  | 9 | `getAppItemInfo` |
  | 10 | `selectAppItem` (sends message 59) |

## 6. Where the list goes: nowhere (**read**)

- The driver display's scripts are compiled into `HMIManager.exe`: a main script, the full app screens (source,
  phone, navigation), the sound area, the turn-by-turn area and ten notifications. There is no screen for a Qt
  app's list.
- `HMIManager.exe` has call stubs for `QtArbiter.exe`'s functions 0 to 5, 7, and 0x0b to 0x20. **There is none for
  6, 8, 9 and 10.**
- Of the five event names only `UpdateNowPlayingInfo` occurs in `HMIManager.exe`; the four list events occur in no
  module of the unit but `QtArbiter.exe`. So the events are dropped, messages 60 and 59 are never sent, and
  `select_item` never comes.
- Now playing does arrive: the sound area's script calls functions 5 and 7 when it is told of new Qt data, and sends
  the sound area (`0A05`). **PC**: a trial app's now playing shows on the display stand-in.
- No `0A03` or `0A07` from the display makes the unit send a Qt app's own list: no code path leads there.
- The item list API is a leftover, or meant for another model's HMI (inferred).

## 7. What the media screen is made of (**read**)

The media screen is the `0A01` with id 31 and app number 1; its title is "Media" in the unit's set language.

- Its script walks the items of the apps view and takes at most 20 rows: every item of **category 1** (media) whose
  device is there, and of category 3 only the native ids 96 (Android Auto) and 99 (CarPlay). A Qt app passes the
  device check at once; for native sources the unit asks the device (USB, iPod, disc, Bluetooth). A row is the
  app's **name**; the script keeps the app id and the Qt app id beside it.
- So TuneIn, Pandora and Spotify are rows because they are Qt apps with `ApplicationCategory` 1. The trial app had
  category 3 and was no row (**read**, and **PC** from its log).
- The choice: the display's `0A03` with n_Id `001F` (31), a_Id = the screen's app number, act = 1, i_Id = row
  number from 1. For a row with a Qt app id the script opens that Qt app, else it switches the native source. The
  mapping of the script's numbers to `0A03`'s bytes is inferred from `dim-link.md`.

## What an app can do

| Wanted | How | Evidence |
|---|---|---|
| now playing in the sound area | the now playing calls of `QVICIFBuiltInDIM` (not described in this note) | **PC** |
| the app's name as a row of the media screen, opened by the steering wheel | `ApplicationCategory` 1 in the manifest; the stand-in can then choose it with `0A03` (n_Id `001F`, a_Id 1, i_Id = its row, act 1) | **read**; not tried: **open** |
| an item list of its own | not possible on this firmware: the calls of parts 1 to 4 succeed and nothing shows | **read** |
