const W: usize = 64;
const H: usize = 72;

const GLYPHS: &str = " A:01110100011000111111100011000110001 B:11110100011111010001100011000111110 C:01110100011000010000100001000101110 D:11110100011000110001100011000111110 E:11111100001111010000100001000011111 F:11111100001111010000100001000010000 G:01110100011000010111100011000101111 H:10001100011111110001100011000110001 I:01110001000010000100001000010001110 J:00111000100001000010000101001001100 K:10001100101010011000101001001010001 L:10000100001000010000100001000011111 M:10001110111010110101100011000110001 N:10001110011010110011100011000110001 O:01110100011000110001100011000101110 P:11110100011000111110100001000010000 Q:01110100011000110001101011001001101 R:11110100011000111110101001001010001 S:01111100001000001110000010000111110 T:11111001000010000100001000010000100 U:10001100011000110001100011000101110 V:10001100011000110001100010101000100 W:10001100011000110101101011010101010 X:10001100010101000100010101000110001 Y:10001100010101000100001000010000100 Z:11111000010001000100010001000011111 0:01110100011001110101110011000101110 1:01000110010100001000010000100011100 2:01110100010000100010001000100011111 3:01110100010000100110000011000101110 4:00010001100101010010111110001000010 5:01111110000100011110000011000101110 6:00110010001000011110100011000101110 7:11111000010001000100001000010000100 8:01110100011000101110100011000101110 9:01110100011000101111000010001001100";

fn glyph(c: char) -> Option<&'static str> {
    let at = GLYPHS.find(&format!(" {c}:"))?;
    GLYPHS.get(at + 3..at + 38)
}

fn color(ext: &str) -> [u8; 4] {
    let rgb = match ext {
        "php" | "phtml" | "tpl" | "twig" => [0x9d, 0x8c, 0xf2],
        "js" | "json" | "mjs" => [0xe5, 0xc0, 0x5a],
        "ts" | "tsx" => [0x3f, 0x8f, 0xd8],
        "css" => [0x5a, 0xa9, 0xf2],
        "scss" | "sass" | "less" => [0xd6, 0x6b, 0xa0],
        "html" | "htm" | "xml" | "svg" => [0xf0, 0x8a, 0x5d],
        "md" => [0x5a, 0x8f, 0xd6],
        "py" => [0x5f, 0x9c, 0xd8],
        "rs" => [0xde, 0x86, 0x5a],
        "sql" => [0xd6, 0x7c, 0xb6],
        "sh" | "bash" => [0x6c, 0xc7, 0x8a],
        "yml" | "yaml" => [0xe0, 0x6c, 0x75],
        "csv" | "xls" | "xlsx" => [0x4f, 0xb3, 0x7a],
        "env" => [0xd9, 0xa4, 0x41],
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "ico" | "bmp" => [0x6c, 0xc7, 0x8a],
        "zip" | "gz" | "tar" | "rar" | "7z" | "xz" | "bz2" | "tgz" => [0xc9, 0x8f, 0x6b],
        _ => [0x8a, 0x93, 0xa8],
    };
    [rgb[0], rgb[1], rgb[2], 0xff]
}

fn extension(name: &str) -> Option<String> {
    let (stem, ext) = name.rsplit_once('.')?;
    (!stem.is_empty() && !ext.is_empty()).then(|| ext.to_lowercase())
}

struct Canvas(Vec<u8>);

impl Canvas {
    fn put(&mut self, x: usize, y: usize, c: [u8; 4]) {
        if x < W && y < H {
            self.0[(y * W + x) * 4..(y * W + x) * 4 + 4].copy_from_slice(&c);
        }
    }

    fn fill(&mut self, x0: usize, y0: usize, w: usize, h: usize, c: [u8; 4]) {
        for y in y0..y0 + h {
            for x in x0..x0 + w {
                self.put(x, y, c);
            }
        }
    }

