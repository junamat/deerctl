# DrunkDeer A75 (352d:2383) — legacy HID protocol

Source: official legacy web driver `drunkdeer-antler.com/drunk/` (JS bundle), cross-checked with
github.com/2xxn/cli-drunkdeer, and verified on hardware (firmware 0.39).

## Transport

- Vendor interface = USB interface 1 (`HID_PHYS ...input1`), report ID `0x04`, 63-byte payload in/out
  (vendor usage page `0xFF00`).
- Write: `[0x04, payload[63]]` to `/dev/hidrawN`. The device answers with an input report on the same
  report ID, usually echoing the command header. The official driver keeps exactly one packet in flight
  and waits for the echo (or ~50 ms) before sending the next.

## Identity `A0 02`

Request: `A0 02 00…`. Response (payload indices, report ID stripped):

| idx | meaning |
|---|---|
| 0..2 | `A0 02 00` |
| 4,5,6 | model triple. `0B 01 01` / `0B 04 01` = A75, `0B 04 03` = A75 Pro, `0B 04 04` = A75 Ultra(?), `0B 04 02` = ISO |
| 7, 8 | firmware: version number = `int(str(b8)+str(b7))`, shown as `0.<b8><b7>` |
| 15 | turbo |
| 16 | rapid trigger |
| 18 | RDT mode |
| 19 | LW (last-win / snap tap) mode |

Firmware ≥ 35 on A75 → web driver sets `precision=2, oldOpenHighPrecision=true` (affects actuation encoding).

## Remap `A0 02 04` (verified)

Three layers: `1` = Default, `2` = Fn1, `3` = Fn2. 126 slots per layer (6 rows × 21 cols,
`index = row*21 + col`). Each layer is sent as 14 packets of 9 slots:

```
[0]=A0 [1]=02 [2]=04 [3]=chunk(1..14) [4]=0E(total) [5]=layer
[6..59] = 9 slots × 6 bytes
[60]=A5
```

Slot (6 bytes) when `keyCmd != 0`; all zeros otherwise (= firmware default for that position):

| keyType | bytes |
|---|---|
| 0 normal key | `idx, keyCmd(252), 0, hidUsage, 0, 0` |
| 1 modifier | `idx, keyCmd(252), modMask, 0, 0, 0` (also Fn/Fn2 group: cmd 255/254) |
| 2 function | `idx, keyCmd(251), funcCode, 0, 0, 0` |
| 3 media/mouse/layer | `idx, keyCmd, 0, 0, 0, 0` |
| 4 RTP group | `idx, F8, rtpNumber, groupNumber, posInGroup, rtMode` |

Type 0 slot looks like a boot-keyboard report (`mod, key`), so `modMask + hidUsage` combos are plausible
(**unverified**).

Device ack: `A0 02 04 <chunk> 0E <layer> …`.

### keyCmd values

- `252` keyboard. type 0 `keyCode` = raw HID usage (0x04..0xE7). F13..F24 = 104..115 — **verified F13**.
  type 1 `keyCode` = modifier bitmask (LCtrl 1, LShift 2, LAlt 4, LGui 8, RCtrl 16, RShift 32, RAlt 64, RGui 128).
- `251` function (type 2): led on/off 14, effect loop 0, color loop 9, pause 13, prev 2, next 1,
  bright+ 4, bright- 5, speed+ 7, speed- 8, Win lock 16, RDT toggle 78, LW toggle 79.
- `255` Fn, `254` Fn2 (type 3, keyCode 255/254 in exports).
- Media (type 3): vol+ 144, vol- 145, mute 146, play/pause 147, stop 148, prev 149, next 150.
- Mouse (type 3): left 176, right 177, middle 178, wheel down 181, wheel left 182, wheel right 183, wheel up 184.

## Other commands (from web driver, not yet verified here)

- `B5 00 1E 01 00 00 01 turbo rt 00 lwRdt rtMatch` — turbo/RT common settings (lwRdt: 1=LW, 2=RDT, 3=both).
- `B6 01 00 row vals[59]` actuation (rows 0,1: 59 keys; row 2: 8 keys). Encoding: `mm*10` normally,
  `mm*100` when oldOpenHighPrecision (fw ≥ 35); the official UI caps this path at 2.00 mm (byte 200).
- `B6 04 …` downstroke, `B6 05 …` upstroke (same layout as actuation).
- `B6 03 01/00` key tracking start/stop; device streams `B7 …` height reports.
- Newer firmware only: `FC 01 …` LW pairs, `FC 03 …` RDT pairs (with trigger travel), `FC 0A mode` clear,
  `FC 05` / `FC 07` pull, bare `AA` = reset keyboard.

## LW / RDT on the legacy path (fw ≥ 0.35 "oldOpenHighPrecision") — from web driver, bytes verified vs its builder

Only one list is active (official driver: RDT wins if both enabled). Requires RT on.

- Default layer (layer 1) slots get keyType 4: `idx, F8, rtpNumber, groupNumber, posInGroup, rtMode(1)`.
- **LW** pair g = (a, b): `a → [a,F8,0,g,0,1]`, `b → [b,F8,0,g,1,1]`. No other packets.
- **RDT** (main → trigger): one rtp per distinct trigger key, n = 1.., group = n-1. `main → [main,F8,n,g,0,1]`.
  Then `AA 00 01` (clear RTP), and per rtp: `A7 n 00 2B 01`,
  `A8 n 01 01 01 26 01 … [37]=02 [38]=hid [39]=01 [40]=00 [41]=6D [42]=03 [43]=hid`.
- `B5` byte 10: 1 = LW, 2 = RDT. Acks: `AA`, `A7`, `A8`, `B5` echo first byte.

## Lighting (A75 legacy) — from web driver, bytes verified vs its builder

- Effect: `AE 01 00 00 mode speed bright color`. speed/bright 0–9. color 0 = rainbow, 1–7 = red, green,
  blue, yellow, magenta, cyan, white. Modes: 0 off, 1 marquee, 2 static, 3 spectrum, 4 breathing,
  5 light on press, 6 stars, 7 wave, 8 surf to center, 9 surf down, 10 ripple, 11 glowing fish,
  12 fountain, 13 traffic, 14 snake, 15 surf sideways, 16 surf cross, 17 laser, 18 random fountain.
  Rainbow allowed on 4, 5, 7, 10, 17; presets on those plus 2.
- Custom (mode 19, fw ≥ 0.020): 7 packets `AE 01 00 00 13 06 bright FF` + up to 13 entries of
  `[0x80+slot, r, g, b]` from byte 8 (keys in layout order), then `FF`. Unpainted keys send 0,0,0.
- Keyboard replies with `AE 01 …`. No way to read the current lighting back on this firmware.
