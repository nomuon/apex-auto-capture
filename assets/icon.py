"""アプリのアイコン (照準 + 再生) を描く。 python assets/icon.py
assets/icon.ico = exe 用、ui/assets/icon.png = ウィンドウ用。要 Pillow"""
import io, math, os, struct
from PIL import Image, ImageDraw

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
TOP, BOTTOM, INK = (0xFF, 0xD0, 0x7E), (0xF7, 0xBC, 0x52), (0x14, 0x1B, 0x1E)
SIZES = [16, 20, 24, 32, 40, 48, 64, 128, 256]
N = 1024


def draw(small):
    """small: 24px 以下でもつぶれない太い版"""
    pad = 0 if small else 32
    mask = Image.new('L', (N, N), 0)
    ImageDraw.Draw(mask).rounded_rectangle((pad, pad, N - 1 - pad, N - 1 - pad), 210, fill=255)
    im = Image.new('RGBA', (N, N))
    d = ImageDraw.Draw(im)
    for y in range(N):
        d.line((0, y, N, y), fill=tuple(round(a + (b - a) * y / N) for a, b in zip(TOP, BOTTOM)) + (255,))
    im.putalpha(mask)

    c = N / 2
    ring, w, out, tri, rad = (345, 100, 410, 150, 14) if small else (306, 66, 392, 138, 24)
    d.ellipse((c - ring, c - ring, c + ring, c + ring), outline=INK, width=w)
    t, inn = w / 2, ring - w / 2
    for a, b in ((c - out, c - inn), (c + inn, c + out)):
        d.rounded_rectangle((a, c - t, b, c + t), 0 if small else 18, fill=INK)
        d.rounded_rectangle((c - t, a, c + t, b), 0 if small else 18, fill=INK)
    p = [(c + 12 + tri * math.cos(a), c + tri * math.sin(a)) for a in (0, 2 * math.pi / 3, 4 * math.pi / 3)]
    d.polygon(p, fill=INK)
    d.line(p + p[:2], fill=INK, width=rad * 2)
    for x, y in p:
        d.ellipse((x - rad, y - rad, x + rad, y + rad), fill=INK)
    return im


def main():
    big, small = draw(False), draw(True)
    at = lambda s: (small if s <= 24 else big).resize((s, s), Image.LANCZOS)
    png = []
    for s in SIZES:
        b = io.BytesIO()
        at(s).save(b, 'PNG', optimize=True)
        png.append(b.getvalue())
    off = 6 + 16 * len(SIZES)
    head = struct.pack('<3H', 0, 1, len(SIZES))
    for s, b in zip(SIZES, png):
        head += struct.pack('<4B2H2I', s % 256, s % 256, 0, 0, 1, 32, len(b), off)
        off += len(b)
    with open(f'{ROOT}/assets/icon.ico', 'wb') as f:
        f.write(head + b''.join(png))
    # タイトルバー (16px) とタスクバーに縮小されるので太い版
    small.resize((256, 256), Image.LANCZOS).save(f'{ROOT}/ui/assets/icon.png', optimize=True)


main()