    fn page(&mut self, ox: usize, oy: usize, lines: bool) {
        let border = [0x7a, 0x84, 0x99, 0xff];
        let paper = [0xf4, 0xf6, 0xfa, 0xff];
        let fold = [0xd5, 0xda, 0xe4, 0xff];
        let ink = [0xb3, 0xba, 0xc8, 0xff];
        let (w, h, corner) = (48usize, 58usize, 14usize);
        for y in 0..h {
            for x in 0..w {
                let from_right = w - 1 - x;
                if from_right + y < corner - 1 {
                    continue;
                }
                let in_fold = from_right < corner && y < corner;
                let edge = x == 0 || y == h - 1 || from_right == 0 || y == 0;
                let color = if edge
                    || from_right + y == corner - 1
                    || (in_fold && (from_right == corner - 1 || y == corner - 1))
                {
                    border
                } else if in_fold {
                    fold
                } else {
                    paper
                };
                self.put(ox + x, oy + y, color);
            }
        }
        if lines {
            for (row, len) in [(19, 30), (25, 24), (31, 28)] {
                self.fill(ox + 8, oy + row, len, 2, ink);
            }
        }
    }

    fn folder(&mut self, ox: usize, oy: usize) {
        let back = [0x6f, 0x9b, 0xd8, 0xff];
        let front = [0x89, 0xb4, 0xfa, 0xff];
        self.fill(ox, oy + 6, 22, 8, back);
        self.fill(ox, oy + 12, 52, 38, back);
        self.fill(ox, oy + 18, 52, 32, front);
    }

    fn label(&mut self, text: &str, ox: usize, oy: usize, color: [u8; 4]) {
        let glyphs: Vec<&str> = text
            .chars()
            .filter_map(|c| glyph(c.to_ascii_uppercase()))
            .take(4)
            .collect();
        if glyphs.is_empty() {
            return;
        }
        let scale = 2;
        let width = glyphs.len() * 6 * scale - scale + 8;
        let height = 7 * scale + 6;
        self.fill(ox, oy, width, height, color);
        for (i, bits) in glyphs.iter().enumerate() {
            for (n, bit) in bits.chars().enumerate() {
                if bit == '1' {
                    let x = ox + 4 + i * 6 * scale + (n % 5) * scale;
                    let y = oy + 3 + (n / 5) * scale;
                    self.fill(x, y, scale, scale, [0xff, 0xff, 0xff, 0xff]);
                }
            }
        }
    }
}

pub(super) fn drag_icon(names: &[String], dirs: &[bool]) -> Vec<u8> {
    let mut canvas = Canvas(vec![0u8; W * H * 4]);
    let all_dirs = !dirs.is_empty() && dirs.iter().all(|d| *d);
    let exts: Vec<Option<String>> = names.iter().map(|n| extension(n)).collect();
    let shared = exts.first().cloned().flatten().filter(|first| {
        exts.iter().all(|e| e.as_deref() == Some(first)) && !dirs.iter().any(|d| *d)
    });
    if all_dirs {
        if names.len() > 1 {
            canvas.folder(8, 8);
        }
        canvas.folder(2, 14);
    } else {
        if names.len() > 1 {
            canvas.page(12, 10, false);
            canvas.page(6, 5, false);
        }
        canvas.page(0, 0, true);
        if let Some(ext) = &shared {
            canvas.label(ext, 0, 38, color(ext));
        }
    }
    if names.len() > 1 {
        let count = names.len().min(99).to_string();
        canvas.label(
            &count,
            W - 6 - count.len() * 12 - 6,
            H - 20,
            [0x89, 0xb4, 0xfa, 0xff],
        );
    }
    let mut out = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut out, W as u32, H as u32);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        if let Ok(mut writer) = encoder.write_header() {
            let _ = writer.write_image_data(&canvas.0);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drag_icon_is_a_png_with_the_file_type() {
        let cases = [
            (vec!["index.php".to_owned()], vec![false]),
            (
                vec!["a.css".to_owned(), "b.css".to_owned(), "c.css".to_owned()],
                vec![false; 3],
            ),
            (vec!["a.js".to_owned(), "b.php".to_owned()], vec![false; 2]),
            (vec!["upload".to_owned()], vec![true]),
            (vec!["README".to_owned()], vec![false]),
        ];
        for (n, (names, dirs)) in cases.iter().enumerate() {
            let bytes = drag_icon(names, dirs);
            assert_eq!(&bytes[1..4], b"PNG");
            let decoder = png::Decoder::new(std::io::Cursor::new(&bytes));
            let info = decoder.read_info().unwrap().info().clone();
            assert_eq!((info.width, info.height), (W as u32, H as u32));
            std::fs::write(format!("/tmp/drag_icon_{n}.png"), &bytes).ok();
        }
        assert_eq!(extension("index.PHP").as_deref(), Some("php"));
        assert_eq!(extension(".htaccess"), None);
        assert!(glyph('Z').is_some() && glyph('9').is_some());
    }
}
