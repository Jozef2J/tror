use std::collections::HashMap;
use std::ops::Range;
use std::time::{Duration, Instant};

use eframe::egui::{self, Align2, ComboBox, FontId, Rect, RichText, ScrollArea, Sense, Ui};
use similar::{Algorithm, DiffOp};

use crate::text::document::{Document, EditKind};
use crate::theme::Palette;

const MAX_BYTES: usize = 32 * 1024 * 1024;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Kind {
    Same,
    Changed,
    Removed,
    Added,
}

#[derive(Clone, Copy, PartialEq, Debug)]
struct Row {
    left: Option<u32>,
    right: Option<u32>,
    kind: Kind,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Item {
    Row(usize),
    Gap(usize, usize),
}


#[derive(Default)]
pub struct DiffPanel {
    pub left: Option<u64>,
    pub right: Option<u64>,
    key: Option<[u64; 4]>,
    texts: [Vec<String>; 2],
    rows: Vec<Row>,
    hunks: Vec<usize>,
    added: usize,
    removed: usize,
    note: String,
    jump: Option<usize>,
    at: usize,
    scroll_x: f32,
    inline: HashMap<usize, [Vec<Range<usize>>; 2]>,
    only: bool,
    opened: std::collections::HashSet<usize>,
    items: Vec<Item>,
    centered: bool,
    loose: bool,
    context: usize,
    edit: Option<(usize, u32, String, bool)>,
    hover_hunk: Option<usize>,
}

pub enum DiffAction {
    Open(u64, usize),
    Replace(u64, Range<usize>, Vec<String>),
}

pub fn splice(doc: &mut Document, range: Range<usize>, new: &[String]) {
    let rope = doc.rope();
    let total = rope.len_chars();
    let count = rope.len_lines() - usize::from(total == 0 || rope.char(total - 1) == '\n');
    let char_of = |l: usize| if l >= rope.len_lines() { total } else { rope.line_to_char(l) };
    let content_end = if count == 0 { 0 } else { char_of(count - 1) + doc.line_len(count - 1) };
    let start_line = range.start.min(count);
    if start_line == count && new.is_empty() {
        return;
    }
    let (span, mut text) = if range.end < count {
        let text: String = new.iter().map(|l| format!("{l}\n")).collect();
        (char_of(start_line)..char_of(range.end), text)
    } else if new.is_empty() {
        if start_line == 0 {
            (0..total, String::new())
        } else {
            (char_of(start_line) - 1..content_end, String::new())
        }
    } else if start_line < count {
        (char_of(start_line)..content_end, new.join("\n"))
    } else if count == 0 {
        (0..content_end, new.join("\n"))
    } else {
        (content_end..content_end, format!("\n{}", new.join("\n")))
    };
    if range.end >= count && content_end == total {
        let last_blank = new.last().map_or_else(
            || start_line > 0 && doc.line_len(start_line - 1) == 0,
            String::is_empty,
        );
        if last_blank {
            text.push('\n');
        }
    }
    if span.is_empty() && text.is_empty() {
        return;
    }
    doc.replace(span, &text, EditKind::Other);
}

fn collapse(rows: &[Row], only: bool, opened: &std::collections::HashSet<usize>, context: usize) -> Vec<Item> {
    if !only {
        return (0..rows.len()).map(Item::Row).collect();
    }
    let mut keep = vec![false; rows.len()];
    for (i, row) in rows.iter().enumerate() {
        if row.kind != Kind::Same {
            let from = i.saturating_sub(context);
            let to = (i + context + 1).min(rows.len());
            keep[from..to].iter_mut().for_each(|k| *k = true);
        }
    }
    let mut items = Vec::new();
    let mut i = 0;
    while i < rows.len() {
        if keep[i] {
            items.push(Item::Row(i));
            i += 1;
            continue;
        }
        let start = i;
        while i < rows.len() && !keep[i] {
            i += 1;
        }
        if opened.contains(&start) || i - start < 3 {
            items.extend((start..i).map(Item::Row));
        } else {
            items.push(Item::Gap(start, i - start));
        }
    }
    items
}

pub fn inline(old: &str, new: &str) -> [Vec<Range<usize>>; 2] {
    let deadline = Instant::now() + Duration::from_millis(20);
    let ops = similar::TextDiff::configure()
        .algorithm(Algorithm::Myers)
        .deadline(deadline)
        .diff_chars(old, new);
    let mut sides: [Vec<Range<usize>>; 2] = [Vec::new(), Vec::new()];
    let mut push = |side: usize, range: Range<usize>| {
        if range.is_empty() {
            return;
        }
        if let Some(last) = sides[side].last_mut()
            && last.end == range.start
        {
            last.end = range.end;
            return;
        }
        sides[side].push(range);
    };
    for op in ops.ops() {
        match *op {
            DiffOp::Equal { .. } => {}
            DiffOp::Delete {
                old_index, old_len, ..
            } => push(0, old_index..old_index + old_len),
            DiffOp::Insert {
                new_index, new_len, ..
            } => push(1, new_index..new_index + new_len),
            DiffOp::Replace {
                old_index,
                old_len,
                new_index,
                new_len,
            } => {
                push(0, old_index..old_index + old_len);
                push(1, new_index..new_index + new_len);
            }
        }
    }
    let changed = |side: &[Range<usize>], len: usize| {
        side.iter().map(|r| r.len()).sum::<usize>() * 10 > len.max(1) * 7
    };
    if changed(&sides[0], old.chars().count()) && changed(&sides[1], new.chars().count()) {
        return [Vec::new(), Vec::new()];
    }
    sides
}

fn lines(doc: &Document) -> Vec<String> {
    let rope = doc.rope();
    let mut lines: Vec<String> = rope
        .lines()
        .map(|line| {
            let mut text = String::from(line);
            if text.ends_with('\n') {
                text.pop();
            }
            text
        })
        .collect();
    if lines.last().is_some_and(|l| l.is_empty()) {
        lines.pop();
    }
    lines
}

fn squeeze(lines: &[String]) -> Vec<String> {
    lines.iter().map(|l| l.split_whitespace().collect::<Vec<_>>().join(" ")).collect()
}

fn build(old: &[String], new: &[String], loose: bool) -> Vec<Row> {
    let deadline = Instant::now() + Duration::from_millis(1500);
    let ops = if loose {
        similar::capture_diff_slices_deadline(Algorithm::Myers, &squeeze(old), &squeeze(new), Some(deadline))
    } else {
        similar::capture_diff_slices_deadline(Algorithm::Myers, old, new, Some(deadline))
    };
    let mut rows = Vec::new();
    let mut push = |left: Option<usize>, right: Option<usize>, kind| {
        rows.push(Row {
            left: left.map(|i| i as u32),
            right: right.map(|i| i as u32),
            kind,
        })
    };
    for op in ops {
        match op {
            DiffOp::Equal {
                old_index,
                new_index,
                len,
            } => {
                for i in 0..len {
                    push(Some(old_index + i), Some(new_index + i), Kind::Same);
                }
            }
            DiffOp::Delete {
                old_index, old_len, ..
            } => {
                for i in 0..old_len {
                    push(Some(old_index + i), None, Kind::Removed);
                }
            }
            DiffOp::Insert {
                new_index, new_len, ..
            } => {
                for i in 0..new_len {
                    push(None, Some(new_index + i), Kind::Added);
                }
            }
            DiffOp::Replace {
                old_index,
                old_len,
                new_index,
                new_len,
            } => {
                for i in 0..old_len.max(new_len) {
                    let left = (i < old_len).then_some(old_index + i);
                    let right = (i < new_len).then_some(new_index + i);
                    let kind = match (left, right) {
                        (Some(_), Some(_)) => Kind::Changed,
                        (Some(_), None) => Kind::Removed,
                        _ => Kind::Added,
                    };
                    push(left, right, kind);
                }
            }
        }
    }
    rows
}

impl DiffPanel {
    pub fn pair(&mut self, left: u64, next: Option<u64>) {
        self.left = Some(left);
        if self.right.is_none() || self.right == self.left {
            self.right = next;
        }
    }

