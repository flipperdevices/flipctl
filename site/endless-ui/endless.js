// Endless UI: ask for an app, get one.
//
// Each request has a manifest written for it (examples/apps/*.yaml, built
// into the wasm module). The page plays the request, writes the manifest
// out, and registers it the way a remote assistant would; the device asks
// the owner, then runs the app pinned (Back stops at the app). While no app
// is up, the device shows "assistant", a level 1 app whose screens this page
// answers, so everything on the LCD is an ordinary FlipCTL screen.
import init, { Showroom } from "../pkg/flipctl_showroom.js";
import { ROLES, KEYS, keyButtons, drawLcd, setClock } from "../device.js";

const REQUESTS = [
  {
    slug: "fridge", app: "fridge", file: "fridge.yaml", needs: "the network",
    prompt: "Show me all the stats coming from the smart fridge on this network.",
    hint: "<kbd>↑</kbd> <kbd>↓</kbd> scroll the stats · <kbd>≡</kbd> <b>Trend</b> for the last few minutes",
  },
  {
    slug: "dns", app: "tommy-dns", file: "dns-block.yaml", needs: "the network",
    prompt: "List all the hosts that `tommys-laptop` is connecting to by DNS name, with a button to toggle blocking each one.",
    hint: "<kbd>↑</kbd> <kbd>↓</kbd> pick a domain · <kbd>OK</kbd> block or unblock it",
  },
  {
    slug: "433", app: "rf433", file: "rf433.yaml", needs: "a USB radio",
    prompt: "What's broadcasting on 433\u00a0MHz around me right now?",
    hint: "<kbd>↑</kbd> <kbd>↓</kbd> pick a transmitter · <kbd>OK</kbd> its signal and readings · <kbd>↩</kbd> back",
  },
];

const ASSISTANT = `apiVersion: flipctl.dev/v1
kind: App
metadata: {id: assistant, title: Assistant, icon: spinner}
spec:
  handler: {exec: endless-ui-page}
`;

const $ = (s) => document.querySelector(s);
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const calm = matchMedia("(prefers-reduced-motion: reduce)").matches;

let room;
let current = 0;
let token = 0;          // bumps on every switch; stale animations stop
let waiting = null;     // the app waiting for the owner's answer
let assistantScreen = null;

// ---- the assistant's screens (contract A) ---------------------------------

const text = (t, size = "normal", tone = "normal") => ({ type: "text", text: t, size, tone, align: "center" });
const centered = (...children) => ({ type: "stack", gap: 6, justify: "center", children, style: { grow: 1 } });

const SCREENS = {
  listening: () => ({ title: "Assistant", icon: "spinner", body: centered(text("Listening…", "large"), text("say what you want to see", "small", "dim")) }),
  // No total: a writer does not know how long the app will be until it is done.
  writing: (n, file) => ({
    title: "Assistant", icon: "spinner",
    body: centered(text("Writing an app", "large"), { type: "progress" }, text(`${file} · ${n} ${n === 1 ? "line" : "lines"}`, "small", "dim")),
  }),
  denied: () => ({
    title: "Assistant", icon: "spinner",
    softkeys: { run: { label: "Retry", action: { call: "again" } } },
    body: centered(text("Not installed", "large"), text("You said no, so it never ran.", "small", "dim")),
  }),
};

function showAssistant(screen) {
  assistantScreen = screen;
  room.plugin_reply("assistant", JSON.stringify({ screen }));
}

function pumpPlugins() {
  for (const req of JSON.parse(room.take_plugin_requests())) {
    if (req.app !== "assistant") continue;
    if (req.method === "render" && assistantScreen) room.plugin_reply("assistant", JSON.stringify({ screen: assistantScreen }));
    if (req.method === "call" && req.params.method === "again") select(current, { replay: true });
  }
}

// ---- the manifest panel ---------------------------------------------------

const esc = (s) => s.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;");

