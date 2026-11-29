#!/usr/bin/env python3
"""Regenerate android/app/src/main/assets/licenses.txt (and ios/Cipherline/licenses.txt):
one `name<TAB>version<TAB>licence` per line — the Rust crates cl-ffi links (from cargo metadata)
plus the Android libraries named in app/build.gradle.kts. Run from the repo root."""
import json, subprocess, sys

meta = json.loads(subprocess.run(["cargo", "metadata", "--format-version", "1", "--locked"], capture_output=True, text=True, check=True).stdout)
pkgs = {p["id"]: p for p in meta["packages"]}
nodes = {n["id"]: n for n in meta["resolve"]["nodes"]}
root = next(p["id"] for p in meta["packages"] if p["name"] == "cl-ffi")
seen, stack = set(), [root]
while stack:
    i = stack.pop()
    if i in seen:
        continue
    seen.add(i)
    for d in nodes[i]["deps"]:
        if any(k["kind"] in (None, "normal") for k in d["dep_kinds"]):
            stack.append(d["pkg"])
rows = []
for i in seen:
    p = pkgs[i]
    if p["name"].startswith("cl-") or p["name"] == "uniffi-bindgen":
        continue
    rows.append((p["name"], p["version"], p.get("license") or "see crate"))
android = [
    ("androidx.activity:activity-compose", "1.11.0", "Apache-2.0"), ("androidx.compose (ui, foundation, material3)", "BOM", "Apache-2.0"),
    ("androidx.lifecycle:lifecycle-runtime-compose", "2.9.1", "Apache-2.0"), ("androidx.media3 (exoplayer, ui)", "1.8.0", "Apache-2.0"),
("dev.chrisbanes.haze", "1.6.0", "Apache-2.0"),
    ("net.java.dev.jna:jna", "5.17.0", "Apache-2.0 OR LGPL-2.1"), ("io.livekit:livekit-android", "2.29.2", "Apache-2.0"),
    ("Firebase Cloud Messaging (firebase-bom)", "34.4.0", "Apache-2.0"),
    ("Nunito, Fredoka, JetBrains Mono (fonts)", "-", "SIL Open Font License 1.1"),
    ("Atkinson Hyperlegible, Lexend, OpenDyslexic (fonts)", "-", "SIL Open Font License 1.1"),
]
ios = [
    # Vendored + patched (ios/Vendor/LiveKit/CIPHERLINE-PATCHES.md); the WebRTC binary is the stock LiveKitWebRTC xcframework.
    ("LiveKit Swift SDK (patched fork)", "2.18.0+cl1", "Apache-2.0"), ("LiveKitWebRTC (webrtc-xcframework)", "150.7871.03", "BSD-3-Clause"),
    ("LiveKitUniFFI (livekit-uniffi-xcframework)", "0.1.9", "Apache-2.0"),
]
# jpeg-encoder (photo send prep) is "(MIT OR Apache-2.0) AND IJG": the IJG part asks for this acknowledgement in the documentation.
android.append(("Independent JPEG Group (via jpeg-encoder)", "-", "IJG: this software is based in part on the work of the Independent JPEG Group"))
rows += android
rows.sort(key=lambda r: r[0].lower())
out = "\n".join("\t".join(r) for r in rows) + "\n"
for path in sys.argv[1:] or ["android/app/src/main/assets/licenses.txt"]:
    # iOS lists the Swift packages too; Android's list is unchanged.
    extra = "".join("\t".join(r) + "\n" for r in ios) if path.startswith("ios/") else ""
    text = out
    if extra:
        allrows = sorted(rows + ios, key=lambda r: r[0].lower()); text = "\n".join("\t".join(r) for r in allrows) + "\n"
    open(path, "w").write(text)
print(len(rows), "entries")
