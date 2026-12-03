# Prior art and credits

This proposal borrows freely from the other proposals on
[flipperdevices/flipctl](https://github.com/flipperdevices/flipctl/pulls).
Thank you to their authors.

| Proposal | What this one took |
|---|---|
| [#3](https://github.com/flipperdevices/flipctl/pull/3) FlipperUI (sqrt0b1000) | A small UI language fitted to the device instead of HTML, scaled up to bigger screens; the UI only renders the backend's source of truth |
| [#4](https://github.com/flipperdevices/flipctl/pull/4) Architecture and evolution path (blockedby) | Semantic view documents rendered per frontend; sessions shared between frontends; the evolution-path framing |
| [#5](https://github.com/flipperdevices/flipctl/pull/5) Thoughts on architecture (dkotTech) | A clear look at the cost of rendering HTML for the device and the terminal, which pushed this design toward one layout step with simple painters |
| [#8](https://github.com/flipperdevices/flipctl/pull/8) Minimal prototype (mohabbis) | Language-agnostic plugins over a process boundary |
| [#9](https://github.com/flipperdevices/flipctl/pull/9) Architecture overview (silart) | A central service owning state, with views kept stateless; JSON plugin definitions for console tools |
| [#10](https://github.com/flipperdevices/flipctl/pull/10) Upstream proposal package (delk73) | Declared extension points and capabilities; the core owns state |
| [#13](https://github.com/flipperdevices/flipctl/pull/13) Arch draft (Atarity) | Trust tiers, permissions with polkit, per-plugin identity |

## Look and feel

The Flipper One's display style follows Flipper's own UI prototype,
[`fake-flipctl2`](https://github.com/flipperdevices/flipperone-testing/tree/dev/fake-flipctl2):
the black status bar, the gray title band, bold text and a drop-shadowed
outline on the focused row, gray value pills, press flashes and animated
icons. Nothing was copied from it: the code, icons and fonts here are new.
The fonts are [Pixel Operator](https://www.dafont.com/pixel-operator.font)
by Jayvee Enaguas (CC0 1.0).

## What is different here

- **Layout is a separate, shared step.** Apps say *what*; profiles say
  *where the keys are*; one layout engine produces positioned frames.
  Painters stay small, and a new display needs no app changes.
- **Everything interactive is declared.** Every button names its action, so
  apps can be generated, reviewed and checked before they run.
- **One contract for every level,** from YAML to games.