    pub fn show_pair(&mut self, left: u64, right: u64) {
        self.left = Some(left);
        self.right = (right != left).then_some(right);
    }

    fn refresh(&mut self, docs: &[Document]) {
        let find = |id: Option<u64>| id.and_then(|id| docs.iter().find(|d| d.id == id));
        let (Some(a), Some(b)) = (find(self.left), find(self.right)) else {
            self.key = None;
            self.rows.clear();
            self.items.clear();
            self.hunks.clear();
            self.note = tr!("Выберите два открытых файла").into();
            return;
        };
        let key = [a.id, a.version, b.id, b.version];
        if self.key == Some(key) {
            return;
        }
        let same_pair = self.key.is_some_and(|k| k[0] == a.id && k[2] == b.id);
        self.key = Some(key);
        self.rows.clear();
        self.items.clear();
        self.hunks.clear();
        self.note.clear();
        if a.len_bytes() > MAX_BYTES || b.len_bytes() > MAX_BYTES {
            self.note = tr!("Файлы больше 32 МБ не сравниваются").into();
            return;
        }
        self.texts = [lines(a), lines(b)];
        self.rows = build(&self.texts[0], &self.texts[1], self.loose);
        self.added = 0;
        self.removed = 0;
        let mut inside = false;
        for (i, row) in self.rows.iter().enumerate() {
            if row.kind != Kind::Same && !inside {
                self.hunks.push(i);
            }
            inside = row.kind != Kind::Same;
            match row.kind {
                Kind::Same => {}
                Kind::Changed => {
                    self.added += 1;
                    self.removed += 1;
                }
                Kind::Removed => self.removed += 1,
                Kind::Added => self.added += 1,
            }
        }
        if self.hunks.is_empty() {
            self.note = tr!("Различий нет").into();
        }
        self.inline.clear();
        if same_pair {
            self.at = self.at.min(self.hunks.len().saturating_sub(1));
            self.items = collapse(&self.rows, self.only, &self.opened, self.context);
            return;
        }
        self.edit = None;
        self.at = 0;
        self.opened.clear();
        self.items = collapse(&self.rows, self.only, &self.opened, self.context);
        self.jump = self.hunks.first().map(|&row| self.place(row));
    }

