# Layout and frames (contract B)

`flipctl-layout` turns a screen plus a profile into a **frame**: every box on
the display, already positioned. Painters only draw frames. Schema:
[`frame.json`](../contracts/schemas/frame.json).

## Steps

1. **Bands.** Soft keys go where the profile puts them; each edge's band is
   as thick as its thickest key. The title band sits on top and stops where
   a top-edge key starts.
2. **Body.** What the bands leave, minus `inset`, is laid out with flexbox
   ([taffy](https://github.com/DioxusLabs/taffy)). Text is measured with the
   profile's fonts; one-line controls never shrink below their text, so
   `wrap: true` rows reflow on narrow panels instead of overlapping.
3. **Focus.** Focusable items (actionable rows, buttons, fields, surfaces)
   are listed in document order with a stable key (`0.1#2`), so focus
   survives data updates and can be mirrored between displays.
4. **Scroll.** If the body overflows, it scrolls to keep focus visible and a
   scrollbar item is added.

## A frame

```json
{
  "profile": "flipper-one", "width": 256, "height": 144,
  "body": {"x": 2, "y": 14, "w": 252, "h": 115},
  "items": [
    {"rect": {"x": 0, "y": 0, "w": 256, "h": 12}, "kind": {"item": "title_bar", "title": "Weather stations"}},
    {"rect": {"x": 205, "y": 131, "w": 51, "h": 13}, "kind": {"item": "softkey", "role": "run", "label": "Listen", "enabled": true, "edge": "bottom"}},
    {"rect": {"x": 2, "y": 40, "w": 252, "h": 12}, "focused": true, "in_body": true, "focus": 0,
     "kind": {"item": "row", "label": "ws-07 Garden", "detail": "6.4°C 64%", "actionable": true}}
  ],
  "focus_order": [{"key": "0.1#0", "rect": {}, "target": {"action": {"go": "chart"}}}],
  "focused": 0
}
```

## Input

`navigate(frame, ui, key)` handles the D-pad for every frontend: Up and Down
move focus (or scroll), Left and Right step number and select fields, OK
activates, Back goes back, and a focused surface captures keys. Pointer
frontends use `hit_test`. Each viewer keeps its own focus and scroll; the
app state is shared.

## Painters

| Crate | Draws into | Notes |
|---|---|---|
| `flipctl-painter-lcd` | Grayscale framebuffer | Bitmap fonts matching the profile, quantized to its depth, tinted like the backlight |
| `flipctl-painter-tui` | ratatui buffer | Braille for pixel art, block characters for charts; also exports HTML for the showroom |
| `flipctl-painter-web` | Positioned HTML | Placement from the frame; rounded corners and hover from CSS |

A painter may restyle (the web rounds corners and shows keys as pills) but
does not move anything.