// One <span class="ln"> per line: comments, keys, strings (with their
// {templates}), numbers and the shell scripts inside `sh: |`.
function highlight(lines) {
  let block = -1; // indent of an open `key: |` block, or -1
  let caps = -1;  // indent of the open `capabilities:` mapping, or -1
  return lines.map((line) => {
    const indent = line.match(/^ */)[0].length;
    const blank = !line.trim();
    if (block >= 0 && !blank && indent <= block) block = -1;
    if (caps >= 0 && !blank && indent <= caps) caps = -1;
    const isCap = caps >= 0 && !blank;
    let h;
    if (block >= 0) {
      h = `<span class="y-sh">${esc(line)}</span>`;
    } else if (/^\s*#/.test(line)) {
      h = `<span class="y-c">${esc(line)}</span>`;
    } else {
      h = esc(line)
        .replace(/"[^"]*"/g, (m) => `<span class="y-s">${m.replace(/\{[\w.]+\}/g, (t) => `<span class="y-t">${t}</span>`)}</span>`)
        .replace(/^(\s*(?:- )?)([A-Za-z_][\w.-]*)(:)(?=\s|$)/, '$1<span class="y-k">$2</span>$3')
        .replace(/([{,] ?)([A-Za-z_][\w-]*)(: )/g, '$1<span class="y-k">$2</span>$3')
        .replace(/(: )(true|false|-?\d+(?:\.\d+)?)(?=\s*(?:$|[,}\]]))/g, '$1<span class="y-n">$2</span>');
      if (/:\s*[|>]-?\s*$/.test(line)) block = indent;
      if (/^\s*capabilities:\s*$/.test(line)) caps = indent;
    }
    return `<span class="ln${isCap ? " cap" : ""}">${h || " "}</span>`;
  });
}

function capsOf(lines) {
  const i = lines.findIndex((l) => /^\s*capabilities:/.test(l));
  if (i < 0) return [];
  const indent = lines[i].match(/^ */)[0].length;
  const out = [];
  for (const l of lines.slice(i + 1)) {
    if (l.trim() && l.match(/^ */)[0].length <= indent) break;
    const m = l.match(/^\s*(\w+):\s*(.*)$/);
    if (!m) continue;
    if (m[1] === "network" && m[2] === "true") out.push("network");
    if (m[1] === "devices") out.push(...m[2].replace(/[[\]]/g, "").split(",").map((d) => d.trim()).filter(Boolean));
    if (m[1] === "rf_transmit" && m[2] === "true") out.push("RF transmit");
  }
  return out;
}

const code = () => $("#code");

function showCode(hl, n) {
  $("#yaml").innerHTML = hl.slice(0, n).join("");
  code().classList.toggle("empty", n === 0);
}

function scrollCodeTo(el, smooth = true) {
  const c = code();
  const top = el ? el.offsetTop - c.clientHeight / 3 : 0;
  c.scrollTo({ top: Math.max(0, top), behavior: smooth && !calm ? "smooth" : "auto" });
}

// ---- the stage -------------------------------------------------------------

// listening → writing → asking → running, or denied.
function stage(name) {
  const req = REQUESTS[current];
  const steps = {
    listening: ["", "", ""],
    writing: ["active", "", ""],
    asking: ["done", "active", ""],
    running: ["done", "done", "active"],
    denied: ["done", "failed", ""],
  }[name];
  const labels = {
    write: name === "writing" ? "Writing" : "Written",
    allow: name === "asking" ? "Asking you" : name === "denied" ? "Denied" : "Allowed",
    run: "Running",
  };
  document.querySelectorAll("#steps li").forEach((li, i) => {
    li.className = steps[i];
    li.querySelector("span").textContent = labels[li.dataset.step];
  });
  const caption = {
    listening: "",
    writing: `Writing <b>${req.file}</b>…`,
    asking: `It wants <b>${req.needs}</b>. Press <kbd>✓</kbd> <b>Allow</b> on the device, or click it on the screen.`,
    running: `${req.hint} <button class="link replay">↻ Replay</button>`,
    denied: `Denied, so the app never ran. <button class="link again">Ask again</button>`,
  }[name];
  $("#caption").innerHTML = caption;
  $("#caption .replay")?.addEventListener("click", () => select(current, { replay: true }));
  $("#caption .again")?.addEventListener("click", () => select(current, { replay: true }));
  $("#manifest").classList.toggle("writing", name === "writing");
  $("#manifest").classList.toggle("asking", name === "asking");
  document.querySelectorAll("#keys button").forEach((b) => b.classList.toggle("beckon", name === "asking" && b.dataset.role === "run"));
}

