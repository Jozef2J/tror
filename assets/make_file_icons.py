from PIL import Image, ImageDraw, ImageFilter, ImageFont
import os

KINDS = {
    "txt": (0x8a, 0x93, 0xa8), "log": (0x8a, 0x93, 0xa8), "ini": (0x8a, 0x93, 0xa8),
    "cfg": (0x8a, 0x93, 0xa8), "conf": (0x8a, 0x93, 0xa8), "env": (0xd9, 0xa4, 0x41),
    "md": (0x5a, 0x8f, 0xd6),
    "html": (0xf0, 0x8a, 0x5d), "htm": (0xf0, 0x8a, 0x5d), "xml": (0xf0, 0x8a, 0x5d), "svg": (0xf0, 0x8a, 0x5d),
    "css": (0x5a, 0xa9, 0xf2), "scss": (0xd6, 0x6b, 0xa0),
    "js": (0xe5, 0xc0, 0x5a), "ts": (0x3f, 0x8f, 0xd8), "json": (0xe5, 0xc0, 0x5a),
    "php": (0x9d, 0x8c, 0xf2), "phtml": (0x9d, 0x8c, 0xf2), "tpl": (0x9d, 0x8c, 0xf2), "twig": (0x9d, 0x8c, 0xf2),
    "sh": (0x6c, 0xc7, 0x8a), "py": (0x5f, 0x9c, 0xd8), "sql": (0xd6, 0x7c, 0xb6),
    "yml": (0xe0, 0x6c, 0x75), "yaml": (0xe0, 0x6c, 0x75), "csv": (0x4f, 0xb3, 0x7a),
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
    if size <= 32:
        band = [left - line, bottom - s * 0.36, right + line, bottom - s * 0.1]
        d.rounded_rectangle(band, s * 0.04, fill=color)
        return img.resize((size, size), Image.LANCZOS)
    for i, w in enumerate([0.46, 0.36, 0.42]):
        y = top + s * (0.2 + i * 0.09)
        d.rounded_rectangle([left + s * 0.1, y, left + s * (0.1 + w), y + s * 0.035], s * 0.017, fill=(0xc9, 0xcd, 0xda))
    text = label.upper()
    font_size = s * (0.2 if len(text) <= 3 else 0.165 if len(text) == 4 else 0.135)
    font = ImageFont.truetype(FONT, int(font_size))
    box = d.textbbox((0, 0), text, font=font)
    tw, th = box[2] - box[0], box[3] - box[1]
    pad_x, pad_y = s * 0.05, s * 0.045
    bw = max(tw + pad_x * 2, s * 0.5)
    bx = left - s * 0.06
    by = bottom - s * 0.38
    d.rounded_rectangle([bx, by, bx + bw, by + th + pad_y * 2], s * 0.045, fill=color)
    d.text((bx + (bw - tw) / 2 - box[0], by + pad_y - box[1]), text, font=font, fill=(255, 255, 255))
    return img.resize((size, size), Image.LANCZOS)


out = os.path.join(os.path.dirname(__file__), "filetypes")
os.makedirs(out, exist_ok=True)
for ext, color in KINDS.items():
    sizes = [16, 20, 24, 32, 40, 48, 64, 128, 256]
    images = [page(n, color, ext) for n in sizes]
    images[-1].save(os.path.join(out, f"{ext}.ico"), sizes=[(n, n) for n in sizes], append_images=images[:-1])
