use super::*;
use crate::widgets::{Icon, icon_hint, paint_glyph};

struct Entry {
    key: String,
    name: String,
    kind: &'static str,
    profile: TermProfile,
    term: Option<usize>,
}

pub(super) fn key_of(profile: &TermProfile) -> String {
    if profile.protocol == TermProtocol::Local {
        return "local".into();
    }
    format!("{}|{}", profile.protocol.label(), profile.name.trim())
}

fn launch_row(
    ui: &mut Ui,
    pal: &Palette,
    icon: Icon,
    name: &str,
    kind: &str,
    lit: bool,
) -> egui::Response {
    let (rect, response) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 26.0), Sense::click());
    let hovered = response.hovered();
    if lit || hovered {
        ui.painter().rect_filled(
            rect,
            5.0,
            if hovered {
                pal.surface_hover
            } else {
                pal.surface
            },
        );
    }
    paint_glyph(
        ui.painter(),
        egui::pos2(rect.left() + 14.0, rect.center().y),
        icon,
        if lit || hovered {
            pal.accent
        } else {
            pal.subtext
        },
    );
    let kind_w = if kind.is_empty() { 0.0 } else { 52.0 };
    let clip = Rect::from_min_max(
        egui::pos2(rect.left() + 28.0, rect.top()),
        egui::pos2(rect.right() - 8.0 - kind_w, rect.bottom()),
    );
    ui.painter_at(clip).text(
        egui::pos2(clip.left(), rect.center().y),
        egui::Align2::LEFT_CENTER,
        name,
        FontId::proportional(13.0),
        pal.text,
    );
    if !kind.is_empty() {
        ui.painter().text(
            egui::pos2(rect.right() - 8.0, rect.center().y),
            egui::Align2::RIGHT_CENTER,
            kind,
            FontId::proportional(11.5),
            pal.faint,
        );
    }
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

fn section(ui: &mut Ui, pal: &Palette, text: &str) {
    ui.add_space(4.0);
    ui.label(RichText::new(text).size(11.5).color(pal.faint));
    ui.add_space(1.0);
}

impl ConsolePanel {
    fn entries(&self) -> Vec<Entry> {
        let mut list: Vec<Entry> = self
            .store
            .iter::<TermProfile>()
            .enumerate()
            .map(|(index, p)| Entry {
                key: key_of(p),
                name: p.name.clone(),
                kind: p.protocol.label(),
                profile: p.clone(),
                term: Some(index),
            })
            .collect();
        for host in self
            .store
            .iter::<Profile>()
            .filter(|p| p.protocol == remote::Protocol::Sftp)
        {
            let profile = TermProfile::from_host(host);
            list.push(Entry {
                key: key_of(&profile),
                name: host.name.clone(),
                kind: "SSH",
                profile,
                term: None,
            });
        }
        list.sort_by_cached_key(|e| e.name.to_lowercase());
        list
    }

    pub(super) fn remember(&mut self, profile: &TermProfile) {
        let key = key_of(profile);
        self.recent.retain(|k| *k != key);
        self.recent.insert(0, key);
        self.recent.truncate(6);
    }

