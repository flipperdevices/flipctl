# Design guide

This guide contains general UI rules, principles, best practices, and a table of contents for all sections.

***

## Contents

- [Basics](design_guide/basics.md): main rules, what the screen is like, colors, the framework.
- [Typography](design_guide/typography.md): fonts, text sizes, glyphs, truncation, wording.
- [UI index](ui_index.md): every component and icon, with a short description.
- [Component structure](design_guide/components.md): how a component file is written.
- [Tools](tools.md): scripts that generate the docs and the UI Catalog, and check the design rules.

***

## Repository structure

- `ui/components/`: one `.slint` file for each component, grouped by category.
- `ui/assets/`: icons, images, animations and sounds for the FlipCTL UI.
- `ui/tools/`: helper scripts, see [Tools](tools.md).
- `demo_apps/`: sources of the apps that the tools generate, such as [UI Catalog](tools/catalog.md). Do not edit them by hand.
- `docs/ui/`: the pages of this guide.

***

## Using the guide

1. Read [Basics](design_guide/basics.md) first to understand the fundamentals of the FlipCTL UI.
2. Check the existing components and icons in the [UI index](ui_index.md) before making a new one.
3. Before using a component, read its description, its Do and Don't, and its example. They are in the comment at the top of its file and on its page in [Components](ui_index.md).
4. Use icons from `ui/assets/icons/`. The pictures in `docs/ui/renders/` are enlarged previews for the docs, never use them in the UI.

***

## Changing the guide

1. All documentation and components are in the [flipctl repository](https://github.com/flipperdevices/flipctl). To make changes to the design guide, create a pull request to the flipctl repository. Then GitHub automation will regenerate the documentation on Archbee when the pull request is merged into the main branch.
2. Write every statement in one place and link to it from others, to keep one source of truth.
3. Edit the `.slint` files to change component guides. Check [Component structure](design_guide/components.md) for more.
4. Do not edit `docs/ui/ui_index.md` or anything in `docs/ui/renders/`. These files are automatically generated based on the components.
5. Use plain Markdown, without HTML, to keep the ability to generate documentation automatically and to use apps like VS Code to read `.md` files.
6. Before pushing new components to the flipctl repository, run `./ui/tools/design_guide_check.sh`. It checks that the components follow the [guides for components](design_guide/components.md), generates the pictures for the documentation and adds the components to UI Catalog.
7. Components that do not follow the guides will be automatically rejected at the pull request stage.
