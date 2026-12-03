#!/usr/bin/env python3
"""A level 1 plugin with no SDK: JSON-RPC lines on stdin/stdout.

Run it through FlipCTL:  flipctl-term examples/apps/dice.yaml
"""
import json
import random
import sys

history = []


def screen(state):
    die = state.get("form", {}).get("die") or "d20"
    last = history[-1] if history else None
    return {
        "title": "Dice (Python)",
        "softkeys": {
            "edit": {"label": "Clear", "action": {"call": "clear"}},
            "run": {"label": "Roll", "action": {"call": {"method": "roll", "params": {"die": "{form.die}"}}}},
        },
        "body": {
            "type": "stack",
            "gap": 1,
            "children": [
                {"type": "select", "id": "die", "label": "Die", "options": ["d6", "d20", "d100"], "value": die},
                {"type": "text", "text": str(last["value"]) if last else "-", "size": "large", "align": "center"},
                {"type": "list", "empty": "Press Roll",
                 "items": [{"label": h["die"], "detail": str(h["value"])} for h in reversed(history[-4:])]},
            ],
        },
    }


def handle(method, params):
    if method == "initialize":
        return {}
    if method == "call" and params["method"] == "roll":
        die = params["params"].get("die", "d20")
        value = random.randint(1, int(die[1:]))
        history.append({"die": die, "value": value})
        return {"screen": screen(params["state"]), "toast": "Critical!" if value == int(die[1:]) else None}
    if method == "call" and params["method"] == "clear":
        history.clear()
    return {"screen": screen(params.get("state", {}))}


for line in sys.stdin:
    req = json.loads(line)
    result = handle(req["method"], req.get("params", {}))
    if result.get("toast") is None:
        result.pop("toast", None)
    print(json.dumps({"jsonrpc": "2.0", "id": req["id"], "result": result}), flush=True)
