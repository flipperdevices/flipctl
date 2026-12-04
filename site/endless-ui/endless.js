// Ask for an app, get one: each request has a manifest written for it
// (examples/apps/*.yaml, built into the wasm module). The page registers it
// the way a remote assistant would, the device asks the owner, and the app
// runs on simulated data.
import init, { Showroom } from "../pkg/flipctl_showroom.js";
import { ROLES, KEYS, keyButtons, drawLcd, setClock } from "../device.js";

const REQUESTS = [
  {
    slug: "fridge", app: "fridge",
    prompt: "Show me all the stats coming from the smart fridge on this network.",
    running: "Running. <b>≡ Trend</b> shows the last few minutes.",
  },
  {
    slug: "dns", app: "tommy-dns",
    prompt: "List all the hosts that `tommys-laptop` is connecting to by DNS name, with a button to toggle blocking each one.",
    running: "Running. Pick a domain and press OK to block or unblock it.",
  },
  {
    slug: "433", app: "rf433",
    prompt: "What's broadcasting on 433 MHz around me right now?",
    running: "Running. Pick a transmitter for its signal and readings.",
  },
];

const $ = (s) => document.querySelector(s);
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const calm = matchMedia("(prefers-reduced-motion: reduce)").matches;
let room, current = 0, token = 0;
let waiting = null; // the app waiting for the owner's answer

const esc = (s) => s.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;");
const promptHtml = (s) => esc(s).replace(/`([^`]+)`/g, "<code>$1</code>");

function highlight(yaml) {
  return yaml.split("\n").map((line) => {
    const t = esc(line);
    if (/^\s*#/.test(line)) return `<span class="c">${t}</span>`;
    return t
      .replace(/"[^"\n]*"/g, (m) => `<span class="s">${m}</span>`)
      .replace(/^(\s*(?:- )?)([A-Za-z_][\w.-]*)(:)(?=\s|$)/, '$1<span class="k">$2</span>$3');
  }).join("\n");
}

function status(html) {
  $("#status").innerHTML = html;
}

function open(app) {
  room.act(JSON.stringify("home"));
  room.act(JSON.stringify({ open: app }));
  status(REQUESTS.find((r) => r.app === app).running);
}

// Shows request `i`: type the request, write the manifest, then install it.
async function select(i) {
  const my = ++token;
  current = (i + REQUESTS.length) % REQUESTS.length;
  const req = REQUESTS[current];
  history.replaceState(null, "", `#${req.slug}`);
  document.querySelectorAll("#dots button").forEach((d, j) => d.classList.toggle("on", j === current));

  // A request still waiting for approval is withdrawn.
  if (waiting && room.awaiting_approval()) room.act(JSON.stringify({ reject: waiting }));
  waiting = null;

  const p = $("#prompt");
  const yaml = room.generated(req.app);
  $("#yaml").textContent = "";
  status("");
  if (!calm) {
    for (let n = 1; n <= req.prompt.length; n += 2) {
      p.innerHTML = esc(req.prompt.slice(0, n).replace(/`/g, "")) + '<span class="caret"></span>';
      await sleep(18);
      if (my !== token) return;
    }
  }
  p.innerHTML = promptHtml(req.prompt);

  status("Writing an app…");
  const lines = yaml.split("\n");
  if (!calm) {
    for (let n = 1; n <= lines.length; n += 2) {
      $("#yaml").innerHTML = highlight(lines.slice(0, n).join("\n"));
      await sleep(22);
      if (my !== token) return;
    }
  }
  $("#yaml").innerHTML = highlight(yaml);

  if (room.has_app(req.app)) return open(req.app);
  room.act(JSON.stringify("home"));
  room.register(yaml, "ephemeral", undefined);
  waiting = req.app;
  status("New apps ask first. Press <b>✓ Allow</b> on the device (or F5).");
}

// After the owner answers on the device: open the app, or say it never ran.
function watchApproval() {
  if (!waiting || room.awaiting_approval()) return;
  const app = waiting;
  waiting = null;
  if (room.has_app(app)) return open(app);
  status('Denied, so the app never ran. <button class="again">Ask again</button>');
  $("#status .again").addEventListener("click", () => select(current));
}

function loop() {
  setClock(room);
  room.tick(performance.now());
  watchApproval();
  drawLcd(room, "flipper-one", $("#lcd"));
}

function frame() {
  loop();
  requestAnimationFrame(frame);
}

function wire() {
  // After a mouse click, give the keyboard back to the device, so Enter
  // means OK there rather than pressing the same button again.
  document.addEventListener("click", (e) => {
    const b = e.target.closest(".ask button");
    if (b && e.detail > 0) b.blur();
  });
  $(".prev").addEventListener("click", () => select(current - 1));
  $(".next").addEventListener("click", () => select(current + 1));
  REQUESTS.forEach((r, i) => {
    const d = document.createElement("button");
    d.setAttribute("aria-label", r.prompt);
    d.addEventListener("click", () => select(i));
    $("#dots").append(d);
  });
  document.querySelectorAll(".controls [data-k]").forEach((b) =>
    b.addEventListener("click", () => room.key("flipper-one", b.dataset.k)));
  $("#keys").addEventListener("click", (e) => {
    const b = e.target.closest("button[data-role]");
    if (b) room.softkey("flipper-one", b.dataset.role);
  });
  $("#lcd").addEventListener("wheel", (e) => { e.preventDefault(); room.scroll("flipper-one", e.deltaY * 0.5); }, { passive: false });
  document.addEventListener("keydown", (e) => {
    if (e.target.closest("button") && (e.key === "Enter" || e.key === " ")) return;
    const fk = /^F([1-5])$/.exec(e.key) || /^([1-5])$/.exec(e.key);
    if (fk) { room.softkey("flipper-one", ROLES[fk[1] - 1]); e.preventDefault(); return; }
    if (KEYS[e.key]) { room.key("flipper-one", KEYS[e.key]); e.preventDefault(); }
  });
}

async function main() {
  await init();
  room = new Showroom();
  const profile = JSON.parse(room.profiles()).find((p) => p.id === "flipper-one");
  keyButtons($("#keys"), "flipper-one", profile, 2);
  wire();
  loop();
  requestAnimationFrame(frame);
  setInterval(loop, 100);
  for (const ev of ["click", "keydown", "wheel"]) document.addEventListener(ev, () => queueMicrotask(loop));
  const start = REQUESTS.findIndex((r) => `#${r.slug}` === location.hash);
  select(Math.max(start, 0));
}

main();
