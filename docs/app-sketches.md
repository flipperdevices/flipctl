# App sketches (levels 1 and 2)

Bikeshedding material, not a spec. Each level has one example written with
nothing but the documented messages ([plugins.md](plugins.md)), plus guesses
at what SDKs could look like. Every SDK name here (`flipctl.App`, `@screen`,
`#[derive(Screen)]`, `Game`, ...) is made up so it can be argued over.

## Level 1: an app with logic

A manifest names a `handler` process; the plugin answers `render` and `call`
with screen documents. Device access stays in the manifest's commands, which
the host runs.

Manifest, shared by every flavor below:

```yaml
apiVersion: flipctl.dev/v1
kind: App
metadata: {id: remotes, title: Remotes, category: Sub-GHz, icon: radio}
spec:
  capabilities: {devices: [/dev/subghz0], transmit: true}
  commands:
    capture: {exec: subghz, args: [capture, --freq, "{form.freq}"]}
    replay:  {exec: subghz, args: [replay, "{form.signal}"]}
  handler: {exec: python3, args: [remotes.py]}
```

### Python, decorators

```python
from flipctl import App, screen, call, ui

app = App()
saved: dict[str, str] = {}          # name -> capture file

@screen("main")
def main(state):
    return ui.Screen(
        title=f"Remotes ({len(saved)})",
        softkeys={"run": ui.Key("Capture", go="capture")},
        body=ui.List(
            [ui.Item(name, detail="replay", call=("replay", {"name": name})) for name in saved],
            empty="Nothing saved yet",
        ),
    )

@screen("capture", run="capture")    # start the command when the screen opens
def capture(state):
    last = state.records[-1] if state.records else None
    return ui.Screen(
        title="Listening…",
        softkeys={"run": ui.Key("Save", call="save", enabled=last is not None)},
        body=ui.Stack(
            ui.Select("freq", "Frequency", ["315", "433.92", "868"]),
            ui.Text(last.file if last else "Press the remote", tone="dim"),
        ),
    )

@call
def save(state):
    rec = state.records[-1]
    saved[f"Remote {len(saved) + 1}"] = rec.file
    return app.go("main", toast="Saved")

@call
def replay(state, name):
    return app.run("replay", set={"signal": saved[name]}, toast=f"Sent {name}")

app.serve()                          # JSON-RPC lines on stdin/stdout
```

### TypeScript, builders

The main screen only:

```ts
import { app, screen, list, item, key } from "@flipctl/sdk";

app.screen("main", ({ saved }) =>
  screen("Remotes")
    .key("run", key("Capture").go("capture"))
    .body(list(Object.keys(saved).map((n) => item(n).detail("replay").call("replay", { name: n })))
      .empty("Nothing saved yet")));
```

### Rust, derives

The screen is a typed struct; the derive turns it into a screen document.

```rust
#[derive(Screen)]
#[screen(title = "Remotes ({saved.len()})")]
struct Main {
    #[softkey(run, label = "Capture", go = "capture")]
    capture: (),
    #[list(empty = "Nothing saved yet", call = "replay")]
    saved: Vec<Remote>,
}

#[derive(ListItem)]
struct Remote {
    #[label] name: String,
    #[detail] file: String,
}
```

## Level 2: a game with a surface

A level 1 app with a `surface` in its body. While the surface has focus,
D-pad keys arrive as `input`, and the plugin pushes `update`s at the
`tick_ms` it asked for in `initialize`. Title, soft keys, Back and Power
still come for free.

### Python, no SDK (only the documented messages)

```python
import json, sys, random, threading, time

W, H = 32, 18
snake, food, heading = [(8, 9), (7, 9), (6, 9)], (20, 9), (1, 0)
TURNS = {"up": (0, -1), "down": (0, 1), "left": (-1, 0), "right": (1, 0)}
lock = threading.Lock()

def screen():
    rows = [["."] * W for _ in range(H)]
    rows[food[1]][food[0]] = "+"                      # half-lit food
    for x, y in snake:
        rows[y][x] = "#"
    return {
        "title": f"Snake · {len(snake) - 3}",
        "fullscreen": True,                           # hide the status bar
        "softkeys": {"run": {"label": "New", "action": {"call": "reset"}}},
        "body": {"type": "surface", "id": "board", "width": W, "height": H,
                 "rows": ["".join(r) for r in rows], "style": {"grow": 1}},
    }

def send(msg):
    print(json.dumps({"jsonrpc": "2.0", **msg}), flush=True)

def step():
    global snake, food
    x, y = snake[0]
    head = ((x + heading[0]) % W, (y + heading[1]) % H)
    if head in snake:
        snake = snake[:3]                             # crash: shrink back
    snake.insert(0, head)
    if head == food:
        food = (random.randrange(W), random.randrange(H))
    else:
        snake.pop()

def ticker():
    while True:
        time.sleep(0.12)
        with lock:
            step()
            send({"method": "update", "params": {"screen": screen()}})

for line in sys.stdin:
    req = json.loads(line)
    method, p = req["method"], req.get("params", {})
    with lock:
        if method == "initialize":
            threading.Thread(target=ticker, daemon=True).start()
            result = {"tick_ms": 120}
        elif method == "input":
            turn = TURNS.get(p["key"])
            if turn and turn != (-heading[0], -heading[1]):
                heading = turn
            result = {}                               # the next tick redraws
        elif method == "call" and p["method"] == "reset":
            snake, heading = [(8, 9), (7, 9), (6, 9)], (1, 0)
            result = {"screen": screen()}
        else:
            result = {"screen": screen()}
        send({"id": req["id"], "result": result})
```

### Rust SDK

The game only draws into a framebuffer; the SDK decides how frames travel.

```rust
#[derive(Default)]
struct Snake { body: VecDeque<(i32, i32)>, heading: (i32, i32), food: (i32, i32) }

impl Game for Snake {
    const SIZE: (u16, u16) = (32, 18);
    const TICK: Duration = Duration::from_millis(120);

    fn chrome(&self) -> Chrome {
        Chrome::new(format!("Snake · {}", self.body.len() - 3))
            .fullscreen()
            .softkey(Run, "New", Self::reset)
    }
    fn key(&mut self, k: Key) { if let Some(d) = k.dir() { self.turn(d) } }
    fn tick(&mut self, fb: &mut Framebuffer) {
        self.step();
        fb.clear();
        fb.set(self.food, Half);
        for &p in &self.body { fb.set(p, On); }
    }
}

fn main() { flipctl::run_game(Snake::default()) }
```

## Open questions

- **Whole screens vs surface frames.** The raw game re-sends the whole screen
  every tick. [plugins.md](plugins.md) plans a fast path for surface frames
  only; a `Game`-style SDK would hide which one is in use, so the transport
  could change without touching games.
- **Pixels as text.** `#`, `+`, `.` rows suit a 32×18 board but not 64
  grays. A surface may want a `depth` field and a binary encoding.
- **State lives in the plugin.** Only form values and records come back with
  each request. Fine for games, but Remotes loses `saved` when the process
  restarts. A small key-value store in the contract would fix that.
- **Where `run` belongs.** Remotes starts its command from the plugin
  (`@screen(run=...)`); the manifest can say the same. Pick one place.
- **Ticks.** Is `tick_ms` a request the host may turn down (battery), and does
  a backgrounded game keep ticking?