async function showPrompt(req, my, typed) {
  const p = $("#prompt");
  const full = esc(req.prompt).replace(/`([^`]+)`/g, "<code>$1</code>");
  if (!typed || calm) {
    p.innerHTML = `<span>${full}</span>`;
    p.classList.remove("out");
    return true;
  }
  p.classList.add("out");
  await sleep(180);
  if (my !== token) return false;
  p.classList.remove("out");
  const plain = req.prompt.replace(/`/g, "");
  for (let n = 0; n <= plain.length; n += 2) {
    p.innerHTML = `<span>${esc(plain.slice(0, n))}<i class="caret"></i></span>`;
    await sleep(16);
    if (my !== token) return false;
  }
  p.innerHTML = `<span>${full}</span>`;
  return true;
}

// Shows request `i`. The first time, the whole story plays; an app already
// allowed just comes back up. `replay` uninstalls it and plays it again.
async function select(i, { replay = false } = {}) {
  const my = ++token;
  current = (i + REQUESTS.length) % REQUESTS.length;
  const req = REQUESTS[current];
  history.replaceState(null, "", `#${req.slug}`);
  document.querySelectorAll("#dots button").forEach((d, j) => {
    d.classList.toggle("on", j === current);
    d.setAttribute("aria-selected", j === current);
  });

  // A request still waiting for an answer is withdrawn.
  if (waiting && room.awaiting_approval()) room.act(JSON.stringify({ reject: waiting }));
  waiting = null;
  if (replay && room.has_app(req.app)) room.remove(req.app);

  const yaml = room.generated(req.app).replace(/\n+$/, "");
  const lines = yaml.split("\n");
  const hl = highlight(lines);
  const caps = capsOf(lines);
  const meta = () => ($("#meta").innerHTML = `${lines.length} lines · asks for ${caps.map((c) => `<span class="cap">${esc(c)}</span>`).join(", ") || "nothing"}`);
  $("#file").textContent = req.file;

  if (room.has_app(req.app)) {
    meta();
    showCode(hl, hl.length);
    scrollCodeTo(null, false);
    await showPrompt(req, my, false);
    room.pin(req.app);
    stage("running");
    return;
  }

  $("#meta").textContent = "";
  room.pin("assistant");
  showAssistant(SCREENS.listening());
  stage("listening");
  showCode(hl, 0);
  if (!(await showPrompt(req, my, true))) return;
  await sleep(calm ? 0 : 250);
  if (my !== token) return;

  stage("writing");
  $("#meta").textContent = "writing…";
  const step = calm ? hl.length : 1;
  for (let n = step; n <= hl.length; n += step) {
    showCode(hl, n);
    code().scrollTop = code().scrollHeight;
    if (n % 2 === 0 || n === hl.length) showAssistant(SCREENS.writing(n, req.file));
    await sleep(calm ? 0 : 24);
    if (my !== token) return;
  }
  await sleep(calm ? 0 : 350);
  if (my !== token) return;

  meta();
  room.register(yaml, "ephemeral", undefined);
  waiting = req.app;
  stage("asking");
  scrollCodeTo($("#yaml .cap"));
}

