// Showroom glue: one engine session (wasm), six viewers, one plugin.
import init, { Showroom } from "./pkg/flipctl_showroom.js";
import * as dice from "./plugins/dice.js";

const LCDS = { "flipper-one": 2, "mono-128x64": 2, "portrait-144x256": 1, "color-320x240": 1 };
const ROLES = ["escape", "view", "power", "edit", "run"];
// What is printed on the Flipper One's soft keys.
const KEY_GLYPHS = { escape: "✕", view: "≡", power: "⏻", edit: "⛶", run: "✓" };
const KEYS = { ArrowUp: "up", ArrowDown: "down", ArrowLeft: "left", ArrowRight: "right", Enter: "ok", " ": "ok", Backspace: "back", Escape: "back" };
const PLUGINS = { dice };

const INSTALL_APP = `# An app installed at runtime. It wants the Sub-GHz radio,
# so the device asks before it appears.
apiVersion: flipctl.dev/v1
kind: App
metadata:
  id: shed-watch
  title: Shed freezer watch
  category: Sub-GHz
  icon: thermometer
  owner: {client: workshop-laptop}
spec:
  capabilities:
    devices: [/dev/subghz0]
  commands:
    listen: {exec: flipctl-sim, args: [weather]}
  screens:
    main:
      title: Shed
      softkeys:
        run: {label: Listen, action: {run: listen}}
      body:
        type: stack
        gap: 2
        children:
          - type: gauge
            label: Shed
            value: {bind: records, where: {station: ws-31}, field: temp_c}
            min: -10
            max: 15
            unit: "°C"
          - type: chart
            values: {bind: records, where: {station: ws-31}, field: temp_c, limit: 30}
            style: {grow: 1}
`;

const $ = (s) => document.querySelector(s);
let room, active = "flipper-one", lastRev = -1, tab = "source";

function keyButtons(id, profile, scale) {
  const host = $(`#keys-${id}`);
  if (!host) return;
  host.innerHTML = "";
  const vertical = profile.frame.keys.some((k) => k.edge === "left" || k.edge === "right");
  if (vertical) host.style.height = `${profile.screen.height * scale}px`;
  for (const k of profile.frame.keys) {
    const b = document.createElement("button");
    b.dataset.role = k.role;
    b.title = k.hint || k.role;
    if (k.role === "power") b.className = "power";
    if (id === "flipper-one") b.textContent = KEY_GLYPHS[k.role] || "";
    const gap = 3;
    if (vertical) {
      Object.assign(b.style, { top: `${k.offset * scale + gap}px`, height: `${k.length * scale - 2 * gap}px`, width: "100%" });
    } else {
      // Percentages, so the keys follow the LCD when it is scaled down.
      const pct = (v) => `${(v / profile.screen.width) * 100}%`;
      Object.assign(b.style, { left: `calc(${pct(k.offset)} + ${gap}px)`, width: `calc(${pct(k.length)} - ${2 * gap}px)` });
    }
    host.append(b);
  }
}

// The LCDs animate (selection glides, icons play), so they redraw every
// frame; everything else only when the session changes.
function drawLcds() {
  for (const id of Object.keys(LCDS)) {
    const c = $(`#lcd-${id}`);
    const w = room.width(id), h = room.height(id);
    if (c.width !== w) { c.width = w; c.height = h; }
    c.getContext("2d").putImageData(new ImageData(new Uint8ClampedArray(room.lcd(id)), w, h), 0, 0);
  }
}

function draw() {
  $("#term").innerHTML = room.terminal("terminal");
  $("#web").innerHTML = room.web("web");
  const t = room.toast();
  $("#toast").hidden = !t;
  $("#toast").textContent = t || "";
  showDoc();
}

function showDoc() {
  if (tab === "install") return;
  $("#doc").textContent = tab === "source" ? room.source() : tab === "screen" ? room.screen_json() : room.frame_json("flipper-one");
}

function pumpPlugins() {
  for (const req of JSON.parse(room.take_plugin_requests())) {
    const p = PLUGINS[req.app];
    if (!p || !p[req.method]) continue;
    room.plugin_reply(req.app, JSON.stringify(p[req.method](req.params) || {}));
  }
}

// Advance simulations and redraw if anything changed. Runs on a timer and
// right after every input, so presses show up immediately.
function loop() {
  const now = new Date();
  room.set_clock(`${String(now.getHours()).padStart(2, "0")}:${String(now.getMinutes()).padStart(2, "0")}`);
  room.tick(performance.now());
  pumpPlugins();
  const rev = room.revision();
  if (rev !== lastRev) { lastRev = rev; draw(); }
  drawLcds();
}

