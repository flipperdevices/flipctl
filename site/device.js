// The Flipper One stand-in shared by the showroom pages: soft keys placed
// from a profile, the LCD canvas, and the keyboard map.

export const ROLES = ["escape", "view", "power", "edit", "run"];
// What is printed on the Flipper One's soft keys.
export const KEY_GLYPHS = { escape: "✕", view: "≡", power: "⏻", edit: "⛶", run: "✓" };
export const KEYS = { ArrowUp: "up", ArrowDown: "down", ArrowLeft: "left", ArrowRight: "right", Enter: "ok", " ": "ok", Backspace: "back", Escape: "back" };

// Places a profile's soft keys under (or beside) its LCD in `host`.
export function keyButtons(host, id, profile, scale) {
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

// Paints one LCD viewer's current pixels into its canvas.
export function drawLcd(room, id, canvas) {
  const w = room.width(id), h = room.height(id);
  if (canvas.width !== w) { canvas.width = w; canvas.height = h; }
  canvas.getContext("2d").putImageData(new ImageData(new Uint8ClampedArray(room.lcd(id)), w, h), 0, 0);
}

// Sets the status bar clock from the local time.
export function setClock(room) {
  const now = new Date();
  room.set_clock(`${String(now.getHours()).padStart(2, "0")}:${String(now.getMinutes()).padStart(2, "0")}`);
}
