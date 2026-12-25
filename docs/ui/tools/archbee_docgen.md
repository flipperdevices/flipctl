# Archbee docgen

Writes the guide into a checkout of [flipperone-docs](https://github.com/flipperdevices/flipperone-docs), the repository of the Flipper One docs site on Archbee. The pages are made from the components and the pages of `docs/ui/design_guide/`. Nothing is written in this repository. Source: `ui/tools/archbee_docgen/`. Needs Python 3 only.

```bash
python3 ui/tools/archbee_docgen/archbee_docgen.py ../flipperone-docs
```

Then check the result in flipperone-docs with `archbee validate` and `archbee broken-links`, and make a pull request there.

A GitHub Action will run it after every merge into the main branch of flipctl, to update the documentation on Archbee.

***

## A component page

Made from the component's file, as the other pages of the site are written:

- The Description, the picture from `docs/ui/renders/`, and the code of the example right under it.
- Properties as a table with the name, type, default and description. The type is read from the code. A property that takes one of a few values shows `enum`, and its values are in the description.
- The other blocks as sections. A block that says only `None.` is left out. Do and Don't are callouts.
- A page named by its path, such as `docs/ui/design_guide/basics.md`, becomes a link to that page on the site.

***

## What it writes

- `docs/ui/design_guide.md` to the Design guide page, `docs/user-interface/Design-guide.md`, and the pages of `docs/ui/design_guide/` under it, to `docs/user-interface/design-guide/`.
- `docs/ui/tools.md` to a Tools page after Components, and the pages of `docs/ui/tools/` under it.
- `docs/ui/ui_index.md`, without its icons and the list of components at the top, to a Components page after Design guide, `docs/user-interface/Components.md`, where a component's name links to its page.
- A page for each component to `docs/user-interface/components/CATEGORY/`, under Components in the menu, one sub-category per folder of `ui/components/`, Core first.
- The pictures to `docs/files/pics/ui/design-guide/`.
- A link to a component's file goes to its page. A link to any other file of this repository goes to GitHub.
- Every table is drawn like a component's Properties. No column is narrower than its longest word, and the rest of the page goes to the columns with the most text. A first column of names is bold. In a table that starts with `| Property |` the names go one per line.
- A numbered list after a `<!-- steps -->` line becomes Archbee steps. In the `.md` file it stays a plain list.
- A code block with no language gets `none`. Without it the site shows the block as JavaScript and colors it.
- Other lines that are only a `<!-- ... -->` comment are left out.

It deletes and writes again only its own folders and the two places in `archbee.json`.
