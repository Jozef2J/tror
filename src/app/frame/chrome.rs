use super::*;
use egui::{CursorIcon, viewport::ResizeDirection};

fn edge(v: f32, min: f32, max: f32) -> i8 {
    if v < min + 4. {
        -1
    } else if v > max - 4. {
        1
    } else {
        0
    }
}
fn grip(r: Rect, p: egui::Pos2) -> Option<(ResizeDirection, CursorIcon)> {
    use ResizeDirection::*;
    if !r.contains(p) {
        return None;
    }
    Some(
        match (
            edge(p.x, r.left(), r.right()),
            edge(p.y, r.top(), r.bottom()),
        ) {
            (-1, -1) => (NorthWest, CursorIcon::ResizeNwSe),
            (1, -1) => (NorthEast, CursorIcon::ResizeNeSw),
            (-1, 1) => (SouthWest, CursorIcon::ResizeNeSw),
            (1, 1) => (SouthEast, CursorIcon::ResizeNwSe),
            (-1, 0) => (West, CursorIcon::ResizeHorizontal),
            (1, 0) => (East, CursorIcon::ResizeHorizontal),
            (0, 1) => (South, CursorIcon::ResizeVertical),
            (0, -1) => (North, CursorIcon::ResizeVertical),
            _ => return None,
        },
    )
}
pub(super) fn borders(ui: &Ui) {
    let ctx = ui.ctx();
    if let Some((dir, cursor)) = ctx.input(|i| {
        if i.viewport().maximized.unwrap_or(false) || i.viewport().fullscreen.unwrap_or(false) {
            return None;
        }
        grip(i.viewport_rect(), i.pointer.hover_pos()?)
    }) {
        ctx.set_cursor_icon(cursor);
        if ctx.input(|i| i.pointer.primary_pressed()) {
            ctx.send_viewport_cmd(ViewportCommand::BeginResize(dir))
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn resizing_respects_offset_and_content() {
        let r = Rect::from_min_size(egui::pos2(5., 9.), egui::vec2(480., 320.));
        assert_eq!(
            grip(r, r.min).map(|p| p.0),
            Some(ResizeDirection::NorthWest)
        );
        assert_eq!(
            grip(r, r.max).map(|p| p.0),
            Some(ResizeDirection::SouthEast)
        );
        assert!(grip(r, r.center()).is_none());
    }
}
