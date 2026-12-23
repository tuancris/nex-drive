"""Redraw the Android icons from the SVG files: python assets/make_android.py

Plain icons become vector drawables. Colored ones use gradients that Android cannot draw, so Edge renders them."""
import re
import subprocess
import tempfile
import time
from pathlib import Path
from PIL import Image, ImageDraw

here = Path(__file__).parent
res = here.parent / "android/app/src/main/res"
EDGE = r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe"
TOKEN = re.compile(r"[a-zA-Z]|[-+]?(?:\d+\.?\d*|\.\d+)(?:e[-+]?\d+)?")
FLAG = re.compile(r"[\s,]*([01])")
ARGS = dict(m=2, l=2, h=1, v=1, c=6, s=4, q=4, t=2, a=7, z=0)


def absolute(d):
    """Android misreads arc flags without spaces and relative moves after a closed shape, so write every command in full."""
    out, i, cmd, x, y, x0, y0 = [], 0, "", 0.0, 0.0, 0.0, 0.0
    skip = lambda i: re.compile(r"[\s,]*").match(d, i).end()
    while (i := skip(i)) < len(d):
        if d[i].isalpha():
            cmd, i = d[i], i + 1
        up, rel, v = cmd.upper(), cmd.islower(), []
        for k in range(ARGS[cmd.lower()]):
            m = (FLAG if up == "A" and k in (3, 4) else TOKEN).match(d, skip(i))
            v.append(float(m[0].strip(" ,\n\t")))
            i = m.end()
        if up == "Z":
            x, y = x0, y0
        elif up == "H":
            x = v[0] = v[0] + x * rel
        elif up == "V":
            y = v[0] = v[0] + y * rel
        else:
            for k in range(5 if up == "A" else 0, len(v), 2):
                v[k] += x * rel
                v[k + 1] += y * rel
            x, y = v[-2:]
        if up == "M":
            x0, y0 = x, y
        out.append(" ".join([up] + [f"{n:.3f}".rstrip("0").rstrip(".") for n in v]))
        # More pairs after a move are lines.
        cmd = {"m": "l", "M": "L"}.get(cmd, cmd)
    return " ".join(out)


for f in sorted((here / "icons").glob("*.svg")):
    if re.match("[cf]_", f.name):
        continue
    d = " ".join(map(absolute, re.findall(r'\bd="([^"]+)"', f.read_text())))
    odd = ' android:fillType="evenOdd"' if "evenodd" in f.read_text() else ""
    (res / "drawable" / f"i_{f.stem.removeprefix('a_')}.xml").write_text(
        '<vector xmlns:android="http://schemas.android.com/apk/res/android" android:width="24dp" android:height="24dp" '
        f'android:viewportWidth="24" android:viewportHeight="24">\n    <path android:fillColor="#000"{odd} android:pathData="{d}" />\n</vector>\n',
        newline="\n",
    )

# Colored icons, all on one transparent sheet.
S = 168
names = [f for f in sorted((here / "icons").glob("*.svg")) if re.match("[cf]_", f.name)]
with tempfile.TemporaryDirectory(ignore_cleanup_errors=True) as t:
    html = Path(t) / "a.html"
    html.write_text(
        "<body style='margin:0;background:transparent'>"
        + "".join(f"<img src='{f.as_uri()}' style='position:absolute;left:{i * S}px;top:0;width:{S}px;height:{S}px'>" for i, f in enumerate(names))
    )
    png = Path(t) / "a.png"
    subprocess.run(
        [EDGE, "--headless=new", "--disable-gpu", f"--user-data-dir={t}/p", "--default-background-color=00000000", "--hide-scrollbars",
         f"--window-size={S * len(names)},{S + 200}", f"--screenshot={png}", html.as_uri()],
        check=True, capture_output=True,
    )
    # Edge may hand the work to another process and return early.
    for _ in range(100):
        if png.exists() and png.stat().st_size:
            break
        time.sleep(0.2)
    time.sleep(0.5)
    sheet = Image.open(png).convert("RGBA")
    for i, f in enumerate(names):
        sheet.crop((i * S, 0, i * S + S, S)).save(res / "drawable-nodpi" / f"{f.stem}.webp", quality=92, method=6)

# Launcher icon: gradient background, white N in front. The outer third may be cut off by the launcher.
N = 432
a, b = (0x2F, 0x6B, 0xFF), (0x12, 0xAF, 0xC0)
g = Image.linear_gradient("L").resize((N, N))
g = Image.blend(g, g.rotate(90), 0.5)
Image.composite(Image.new("RGB", (N, N), b), Image.new("RGB", (N, N), a), g).save(res / "drawable-nodpi" / "ic_back.webp", quality=95)
K = 4
ink = Image.new("RGBA", (N * K, N * K))
d = ImageDraw.Draw(ink)
z = N * K * 0.62  # size of the desktop icon's square inside this one
o = (N * K - z) / 2
t, u, l, r, s = (o + z * v for v in (0.27, 0.73, 0.31, 0.69, 0))
w = z * 0.115
d.line([(l, t), (r, u)], fill="white", width=int(w))
for x in (l, r):
    d.rounded_rectangle([x - w / 2, t - w * 0.3, x + w / 2, u + w * 0.3], w * 0.2, fill="white")
ink.resize((N, N), Image.LANCZOS).save(res / "drawable-nodpi" / "ic_front.webp", quality=95)
Image.open(here / "nexdrive.png").save(res / "drawable-nodpi" / "logo.webp", quality=95)
