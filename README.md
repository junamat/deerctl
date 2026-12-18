# deerctl

Custom configuration driver for the DrunkDeer A75 ANSI (USB `352d:2383`).

Two parts:

- **`web/index.html`** — the whole configurator in one static file. It talks to the keyboard from the
  browser over **WebHID**, so there is no server: host it anywhere with HTTPS (GitHub Pages, Netlify,
  Cloudflare Pages…) or open it from `deerctl serve`. Works in Chrome, Edge, Opera, Brave and other
  Chromium browsers on Windows, macOS and Linux. Firefox and Safari don't have WebHID.
- **`deerctl`** — optional Rust CLI (Linux, `/dev/hidraw*`) for scripting, plus a tiny local server
  for the page.

## Use the page

1. Open the page, click **Connect keyboard**, pick the DrunkDeer. Next visits reconnect on their own.
2. Edit, then **Apply** (Ctrl+S). Settings are stored on the keyboard, so they keep working without
   the page, on any computer.

Profiles are kept in the browser (localStorage) and use the **same JSON format as the official web
driver export** (plus optional `performance` and `socd` fields): Import / Export moves them between
browsers and to or from the official driver.

Only the A75 ANSI layout is built in. Other DrunkDeer models connect read-only and Apply refuses
to write to them. Firmware below 0.035 gets remapping only (analog settings use another encoding).

**Live:** https://junamat.github.io/deerctl/

### Hosting

It's one file with no external requests. Put `web/index.html` on any HTTPS host (this repo deploys it to GitHub Pages on every push to `main`); WebHID needs a
secure context (`https://` or `http://localhost`).

## CLI / local server

```bash
cargo build --release
./target/release/deerctl            # serves the page at http://127.0.0.1:7575 and opens the browser
```

```
deerctl [serve] [--port N] [--no-open]   serve the page locally
deerctl info                              keyboard identity (model, firmware, RT/turbo)
deerctl apply <profile.json> [--force]    write a profile (keymap, LW/RDT, analog)
deerctl import <export.json> [name]       add a web-driver export to ~/.config/deerctl/profiles
deerctl dump <profile.json>               print the raw keymap + RDT packets (debug)
```

When the page is opened from `deerctl serve` the first time, it copies the profiles from
`~/.config/deerctl/profiles/` into the browser.

## What it can do

- Remap **any** key on Default / Fn / Fn2 layers to **any HID usage** (0–255): F13–F24, intl/lang keys,
  Exec/Help/Undo/Cut/Copy/Paste, numpad, etc. (verified: Fn+F1 → F13).
- Modifiers, media keys, mouse buttons/wheel, lighting/board functions, Fn/Fn2.
- Modifier+key combos (e.g. Ctrl+F13) — experimental, encoded as `[mods, key]` in the slot.
- Raw slot editor (keyCmd/keyType/keyCode) for poking at firmware.
- Safety: refuses to write a Default layer with no Fn key (would lock you out of the Fn layers).
- Per-key actuation (0.20–2.00 mm) and rapid trigger press/release sensitivity (0.01–2.00 mm), turbo
  switch, live key-travel view (~200 Hz) with an "actuated at X.XX mm" readout.
  Analog settings are only written when the profile has them (Settings → "Write actuation & rapid trigger").
- Last Win (SOCD / snap-tap) pairs and Release Dual-Trigger (release one key → tap another), one mode at a
  time like the official driver on this firmware. Applying either forces Rapid Trigger on and turbo off.

- Lighting: 19 effects with brightness, speed and color (rainbow or 7 presets), plus per-key custom
  colors. Changes show on the keyboard as you make them; Apply stores them with the profile.

UI keys: `Ctrl+S` apply (save + write) · `Ctrl+Z` undo · `Esc` deselect · `Del` reset key (Remap) ·
`Ctrl+A` select all (Actuation/RT) · drag or Shift-click to multi-select.

## Not yet

RDT trigger travel isn't configurable on fw < new protocol (the official driver doesn't send it either).

## Permissions (Linux)

Chrome and the CLI both open `/dev/hidraw*`. It is usually granted to the logged-in user via
`uaccess`. If Connect fails with an access error, or `deerctl info` says permission denied:

```
# /etc/udev/rules.d/70-drunkdeer.rules
KERNEL=="hidraw*", ATTRS{idVendor}=="352d", TAG+="uaccess"
```