    fn place(&self, row: usize) -> usize {
        self.items
            .iter()
            .position(|item| match *item {
                Item::Row(r) => r >= row,
                Item::Gap(start, len) => start + len > row,
            })
            .unwrap_or(0)
    }

    fn hunk_of(&self, row: usize) -> Option<usize> {
        if self.rows.get(row)?.kind == Kind::Same {
            return None;
        }
        let at = self.hunks.partition_point(|&start| start <= row);
        at.checked_sub(1).map(|i| self.hunks[i])
    }

    fn transfer(&self, start: usize, to: usize) -> Option<DiffAction> {
        let from = 1 - to;
        let end = (start..self.rows.len())
            .find(|&r| self.rows[r].kind == Kind::Same)
            .unwrap_or(self.rows.len());
        let side = |row: &Row, s: usize| if s == 0 { row.left } else { row.right };
        let source: Vec<String> = self.rows[start..end]
            .iter()
            .filter_map(|r| side(r, from))
            .map(|l| self.texts[from][l as usize].clone())
            .collect();
        let target: Vec<u32> = self.rows[start..end].iter().filter_map(|r| side(r, to)).collect();
        let range = match (target.first(), target.last()) {
            (Some(&a), Some(&b)) => a as usize..b as usize + 1,
            _ => {
                let at = self.rows[end..]
                    .iter()
                    .find_map(|r| side(r, to))
                    .map_or(self.texts[to].len(), |l| l as usize);
                at..at
            }
        };
        let id = if to == 0 { self.left } else { self.right }?;
        Some(DiffAction::Replace(id, range, source))
    }

    fn regroup(&mut self) {
        self.items = collapse(&self.rows, self.only, &self.opened, self.context);
    }

    pub fn configure(&mut self, loose: bool, context: u8) {
        let context = context as usize;
        if self.loose != loose {
            self.loose = loose;
            self.key = None;
        }
        if self.context != context {
            self.context = context;
            self.regroup();
        }
    }

