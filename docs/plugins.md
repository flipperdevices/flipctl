# Plugins (levels 1 and 2)

A plugin is the app's `handler` process. It speaks JSON-RPC 2.0, one message
per line, on stdin and stdout. Any language that can read a line and print
JSON can be a plugin. Schema for replies:
[`plugin-reply.json`](../contracts/schemas/plugin-reply.json).

## Messages

| Direction | Method | Params | Result |
|---|---|---|---|
| host → plugin | `initialize` | `{protocol: "flipctl-plugin/1", app}` | `{tick_ms?}` |
| host → plugin | `render` | `{screen, state}` | `{screen?, toast?}` |
| host → plugin | `call` | `{method, params, state}` | `{screen?, toast?}` |
| host → plugin | `input` | `{surface, key}` | `{screen?}` (level 2) |
| plugin → host | `update` (notification) | `{screen}` | |

`state` is `{form: {id: value}, records: [...]}`: the current field values and
the latest records from the app's commands. Plugins never get device access
the manifest did not declare; the host runs commands for them.

A plugin can keep static screens in its manifest and only answer for the
dynamic ones. `render` is sent when the app navigates to a screen the
manifest does not define.

## Example (Python, no SDK)

```python
import json, sys, random

def screen(state, last=None):
    return {"title": "Dice",
            "softkeys": {"run": {"label": "Roll", "action": {"call": "roll"}}},
            "body": {"type": "text", "text": str(last or "-"), "size": "large", "align": "center"}}

for line in sys.stdin:
    req = json.loads(line)
    p = req.get("params", {})
    if req["method"] == "initialize":
        result = {}
    elif req["method"] == "call":
        result = {"screen": screen(p["state"], random.randint(1, 20))}
    else:
        result = {"screen": screen(p["state"])}
    print(json.dumps({"jsonrpc": "2.0", "id": req["id"], "result": result}), flush=True)
```

The showroom's Dice app is the same thing in JavaScript
([`site/plugins/dice.js`](../site/plugins/dice.js)), answered in the page.

## SDKs

SDKs only make producing these documents pleasant: Rust derives, TypeScript
builders, Python decorators. The showroom shows the intended shape. They
compile to the same messages, so nothing in the host depends on them.

[app-sketches.md](app-sketches.md) has example apps for both levels and
possible SDK shapes, for discussion.

## Level 2: surfaces

A `surface` widget reserves a pixel area. While it has focus, D-pad keys go
to the plugin as `input`, and the plugin pushes `update`s at up to the
`tick_ms` it asked for. The planned fast path replaces whole-screen updates
with surface frames over a shared-memory or binary channel; the screen
around the surface (title, soft keys) stays declarative, so a game still
gets Back and Power for free.
