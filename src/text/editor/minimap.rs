use super::*;
use egui::{Color32, Mesh, Shape};

const WIDTH: f32 = 96.0;
const MIN_EDITOR: f32 = 320.0;
const LINE_HEIGHT: f32 = 3.0;
const MAX_SLOTS: usize = 360;
const MAX_COLS: usize = 80;

pub(super) fn width(available: f32, enabled: bool) -> f32 {
    if enabled && available >= MIN_EDITOR + WIDTH + BAR {
        WIDTH
    } else {
        0.0
    }
}

#[derive(Clone, PartialEq)]
struct Key {
    rect: Rect,
    version: u64,
    syntax: String,
    generation: u64,
    doc: u64,
    window: Option<usize>,
    tab: usize,
    folds: Vec<(usize, usize)>,
}

pub(super) struct Track {
    rect: Rect,
    step: f32,
    slots: usize,
    rows: usize,
}

impl Track {
    pub(super) fn new(area: Rect, rows: usize) -> Option<Self> {
        if area.width() < 1.0 || area.height() < 1.0 || rows == 0 {
            return None;
        }
        let height = (rows as f32 * LINE_HEIGHT).max(24.0).min(area.height());
        let slots = (height.ceil() as usize).clamp(1, MAX_SLOTS).min(rows);
        Some(Self {
            rect: Rect::from_min_size(area.min, egui::vec2(area.width(), height)),
            step: height / slots as f32,
            slots,
            rows,
        })
    }

    fn visual(&self, slot: usize) -> usize {
        (slot as u64 * (self.rows - 1) as u64 / self.slots.saturating_sub(1).max(1) as u64) as usize
    }

    pub(super) fn thumb(&self, ui: &Ui, doc: &Document, m: &Metrics, visible: &[(usize, f64)], height: f64, max_y: f64) -> Rect {
        let row = m.row_h as f64;
        let top = doc.scroll_y / row;
        let count = if m.wrap {
            visible.last().map_or(1.0, |&(line, y)| {
                let h = layout_line(ui, doc, line, m).rows() as f64 * row;
                doc.to_visual(line) as f64 + ((height - y) / h).clamp(0.0, 1.0) - top
            })
        } else {
            height / row
        };
        let unit = self.rect.height() as f64 / self.rows as f64;
        let y = self.rect.top() + (top * unit) as f32;
        let h = ((count * unit) as f32).min(self.rect.bottom() - y).max(7.0).min(self.rect.height());
        let y = if h <= 7.0 && max_y > 0.0 {
            self.rect.top() + (self.rect.height() - h) * (doc.scroll_y / max_y) as f32
        } else {
            y
        };
        Rect::from_min_size(
            egui::pos2(self.rect.left(), y.min(self.rect.bottom() - h)),
            egui::vec2(self.rect.width(), h),
        )
    }

    pub(super) fn navigate(&self, ui: &Ui, doc: &mut Document, thumb: Rect, row: f64, max_y: f64) {
        let id = editor_id(doc.id).with("minimap");
        let handle = ui.interact(self.rect, id, Sense::click_and_drag())
            .on_hover_cursor(CursorIcon::PointingHand);
        if max_y <= 0.0 || !(handle.is_pointer_button_down_on() && ui.input(|i| i.pointer.primary_down())
            || handle.clicked() || handle.drag_stopped_by(egui::PointerButton::Primary)) {
            return;
        }
        let Some(p) = handle.interact_pointer_pos() else { return };
        let scale = if thumb.height() <= 7.0 && self.rect.height() > thumb.height() {
            max_y / (self.rect.height() - thumb.height()) as f64
        } else {
            self.rows as f64 * row / self.rect.height() as f64
        };
        let key = id.with("grab");
        if ui.input(|i| i.pointer.primary_pressed()) {
            let start = if thumb.contains(p) {
                doc.scroll_y
            } else {
                ((p.y - self.rect.top() - thumb.height() * 0.5) as f64 * scale).clamp(0.0, max_y)
            };
            ui.data_mut(|d| d.insert_temp(key, (p.y, start)));
        }
        if let Some((origin, start)) = ui.data(|d| d.get_temp::<(f32, f64)>(key)) {
            let y = start + (p.y - origin) as f64 * scale;
            doc.stop_reveal();
            doc.scroll_to(doc.scroll_x, y, f64::INFINITY, max_y);
        }
    }

