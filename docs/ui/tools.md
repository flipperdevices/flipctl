# Tools

The design guide and documentation use tools for generating docs, reformatting text, organising files and checking the rules.

These tools are separate projects included in the FlipCTL repository. They are in `ui/tools/`, outside flipctl's build and CI.

***

## [Render](tools/render.md)

Draws the pictures of the guide and writes the UI index.

```bash
./ui/tools/render/render.sh
```

***

## [Component check](tools/component_check.md)

Checks the description of every component, the design rules and the links.

```bash
./ui/tools/component_check/component_check.sh
```

***

## [UI Catalog](tools/catalog.md)

An app that shows every component on the device.

```bash
./ui/tools/catalog/build.sh
```

***

## [Archbee docgen](tools/archbee_docgen.md)

Writes the guide into flipperone-docs, for the docs site. A GitHub Action will run it after every merge, see [Archbee docgen](tools/archbee_docgen.md).

```bash
python3 ui/tools/archbee_docgen/archbee_docgen.py ../flipperone-docs
```

***

## Design guide check

After changing a component, run them all with one script, and look at the pictures Render made:

```bash
./ui/tools/design_guide_check.sh
```

It runs Component check, then Render, then the UI Catalog build, and stops at the first failure. Without Docker, add `--no-catalog` to skip the UI Catalog build.