    pub(super) fn launcher(
        &mut self,
        ui: &mut Ui,
        pal: &Palette,
        ctx: &egui::Context,
        height: f32,
    ) -> bool {
        let field = ui.add(
            TextEdit::singleline(&mut self.launch_query)
                .hint_text(tr!("Поиск сервера"))
                .margin(egui::Margin::symmetric(8, 4))
                .min_size(egui::vec2(0.0, 24.0))
                .align(egui::Align2::LEFT_CENTER)
                .desired_width(f32::INFINITY),
        );
        if std::mem::take(&mut self.launch_focus) {
            field.request_focus();
        }
        let needle = self.launch_query.trim().to_lowercase();
        let entries = self.entries();
        let matches = |e: &Entry| {
            needle.is_empty()
                || e.name.to_lowercase().contains(&needle)
                || e.profile.host.to_lowercase().contains(&needle)
        };
        let shown: Vec<&Entry> = entries.iter().filter(|e| matches(e)).collect();
        let mut open: Option<TermProfile> = None;
        let mut action = None;
        if field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
            open = shown.first().map(|e| e.profile.clone());
        }
        ui.add_space(4.0);
        let local = tr!("Локальный терминал");
        if (needle.is_empty()
            || local.to_lowercase().contains(&needle)
            || "local".contains(&needle))
            && launch_row(ui, pal, Icon::Desktop, local, "", false)
                .on_hover_text(tf!(
                    "{} на этом компьютере, в папке проекта",
                    "{} on this computer, in the project folder",
                    crate::console::local::program()
                ))
                .clicked()
        {
            open = Some(self.local_profile());
        }
        if needle.is_empty() {
            let recent: Vec<&Entry> = self
                .recent
                .iter()
                .filter_map(|key| entries.iter().find(|e| e.key == *key))
                .take(3)
                .collect();
            if !recent.is_empty() {
                section(ui, pal, tr!("Недавние"));
                for entry in recent {
                    if launch_row(ui, pal, Icon::Server, &entry.name, entry.kind, false).clicked() {
                        open = Some(entry.profile.clone());
                    }
                }
            }
        }
        if !shown.is_empty() {
            section(
                ui,
                pal,
                if needle.is_empty() {
                    tr!("Все серверы (А–Я)")
                } else {
                    tr!("Найдено")
                },
            );
            let room = (ui.max_rect().bottom() - ui.cursor().top() - 52.0).max(52.0);
            ScrollArea::vertical()
                .id_salt("tror_console_launch")
                .max_height(height.min(room))
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    for entry in &shown {
                        let row = launch_row(ui, pal, Icon::Server, &entry.name, entry.kind, false);
                        if row.clicked() {
                            open = Some(entry.profile.clone());
                        }
                        if let Some(index) = entry.term {
                            row.context_menu(|ui| {
                                let id = egui::Id::unique("tror_term_profiles");
                                if let Some(a) =
                                    crate::widgets::profile_menu(ui, pal, id, index, &entry.name)
                                {
                                    action = Some(a);
                                }
                            });
                        } else {
                            row.on_hover_text(tr!("SSH по профилю сервера из панели хостов"));
                        }
                    }
                });
        } else if !needle.is_empty() {
            ui.label(
                RichText::new(tr!("Ничего не найдено"))
                    .small()
                    .color(pal.subtext),
            );
        }
        ui.add_space(4.0);
        ui.separator();
        let mut settings = false;
        ui.horizontal(|ui| {
            if ui.button(tr!("Подключения…")).clicked() {
                settings = true;
            }
            if ui.button(tr!("Добавить консоль…")).clicked() {
                action = Some(crate::widgets::ProfileAction::Add);
            }
        });
        if settings {
            self.open_editor(false);
            return true;
        }
        if let Some(action) = action {
            self.profile_action(action, ctx);
            return true;
        }
        if let Some(profile) = open {
            self.launch_query.clear();
            self.open(profile, ctx);
            return true;
        }
        false
    }

    pub(super) fn empty(&mut self, ui: &mut Ui, rect: Rect, pal: &Palette, ctx: &egui::Context) {
        ui.painter().rect_filled(rect, 0.0, pal.base);
        let width = rect.width().clamp(200.0, 360.0);
        let column = Rect::from_min_size(
            egui::pos2(rect.left() + 16.0, rect.top() + 10.0),
            egui::vec2(width, (rect.height() - 14.0).max(40.0)),
        );
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(column));
        child.label(RichText::new(tr!("Откройте терминал")).color(pal.text));
        child.label(
            RichText::new(tr!(
                "Локальный или SSH на любом сервере из списка подключений."
            ))
            .small()
            .color(pal.subtext),
        );
        child.add_space(6.0);
        let height = (column.height() - 150.0).max(52.0);
        self.launcher(&mut child, pal, ctx, height);
    }

    pub(super) fn find_bar(&mut self, ui: &mut Ui, pal: &Palette) {
        let Some(query) = &mut self.find else {
            return;
        };
        let mut step: Option<bool> = None;
        let mut close = false;
        let mut restart = false;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            let field = ui.add(
                TextEdit::singleline(query)
                    .hint_text(tr!("Найти в выводе"))
                    .margin(egui::Margin::symmetric(8, 3))
                    .desired_width((ui.available_width() - 120.0).clamp(80.0, 280.0)),
            );
            if std::mem::take(&mut self.find_focus) {
                field.request_focus();
                crate::widgets::select_all(ui, field.id, query);
            }
            restart = field.changed();
            if field.lost_focus() {
                let (enter, shift, escape) = ui.input(|i| {
                    (
                        i.key_pressed(egui::Key::Enter),
                        i.modifiers.shift,
                        i.key_pressed(egui::Key::Escape),
                    )
                });
                if enter {
                    step = Some(!shift);
                    self.find_keep = true;
                }
                close |= escape;
            }
            if std::mem::take(&mut self.find_keep) && step.is_none() {
                field.request_focus();
            }
            if icon_hint(ui, pal, Icon::Up, tr!("Выше (Enter)")).clicked() {
                step = Some(true);
            }
            if icon_hint(ui, pal, Icon::Down, tr!("Ниже (Shift+Enter)")).clicked() {
                step = Some(false);
            }
            if self.find_miss {
                ui.label(RichText::new(tr!("не найдено")).small().color(pal.warn));
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if icon_hint(ui, pal, Icon::Close, tr!("Закрыть поиск (Esc)")).clicked()
                {
                    close = true;
                }
            });
        });
        if close {
            self.find = None;
            self.find_miss = false;
            self.focus_active();
            return;
        }
        let query = self.find.clone().unwrap_or_default();
        let Some(session) = self.sessions.get_mut(self.active) else {
            return;
        };
        if restart {
            session.screen.deselect();
            self.find_miss = !query.is_empty() && !session.screen.find(&query, true);
        } else if let Some(older) = step {
            self.find_miss = !session.screen.find(&query, older);
        }
    }

    pub(super) fn status_line(&self, ui: &mut Ui, pal: &Palette) {
        let Some(session) = self.sessions.get(self.active) else {
            return;
        };
        let p = &session.profile;
        let place = match p.protocol {
            TermProtocol::Local => format!(
                "{} · {}",
                p.protocol.label(),
                crate::console::local::program()
            ),
            _ => {
                let user = p.user.trim();
                let at = if user.is_empty() {
                    String::new()
                } else {
                    format!("{user}@")
                };
                if p.host.trim().is_empty() {
                    format!("{} · {}", p.protocol.label(), session.title())
                } else {
                    format!("{} · {at}{}", p.protocol.label(), p.address())
                }
            }
        };
        let (cols, rows) = session.screen.size();
        let state = if session.connected {
            String::new()
        } else if session.shell.is_some() {
            format!("{} · ", tr!("подключение"))
        } else {
            format!("{} · ", tr!("отключено"))
        };
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 12.0;
            ui.add(egui::Label::new(RichText::new(place).size(11.5).color(pal.faint)).truncate());
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(
                    RichText::new(format!("{state}{cols}×{rows} · UTF-8"))
                        .size(11.5)
                        .color(pal.faint),
                );
            });
        });
    }

    pub(super) fn lost_banner(
        ui: &mut Ui,
        pal: &Palette,
        body: Rect,
        status: &str,
        id: u64,
    ) -> bool {
        let label = tr!("Переподключить");
        let font = egui::TextStyle::Button.resolve(ui.style());
        let label_w = ui.fonts_mut(|f| f.layout_no_wrap(label.to_owned(), font, pal.text).size().x)
            + 2.0 * ui.spacing().button_padding.x
            + 8.0;
        let width = (body.width() - 16.0).clamp(label_w + 80.0, 520.0);
        let rect = Rect::from_min_size(
            egui::pos2(body.left() + 8.0, body.bottom() - 40.0),
            egui::vec2(width, 32.0),
        );
        ui.painter().rect_filled(rect, 6.0, pal.crust);
        ui.painter().rect_stroke(
            rect,
            6.0,
            Stroke::new(1.0, pal.warn),
            egui::StrokeKind::Inside,
        );
        paint_glyph(
            ui.painter(),
            egui::pos2(rect.left() + 16.0, rect.center().y),
            Icon::Unplug,
            pal.warn,
        );
        let button = Rect::from_min_size(
            egui::pos2(rect.right() - label_w - 6.0, rect.top() + 4.0),
            egui::vec2(label_w, 24.0),
        );
        let text = if status.is_empty() {
            tr!("Соединение закрыто").to_owned()
        } else {
            let mut chars = status.chars();
            chars
                .next()
                .map(|c| c.to_uppercase().chain(chars).collect())
                .unwrap_or_default()
        };
        let room = (button.left() - 8.0 - (rect.left() + 30.0)).max(20.0);
        let mut job = egui::text::LayoutJob::simple_singleline(
            text.clone(),
            FontId::proportional(12.5),
            pal.text,
        );
        job.wrap = egui::text::TextWrapping::truncate_at_width(room);
        let galley = ui.fonts_mut(|f| f.layout_job(job));
        let elided = galley.elided;
        ui.painter().galley(
            egui::pos2(rect.left() + 30.0, rect.center().y - galley.size().y / 2.0),
            galley,
            pal.text,
        );
        if elided {
            let note = Rect::from_min_max(rect.min, egui::pos2(button.left() - 6.0, rect.bottom()));
            ui.interact(
                note,
                egui::Id::unique(("tror_term_lost_text", id)),
                Sense::hover(),
            )
            .on_hover_text(&text);
        }
        let mut slot = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(button)
                .id_salt(("tror_term_lost", id)),
        );
        slot.add_sized(
            button.size(),
            crate::widgets::primary(label, pal).wrap_mode(egui::TextWrapMode::Extend),
        )
        .clicked()
    }
}
