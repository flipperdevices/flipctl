# Screens, actions and apps (contract A)

Everything an app, plugin or remote client produces. Schemas:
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
| `list` | Rows of `label`, `detail`, optional `action` and `toggle`; static or bound | rows with actions |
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
| `{go: {screen, set: {id: value}}}` | Set form values (templates allowed), then push |
| `{open: app}` | Open another app |
| `{run: command}`, `cancel` | Start or stop one of the app's declared commands |
| `{run: {command, set: {id: value}}}` | Set form values (templates allowed), then start the command |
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
(raw output), `last` (the last record). Prefix a command name to read that
command's latest run instead: `hosts.records`, `ports.last`. Steps run in
order: `where`, `latest_by`, `sort`/`desc`, `limit`.

Templates (`{...}`) work in labels, text, titles, actions and command
arguments: `form.<id>`, `last.<field>`, `job.state`, `job.count`, the same
per command (`hosts.state`, `ports.count`), and the record's own fields
inside list bindings.

A screen can start a command when it opens: `run: ports`.

### Rows that act on themselves

A list row can carry an on/off switch whose state comes from the data, and
an action that hands the row's own values to a command:

```yaml
items:
  bind: lookups.records
  latest_by: domain
  label: "{domain}"
  toggle: "{blocked}"            # true, 1, yes or on shows the switch on
  action: {run: {command: toggle, set: {domain: "{domain}", blocked: "{blocked}"}}}
```

Selecting the row sets `form.domain` and `form.blocked`, then runs `toggle`
(which reads them through `env`). The switch does not flip by itself: it
shows whatever the next record says, so the screen never claims a state
the system is not in. Example: [`dns-block.yaml`](../examples/apps/dns-block.yaml).

## Icons and the status bar

```yaml
metadata:
  icon: wifi                        # launcher row and title bar
screens:
  main:
    fullscreen: true                # no status bar (games, viewers)
    body:
      type: list
      items: {bind: records, label: "{ssid}", icon: wifi}
```

Icons come from a shared set (`wifi`, `bluetooth`, `network`, `ping`,
`weather`, `radio`, `thermometer`, `dice`, `apps`, ...); several are animated
and play while their row is focused; terminals show a one-cell symbol
instead. Apps without an icon get one for their
category. Displays without icons ignore them.

The status bar (clock, Wi-Fi, a spinner while a command runs, battery) is the
system's: the engine fills `system` on every screen, and an app cannot set it.

## Commands and shell pipelines

`exec` runs a program directly. `sh` runs a POSIX shell script, so any CLI
plus `jq` becomes a data source with no code:

```yaml
commands:
  hosts:
    env: {TARGET: "{form.target}"}       # values arrive as variables
    sh: |
      nmap -sn -oG - "$TARGET" |
        jq -Rc 'capture("^Host: (?<ip>\\S+) \\((?<name>[^)]*)\\)\\s+Status: Up")'
```

Templates never go into the script itself, only into `env` and `args`, so a
form value cannot inject commands. See
[`examples/apps/nmap.yaml`](../examples/apps/nmap.yaml): pick a range, scan,
select a host, and its port scan starts.

## Apps

```yaml
apiVersion: flipctl.dev/v1
kind: App
metadata:
  id: weather                     # [a-z0-9][a-z0-9._-]*
  title: Weather stations
  category: Sub-GHz
  owner: {client: workshop-laptop} # set by whoever registered it at runtime
spec:
  capabilities: {devices: [/dev/subghz0]}
  commands:
    listen: {exec: rtl_433, args: [-F, json, -f, "{form.freq}M"], parse: jsonl}
    # or: {sh: "...", env: {...}}
  handler: {exec: python3, args: [weather.py]}   # optional: level 1
  screens: {main: ...}
  entry: main
```

Full examples: [`examples/apps`](../examples/apps).
