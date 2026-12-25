# Component structure

A component is one file, `ui/components/CATEGORY/NAME.slint`. The file holds the description, rules, do's and don'ts alongside the code.

`CATEGORY` is a folder, such as `core` or `buttons`. The UI index and UI Catalog group the components by it and show it with a capital letter, `Buttons`. A new folder makes a new group. Its name is lower case, words joined with `_`.

[frame.slint](../../../ui/components/core/frame.slint) and [text.slint](../../../ui/components/core/text.slint) are written this way. Look at them before writing a new one.

***

## Parts of the file

1. **Description.** A comment at the top, divided into blocks that contain the rules and guides.
2. **Code.** The declarative part of the component, written in Slint.
3. **Example.** `export component NAMEExample` after the code, for the rendered preview in the UI index and the documentation. The component with mock values, all its variants and states next to each other, cut to their own size.
4. **Demo.** `export component NAMEDemo` at the end, an interactive example showcasing the component in UI Catalog. The component in its place on the 256 x 144 px screen, reacting to the keys. See [How to write a demo for UI Catalog](#how-to-write-a-demo-for-ui-catalog).

***

## Description blocks

Every component has all the blocks, in this order. This set is mandatory. A component without any of them does not pass the [check](../tools/component_check.md). If a block does not apply, write `None.`, so that it is clear the block was not forgotten, such as `// States: None.`

| Block | What it says |
| --- | --- |
| `Description` | General information about the component: what it is for and what it draws. |
| `Anatomy` | Breakdown of the component parts. |
| `Properties` | List of every property that can be set, with a description. Declared in the code as `in property <SoftKey> key;`. See [How to describe a property](#how-to-describe-a-property). |
| `Variants` | Description of the different kinds of this component. Set when the component is created, and does not change while the screen is open. |
| `States` | How each state looks, and the priority of the states. A state changes while the screen is open: pressed, disabled, enabled. |
| `Size` | How its width and height are set. If they can change, the minimum and the maximum. |
| `Position` | Where it can stand on the screen. |
| `Behaviour` | When it is shown, and what happens when it is used. |
| `Use for` | What to use it for. |
| `Do`, `Don't` | Best practices and bad practices. |

### How to describe a property

The default of each property, and a description of what should be declared in it.

The common properties from [Basics](basics.md), `x`, `y`, `width`, `height`, `visible` and `anchor`, are not described for each component.

The code does not explain the properties again, only the description part does.

A line is the name, the default and what to write in it:

```
//   fill            Default #ffffff. Color or transparent.
//   corner-radius   Default 0px, square. Integer px. All corners.
```

A property that takes one of a few values lists them, one per line:

```
//   wrap                  Default word-wrap.
//                         - `word-wrap` wraps by words in the set width of the text box.
//                         - `no-wrap` keeps the text on one line.
```

***

## How to write the comment

Scripts read the comment and check it against the design guide, so keep it strictly formatted:

- A block name and a colon: `// Size:`. A short block may go on the same line: `// States: None.`
- A key and its value: the key indented by 3 spaces, then two or more spaces, then the value. A long value goes on under the value, at the same indent.
- A list: lines that start with `- `.
- Code, values and file names in backticks: `` `no-wrap` ``.

Wording rules:

- A key is lower case. A value and a sentence start with a capital letter and end with a period.
- Short sentences, no colon in the middle of a sentence. A colon comes only after a block name and before a list.
- No pictures drawn with characters: no grids, boxes or tables built with spaces.
- A page or a component is named by its path, such as `docs/ui/design_guide/typography.md` or `ui/components/core/frame.slint`. The scripts turn it into a link.

***

## Checking

Run in the root of the repository, after changing a component:

```bash
./ui/tools/design_guide_check.sh
```

It checks the component, renders it into the [UI index](../ui_index.md) and adds it to UI Catalog, see [Tools](../tools.md). What it checks is in [Component check](../tools/component_check.md).

***

## How to write a demo for UI Catalog

1. Show the component in its place, the way an app would use it.
2. If the component reacts to keys and its state can change, show it in the demo, and add a text hint that says which key does what.
3. The demo reacts to the keys like this. Back closes the demo, so it never comes in `key`.

   ```slint
   export component SoftKeyButtonDemo {
       in property <string> key; // the key held now, empty when none is

       SoftKeyButton { key: SoftKey.esc; label: "Cancel"; pressed: root.key == "esc"; }
   }
   ```