function frame() {
  loop();
  requestAnimationFrame(frame);
}

function setActive(id) {
  active = id;
  document.querySelectorAll(".viewer, .subs figure").forEach((v) => v.classList.toggle("active", v.dataset.viewer === id));
}

function wire() {
  // Physical buttons on the device and sub-displays.
  document.querySelectorAll("[data-viewer]").forEach((v) => {
    v.addEventListener("pointerdown", (e) => {
      const fig = e.target.closest("figure[data-viewer]");
      setActive(fig ? fig.dataset.viewer : v.dataset.viewer);
    });
  });
  document.querySelectorAll(".controls [data-k]").forEach((b) =>
    b.addEventListener("click", () => room.key("flipper-one", b.dataset.k)));
  document.querySelectorAll(".softkeys").forEach((host) =>
    host.addEventListener("click", (e) => {
      const b = e.target.closest("button[data-role]");
      if (b) room.softkey(host.id.slice(5), b.dataset.role);
    }));

  // Web viewer: pointer.
  $("#web").addEventListener("click", (e) => {
    const key = e.target.closest("[data-key]");
    if (key) return room.softkey("web", key.dataset.key);
    const item = e.target.closest("[data-focus]");
    if (!item) return;
    const step = e.target.closest("[data-step]");
    room.click("web", Number(item.dataset.focus), step ? Number(step.dataset.step) : 0);
  });
  for (const [sel, id, unit] of [["#web", "web", 1], ["#term", "terminal", 1 / 18], ["#lcd-flipper-one", "flipper-one", 0.5]]) {
    $(sel).addEventListener("wheel", (e) => { e.preventDefault(); room.scroll(id, e.deltaY * unit); }, { passive: false });
  }

  // Keyboard goes to the last viewer you touched.
  document.addEventListener("keydown", (e) => {
    if (e.target.closest("textarea")) return;
    const fk = /^F([1-5])$/.exec(e.key) || /^([1-5])$/.exec(e.key);
    if (fk) { room.softkey(active, ROLES[fk[1] - 1]); e.preventDefault(); return; }
    if (KEYS[e.key]) { room.key(active, KEYS[e.key]); e.preventDefault(); }
  });

  new ResizeObserver(([entry]) => room.resize("web", Math.floor(entry.contentRect.width), 420)).observe($(".webframe"));

  // Inspector tabs.
  document.querySelectorAll(".inspect .tabs button").forEach((b) =>
    b.addEventListener("click", () => {
      tab = b.dataset.tab;
      document.querySelectorAll(".inspect .tabs button").forEach((x) => x.classList.toggle("on", x === b));
      document.querySelectorAll(".inspect .hint").forEach((h) => (h.hidden = h.dataset.for !== tab));
      $("#doc").hidden = tab === "install";
      $("#install").hidden = tab !== "install";
      showDoc();
    }));
  $("#install-src").value = INSTALL_APP;
  $("#install-send").addEventListener("click", () => {
    try {
      $("#install-msg").textContent = room.register($("#install-src").value, "ephemeral", undefined) + ". Look at the device.";
    } catch (err) {
      $("#install-msg").textContent = String(err);
    }
  });

  // Code tabs.
  document.querySelectorAll(".lang .tabs button").forEach((b) =>
    b.addEventListener("click", () => {
      document.querySelectorAll(".lang .tabs button").forEach((x) => x.classList.toggle("on", x === b));
      document.querySelectorAll(".lang pre").forEach((p) => (p.hidden = p.dataset.code !== b.dataset.lang));
    }));
}

async function main() {
  await init();
  room = new Showroom();
  const diceSrc = await fetch("plugins/dice.js").then((r) => r.text()).catch(() => dice.manifest);
  room.register(dice.manifest, "system", diceSrc);
  for (const p of JSON.parse(room.profiles())) if (LCDS[p.id]) keyButtons(p.id, p, LCDS[p.id]);
  wire();
  setActive("flipper-one");
  // Start on something alive.
  if (!location.hash.includes("home")) {
    room.act(JSON.stringify({ open: "weather" }));
    room.act(JSON.stringify({ run: "listen" }));
  }
  loop();
  requestAnimationFrame(frame);
  // Timers keep the session moving where animation frames are throttled.
  setInterval(loop, 100);
  // Any press anywhere on the stage redraws right away.
  for (const ev of ["click", "keydown", "wheel"]) document.addEventListener(ev, () => queueMicrotask(loop));
}

main();
