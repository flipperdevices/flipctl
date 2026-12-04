# Profiles

A profile describes one display and its controls. Built-in profiles live in
[`contracts/profiles`](../contracts/profiles); the schema is
[`profile.json`](../contracts/schemas/profile.json).

```json
{
  "id": "flipper-one",
  "screen":  {"width": 256, "height": 144, "unit": "px", "depth": "gray64"},
  "font": {
    "small":  {"w": 7, "h": 9,  "face": "operator-8"},
    "normal": {"w": 7, "h": 13, "face": "operator"},
    "large":  {"w": 8, "h": 13, "face": "operator-bold"}
  },
  "spacing": {"x": 2, "y": 2},
  "frame": {
    "status": {"height": 13},
    "title": {"height": 16},
    "inset": 2,
    "quiet_keys": true,
    "keys": [
      {"role": "escape", "edge": "bottom", "offset": 0,   "length": 48, "depth": 14, "hint": "Escape"},
      {"role": "view",   "edge": "bottom", "offset": 52,  "length": 48, "depth": 14},
      {"role": "power",  "edge": "bottom", "offset": 104, "length": 48, "depth": 14},
      {"role": "edit",   "edge": "bottom", "offset": 156, "length": 48, "depth": 14},
      {"role": "run",    "edge": "bottom", "offset": 208, "length": 48, "depth": 14}
    ]
  },
  "metrics": {"control_h": 16, "pad_x": 3, "gauge_h": 8, "chart_h": 34, "pixel": {"x": 1, "y": 1}, "radius": 3, "icon": 14},
  "input": {"dpad": true, "pointer": false, "keyboard": false}
}
```

## Soft keys

Each key is placed where its physical control is:

- `edge`: `top`, `bottom`, `left` or `right`.
- `offset`, `length`: position along that edge in screen units (from the
  left for top/bottom, from the top for left/right).
- `depth`: recommended thickness into the screen. Keys on one edge form a
  band as thick as the thickest key; the body gets what the bands leave.
- `hint`: the control's name, for frontends that show it (`F5`).
- `collapse`: hide the key when the screen does not bind it, letting the
  others slide toward the end of the edge. Use it for toolbars; leave it off
  for physical keys, which keep their place.

`quiet_keys` draws only the keys a screen binds: no Power label and no
default Back (the Flipper One has a hardware Back), and an edge with nothing
on it takes no space. Keys still keep their positions.

The Flipper One positions above are placeholders until the hardware is final;
changing them changes no app.

## Fonts, status bar and icons

- `font.*.face` names a proportional bitmap face from `flipctl-pixels`
  (`operator`, `operator-8`, with `-bold` variants used for focus and
  titles). Layout measures and wraps text with the face's real glyph widths,
  so what it wraps is exactly what the painter draws. Without a face, text
  is measured as `w` per character (terminals, monospace panels).
- `frame.status` adds a system status bar above the title: clock, Wi-Fi,
  activity and battery. A screen can take the whole display with
  `fullscreen: true`.
- `metrics.icon` is the icon size; `0` hides icons. Rows with an icon grow
  to fit it.

## Built-in profiles

| id | Screen | Keys | Shows |
|---|---|---|---|
| `flipper-one` | 256×144, 64 grays | 5 below | The target |
| `terminal` | 80×24 cells | 5 in the last row, F-keys | The TUI |
| `web` | resizable | pills in the title bar, collapsing | The browser |
| `mono-128x64` | 128×64, 1-bit | 3 below | Small mono panels |
| `portrait-144x256` | 144×256 | 3 below | Narrow screens; rows wrap |
| `color-320x240` | 320×240 color | 5 on the right edge | Side keys |