// After the owner answers on the device: run the app, or say it never ran.
function watchApproval() {
  if (!waiting || room.awaiting_approval()) return;
  const app = waiting;
  waiting = null;
  if (room.has_app(app)) {
    room.pin(app);
    stage("running");
  } else {
    room.pin("assistant");
    showAssistant(SCREENS.denied());
    stage("denied");
  }
}

// ---- loop and input -------------------------------------------------------

function loop() {
  setClock(room);
  room.tick(performance.now());
  pumpPlugins();
  watchApproval();
  drawLcd(room, "flipper-one", $("#lcd"));
}

function frame() {
  loop();
  requestAnimationFrame(frame);
}

function wire() {
  $(".prev").addEventListener("click", () => select(current - 1));
  $(".next").addEventListener("click", () => select(current + 1));
  REQUESTS.forEach((r, i) => {
    const d = document.createElement("button");
    d.setAttribute("role", "tab");
    d.setAttribute("aria-label", r.prompt.replace(/`/g, ""));
    d.addEventListener("click", () => select(i));
    $("#dots").append(d);
  });
  // After a mouse click, the keyboard goes back to the device, so Enter
  // means OK there rather than pressing the same button again.
  document.addEventListener("click", (e) => {
    const b = e.target.closest("button");
    if (b && e.detail > 0) b.blur();
  });

  document.querySelectorAll(".controls [data-k]").forEach((b) =>
    b.addEventListener("click", () => room.key("flipper-one", b.dataset.k)));
  $("#keys").addEventListener("click", (e) => {
    const b = e.target.closest("button[data-role]");
    if (b) room.softkey("flipper-one", b.dataset.role);
  });
  const lcd = $("#lcd");
  lcd.addEventListener("click", (e) => {
    const r = lcd.getBoundingClientRect();
    room.tap("flipper-one", ((e.clientX - r.left) / r.width) * lcd.width, ((e.clientY - r.top) / r.height) * lcd.height);
  });
  lcd.addEventListener("wheel", (e) => { e.preventDefault(); room.scroll("flipper-one", e.deltaY * 0.25); }, { passive: false });

  document.addEventListener("keydown", (e) => {
    if (e.metaKey || e.ctrlKey || e.altKey) return;
    if (e.key === "[" || e.key === "]") { select(current + (e.key === "]" ? 1 : -1)); return; }
    // Keyboard users on a page button keep Enter and Space for it.
    if (e.target.closest("button") && (e.key === "Enter" || e.key === " ")) return;
    const fk = /^F([1-5])$/.exec(e.key) || /^([1-5])$/.exec(e.key);
    if (fk) { room.softkey("flipper-one", ROLES[fk[1] - 1]); e.preventDefault(); return; }
    if (KEYS[e.key]) { room.key("flipper-one", KEYS[e.key]); e.preventDefault(); }
  });

  $("#copy").addEventListener("click", async () => {
    try {
      await navigator.clipboard.writeText(room.generated(REQUESTS[current].app));
      $("#copy").textContent = "Copied";
    } catch {
      $("#copy").textContent = "Copy failed";
    }
    setTimeout(() => ($("#copy").textContent = "Copy"), 1400);
  });
}

async function main() {
  await init();
  room = new Showroom();
  room.register(ASSISTANT, "system", undefined);
  const profile = JSON.parse(room.profiles()).find((p) => p.id === "flipper-one");
  keyButtons($("#keys"), "flipper-one", profile, 2);
  wire();
  loop();
  requestAnimationFrame(frame);
  setInterval(loop, 100);
  for (const ev of ["click", "keydown", "wheel"]) document.addEventListener(ev, () => queueMicrotask(loop));
  const start = REQUESTS.findIndex((r) => `#${r.slug}` === location.hash);
  await sleep(calm ? 0 : 300);
  select(Math.max(start, 0));
}

main();
