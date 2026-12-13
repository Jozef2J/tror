use super::*;
pub(in crate::app) mod journal;
mod server;
use crate::widgets::{self, primary};
use similar::{ChangeTag, TextDiff};
use std::collections::BTreeMap;
use std::sync::Arc;

struct History {
    name: String,
    path: Option<PathBuf>,
    versions: Vec<Arc<str>>,
    selected: usize,
}

impl History {
    fn record(&mut self, text: String) {
        if self.versions.last().is_none_or(|v| v.as_ref() != text) {
            if self.versions.len() >= 12 {
                self.versions.remove(1);
            }
            self.versions.push(text.into());
            self.selected = self.versions.len().saturating_sub(2);
        }
    }

    #[cfg(test)]
    fn changed(&self) -> bool {
        self.versions.first() != self.versions.last()
    }
}

#[derive(Default)]
pub(in crate::app) struct Session {
    files: BTreeMap<u64, History>,
    server: server::ServerHistory,
}

fn caption(ui: &mut Ui, pal: &Palette, label: impl Into<String>) {
    ui.label(RichText::new(label).small().color(pal.subtext));
}

fn line(ui: &mut Ui, pal: &Palette, label: &str, tag: &str, selected: bool) -> bool {
    let (rect, res) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 26.0), Sense::click());
    if res.hovered() || selected {
        ui.painter().rect_filled(
            rect,
            4.0,
            if selected {
                pal.selection
            } else {
                pal.surface_hover
            },
        );
    }
    let right = ui.painter().text(
        rect.right_center() - egui::vec2(6.0, 0.0),
        egui::Align2::RIGHT_CENTER,
        tag,
        FontId::proportional(12.0),
        pal.accent,
    );
    let mut clip = rect.shrink2(egui::vec2(6.0, 0.0));
    clip.max.x = (right.left() - 6.0).max(clip.min.x);
    widgets::row_name(ui, clip, label, pal.text);
    res.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, label));
    res.on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(label)
        .clicked()
}

fn changes(ui: &mut Ui, pal: &Palette, before: &str, after: &str) {
    if before == after {
        caption(ui, pal, tr!("Нет изменений"));
        return;
    }
    if before.len() + after.len() > 32000 {
        caption(ui, pal, tr!("Сравнение доступно для небольших файлов"));
        return;
    }
    let diff = TextDiff::from_lines(before, after);
    for v in diff
        .iter_all_changes()
        .filter(|v| v.tag() != ChangeTag::Equal)
        .take(16)
    {
        let (sign, color) = if v.tag() == ChangeTag::Delete {
            ("−", widgets::DANGER)
        } else {
            ("+", widgets::ok_color(ui))
        };
        let text = v.as_str().unwrap_or("").trim_end();
        ui.add(
            egui::Label::new(
                RichText::new(format!("{sign} {text}"))
                    .monospace()
                    .color(color),
            )
            .truncate(),
        )
        .on_hover_text(text);
    }
}

impl Session {
    fn rekey(&mut self, old: u64, new: u64) {
        if let Some(h) = self.files.remove(&old) {
            self.files.insert(new, h);
        }
    }

    pub(in crate::app) fn relocate(&mut self, d: &Document) {
        self.files.remove(&d.id);
        self.opened(d);
    }

    pub(in crate::app) fn opened(&mut self, d: &Document) {
        if d.len_bytes() > 131072 || !d.has_path() {
            return;
        }
        if let Some((&old, _)) = self.files.iter().find(|(_, h)| h.path == d.path) {
            self.rekey(old, d.id);
            self.saved(d);
            return;
        }
        if self.files.len() >= 48 {
            return;
        }
        let name = d.title();
        let lower = name.to_lowercase();
        if lower.starts_with('.')
            || lower.starts_with("id_")
            || lower.ends_with(".pem")
            || lower.ends_with(".key")
            || lower.contains("config")
        {
            return;
        }
        self.files.insert(
            d.id,
            History {
                name,
                path: d.path.clone(),
                selected: 0,
                versions: vec![d.text().into()],
            },
        );
    }

    pub(in crate::app) fn saved(&mut self, d: &Document) {
        if let Some(h) = self.files.get_mut(&d.id) {
            if h.path != d.path || d.len_bytes() > 131072 {
                self.files.remove(&d.id);
            } else {
                h.record(d.text());
            }
        }
    }

    pub(in crate::app) fn ui(
        &mut self,
        ui: &mut Ui,
        pal: &Palette,
        docs: &mut [Document],
        panels: &[RemotePanel],
        active: usize,
        actions: &mut Vec<Action>,
    ) {
        ui.add_space(6.0);
        ScrollArea::vertical()
            .id_salt("file_history")
            .auto_shrink(false)
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                let mut doc = docs.get_mut(active);
                if let Some(d) = doc.as_deref_mut()
                    && d.remote.is_some()
                {
                    self.server.show(ui, pal, d, panels, actions);
                } else {
                    self.server = Default::default();
                    self.history(ui, pal, doc, actions);
                }
            });
    }

    fn history(
        &mut self,
        ui: &mut Ui,
        pal: &Palette,
        doc: Option<&mut Document>,
        actions: &mut Vec<Action>,
    ) {
        let Some((d, h)) = doc.and_then(|d| self.files.get_mut(&d.id).map(|h| (d, h))) else {
            caption(ui, pal, tr!("Откройте небольшой локальный файл."));
            return;
        };
        widgets::title(ui, pal, &h.name);
        caption(ui, pal, tr!("До 12 версий в памяти сеанса"));
        ui.separator();
        for (i, version) in h.versions.iter().enumerate().rev() {
            let name = if i == 0 {
                tr!("Исходная версия").to_string()
            } else {
                tf!("Сохранение №{i}", "Save #{i}")
            };
            if line(ui, pal, &name, &size_label(version.len()), h.selected == i) {
                h.selected = i;
            }
        }
        ui.separator();
        let version = &h.versions[h.selected];
        let current = d.text();
        changes(ui, pal, version, &current);
        if ui
            .add_enabled(
                version.as_ref() != current,
                primary(tr!("Вернуть в редактор"), pal),
            )
            .clicked()
        {
            d.set_text(version);
            actions.push(Action::Goto(d.id, 1));
        }
        caption(
            ui,
            pal,
            tr!("Ctrl+Z отменяет восстановление. Запись после Ctrl+S."),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn journal_counts_only_net_changes() {
        let mut session = Session::default();
        let mut d = Document::empty(14, 1);
        d.path = Some("example.php".into());
        d.set_text("start");
        session.opened(&d);
        assert!(!session.files[&14].changed());
        for i in 1..16 {
            d.set_text(&i.to_string());
            session.saved(&d);
        }
        assert!(session.files[&14].changed());
        assert_eq!(session.files[&14].versions.len(), 12);
        d.id = 15;
        session.opened(&d);
        assert_eq!(session.files.len(), 1);
        d.set_text("start");
        session.saved(&d);
        assert!(!session.files[&15].changed());
    }
}