    fn picker(&mut self, ui: &mut Ui, pal: &Palette, docs: &[Document], side: usize) {
        let slot = if side == 0 { &mut self.left } else { &mut self.right };
        let current = slot.and_then(|id| docs.iter().find(|d| d.id == id));
        let title = current.map(|d| d.title()).unwrap_or_else(|| tr!("— выбрать —").into());
        let (icon, _) = ui.allocate_exact_size(egui::vec2(16.0, 20.0), Sense::hover());
        crate::widgets::paint_icon(ui.painter(), icon.center(), false, &title, pal);
        let response = ComboBox::from_id_salt(("tror_diff_side", side))
            .width(190.0)
            .selected_text(&title)
            .show_ui(ui, |ui| {
                for doc in docs {
                    let label = doc.location().unwrap_or_else(|| doc.title());
                    ui.selectable_value(slot, Some(doc.id), label);
                }
            })
            .response;
        response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, true, &title));
        if let Some(path) = current.and_then(|d| d.location()) {
            response.on_hover_text(path);
        }
    }

    fn toolbar(&mut self, ui: &mut Ui, pal: &Palette, docs: &[Document]) {
        use crate::widgets::{Icon, icon_hint};
        crate::widgets::wrapped_row(ui, 6.0, |ui| {
            self.picker(ui, pal, docs, 0);
            if icon_hint(ui, pal, Icon::Swap, tr!("Поменять местами")).clicked() {
                std::mem::swap(&mut self.left, &mut self.right);
            }
            self.picker(ui, pal, docs, 1);
            ui.add_space(6.0);
            if !self.hunks.is_empty() {
                let count = self.hunks.len();
                ui.label(
                    RichText::new(tf!("{} из {count}", "{} of {count}", self.at + 1)).color(pal.subtext),
                );
                ui.label(RichText::new(format!("+{}", self.added)).color(ADDED));
                ui.label(RichText::new(format!("−{}", self.removed)).color(REMOVED));
                let mut step = 0isize;
                if icon_hint(ui, pal, Icon::Up, tr!("Предыдущее отличие")).clicked() {
                    step = -1;
                }
                if icon_hint(ui, pal, Icon::Down, tr!("Следующее отличие")).clicked() {
                    step = 1;
                }
                if step != 0 {
                    self.at = (self.at as isize + step).rem_euclid(count as isize) as usize;
                    self.jump = Some(self.place(self.hunks[self.at]));
                }
                let mut only = self.only;
                if crate::widgets::switch(ui, pal, &mut only, tr!("Только отличия")) {
                    self.only = only;
                    self.opened.clear();
                    self.regroup();
                    self.jump = Some(self.place(self.hunks[self.at]));
                }
            }
            if !self.note.is_empty() {
                ui.label(RichText::new(&self.note).color(pal.subtext));
            }
        });
    }

    fn ruler(&mut self, ui: &mut Ui, pal: &Palette, rect: Rect, row_h: f32, offset: f32, shown: f32) {
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 0.0, pal.mantle);
        painter.line_segment([rect.left_top(), rect.left_bottom()], egui::Stroke::new(1.0, pal.border));
        let total = self.items.len().max(1) as f32;
        let scale = rect.height() / total;
        let mut last: Option<(i32, egui::Color32)> = None;
        for (index, item) in self.items.iter().enumerate() {
            let Item::Row(row) = *item else {
                continue;
            };
            let color = match self.rows[row].kind {
                Kind::Same => continue,
                Kind::Changed => CHANGED,
                Kind::Removed => REMOVED,
                Kind::Added => ADDED,
            };
            let y = rect.top() + index as f32 * scale;
            let pixel = y as i32;
            if last == Some((pixel, color)) {
                continue;
            }
            last = Some((pixel, color));
            painter.rect_filled(
                Rect::from_min_max(
                    egui::pos2(rect.left() + 3.0, y),
                    egui::pos2(rect.right() - 2.0, y + scale.max(2.0)),
                ),
                0.0,
                color,
            );
        }
        let content = total * row_h;
        if content > shown {
            let top = rect.top() + offset / content * rect.height();
            let height = (shown / content * rect.height()).max(6.0);
            painter.rect_stroke(
                Rect::from_min_size(egui::pos2(rect.left() + 1.5, top), egui::vec2(rect.width() - 3.0, height)),
                2.0,
                egui::Stroke::new(1.0, pal.subtext),
                egui::StrokeKind::Inside,
            );
        }
        let response = ui.interact(rect, egui::Id::unique("tror_diff_ruler"), Sense::click_and_drag());
        if let Some(pos) = response.interact_pointer_pos()
            && (response.clicked() || response.dragged())
        {
            let at = ((pos.y - rect.top()) / scale).max(0.0) as usize;
            let visible = (shown / row_h) as usize;
            self.jump = Some(at.saturating_sub(visible / 2).min(self.items.len().saturating_sub(1)));
            self.centered = true;
        }
    }

    pub fn ui(
        &mut self,
        ui: &mut Ui,
        pal: &Palette,
        docs: &[Document],
        dark: bool,
        font_size: f32,
    ) -> Option<DiffAction> {
        self.refresh(docs);
        let mut action = None;
        let mut finish: Option<bool> = None;
        let mut hovered = None;
        ui.add_space(6.0);
        let pair = (self.left, self.right);
        self.toolbar(ui, pal, docs);
        if pair != (self.left, self.right) {
            self.refresh(docs);
        }
        ui.add_space(6.0);
        if self.rows.is_empty() {
            return None;
        }
        let font = FontId::monospace(font_size - 1.0);
        let char_w = ui.fonts_mut(|f| f.glyph_width(&font, '0'));
        let row_h = (font_size * 1.5).round();
        let full = ui.available_rect_before_wrap();
        let (area, ruler) = full.split_left_right_at_x(full.right() - 14.0);
        ui.painter().rect_filled(area, 0.0, pal.base);
        if ui.rect_contains_pointer(area) {
            let dx = ui.input(|i| i.smooth_scroll_delta.x);
            self.scroll_x = (self.scroll_x - dx).max(0.0);
        }
        let (red, green, red_strong, green_strong) = if dark {
            (
                egui::Color32::from_rgb(0x3f, 0x20, 0x28),
                egui::Color32::from_rgb(0x1b, 0x38, 0x28),
                egui::Color32::from_rgb(0x7a, 0x2c, 0x3a),
                egui::Color32::from_rgb(0x23, 0x6b, 0x41),
            )
        } else {
            (
                egui::Color32::from_rgb(0xff, 0xdc, 0xdc),
                egui::Color32::from_rgb(0xd8, 0xf5, 0xdc),
                egui::Color32::from_rgb(0xff, 0xa8, 0xa8),
                egui::Color32::from_rgb(0x9b, 0xe3, 0xa8),
            )
        };
        let digits = self.texts[0]
            .len()
            .max(self.texts[1].len())
            .to_string()
            .len() as f32;
        let gutter = (digits + 2.0) * char_w;
        let skip = (self.scroll_x / char_w) as usize;
        let mut scroll = ScrollArea::vertical()
            .id_salt("tror_diff_rows")
            .auto_shrink(false);
        if let Some(index) = self.jump.take() {
            let lead = if std::mem::take(&mut self.centered) { 0.0 } else { 3.0 };
            scroll = scroll.vertical_scroll_offset((index as f32 - lead).max(0.0) * row_h);
        }
        let mut expand = None;
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(area));
        child.spacing_mut().item_spacing.y = 0.0;
        let output = scroll.show_rows(&mut child, row_h, self.items.len(), |ui, range| {
            for index in range {
                let row = match self.items[index] {
                    Item::Row(row) => row,
                    Item::Gap(start, len) => {
                        let (rect, response) = ui.allocate_exact_size(
                            egui::vec2(ui.available_width(), row_h),
                            Sense::click(),
                        );
                        let fill = if response.hovered() { pal.surface_hover } else { pal.mantle };
                        ui.painter().rect_filled(rect, 0.0, fill);
                        ui.painter().text(
                            rect.center(),
                            Align2::CENTER_CENTER,
                            tf!(
                                "··· одинаковых строк: {len} — показать ···",
                                "··· {len} identical lines — show ···"
                            ),
                            FontId::proportional(font_size - 2.0),
                            pal.faint,
                        );
                        if response.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                            expand = Some(start);
                        }
                        continue;
                    }
                };
                let row_data = self.rows[row];
                if row_data.kind == Kind::Changed
                    && !self.inline.contains_key(&row)
                    && let (Some(l), Some(r)) = (row_data.left, row_data.right)
                {
                    let ranges = inline(&self.texts[0][l as usize], &self.texts[1][r as usize]);
                    self.inline.insert(row, ranges);
                }
                let (rect, response) =
                    ui.allocate_exact_size(egui::vec2(ui.available_width(), row_h), Sense::click());
                let (left, right) = rect.split_left_right_at_fraction(0.5);
                let hunk = self.hunk_of(row);
                if hunk.is_some() && ui.rect_contains_pointer(rect) {
                    hovered = hunk;
                }
                let painter = ui.painter().clone();
                for (side, half, line) in [(0, left, row_data.left), (1, right, row_data.right)] {
                    let fill = match (row_data.kind, side, line) {
                        (Kind::Same, _, _) => None,
                        (_, _, None) => Some(pal.mantle),
                        (_, 0, _) => Some(red),
                        _ => Some(green),
                    };
                    if let Some(fill) = fill {
                        painter.rect_filled(half, 0.0, fill);
                    }
                    let Some(line) = line else {
                        continue;
                    };
                    painter.text(
                        egui::pos2(half.left() + gutter - char_w, half.center().y),
                        Align2::RIGHT_CENTER,
                        (line + 1).to_string(),
                        font.clone(),
                        pal.faint,
                    );
                    let text_rect = Rect::from_min_max(
                        egui::pos2(half.left() + gutter, half.top()),
                        half.right_bottom(),
                    );
                    if let Some((edit_side, edit_line, buffer, fresh)) = &mut self.edit
                        && *edit_side == side
                        && *edit_line == line
                    {
                        painter.rect_filled(text_rect, 0.0, pal.surface);
                        let mut slot = ui.new_child(egui::UiBuilder::new().max_rect(text_rect));
                        let field = slot.add(
                            egui::TextEdit::singleline(buffer)
                                .font(font.clone())
                                .frame(egui::Frame::NONE)
                                .margin(egui::Margin::ZERO)
                                .desired_width(text_rect.width()),
                        );
                        if std::mem::take(fresh) {
                            field.request_focus();
                        }
                        if field.lost_focus() {
                            finish = Some(!ui.input(|i| i.key_pressed(egui::Key::Escape)));
                        }
                        continue;
                    }
                    let room = (text_rect.width() / char_w) as usize + 2;
                    if let Some(ranges) = self.inline.get(&row) {
                        let strong = if side == 0 { red_strong } else { green_strong };
                        let clip = painter.with_clip_rect(text_rect.intersect(painter.clip_rect()));
                        for range in &ranges[side] {
                            if range.end <= skip || range.start > skip + room {
                                continue;
                            }
                            let from = range.start.max(skip) - skip;
                            let to = range.end.min(skip + room) - skip;
                            clip.rect_filled(
                                Rect::from_min_max(
                                    egui::pos2(text_rect.left() + from as f32 * char_w, half.top() + 2.0),
                                    egui::pos2(text_rect.left() + to as f32 * char_w, half.bottom() - 2.0),
                                ),
                                2.0,
                                strong,
                            );
                        }
                    }
                    let shown: String = self.texts[side][line as usize]
                        .chars()
                        .skip(skip)
                        .take(room)
                        .map(|c| if c == '\t' { ' ' } else { c })
                        .collect();
                    painter
                        .with_clip_rect(text_rect.intersect(painter.clip_rect()))
                        .text(text_rect.left_center(), Align2::LEFT_CENTER, shown, font.clone(), pal.text);
                }
                painter.line_segment(
                    [left.right_top(), left.right_bottom()],
                    egui::Stroke::new(1.0, pal.border),
                );
                if hunk == Some(row) && self.hover_hunk == Some(row) {
                    for (to, glyph, tip) in [
                        (0, "←", tr!("Перенести этот блок в левый файл")),
                        (1, "→", tr!("Перенести этот блок в правый файл")),
                    ] {
                        let x = if to == 0 { left.right() - 11.0 } else { left.right() + 11.0 };
                        let spot = Rect::from_center_size(egui::pos2(x, rect.center().y), egui::vec2(20.0, row_h - 2.0));
                        let button = ui.interact(spot, response.id.with(to), Sense::click());
                        button.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, tip));
                        let lit = button.hovered();
                        painter.rect_filled(spot, 4.0, if lit { pal.accent } else { pal.surface_hover });
                        painter.text(
                            spot.center(),
                            Align2::CENTER_CENTER,
                            glyph,
                            FontId::proportional(font_size - 1.0),
                            if lit { pal.base } else { pal.text },
                        );
                        if button.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(tip).clicked() {
                            action = self.transfer(row, to);
                        }
                    }
                }
                if response.double_clicked()
                    && let Some(pos) = response.interact_pointer_pos()
                {
                    let side = usize::from(pos.x >= left.right());
                    let line = if side == 0 { row_data.left } else { row_data.right };
                    if let Some(line) = line {
                        self.edit = Some((side, line, self.texts[side][line as usize].clone(), true));
                    }
                }
                response.context_menu(|ui| {
                    if let Some(start) = hunk {
                        if ui.button(tr!("Перенести блок в левый файл")).clicked() {
                            action = self.transfer(start, 0);
                            ui.close();
                        }
                        if ui.button(tr!("Перенести блок в правый файл")).clicked() {
                            action = self.transfer(start, 1);
                            ui.close();
                        }
                        ui.separator();
                    }
                    for (id, line, label) in [
                        (self.left, row_data.left.or(row_data.right), tr!("Открыть левый файл на этой строке")),
                        (self.right, row_data.right.or(row_data.left), tr!("Открыть правый файл на этой строке")),
                    ] {
                        if let (Some(id), Some(line)) = (id, line)
                            && ui.button(label).clicked()
                        {
                            action = Some(DiffAction::Open(id, line as usize + 1));
                            ui.close();
                        }
                    }
                });
            }
        });
        if let Some(start) = expand {
            self.opened.insert(start);
            self.regroup();
        }
        self.hover_hunk = hovered;
        if let Some(save) = finish
            && let Some((side, line, buffer, _)) = self.edit.take()
            && save
            && self.texts[side].get(line as usize) != Some(&buffer)
            && let Some(id) = if side == 0 { self.left } else { self.right }
        {
            let line = line as usize;
            action = Some(DiffAction::Replace(id, line..line + 1, vec![buffer]));
        }
        self.ruler(ui, pal, ruler, row_h, output.state.clamped_offset().y, output.inner_rect.height());
        ui.advance_cursor_after_rect(full);
        action
    }
}

