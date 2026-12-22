use super::*;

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

fn target_offset(fraction: f64, total: usize, visible: usize, row: f64, max_y: f64) -> f64 {
    ((fraction.clamp(0.0, 1.0) * total as f64 - visible as f64 / 2.0) * row)
        .clamp(0.0, max_y)
}

#[allow(clippy::too_many_arguments)]
pub(super) fn show(
    ui: &Ui, doc: &mut Document, id: Id, rect: Rect,
    metrics: &Metrics, view_h: f64, max_y: f64, pal: &Palette,
) {
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 0.0, pal.mantle);
    let total = doc.shown_count().max(1);
    let inner = rect.shrink(5.0);
    if inner.width() <= 0.0 || inner.height() <= 0.0 {
        return;
    }
    let height = (total as f32 * LINE_HEIGHT).min(inner.height());
    let map = Rect::from_min_size(inner.min, egui::vec2(inner.width(), height));
    let row = metrics.row_h as f64;
    let visible_count = |doc: &Document| {
        let visible = visible_lines(ui, doc, metrics, view_h as f32);
        let first = visible.first().map_or(0, |v| doc.to_visual(v.0));
        let last = visible.last().map_or(first, |v| doc.to_visual(v.0));
        last.saturating_sub(first).saturating_add(1)
    };

    let response = ui.interact(map, id, Sense::click_and_drag());
    if max_y > 0.0
        && (response.clicked() || response.dragged())
        && let Some(p) = response.interact_pointer_pos()
    {
        let frac = ((p.y - map.top()) / height) as f64;
        let y = target_offset(frac, total, visible_count(doc), row, max_y);
        doc.stop_reveal();
        doc.scroll_to(doc.scroll_x, y, f64::INFINITY, max_y);
        ui.ctx().request_repaint();
    }

    // Sample a bounded number of rows and columns: never copy or lay out a large file.
    let slots = (height.ceil() as usize).clamp(1, MAX_SLOTS).min(total);
    let step = height / slots as f32;
    let cell = map.width() / MAX_COLS as f32;
    for slot in 0..slots {
        let visual = slot * total / slots;
        let line = doc.line_of_visual(visual);
        if line >= doc.line_count() {
            continue;
        }
        let y = map.top() + (slot as f32 + 0.5) * step;
        let spans = doc.spans(line);
        let mut spans = spans.iter();
        let mut current = spans.next();
        let mut span_end = current.map_or(0, |s| s.len as usize);
        let mut byte = 0;
        let mut col = 0;
        let mut run: Option<(usize, egui::Color32)> = None;
        let flush = |run: &mut Option<(usize, egui::Color32)>, end: usize| {
            if let Some((start, color)) = run.take() && start < end {
                painter.line_segment(
                    [
                        egui::pos2(map.left() + start as f32 * cell, y),
                        egui::pos2(map.left() + end as f32 * cell, y),
                    ],
                    Stroke::new((step * 0.55).clamp(0.5, 1.5), color.gamma_multiply(0.65)),
                );
            }
        };
        for ch in doc.line(line).chars().take(MAX_COLS) {
            if col >= MAX_COLS || ch == '\n' || ch == '\r' {
                break;
            }
            while byte >= span_end && current.is_some() {
                current = spans.next();
                span_end += current.map_or(0, |s| s.len as usize);
            }
            let color = current.map_or(pal.subtext, |s| s.color);
            byte += ch.len_utf8();
            if ch.is_whitespace() {
                flush(&mut run, col);
                col += if ch == '\t' { 4 - col % 4 } else { 1 };
            } else {
                if run.is_some_and(|(_, prev)| prev != color) {
                    flush(&mut run, col);
                }
                if run.is_none() {
                    run = Some((col, color));
                }
                col += 1;
            }
        }
        flush(&mut run, col.min(MAX_COLS));
    }

    // Scroll position is independent from the cursor and selection.
    let fraction = (doc.scroll_y / row / total as f64).clamp(0.0, 1.0) as f32;
    let thumb_h = (height * visible_count(doc) as f32 / total as f32).clamp(1.0_f32.min(height), height);
    let top = (map.top() + height * fraction).min(map.bottom() - thumb_h);
    let thumb = Rect::from_min_size(egui::pos2(map.left(), top), egui::vec2(map.width(), thumb_h));
    painter.rect_filled(thumb, 2.0, pal.accent.gamma_multiply(0.13));
    painter.rect_stroke(thumb, 2.0, Stroke::new(1.0, pal.border), egui::StrokeKind::Inside);
    if response.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn narrow_editor_keeps_its_space() {
        assert_eq!(width(300.0, true), 0.0);
        assert_eq!(width(800.0, false), 0.0);
        assert_eq!(width(800.0, true), WIDTH);
    }

    #[test]
    fn minimap_navigation_clamps_and_centres() {
        assert_eq!(target_offset(0.0, 100, 20, 10.0, 800.0), 0.0);
        assert_eq!(target_offset(0.5, 100, 20, 10.0, 800.0), 400.0);
        assert_eq!(target_offset(1.0, 100, 20, 10.0, 800.0), 800.0);
    }
}
