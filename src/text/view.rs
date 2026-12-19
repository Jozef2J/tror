use std::ops::Range;

use eframe::egui::Color32;
use ropey::{Rope, RopeSlice};

use crate::text::document::Document;
use crate::text::highlight::{Span, Syntaxes};

impl Document {
    pub fn highlight(
        &mut self,
        syn: &Syntaxes,
        visible: Range<usize>,
        budget: Option<std::time::Duration>,
    ) -> bool {
        self.hl.process(syn, &self.rope, &self.syntax, self.version, visible, budget)
    }

    pub fn spans(&self, line: usize) -> &[Span] {
        self.hl.spans(line)
    }

    pub fn text_color(&self) -> Color32 {
        self.hl.default_color
    }

    pub fn text(&self) -> String {
        self.rope.to_string()
    }

    pub fn rope(&self) -> Rope {
        self.rope.clone()
    }

    pub fn char_to_line(&self, pos: usize) -> usize {
        self.rope.char_to_line(pos)
    }

    pub fn line_to_char(&self, line: usize) -> usize {
        self.rope.line_to_char(line)
    }

    pub fn len_bytes(&self) -> usize {
        self.rope.len_bytes()
    }

    pub fn char_at(&self, pos: usize) -> char {
        self.rope.char(pos)
    }

