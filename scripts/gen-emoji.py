#!/usr/bin/env python3
"""Compact emoji data for the core, from the dataset desktop uses (@emoji-mart/data 1.2.1,
sets/15/native.json, MIT licence — see core/cl-sync/data/EMOJI-LICENSE).

  python3 scripts/gen-emoji.py [path/to/@emoji-mart/data]

Writes core/cl-sync/data/emoji.json:
  {"c": [[category_id, [emoji ids…]], …],
   "e": {id: [name, "kw1 kw2 …", ["native", skin1…skin5]]},
   "a": {alias: id}}
"""
import json, os, sys
ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
src = sys.argv[1] if len(sys.argv) > 1 else "node_modules/@emoji-mart/data"
d = json.load(open(os.path.join(src, "sets/15/native.json")))
out = {
    "c": [[c["id"], c["emojis"]] for c in d["categories"]],
    "e": {k: [v["name"], " ".join(v.get("keywords", [])), [s["native"] for s in v["skins"]]] for k, v in d["emojis"].items()},
    "a": d.get("aliases", {}),
}
dst = os.path.join(ROOT, "core/cl-sync/data/emoji.json")
json.dump(out, open(dst, "w"), ensure_ascii=False, separators=(",", ":"))
print(dst, os.path.getsize(dst), "bytes,", len(out["e"]), "emojis")