    fn mesh(&self, doc: &Document, tab: usize) -> Mesh {
        let mut mesh = Mesh::default();
        for slot in 0..self.slots {
            let line = doc.line_of_visual(self.visual(slot));
            let mut spans = doc.spans(line).iter();
            let mut span = spans.next();
            let mut end = span.map_or(0, |s| s.len as usize);
            let mut bytes = 0;
            let mut col = 0;
            let mut run: Option<(usize, Color32)> = None;
            let y = self.rect.top() + slot as f32 * self.step;
            let x = self.rect.left();
            let cell = self.rect.width() / MAX_COLS as f32;
            let mut flush = |from: usize, to: usize, color: Color32| {
                let start = egui::pos2(x + from as f32 * cell, y);
                let size = egui::vec2((to - from) as f32 * cell, (self.step * 0.47).clamp(0.7, 1.5));
                mesh.add_colored_rect(Rect::from_min_size(start, size), color.gamma_multiply(0.65));
            };
            for ch in doc.line(line).chars() {
                if col >= MAX_COLS || ch == '\n' || ch == '\r' {
                    break;
                }
                while span.is_some() && bytes >= end {
                    span = spans.next();
                    end += span.map_or(0, |s| s.len as usize);
                }
                let color = span.map_or(doc.text_color(), |s| s.color);
                if let Some((from, previous)) = run
                    && (ch.is_whitespace() || color != previous)
                {
                    flush(from, col, previous);
                    run = None;
                }
                if !ch.is_whitespace() && run.is_none() {
                    run = Some((col, color));
                }
                col += if ch == '\t' { tab - col % tab } else { 1 };
                bytes += ch.len_utf8();
            }
            if let Some((from, color)) = run {
                flush(from, col, color);
            }
        }
        mesh
    }

    pub(super) fn paint(&self, ui: &Ui, doc: &Document, pal: &Palette, thumb: Rect, generation: u64, pending: bool) {
        let key = Key {
            doc: doc.id,
            window: (doc.len_bytes() > crate::text::highlight::FULL_LIMIT).then_some(doc.scroll_y as usize),
            rect: self.rect,
            version: doc.version,
            syntax: doc.syntax.clone(),
            generation,
            tab: crate::theme::TAB.load(std::sync::atomic::Ordering::Relaxed).max(1) as usize,
            folds: doc.hidden.clone(),
        };
        let cache = ui.scope_id().with("minimap_mesh");
        let cached = ui.data(|d| d.get_temp::<(Key, Arc<Mesh>)>(cache));
        let mesh = match cached {
            Some((old, mesh)) if old == key && !pending => mesh,
            _ => {
                let mesh = Arc::new(self.mesh(doc, key.tab));
                if !pending {
                    ui.data_mut(|d| d.insert_temp(cache, (key, mesh.clone())));
                }
                mesh
            }
        };
        let painter = ui.painter_at(self.rect);
        painter.rect_filled(thumb, 3.0, pal.subtext.gamma_multiply(0.13));
        painter.add(Shape::Mesh(mesh));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn minimap_samples_both_ends_and_caps_work() {
        let area = Rect::from_min_size(Pos2::ZERO, egui::vec2(WIDTH, 600.0));
        let map = Track::new(area, 1_000_000).unwrap();
        assert_eq!(map.slots, MAX_SLOTS);
        assert_eq!(map.visual(0), 0);
        assert_eq!(map.visual(map.slots - 1), 999_999);
        assert!(Track::new(Rect::NOTHING, 1).is_none());
    }

    #[test]
    fn narrow_editor_keeps_its_space() {
        assert_eq!(width(300.0, true), 0.0);
        assert_eq!(width(800.0, false), 0.0);
        assert_eq!(width(800.0, true), WIDTH);
    }
}
