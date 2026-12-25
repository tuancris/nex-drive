"""Redraw the NexDrive icon and the installer image (Windows, for its fonts): python assets/make_icon.py"""
from pathlib import Path
from PIL import Image, ImageDraw, ImageFilter, ImageFont

N = 1024
a, b = (0x2F, 0x6B, 0xFF), (0x12, 0xAF, 0xC0)
g = Image.linear_gradient("L").resize((N, N))
g = Image.blend(g, g.rotate(90), 0.5)
im = Image.composite(Image.new("RGB", (N, N), b), Image.new("RGB", (N, N), a), g).convert("RGBA")
ink = Image.new("RGBA", (N, N))
d = ImageDraw.Draw(ink)
t, u, l, r, s = .27 * N, .73 * N, .31 * N, .69 * N, int(.115 * N)
d.line([(l, t), (r, u)], fill="white", width=s)
for x in (l, r):
    d.rounded_rectangle([x - s / 2, t - s * .3, x + s / 2, u + s * .3], s * .2, fill="white")
im.alpha_composite(ink)
m = Image.new("L", (N, N))
ImageDraw.Draw(m).rounded_rectangle([0, 0, N - 1, N - 1], int(N * .27), fill=255)
im.putalpha(m)
out = Path(__file__).parent
im.resize((256, 256), Image.LANCZOS).save(out / "nexdrive.png")
im.save(out / "nexdrive.ico", sizes=[(s, s) for s in (16, 20, 24, 32, 48, 64, 128, 256)])

# macOS: the same icon with the margin and soft shadow that the Dock and Finder expect.
body = im.resize((824, 824), Image.LANCZOS)
shade = Image.new("L", (N, N))
shade.paste(body.getchannel("A").point(lambda v: v * 3 // 10), (100, 112))
mac = Image.new("RGBA", (N, N))
mac.putalpha(shade.filter(ImageFilter.GaussianBlur(12)))
mac.alpha_composite(body, (100, 100))
mac.save(out / "nexdrive.icns")

# Side image for the installer's welcome page (164x314 at 100% scale, drawn at twice the size for sharp screens).
W, H = 328, 628
g = Image.linear_gradient("L").resize((W, H))
side = Image.composite(Image.new("RGB", (W, H), b), Image.new("RGB", (W, H), a), g)
mark = ink.crop(ink.getbbox())
mark = mark.resize((132, round(132 * mark.height / mark.width)), Image.LANCZOS)
side.paste(mark, ((W - mark.width) // 2, 200), mark)
font = ImageFont.truetype("segoeuib.ttf", 40)
ImageDraw.Draw(side).text((W / 2, 200 + mark.height + 50), "NexDrive", font=font, fill="white", anchor="mm")
side.save(out.parent / "installer" / "side.bmp")