const ADDED: egui::Color32 = egui::Color32::from_rgb(0x6c, 0xc7, 0x8a);
const REMOVED: egui::Color32 = egui::Color32::from_rgb(0xe0, 0x6c, 0x75);
const CHANGED: egui::Color32 = egui::Color32::from_rgb(0xe5, 0xa0, 0x5a);

#[cfg(test)]
mod tests {
    use super::*;

    fn text(lines: &[&str]) -> Vec<String> {
        lines.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn rows_align_equal_lines_and_mark_changes() {
        let old = text(&["a", "b", "c", "d", "e"]);
        let new = text(&["a", "B", "c", "e", "f", "g"]);
        let rows = build(&old, &new, false);
        let kinds: Vec<Kind> = rows.iter().map(|r| r.kind).collect();
        assert_eq!(
            kinds,
            [
                Kind::Same,
                Kind::Changed,
                Kind::Same,
                Kind::Removed,
                Kind::Same,
                Kind::Added,
                Kind::Added
            ]
        );
        assert_eq!(rows[1].left, Some(1));
        assert_eq!(rows[1].right, Some(1));
        assert_eq!(
            rows[3],
            Row {
                left: Some(3),
                right: None,
                kind: Kind::Removed
            }
        );
        assert_eq!(rows[4].left, Some(4));
        assert_eq!(rows[4].right, Some(3));
        let left: Vec<u32> = rows.iter().filter_map(|r| r.left).collect();
        let right: Vec<u32> = rows.iter().filter_map(|r| r.right).collect();
        assert_eq!(left, (0..5).collect::<Vec<u32>>());
        assert_eq!(right, (0..6).collect::<Vec<u32>>());
    }

    #[test]
    fn inline_changes_mark_only_differing_chars() {
        let [left, right] = inline("$price = 100;", "$price = 250;");
        assert!(!left.is_empty() && !right.is_empty());
        assert!(left.iter().chain(&right).all(|r| r.start >= 9 && r.end <= 12));
        let [left, right] = inline("echo $a;", "echo $a . $b;");
        assert!(left.is_empty());
        assert_eq!(right, vec![7..12]);
        let [left, right] = inline("abc", "xyz");
        assert!(left.is_empty() && right.is_empty());
    }

    #[test]
    fn only_differences_folds_long_equal_runs() {
        let old: Vec<String> = (0..40).map(|i| format!("line {i}")).collect();
        let mut new = old.clone();
        new[20] = "changed".into();
        let rows = build(&old, &new, false);
        let mut opened = std::collections::HashSet::new();
        let items = collapse(&rows, true, &opened, 3);
        assert_eq!(items.first(), Some(&Item::Gap(0, 17)));
        assert!(items.contains(&Item::Row(20)));
        assert_eq!(items.last(), Some(&Item::Gap(24, 16)));
        assert_eq!(items.len(), 1 + 7 + 1);
        opened.insert(0);
        assert_eq!(collapse(&rows, true, &opened, 3).len(), 17 + 7 + 1);
        assert_eq!(collapse(&rows, false, &opened, 3).len(), 40);
    }

    #[test]
    fn splice_replaces_inserts_and_removes_lines() {
        let cases: [(&str, Range<usize>, &[&str], &str); 9] = [
            ("a\nb\nc\n", 1..2, &["B"], "a\nB\nc\n"),
            ("a\nb\nc\n", 1..1, &["x"], "a\nx\nb\nc\n"),
            ("a\nb\nc\n", 1..2, &[], "a\nc\n"),
            ("a\nb\nc\n", 2..3, &[], "a\nb\n"),
            ("a\nb\nc", 3..3, &["d"], "a\nb\nc\nd"),
            ("a\nb\nc\n", 3..3, &["d", "e"], "a\nb\nc\nd\ne\n"),
            ("a\nb\nc\n", 2..3, &["C"], "a\nb\nC\n"),
            ("a\nb\nc\n", 0..3, &[], ""),
            ("", 0..0, &["x"], "x"),
        ];
        for (before, range, new, after) in cases {
            let mut doc = Document::from_text(before);
            let new: Vec<String> = new.iter().map(|s| s.to_string()).collect();
            splice(&mut doc, range.clone(), &new);
            assert_eq!(String::from(&doc.rope), after, "{before:?} {range:?} {new:?}");
        }
    }

    #[test]
    fn blocks_move_to_the_other_side() {
        let mut right = Document::from_text("a\nX\nc\nd\n");
        right.id = 2;
        let mut docs = vec![Document::from_text("a\nb\nc\n"), right];
        let mut panel = DiffPanel::default();
        panel.show_pair(1, 2);
        panel.refresh(&docs);
        assert_eq!(panel.hunks.len(), 2);
        while let Some(&start) = panel.hunks.first() {
            let Some(DiffAction::Replace(id, range, lines)) = panel.transfer(start, 0) else {
                panic!("no action");
            };
            assert_eq!(id, 1);
            splice(&mut docs[0], range, &lines);
            panel.refresh(&docs);
        }
        assert_eq!(String::from(&docs[0].rope), "a\nX\nc\nd\n");
        docs[0].set_text("a\nc\n");
        panel.refresh(&docs);
        let Some(DiffAction::Replace(id, range, lines)) = panel.transfer(panel.hunks[0], 1) else {
            panic!("no action");
        };
        assert_eq!((id, range.clone()), (2, 1..2));
        splice(&mut docs[1], range, &lines);
        panel.refresh(&docs);
        let Some(DiffAction::Replace(_, range, lines)) = panel.transfer(panel.hunks[0], 1) else {
            panic!("no action");
        };
        splice(&mut docs[1], range, &lines);
        assert_eq!(String::from(&docs[1].rope), "a\nc\n");
    }

    #[test]
    fn transferring_last_blank_line_finishes_comparison() {
        for (before, after) in [
            ("а", "а\n\n"),
            ("", "\n"),
            ("\n", ""),
            ("а\nб\n", ""),
            ("а\nб", "а\n\n"),
            ("а\n\nб", "а\n\n"),
        ] {
            let mut docs = [Document::from_text(before), Document::from_text(after)];
            docs[1].id = 2;
            let mut panel = DiffPanel::default();
            panel.show_pair(1, 2);
            panel.refresh(&docs);
            let Some(DiffAction::Replace(1, range, lines)) = panel.transfer(panel.hunks[0], 0) else {
                panic!("no transfer");
            };
            splice(&mut docs[0], range, &lines);
            panel.refresh(&docs);
            assert_eq!(docs[0].text(), after, "{before:?}");
            assert!(panel.hunks.is_empty());
            docs[0].undo();
            assert_eq!(docs[0].text(), before);
        }
    }

    #[test]
    fn identical_texts_have_no_changes() {
        let a = text(&["x", "y"]);
        assert!(build(&a, &a, false).iter().all(|r| r.kind == Kind::Same));
        let b = text(&["  one", "two  "]);
        let c = text(&["one", "two"]);
        assert!(build(&b, &c, true).iter().all(|r| r.kind == Kind::Same));
        assert!(build(&b, &c, false).iter().any(|r| r.kind != Kind::Same));
    }
}
