from PIL import Image, ImageDraw, ImageFilter, ImageFont
import os

KINDS = {
    "txt": ("#536786", "T"), "log": ("#72523d", "L"), "md": ("#1961ad", "M"),
    "ini": ("#536d57", "I"), "cfg": ("#50637d", "C"), "conf": ("#83522c", "CF"),
    "env": ("#986115", "E"), "html": ("#c34517", "H"), "htm": ("#aa3b33", "HT"),
    "xml": ("#bd451a", "X"), "svg": ("#a66505", "S"), "css": ("#1969b2", "CS"),
    "scss": ("#a63171", "SC"), "js": ("#906600", "JS"), "ts": ("#1666af", "TS"),
    "json": ("#846100", "{}"), "php": ("#5c51b1", "P"), "phtml": ("#7b47a2", "PH"),
    "tpl": ("#854ca8", "TP"), "twig": ("#418047", "TW"), "sh": ("#117653", ">_"),
    "py": ("#2b6497", "PY"), "sql": ("#ac357a", "Q"), "yml": ("#b73748", "Y"),
    "yaml": ("#9f3b30", "YA"), "csv": ("#188059", "V"),
}

FONT = os.path.join(os.path.dirname(__file__), "fonts", "Inter-Medium.ttf")
PAGE = (0xf5, 0xf6, 0xfa)
EDGE = (0x9a, 0xa0, 0xb4)
FOLD = (0xd9, 0xdc, 0xe6)


def page(size, color, label):
    k = 4
    s = size * k
    img = Image.new("RGBA", (s, s), (0, 0, 0, 0))
    d = ImageDraw.Draw(img)
    left, right = s * 0.17, s * 0.83
    top, bottom = s * 0.05, s * 0.95
    fold = s * (0.24 if size <= 32 else 0.2)
    radius = s * 0.05
    line = max(k, round(s * 0.012))
    body = [(left, top), (right - fold, top), (right, top + fold), (right, bottom), (left, bottom)]
    mask = Image.new("L", (s, s), 0)
    md = ImageDraw.Draw(mask)
    md.rounded_rectangle([left, top, right, bottom], radius, fill=255)
    md.polygon([(right - fold, top - 1), (right + 1, top - 1), (right + 1, top + fold)], fill=0)
    fill = Image.new("RGBA", (s, s), PAGE + (255,))
    img.paste(fill, (0, 0), mask)
    edge = mask.filter(ImageFilter.MaxFilter(line * 2 + 1))
    ring = Image.new("RGBA", (s, s), EDGE + (255,))
    outline = Image.new("RGBA", (s, s), (0, 0, 0, 0))
    outline.paste(ring, (0, 0), edge)
    outline.alpha_composite(img)
    img = outline
    d = ImageDraw.Draw(img)
    d.polygon([(right - fold, top), (right - fold, top + fold), (right, top + fold)], fill=FOLD, outline=EDGE, width=line)
    small = size <= 32
    if not small:
        for i, w in enumerate([0.32, 0.42, 0.36]):
            x, y = left + s * 0.09, top + s * (0.18 + i * 0.085)
            d.rounded_rectangle([x, y, x + s * w, y + s * 0.038], s * 0.018, fill=EDGE)
    text = KINDS[label][1] if small else label.upper()
    w, h = s * 0.88, s * (0.56 if small else 0.38)
    x, y = (s - w) / 2, bottom - h - s * 0.03
    d.rounded_rectangle([x, y, x + w, y + h], s * 0.065, fill=color)
    font = ImageFont.truetype(FONT, s)
    l, t, r, b = font.getbbox(text)
    scale = min((w - s * 0.1) / (r - l), h * 0.7 / (b - t))
    font = ImageFont.truetype(FONT, round(s * scale))
    l, t, r, b = font.getbbox(text)
    d.text((x + (w - r - l) / 2, y + (h - b - t) / 2), text, font=font, fill="white",
           stroke_width=round(s * (0.01 if small else 0.005)))
    return img.resize((size, size), Image.LANCZOS)


out = os.path.join(os.path.dirname(__file__), "filetypes")
os.makedirs(out, exist_ok=True)
for ext, (color, _) in KINDS.items():
    sizes = [16, 20, 24, 32, 40, 48, 64, 128, 256]
    images = [page(n, color, ext) for n in sizes]
    images[-1].save(os.path.join(out, f"{ext}.ico"), sizes=[(n, n) for n in sizes], append_images=images[:-1])
