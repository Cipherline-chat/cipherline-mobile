#!/usr/bin/env python3
"""App icons from the desktop mark (apps/desktop/build-assets/icon.svg): the jellyfish — dome,
four bars, wave-notch eyes — lume #25E0C8 on abyss #0B0F1E.

  python3 scripts/gen-icons.py

Writes:
  Android  res/drawable/ic_launcher_foreground.xml  adaptive foreground (vector, colour)
           res/drawable-xxxhdpi/ic_launcher_mono.png themed-icon layer (alpha, eyes cut out)
           res/drawable-*/ic_notification.png        status-bar icon (alpha, eyes cut out)
           res/mipmap-anydpi-v26/ic_launcher(_round).xml
  iOS      Cipherline/Assets.xcassets/AppIcon.appiconset (1024, opaque; default/dark/tinted)

Safe areas: an adaptive icon is 108 dp and launchers keep only a 66 dp circle (Pixel), so the
mark is scaled until its farthest point sits inside a 50 dp circle. iOS masks a squircle from
the full square: the mark is ~60 % of the width there, like other messaging apps.
"""
import math
import os

from PIL import Image, ImageDraw

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
RES = os.path.join(ROOT, "android/app/src/main/res")
IOS = os.path.join(ROOT, "ios/Cipherline/Assets.xcassets")
LUME = (0x25, 0xE0, 0xC8, 255)
ABYSS = (0x0B, 0x0F, 0x1E, 255)

# Mark geometry in desktop's 110-unit space.
BARS = [22.5, 39.8, 57.1, 74.4]
BAR_W, BAR_Y, BAR_H, BAR_R = 13, 44, 34, 6.5
DOME = (21, 14, 89, 82)  # circle bbox, upper half drawn
BAND = (21, 48, 89, 53)
EYES = [33.5, 61.5]  # zigzag start x; points (x,40) (x+3.75,35) (x+7.5,40) (x+11.25,35) (x+15,40)
EYE_W = 3.5
# Bounding box and the centre used for placement.
BX0, BY0, BX1, BY1 = 21, 14, 89, 78
CX, CY = (BX0 + BX1) / 2, (BY0 + BY1) / 2


def farthest_from_centre():
    pts = [(BX0, 48), (BX1, 48)]
    for x in BARS:
        for px in (x, x + BAR_W):
            pts.append((px, BY1 - BAR_R * (1 - math.cos(math.pi / 4))))  # rounded corner, ~
    pts.append((CX, BY0))
    return max(math.hypot(px - CX, py - CY) for px, py in pts)


def draw_mark(img, scale, ox, oy, fill, eyes):
    """Draw at `scale` px per unit with the mark's centre at (ox, oy). eyes: colour or None
    (None = cut the eyes out of the alpha)."""
    d = ImageDraw.Draw(img)
    t = lambda x, y: (ox + (x - CX) * scale, oy + (y - CY) * scale)
    for x in BARS:
        (x0, y0), (x1, y1) = t(x, BAR_Y), t(x + BAR_W, BAR_Y + BAR_H)
        d.rounded_rectangle([x0, y0, x1, y1], radius=BAR_R * scale, fill=fill)
    (x0, y0), (x1, y1) = t(DOME[0], DOME[1]), t(DOME[2], DOME[3])
    d.pieslice([x0, y0, x1, y1], 180, 360, fill=fill)
    (x0, y0), (x1, y1) = t(BAND[0], BAND[1]), t(BAND[2], BAND[3])
    d.rectangle([x0, y0, x1, y1], fill=fill)
    eye_fill = eyes if eyes is not None else (0, 0, 0, 0)
    w = EYE_W * scale
    for ex in EYES:
        pts = [t(ex + i * 3.75, 40 if i % 2 == 0 else 35) for i in range(5)]
        d.line(pts, fill=eye_fill, width=max(1, round(w)), joint="curve")
        for p in pts:  # round caps and joins
            d.ellipse([p[0] - w / 2, p[1] - w / 2, p[0] + w / 2, p[1] + w / 2], fill=eye_fill)


def render(size, mark_width_frac, bg, fill, eyes, ss=4):
    big = size * ss
    img = Image.new("RGBA", (big, big), bg if bg else (0, 0, 0, 0))
    scale = big * mark_width_frac / (BX1 - BX0)
    draw_mark(img, scale, big / 2, big / 2, fill, eyes)
    return img.resize((size, size), Image.LANCZOS)


def write(path, data):
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path, "w") as f:
        f.write(data)


