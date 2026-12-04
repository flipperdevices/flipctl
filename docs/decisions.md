# Decisions

Short records: the choice, why, and what was given up.

### 1. Declarative screens, not HTML

**Chosen:** a small widget vocabulary in JSON/YAML.
**Why:** it fits a 256×144 panel, can be checked before running, and is
easy to write by hand or generate. HTML would need a browser engine on the device or a lossy
conversion for the terminal.
**Given up:** arbitrary visual design. Flexbox in the body keeps most of it.

### 2. Two contracts: documents and frames

**Chosen:** apps produce screen documents (A); layout produces frames (B).
**Why:** all layout logic lives in one place and is tested once. Painters
become a few hundred lines each.
**Given up:** painters cannot reflow on their own; they must ask for a new frame.

### 3. Soft keys placed by the profile

**Chosen:** profiles give each key an edge, offset and length.
**Why:** labels must sit above their physical buttons, and other hardware
puts keys elsewhere. Apps name roles (`run`), never positions.

### 4. Rust for the reference implementation

**Why:** one codebase compiles to the device, the daemon, the terminal and
the browser (the showroom is the same code). Strong types make the contract
explicit and generate the JSON Schemas.
**Given up:** contributor familiarity compared with Go or TypeScript. The
contract is language-neutral, so plugins and SDKs do not need Rust.

### 5. A sans-I/O engine

**Chosen:** the engine returns effects (spawn, kill, plugin request) instead
of doing I/O.
**Why:** the browser and the daemon share it, and tests need no processes.

### 6. Hypermedia-style plugins

**Chosen:** a plugin answers "what is the next screen?" (`render`, `call`).
**Why:** plugins stay stateless or simple, the host keeps navigation, and a
slow plugin cannot freeze input.
**Given up:** per-frame animation over this path; that is what surfaces (level 2) are for.

### 7. Motion in the painter, not the contract

**Chosen:** frames stay still pictures; an `Animator` beside the LCD painter
compares consecutive frames (focus keys are stable) and draws the in-between.
**Why:** apps, plugins and layout stay stateless and testable, every app gets
the same motion for free, and displays that cannot animate lose nothing.
**Given up:** app-defined animation outside icons and surfaces.

### 8. Approval on the device

**Chosen:** capability grants need a key press on the device.
**Why:** remote clients and scripts can propose apps but cannot grant
themselves radio or network access.
