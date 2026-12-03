# Screens, actions and apps (contract A)

Everything an app, plugin or agent produces. Schemas:
[`contracts/schemas/screen.json`](../contracts/schemas/screen.json),
[`app-manifest.json`](../contracts/schemas/app-manifest.json).

## A screen

```yaml
title: Weather stations
softkeys:                      # escape, view, edit, run; power is the system's
  view: {label: Chart, action: {go: chart}}
  run:  {label: Listen, action: {run: listen}}
body:                          # one widget, usually a stack
  type: stack
  gap: 2
  children:
    - {type: gauge, label: Garden, value: {bind: last, field: temp_c}, min: -10, max: 30, unit: "°C"}
    - {type: list, items: {bind: records, latest_by: station, label: "{name}"}}
```

Escape defaults to **Back** when a screen does not bind it.

## Widgets

| Widget | What it is | Focusable |
|---|---|---|
| `stack` | Flexbox container: `direction` row/column, `gap`, `wrap`, `align`, `justify` | |
| `text` | Wrapped text; `size` small/normal/large, `tone` normal/dim/accent/danger | |
| `button` | Label plus action; `primary` | yes |
| `list` | Rows of `label`, `detail`, optional `action`; static or bound | rows with actions |
| `input` | Text or number field (`min`, `max`, `step`) | yes |
| `toggle`, `select` | On/off, one of `options` | yes |
| `table` | `columns` (key, label, weight) over records | |
| `progress`, `gauge` | A fraction (or indeterminate); a labelled value in a range | |
| `chart` | `line` or `bar` series | |
| `pixels` | Small bitmap: rows of `#` (on), `+` (half), `.` (off) | |
| `divider`, `spacer` | | |
| `surface` | A live pixel area fed by a plugin (level 2) | yes |

Any widget accepts `style`: `grow`, `width`, `height` (units or `"50%"`),
`padding`, `border`. Units are the profile's: pixels on an LCD, cells in a
terminal. Prefer `grow` and percentages so screens fit every profile.

## Actions

| Action | Does |
|---|---|
| `back`, `home` | Navigate |
| `{go: screen}` | Push one of the app's screens |
| `{open: app}` | Open another app |
| `{run: command}`, `cancel` | Start or stop one of the app's declared commands |
| `{call: method}` / `{call: {method, params}}` | Ask the app's plugin for the next screen (level 1) |
| `{confirm: id}`, `{reject: id}` | Reserved for system dialogs |

The manifest is checked when it is registered: every `go` names a screen,
every `run` names a command, and `call` requires a handler.

## Data binding

A widget value can be a binding instead of a literal:

```yaml
value: {bind: records, where: {station: ws-07}, field: temp_c}
items: {bind: records, latest_by: addr, sort: rssi, desc: true, limit: 10,
        label: "{name}", detail: "{rssi} dBm", action: {go: device}}
```

Sources: `records` (JSON lines from the app's latest command), `lines`
(raw output), `last` (the last record). Steps run in order: `where`,
`latest_by`, `sort`/`desc`, `limit`.

Templates (`{...}`) work in labels, text, titles, actions and command
arguments: `form.<id>`, `last.<field>`, `job.state`, `job.count`, and the
record's own fields inside list bindings. Command arguments are passed as
separate argv entries, never through a shell.

## Apps

```yaml
apiVersion: flipctl.dev/v1
kind: App
metadata:
  id: weather                     # [a-z0-9][a-z0-9._-]*
  title: Weather stations
  category: Sub-GHz
  owner: {agent: assistant}       # set when an agent made it
spec:
  capabilities: {devices: [/dev/subghz0]}
  commands:
    listen: {exec: rtl_433, args: [-F, json, -f, "{form.freq}M"], parse: jsonl}
  handler: {exec: python3, args: [weather.py]}   # optional: level 1
  screens: {main: ...}
  entry: main
```

Full examples: [`examples/apps`](../examples/apps).