def android():
    # Fit inside a 62 dp circle of the 108 dp canvas (Pixel keeps 66 dp).
    # Pixel shows a 72 dp circle (66 dp guaranteed). The farthest point sits on a 25 dp radius:
    # nothing is ever cut off, and the mark has the breathing room other apps have.
    scale = 25 / farthest_from_centre()  # dp per unit
    ox = oy = 54
    def t(x, y):
        return ox + (x - CX) * scale, oy + (y - CY) * scale
    paths = []
    for x in BARS:
        (x0, y0), (x1, y1) = t(x, BAR_Y), t(x + BAR_W, BAR_Y + BAR_H)
        r = BAR_R * scale
        paths.append(f"M{x0 + r:.3f},{y0:.3f} h{x1 - x0 - 2 * r:.3f} a{r:.3f},{r:.3f} 0 0 1 {r:.3f},{r:.3f} v{y1 - y0 - 2 * r:.3f} a{r:.3f},{r:.3f} 0 0 1 {-r:.3f},{r:.3f} h{-(x1 - x0 - 2 * r):.3f} a{r:.3f},{r:.3f} 0 0 1 {-r:.3f},{-r:.3f} v{-(y1 - y0 - 2 * r):.3f} a{r:.3f},{r:.3f} 0 0 1 {r:.3f},{-r:.3f} z")
    (dx0, dy0), (dx1, _) = t(DOME[0], 48), t(DOME[2], 48)
    rr = 34 * scale
    paths.append(f"M{dx0:.3f},{dy0:.3f} A{rr:.3f},{rr:.3f} 0 0 1 {dx1:.3f},{dy0:.3f} L{dx1:.3f},{t(0, 53)[1]:.3f} L{dx0:.3f},{t(0, 53)[1]:.3f} Z")
    eyes = []
    for ex in EYES:
        pts = [t(ex + i * 3.75, 40 if i % 2 == 0 else 35) for i in range(5)]
        eyes.append("M" + " L".join(f"{x:.3f},{y:.3f}" for x, y in pts))
    body = "\n".join(f'    <path android:fillColor="#FF25E0C8" android:pathData="{p}" />' for p in paths)
    eye = "\n".join(
        f'    <path android:strokeColor="#FF0B0F1E" android:strokeWidth="{EYE_W * scale:.3f}" android:strokeLineCap="round" android:strokeLineJoin="round" android:fillColor="#00000000" android:pathData="{p}" />'
        for p in eyes)
    write(f"{RES}/drawable/ic_launcher_foreground.xml", f'''<?xml version="1.0" encoding="utf-8"?>
<!-- Generated by scripts/gen-icons.py — the desktop mark, inside the adaptive-icon safe circle. -->
<vector xmlns:android="http://schemas.android.com/apk/res/android"
    android:width="108dp" android:height="108dp" android:viewportWidth="108" android:viewportHeight="108">
{body}
{eye}
</vector>
''')
    write(f"{RES}/values/ic_launcher_background.xml", '''<?xml version="1.0" encoding="utf-8"?>
<resources>
    <color name="ic_launcher_background">#FF0B0F1E</color>
</resources>
''')
    adaptive = '''<?xml version="1.0" encoding="utf-8"?>
<adaptive-icon xmlns:android="http://schemas.android.com/apk/res/android">
    <background android:drawable="@color/ic_launcher_background" />
    <foreground android:drawable="@drawable/ic_launcher_foreground" />
    <monochrome android:drawable="@drawable/ic_launcher_mono" />
</adaptive-icon>
'''
    write(f"{RES}/mipmap-anydpi-v26/ic_launcher.xml", adaptive)
    write(f"{RES}/mipmap-anydpi-v26/ic_launcher_round.xml", adaptive)
    # Themed icon (Android 13): alpha only, so the eyes are holes. 108 dp at xxxhdpi = 432 px.
    frac = (BX1 - BX0) * scale / 108
    os.makedirs(f"{RES}/drawable-xxxhdpi", exist_ok=True)
    render(432, frac, None, (255, 255, 255, 255), None).save(f"{RES}/drawable-xxxhdpi/ic_launcher_mono.png")
    # Status bar: 24 dp, alpha only; the mark fills ~20 of 24 dp so it reads as a shape, not a dot.
    for folder, px in {"mdpi": 24, "hdpi": 36, "xhdpi": 48, "xxhdpi": 72, "xxxhdpi": 96}.items():
        os.makedirs(f"{RES}/drawable-{folder}", exist_ok=True)
        render(px, 20 / 24, None, (255, 255, 255, 255), None, ss=8).save(f"{RES}/drawable-{folder}/ic_notification.png")
    old = f"{RES}/drawable/ic_notification.xml"
    if os.path.exists(old):
        os.remove(old)


def ios():
    d = f"{IOS}/AppIcon.appiconset"
    os.makedirs(d, exist_ok=True)
    # App Store / home screen: opaque, abyss plate, mark ~60 % wide.
    img = render(1024, 0.60, ABYSS, LUME, ABYSS)
    img.convert("RGB").save(f"{d}/icon-1024.png")
    # Dark appearance: same art (the app is dark already) on a transparent plate per Apple's spec.
    render(1024, 0.60, None, LUME, ABYSS).save(f"{d}/icon-1024-dark.png")
    # Tinted: greyscale, the system colours it.
    render(1024, 0.60, (0, 0, 0, 255), (255, 255, 255, 255), (0, 0, 0, 255)).convert("L").save(f"{d}/icon-1024-tinted.png")
    write(f"{d}/Contents.json", '''{
  "images" : [
    { "filename" : "icon-1024.png", "idiom" : "universal", "platform" : "ios", "size" : "1024x1024" },
    { "appearances" : [ { "appearance" : "luminosity", "value" : "dark" } ], "filename" : "icon-1024-dark.png", "idiom" : "universal", "platform" : "ios", "size" : "1024x1024" },
    { "appearances" : [ { "appearance" : "luminosity", "value" : "tinted" } ], "filename" : "icon-1024-tinted.png", "idiom" : "universal", "platform" : "ios", "size" : "1024x1024" }
  ],
  "info" : { "author" : "xcode", "version" : 1 }
}
''')
    write(f"{IOS}/Contents.json", '{\n  "info" : { "author" : "xcode", "version" : 1 }\n}\n')


if __name__ == "__main__":
    android()
    ios()
    print("icons written")
