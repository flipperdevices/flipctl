# Render

Draws the pictures of the guide and writes the [UI index](../ui_index.md). Source: `ui/tools/render/`.

```bash
./ui/tools/render/render.sh           # once
./ui/tools/render/render.sh --watch   # again after every save, Ctrl+C to stop
```

The first run builds the tool, which takes a few minutes. Later runs start at once.

***

## What it does

1. For every component in `ui/components/`, draws its `NAMEExample` with Slint, as the screen would, enlarges it 4 times without smoothing and saves it to `docs/ui/renders/NAME.png`. An example the size of the screen, 256 x 144 px, is cut to what it draws.
2. For every icon in `ui/assets/icons/`, saves a preview, `docs/ui/renders/icons/NAME_preview.png`, or a GIF for an animation.
3. Writes `docs/ui/ui_index.md` whole. At the top, a list of every component by category, each a link to its section. Then the components by category, with the Description block of each and its picture, then the icons.
4. The UI index has only the components and icons that are in their folders now. When one is deleted from its folder, it is removed from the index, and so is its preview.
5. In every page of `docs/ui/`, draws what each `<!-- render ... -->` line asks for and puts the picture on the next line.

***

## Render lines

A line in a page that the tool replaces with a picture. It is a comment, so it is not shown on the page in a `.md` file viewer or in Archbee.

| Line | Picture |
| --- | --- |
| `<!-- render component Text -->` | The example of a component, cut to its own size |
| `<!-- render component Text size -->` | The same, with its width and height marked |
| `<!-- render component Text icon -->` | The same, with the height of its icon marked |
| `<!-- render screen StatusBar -->` | Examples on the 256 x 144 px screen, several names allowed |
| `<!-- render glyphs Busy9px -->` | The glyph set every font must have, drawn in the font. The set is the code block after `<!-- glyph set -->` in [Typography](../design_guide/typography.md). Fails if the font lacks one |

***

## Limits

- It writes only to `docs/ui/` and `ui/`, and stops with an error before writing anywhere else.
- It reads the fonts from `ui/fonts/`.
- It draws every picture again on every run, so a change to a component also shows in the components built on it, such as Frame in SoftKeyButton. A page or the UI index is not written again when its text is the same.
- Do not edit `docs/ui/ui_index.md` or `docs/ui/renders/` by hand, since the next run overwrites them.
