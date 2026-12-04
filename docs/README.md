# FlipCTL: one document, every screen

A proposal for how FlipCTL apps describe their UI and how each display
draws it. **[Try it live](https://gsfraley.github.io/flipctl/)**: the
showroom runs this code in the browser.

This is one community proposal among several (see [prior art](prior-art.md)),
not the project's direction.

## The idea in one picture

```mermaid
flowchart LR
  subgraph apps[Apps: any language]
    Y[YAML manifest] --> E
    P[Plugin process<br/>JSON-RPC on stdio] --> E
  end
  E[Engine<br/>data, actions, jobs] -- "screen document<br/>(contract A)" --> L
  PR[Device profile<br/>screen, fonts, key positions] --> L
  L[Layout<br/>frame + flexbox body] -- "frame<br/>(contract B)" --> D1[LCD painter]
  L --> D2[Terminal painter]
  L --> D3[Web painter]
```

1. **Apps produce screen documents.** A screen is a title, up to four soft
   keys and a body of widgets. Every interactive element names its action,
   so the whole app can be read, checked and previewed without running it.
   → [screens.md](screens.md)
2. **Profiles describe hardware.** Screen size, color depth, fonts, and
   where each physical key is, to the pixel. → [profiles.md](profiles.md)
3. **Layout turns a screen and a profile into a frame.** Soft keys go over
   their buttons; the body is laid out with flexbox. Every box gets a
   position. → [layout.md](layout.md)
4. **Painters draw frames.** They make no layout decisions, so supporting a
   new display means writing a painter, not touching apps.

## Three levels, one contract

| Level | The app is | Good for | Status |
|---|---|---|---|
| 0 | A YAML manifest plus commands (or shell pipelines) whose output feeds bound widgets | Scanners, dashboards, wrappers around CLI tools | Built |
| 1 | A process in any language answering `render` and `call` ([plugins.md](plugins.md)) | Apps with logic | Built: Python example in the TUI, JavaScript in the showroom |
| 2 | A level 1 app that adds a *surface* widget and gets raw keys | Games, live visualizations | Contract defined; not built |

Levels share the same screen documents. A level 2 game still has a title, soft
keys and a body; one widget in the body is a fast pixel surface.

## Safety

Apps declare capabilities (network, device paths, RF transmit). An app that
is not built in waits for the owner to approve it **on the device**, so a
remote client or script can propose an app but cannot grant itself access.
→ [security.md](security.md)

## Repository map

```
contracts/   profiles/*.json and generated schemas/*.json (the language-neutral contract)
rust/        the reference implementation (Cargo workspace)
  crates/flipctl-contract       types for both contracts; generates the schemas
  crates/flipctl-layout         screen + profile -> frame
  crates/flipctl-engine         apps, navigation, jobs, data binding; no I/O
  crates/flipctl-pixels         bitmap fonts and icons, shared by layout and the LCD painter
  crates/flipctl-painter-lcd    grayscale framebuffer, with motion between frames
  crates/flipctl-painter-tui    terminal cells (ratatui)
  crates/flipctl-painter-web    positioned HTML
  crates/flipctl-host           runs effects with real processes and plugins
  crates/flipctl-term           the terminal frontend
  crates/flipctl-showroom       all of the above in wasm, for site/
examples/    apps/*.yaml, screens/*.yaml, plugins/ (Python with no SDK)
site/        the showroom page (GitHub Pages)
docs/        this proposal
```

## Milestones

Each one is useful on its own.

| | Milestone | State |
|---|---|---|
| M0 | Contracts: types, schemas, profiles | Done |
| M1 | Layout and the three painters; showroom | Done |
| M2 | Daemon: real processes, HTTP API, device and terminal frontends | Process host and terminal frontend built; HTTP daemon next |
| M3 | Level 1 process host plus Rust, Python and TypeScript SDKs | Host done; SDKs sketched |
| M4 | Remote API: register, preview, run and read screens from other machines | Designed (prototype in an earlier Go branch) |
| M5 | Level 2 surfaces | Designed |

## Decisions

Short records of the choices and their alternatives: [decisions.md](decisions.md).

## Building

```sh
cd rust && cargo test                      # contracts, layout, engine
cargo run -p flipctl-contract --bin flipctl-contracts   # regenerate contracts/schemas
cargo run -p flipctl-showroom --example snapshot -- ../examples/screens/weather.yaml out/
cargo run -p flipctl-showroom --example frames -- out/ "down,film:160,ok,film:160"   # motion, frame by frame
cargo run -p flipctl-term -- ../examples/apps/*.yaml   # from the repo root for the Python plugin
site/build.sh                              # wasm into site/pkg, then serve site/
```