    pub fn line(&self, line: usize) -> RopeSlice<'_> {
        self.rope.line(line)
    }

    pub fn slice(&self, range: impl std::ops::RangeBounds<usize>) -> RopeSlice<'_> {
        self.rope.slice(range)
    }

    pub fn chars_at(&self, pos: usize) -> ropey::iter::Chars<'_> {
        self.rope.chars_at(pos)
    }

    pub fn select(&mut self, anchor: usize, head: usize) {
        let len = self.len();
        self.sel = (anchor.min(len), head.min(len));
        self.goal_x = None;
    }

    pub fn jump_to(&mut self, anchor: usize, head: usize) {
        self.select(anchor, head);
        self.reveal = true;
    }

    pub fn move_to_goal(&mut self, pos: usize, extend: bool, goal: f64) {
        self.move_to(pos, extend);
        self.goal_x = Some(goal);
    }

    pub fn collapse_to_primary(&mut self) {
        let sel = self.sel;
        self.clear_extra();
        self.sel = sel;
    }

    pub fn extras(&self) -> Vec<(usize, usize)> {
        self.extra.clone()
    }

    pub fn stop_reveal(&mut self) {
        self.reveal = false;
    }

    pub fn take_reveal(&mut self) -> Option<usize> {
        std::mem::take(&mut self.reveal).then_some(self.sel.1)
    }

    pub fn reveal_cursor(&mut self) {
        let line = self.char_to_line(self.sel.1);
        if self.hidden_range(line).is_some() {
            self.reveal_line(line);
            self.reveal = true;
        }
    }

    pub fn scroll_by(&mut self, dx: f64, dy: f64) {
        self.scroll_x += dx;
        self.scroll_y += dy;
    }

    pub fn scroll_to(&mut self, x: f64, y: f64, max_x: f64, max_y: f64) {
        self.scroll_x = x.clamp(0.0, max_x.max(0.0));
        self.scroll_y = y.clamp(0.0, max_y.max(0.0));
    }

    pub fn widen(&mut self, width: f64) {
        self.content_w = self.content_w.max(width);
    }

    pub fn note_activity(&mut self, now: f64, before: (u64, (usize, usize))) {
        if before != (self.version, self.sel) {
            self.activity = now;
        }
    }

    pub fn set_block(&mut self, anchor: (usize, f64), target: (usize, f64)) {
        self.block = Some(((anchor.0, anchor.1.max(0.0)), (target.0, target.1.max(0.0))));
    }

    pub fn has_block(&self) -> bool {
        self.block.is_some()
    }

    pub fn anchor_line(&self) -> usize {
        self.char_to_line(self.sel.0.min(self.len()))
    }

    pub fn clear_block(&mut self) {
        self.block = None;
    }

    pub fn set_block_cursors(&mut self, cursors: Vec<(usize, usize)>) {
        let Some(&sel) = cursors.last() else {
            return;
        };
        let primary = cursors.len() - 1;
        let block = self.block;
        self.set_cursors(cursors.clone(), primary);
        if self.cursors().len() != cursors.len() {
            self.sel = sel;
            self.extra = cursors[..primary].to_vec();
        }
        self.block = block;
        self.reveal = true;
    }

    pub fn has_mark(&self, line: usize) -> bool {
        self.marks.contains(&line)
    }

    pub fn toggle_mark_at(&mut self, line: usize) {
        if !self.marks.remove(&line) {
            self.marks.insert(line);
        }
    }

    pub fn cursor_line(&self) -> usize {
        self.char_to_line(self.sel.1.min(self.len()))
    }

    pub fn has_marks(&self) -> bool {
        !self.marks.is_empty()
    }

    pub fn clear_marks(&mut self) {
        self.marks.clear();
    }

    pub fn has_folds(&self) -> bool {
        !self.folds.is_empty()
    }

    pub fn folded_at(&self, line: usize) -> bool {
        self.folds.iter().any(|f| f.0 <= line && f.1 >= line)
    }

    pub fn request_reveal(&mut self) {
        self.reveal = true;
    }

    pub fn view_state(&self) -> (Vec<usize>, Vec<(usize, usize)>) {
        (self.marks.iter().copied().collect(), self.folds.clone())
    }

    pub fn select_next_match(&mut self) {
        if !self.has_selection() {
            self.select_word_at(self.sel.1);
            return;
        }
        let needle = self.selected_text();
        let mut cursors = self.cursors();
        let mut occupied: Vec<_> = cursors.iter().map(|&(a, h)| a.min(h)..a.max(h)).collect();
        occupied.sort_by_key(|r| r.start);
        let head = self.selection().end;
        let primary_index = occupied
            .partition_point(|r| r.start < head)
            .saturating_sub(1);
        let gaps = occupied.iter().map(|r| r.end).chain([0]).zip(
            occupied
                .iter()
                .skip(1)
                .map(|r| r.start)
                .chain([self.len(), occupied[0].start]),
        );
        for (start, limit) in gaps
            .clone()
            .skip(primary_index)
            .chain(gaps.take(primary_index))
        {
            if start < limit {
                let gap = self.rope.slice(start..limit);
                if let Some(at) = gap.to_string().find(&needle) {
                    let pos = start + gap.byte_to_char(at);
                    let primary = cursors.len();
                    cursors.push((pos, pos + needle.chars().count()));
                    self.set_cursors(cursors, primary);
                    self.reveal = true;
                    return;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn next_occurrence_wraps_past_multiple_matches_and_rejects_overlaps() {
        let mut doc = Document::from_text("🚀a\t🚀a 🚀a 🚀a");
        doc.select(11, 9);
        for pos in [0, 3, 6] {
            doc.select_next_match();
            assert_eq!(doc.sel, (pos, pos + 2));
        }
        doc.select_next_match();
        assert_eq!(doc.cursors().len(), 4);
        let before = doc.cursors();
        doc.insert_text("я");
        assert_eq!(doc.text(), "я\tя я я");
        let after = doc.cursors();
        doc.undo();
        assert_eq!(doc.cursors(), before);
        doc.redo();
        assert_eq!(doc.cursors(), after);

        let mut doc = Document::from_text("aaaaa");
        doc.select(1, 3);
        doc.select_next_match();
        doc.select_next_match();
        assert_eq!(doc.texts(), ["aa", "aa"]);
        doc.set_cursors(vec![(0, 0), (0, 2), (3, 2), (3, 4)], 2);
        assert_eq!(doc.sel, (3, 2));
        assert_eq!(doc.cursors().len(), 3);
    }

    #[test]
    fn rectangular_paste_undo_restores_selection_and_primary() {
        let mut doc = Document::from_text("\t🚀a\n\tбb\n\tвc");
        doc.set_block((2, 20.0), (0, 10.0));
        doc.set_block_cursors(vec![(10, 9), (6, 5), (2, 1)]);
        let before = doc.cursors();
        let rect = doc.block;
        doc.insert_text("А\nБ\nВ");
        assert_eq!(doc.text(), "\tАa\n\tБb\n\tВc");
        doc.undo();
        assert_eq!(doc.cursors(), before);
        assert_eq!(doc.block, rect);
        assert_eq!(doc.text(), "\t🚀a\n\tбb\n\tвc");
        doc.redo();
        assert!(doc.block.is_none());
    }

    #[test]
    fn undo_line_move_preserves_bookmarks_and_folds() {
        let mut doc = Document::from_text("one\nfoo {\n  test\n}\ntwo\n");
        doc.toggle_mark_at(4);
        assert!(doc.toggle_fold(1));
        doc.move_to(0, false);
        doc.duplicate_lines();
        doc.undo();
        assert!(doc.has_mark(4));
        assert!(doc.is_folded(1));
        doc.move_to(doc.line_to_char(4), false);
        doc.move_lines(true);
        doc.undo();
        assert!(doc.has_mark(4));
        assert!(doc.is_folded(1));
    }
}
