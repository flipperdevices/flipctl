// A level 1 plugin in plain JavaScript. A process plugin gets the same
// messages over stdin/stdout (JSON-RPC); here the page passes them in.

export const manifest = `apiVersion: flipctl.dev/v1
kind: App
metadata:
  id: dice
  title: Dice
  summary: A plugin that answers render and call
  category: Toys
  icon: dice
spec:
  handler:
    exec: node
    args: [plugins/dice.js]
  entry: main
`;

const history = [];

function screen(state) {
  const die = state.form.die || "d20";
  const last = history[history.length - 1];
  return {
    title: "Dice",
    softkeys: {
      edit: { label: "Clear", action: { call: "clear" } },
      run: { label: "Roll", action: { call: { method: "roll", params: { die: "{form.die}" } } } },
    },
    body: {
      type: "stack",
      gap: 2,
      children: [
        { type: "select", id: "die", label: "Die", options: ["d6", "d20", "d100"], value: die },
        { type: "text", text: last ? `${last.value}` : "-", size: "large", align: "center", tone: last && last.crit ? "accent" : "normal" },
        { type: "list", items: history.slice(-4).reverse().map((h) => ({ label: h.die, detail: `${h.value}` })), empty: "Press Roll" },
      ],
    },
  };
}

export function render(params) {
  return { screen: screen(params.state) };
}

export function call(params) {
  if (params.method === "roll") {
    const sides = parseInt(params.params.die.slice(1), 10);
    const value = 1 + Math.floor(Math.random() * sides);
    history.push({ die: params.params.die, value, crit: value === sides });
    return { screen: screen(params.state), toast: value === sides ? "Critical!" : undefined };
  }
  if (params.method === "clear") history.length = 0;
  return { screen: screen(params.state) };
}
