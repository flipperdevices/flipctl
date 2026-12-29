# Component check

Checks the description of every component in `ui/components/`, how it is built and its links. It also checks the links of the docs. Changes nothing. Source: `ui/tools/component_check/`.

```bash
./ui/tools/component_check/component_check.sh
```

It prints three parts, Description, Design and Links, each with what it found and a count, and fails if any finds a problem.

***

## Description

By [Components](../design_guide/components.md):

- Every component is in a category folder, `ui/components/CATEGORY/`.
- The comment at the top has every block, in order, and none is empty.
- Properties lists every property the code declares, and no property the code does not have. Properties described in [Basics](../design_guide/basics.md), such as `x` and `anchor`, need not be listed.

Each file is `OK`, or `FAIL` with every problem it has, one per line. Then the count, such as `3 components, 0 failed`.

***

## Design

The code against the rules of the guide. Each rule names the page it comes from.

| Rule | From |
| --- | --- |
| Text is our Text component, imported from `ui/components/core/text.slint`, not Slint's own | [Typography](../design_guide/typography.md) |
| `font-size` is 16 px or a multiple of it | [Typography](../design_guide/typography.md) |
| `font-family` is set only inside the Text component | [Typography](../design_guide/typography.md) |
| Text takes only `text`, `color`, `font-size`, the alignments, `letter-spacing` and `wrap`. Not `overflow`: a cut text is truncated in the middle | [Typography](../design_guide/typography.md) |
| Sizes and positions are integer px, never `1.5px` | [Basics](../design_guide/basics.md) |
| No `border-radius`: it leaves grey pixels. Rounded corners come from Frame | [Frame](../../../ui/components/core/frame.slint) |
| A component gets only the properties in its Properties block, and every one it requires | The component's own file |

***

## Links

Every relative link in `docs/ui/` and in the component comments leads to a file that exists. Links to websites and links inside code blocks are not checked.

Each broken link is printed with the file and the line, then the count, such as `13 files, 0 broken links`.
