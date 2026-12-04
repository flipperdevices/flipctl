# Layout and frames (contract B)

`flipctl-layout` turns a screen plus a profile into a **frame**: every box on
the display, already positioned. Painters only draw frames. Schema:
[`frame.json`](../contracts/schemas/frame.json).

## Steps

1. **Bands.** The status bar (if the profile has one and the screen is not
   `fullscreen`) goes on top. Soft keys go where the profile puts them; each
   edge's band is as thick as its thickest key. The title band sits under the
   status bar and stops where a top-edge key starts.
2. **Body.** What the bands leave, minus `inset`, is laid out with flexbox
   ([taffy](https://github.com/DioxusLabs/taffy)). Text is measured with the
   profile's fonts; one-line controls never shrink below their text, so
   `wrap: true` rows reflow on narrow panels instead of overlapping.
3. **Focus.** Focusable items (actionable rows, buttons, fields, surfaces)
   are listed in document order with a stable key (`0.1#2`), so focus
   survives data updates and can be mirrored between displays.
4. **Scroll.** If the body overflows, it is laid out again a gutter narrower,
   scrolls to keep focus visible, and gets a scrollbar item. Items within a
   body's height above and below stay in the frame so painters can animate
   scrolling.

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
app state is shared. (The showroom copies focus between its displays so one
selection shows everywhere; that is a choice, not a rule.)

## Painters

| Crate | Draws into | Notes |
|---|---|---|
| `flipctl-painter-lcd` | Grayscale framebuffer | Bitmap fonts matching the profile, quantized to its depth, tinted like the backlight |
| `flipctl-painter-tui` | ratatui buffer | Braille for pixel art, block characters for charts; also exports HTML for the showroom |
| `flipctl-painter-web` | Positioned HTML | Placement from the frame; rounded corners and hover from CSS |

A painter may restyle (the web rounds corners and shows keys as pills) but
does not move anything.

## Motion

Frames are still pictures; motion is the painter's business. The LCD
painter's `Animator` keeps the last frame of one display and, because focus
keys are stable, knows that focus moved from one row to another. It returns
an `Anim` for each paint:

- the selection outline glides to its new row (110 ms, ease-out), and the
  body glides when it scrolls (150 ms);
- a pressed row or soft key flashes inverted for 120 ms before its action
  runs;
- the focused row's icon plays its animation;
- a toast is drawn as a message box.

A new screen snaps instead of gliding. None of this needs app changes or a
round trip, and frontends without motion (the terminal) ignore it.
