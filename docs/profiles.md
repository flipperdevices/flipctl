# Profiles

A profile describes one display and its controls. Built-in profiles live in
[`contracts/profiles`](../contracts/profiles); the schema is
[`profile.json`](../contracts/schemas/profile.json).

```json
{
  "id": "flipper-one",
  "screen":  {"width": 256, "height": 144, "unit": "px", "depth": "gray64"},
  "font":    {"small": {"w": 5, "h": 8}, "normal": {"w": 6, "h": 10}, "large": {"w": 8, "h": 13}},
  "spacing": {"x": 2, "y": 2},
  "frame": {
    "title": {"height": 12},
    "inset": 2,
    "keys": [
      {"role": "escape", "edge": "bottom", "offset": 0,   "length": 51, "depth": 13, "hint": "Escape"},
      {"role": "view",   "edge": "bottom", "offset": 51,  "length": 51, "depth": 13},
      {"role": "power",  "edge": "bottom", "offset": 102, "length": 52, "depth": 13},
      {"role": "edit",   "edge": "bottom", "offset": 154, "length": 51, "depth": 13},
      {"role": "run",    "edge": "bottom", "offset": 205, "length": 51, "depth": 13}
    ]
  },
  "metrics": {"control_h": 12, "pad_x": 3, "gauge_h": 10, "chart_h": 34, "pixel": {"x": 1, "y": 1}, "radius": 0},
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

The Flipper One positions above are evenly spaced placeholders until the
hardware is final; changing them changes no app.

## Built-in profiles

| id | Screen | Keys | Shows |
|---|---|---|---|
| `flipper-one` | 256×144, 64 grays | 5 below | The target |
| `terminal` | 80×24 cells | 5 in the last row, F-keys | The TUI |
| `web` | resizable | pills in the title bar, collapsing | The browser |
| `mono-128x64` | 128×64, 1-bit | 3 below | Small mono panels |
| `portrait-144x256` | 144×256 | 3 below | Narrow screens; rows wrap |
| `color-320x240` | 320×240 color | 5 on the right edge | Side keys |
