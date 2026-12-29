# UI Catalog

An app for the device. It has a menu of every component by category, and opens each one on the real screen. Source: `ui/tools/catalog/`. It writes the app into `demo_apps/catalog/`.

```bash
./ui/tools/catalog/build.sh                          # write the app and build it
./ui/tools/catalog/build.sh test                     # draw every screen into demo_apps/catalog/target/screens/
```

***

## How it works

- The tool copies the app's code from `ui/tools/catalog/template/` into `demo_apps/catalog/`, and writes its menu and page there from the components. Edit the template, not `demo_apps/catalog/`.
- The menu is made on every run. Every component in `ui/components/` with a `NAMEDemo` or a `NAMEExample` is in it. Nothing in the app names a component.
- A demo gets the key that is held and reacts to it. An example is only shown.
- Back goes up one level. Back on the first menu leaves the app.

***

## What it needs

- Docker, with the `flipctl-cross` and `flipctl-bundle` images.
- To pack the app, the AppImage tools, which left this repository for flipctl-apps. `APPIMAGE_TOOLS` is a checkout that has `tools/appimage/bundle.py` and `target/appimage/tools/runtime-aarch64`. Without them `test` still works.
- The build cache is the Docker volume `ui-catalog-flipctl-target`.
