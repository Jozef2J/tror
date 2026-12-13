use std::sync::mpsc::Receiver;

use super::*;
use crate::remote::{
    DbKind, DbProfile, Profile, Protocol, Section, Store, TermProfile, TermProtocol,
};
use crate::widgets::{Icon, paint_glyph};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Login {
    Password,
    Key,
    Agent,
}

pub struct Connections {
    store: Store,
    hosts: Vec<Profile>,
    terms: Vec<TermProfile>,
    dbs: Vec<DbProfile>,
    pick: Option<(Section, usize)>,
    query: String,
    reveal: bool,
    more: bool,
    tab: u8,
    login: Option<Login>,
    probe: Option<Receiver<Result<String, String>>>,
    result: Option<Result<String, String>>,
    note: Option<Result<String, String>>,
}

enum Outcome {
    Keep,
    Close,
    Connect(Section, String),
}

fn storage() -> Option<std::path::PathBuf> {
    eframe::storage_dir("Tror").map(|dir| dir.join("connections.json"))
}

fn icon_of(section: Section) -> Icon {
    match section {
        Section::Hosts => Icon::Server,
        Section::Consoles => Icon::Terminal,
        Section::Databases => Icon::Table,
    }
}

fn list_row(
    ui: &mut Ui,
    pal: &Palette,
    icon: Icon,
    name: &str,
    selected: bool,
    production: bool,
) -> egui::Response {
    let (rect, response) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 26.0), Sense::click());
    let hovered = response.hovered();
    if selected {
        ui.painter().rect_filled(rect, 5.0, pal.surface);
    } else if hovered {
        ui.painter().rect_filled(rect, 5.0, pal.crust);
    }
    paint_glyph(
        ui.painter(),
        egui::pos2(rect.left() + 14.0, rect.center().y),
        icon,
        if selected { pal.accent } else { pal.subtext },
    );
    let right = rect.right() - if production { 18.0 } else { 6.0 };
    let clip = Rect::from_min_max(
        egui::pos2(rect.left() + 28.0, rect.top()),
        egui::pos2(right, rect.bottom()),
    );
    let name = if name.trim().is_empty() {
        tr!("без имени")
    } else {
        name
    };
    ui.painter_at(clip).text(
        egui::pos2(clip.left(), rect.center().y),
        egui::Align2::LEFT_CENTER,
        name,
        FontId::proportional(13.0),
        if selected { pal.text } else { pal.subtext },
    );
    if production {
        ui.painter().circle_filled(
            egui::pos2(rect.right() - 10.0, rect.center().y),
            3.5,
            pal.warn,
        );
    }
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

fn segments<T: PartialEq + Copy>(ui: &mut Ui, value: &mut T, options: &[(T, &str)]) -> bool {
    let mut changed = false;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 2.0;
        for (option, label) in options {
            if ui.selectable_label(*value == *option, *label).clicked() && *value != *option {
                *value = *option;
                changed = true;
            }
        }
    });
    changed
}

fn secret(ui: &mut Ui, pal: &Palette, text: &mut String, reveal: &mut bool, hint: &str, wide: f32) {
    ui.horizontal(|ui| {
        ui.add(
            TextEdit::singleline(text)
                .password(!*reveal)
                .hint_text(hint)
                .desired_width(wide - 34.0),
        );
        let eye = if *reveal { Icon::EyeOff } else { Icon::Eye };
        let hint = if *reveal {
            tr!("Скрыть")
        } else {
            tr!("Показать")
        };
        if crate::widgets::icon_hint(ui, pal, eye, hint).clicked() {
            *reveal = !*reveal;
        }
    });
}

fn key_rows(
    ui: &mut Ui,
    pal: &Palette,
    key_file: &mut String,
    passphrase: &mut String,
    reveal: &mut bool,
    wide: f32,
) {
    ui.label(tr!("Файл ключа"));
    ui.horizontal(|ui| {
        ui.add(
            TextEdit::singleline(key_file)
                .hint_text("RSA, ECDSA, Ed25519, .ppk")
                .desired_width(wide - 78.0),
        );
        if ui.button(tr!("Обзор…")).clicked()
            && let Some(file) = crate::system::picker::files().pick_file()
        {
            *key_file = file.display().to_string();
        }
    });
    ui.end_row();
    if !key_file.trim().is_empty() {
        ui.label("");
        match crate::remote::key_kind(key_file) {
            Ok(kind) => ui.label(
                RichText::new(tf!("ключ: {kind}", "key: {kind}"))
                    .small()
                    .color(pal.subtext),
            ),
            Err(e) => ui.label(RichText::new(e).small().color(pal.warn)),
        };
        ui.end_row();
    }
    ui.label(tr!("Парольная фраза"));
    secret(ui, pal, passphrase, reveal, tr!("если ключ защищён"), wide);
    ui.end_row();
}

impl Connections {
    pub fn open(request: crate::remote::EditRequest) -> Self {
        let store = Store::load(storage());
        let mut window = Self {
            hosts: store.drafts::<Profile>(),
            terms: store.drafts::<TermProfile>(),
            dbs: store.drafts::<DbProfile>(),
            store,
            pick: None,
            query: String::new(),
            reveal: false,
            more: false,
            tab: 0,
            login: None,
            probe: None,
            result: None,
            note: None,
        };
        if request.new {
            window.add(request.section);
        } else {
            let index = request
                .name
                .as_deref()
                .and_then(|name| match request.section {
                    Section::Hosts => window.hosts.iter().position(|p| p.name == name),
                    Section::Consoles => window.terms.iter().position(|p| p.name == name),
                    Section::Databases => window.dbs.iter().position(|p| p.name == name),
                });
            let fallback = (window.count(request.section) > 0).then_some(0);
            window.pick = index.or(fallback).map(|i| (request.section, i));
        }
        window
    }

    fn count(&self, section: Section) -> usize {
        match section {
            Section::Hosts => self.hosts.len(),
            Section::Consoles => self.terms.len(),
            Section::Databases => self.dbs.len(),
        }
    }

    fn name(&self, section: Section, index: usize) -> (String, String, bool) {
        match section {
            Section::Hosts => self
                .hosts
                .get(index)
                .map(|p| (p.name.clone(), p.host.clone(), p.production)),
            Section::Consoles => self
                .terms
                .get(index)
                .map(|p| (p.name.clone(), p.host.clone(), false)),
            Section::Databases => self
                .dbs
                .get(index)
                .map(|p| (p.name.clone(), p.host.clone(), p.production)),
        }
        .unwrap_or_default()
    }

    fn select(&mut self, pick: Option<(Section, usize)>) {
        if self.pick != pick {
            self.pick = pick;
            self.result = None;
            self.probe = None;
            self.login = None;
        }
    }

    fn add(&mut self, section: Section) {
        let index = match section {
            Section::Hosts => {
                self.hosts.push(Profile::new(tf!(
                    "Сервер {}",
                    "Server {}",
                    self.hosts.len() + 1
                )));
                self.hosts.len() - 1
            }
            Section::Consoles => {
                self.terms.push(TermProfile {
                    name: tf!("Консоль {}", "Console {}", self.terms.len() + 1),
                    ..Default::default()
                });
                self.terms.len() - 1
            }
            Section::Databases => {
                self.dbs.push(DbProfile {
                    name: tf!("База {}", "Database {}", self.dbs.len() + 1),
                    ..Default::default()
                });
                self.dbs.len() - 1
            }
        };
        self.select(Some((section, index)));
    }

    fn duplicate(&mut self, section: Section, index: usize) {
        let copy = |name: &str| tf!("{name} (копия)", "{name} (copy)");
        let at = match section {
            Section::Hosts => {
                let Some(mut p) = self.hosts.get(index).cloned() else {
                    return;
                };
                p.name = copy(&p.name);
                self.hosts.push(p);
                self.hosts.len() - 1
            }
            Section::Consoles => {
                let Some(mut p) = self.terms.get(index).cloned() else {
                    return;
                };
                p.name = copy(&p.name);
                self.terms.push(p);
                self.terms.len() - 1
            }
            Section::Databases => {
                let Some(mut p) = self.dbs.get(index).cloned() else {
                    return;
                };
                p.name = copy(&p.name);
                self.dbs.push(p);
                self.dbs.len() - 1
            }
        };
        self.select(Some((section, at)));
    }

    fn remove(&mut self, section: Section, index: usize) {
        match section {
            Section::Hosts if index < self.hosts.len() => drop(self.hosts.remove(index)),
            Section::Consoles if index < self.terms.len() => drop(self.terms.remove(index)),
            Section::Databases if index < self.dbs.len() => drop(self.dbs.remove(index)),
            _ => return,
        }
        let left = self.count(section);
        self.select((left > 0).then(|| (section, index.min(left - 1))));
    }

    fn list(&mut self, ui: &mut Ui, pal: &Palette) {
        ui.add(
            TextEdit::singleline(&mut self.query)
                .hint_text(tr!("Поиск"))
                .margin(egui::Margin::symmetric(8, 4))
                .desired_width(f32::INFINITY),
        );
        let needle = self.query.trim().to_lowercase();
        let mut pick = None;
        let mut add = None;
        let mut dup = None;
        let mut remove = None;
        let height = (ui.ctx().content_rect().height() - 290.0).clamp(120.0, 520.0);
        ScrollArea::vertical()
            .id_salt("tror_connections_list")
            .max_height(height)
            .auto_shrink([false, true])
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                for (section, title) in [
                    (Section::Hosts, tr!("Серверы")),
                    (Section::Consoles, tr!("Только консоль")),
                    (Section::Databases, tr!("Базы данных")),
                ] {
                    let count = self.count(section);
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(format!("{title} · {count}"))
                                .size(11.5)
                                .color(pal.faint),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let hint = match section {
                                Section::Hosts => tr!("Добавить сервер (SFTP, FTP)"),
                                Section::Consoles => tr!("Добавить консоль (SSH, Telnet, Mosh)"),
                                Section::Databases => tr!("Добавить базу данных"),
                            };
                            if crate::widgets::plus_button(ui, pal, egui::vec2(20.0, 18.0))
                                .on_hover_text(hint)
                                .clicked()
                            {
                                add = Some(section);
                            }
                        });
                    });
                    let mut order: Vec<(usize, String, String, bool)> = (0..count)
                        .map(|i| {
                            let (name, host, production) = self.name(section, i);
                            (i, name, host, production)
                        })
                        .filter(|(_, name, host, _)| {
                            needle.is_empty()
                                || name.to_lowercase().contains(&needle)
                                || host.to_lowercase().contains(&needle)
                        })
                        .collect();
                    order.sort_by_cached_key(|(_, name, _, _)| name.to_lowercase());
                    for (index, name, _, production) in order {
                        let selected = self.pick == Some((section, index));
                        let row = list_row(ui, pal, icon_of(section), &name, selected, production);
                        if row.clicked() {
                            pick = Some((section, index));
                        }
                        row.context_menu(|ui| {
                            if ui.button(tr!("Дублировать")).clicked() {
                                dup = Some((section, index));
                                ui.close();
                            }
                            if ui.button(tr!("Удалить")).clicked() {
                                remove = Some((section, index));
                                ui.close();
                            }
                        });
                    }
                }
            });
        ui.add_space(6.0);
        ui.menu_button(tr!("Импорт…"), |ui| self.import_menu(ui))
            .response
            .on_hover_text(tr!("Импорт серверов из FileZilla и WinSCP"));
        if let Some(note) = &self.note {
            let (text, color) = match note {
                Ok(text) => (text.as_str(), crate::widgets::ok_color(ui)),
                Err(text) => (text.as_str(), pal.warn),
            };
            ui.add(egui::Label::new(RichText::new(text).small().color(color)).wrap());
        }
        if let Some(pick) = pick {
            self.select(Some(pick));
        }
        if let Some(section) = add {
            self.add(section);
        }
        if let Some((section, index)) = dup {
            self.duplicate(section, index);
        }
        if let Some((section, index)) = remove {
            self.remove(section, index);
        }
    }

    fn import_menu(&mut self, ui: &mut Ui) {
        use crate::remote::import;
        let mut found = None;
        if let Some(path) = import::filezilla_file() {
            if ui.button(tr!("Из FileZilla")).clicked() {
                found = Some(std::fs::read_to_string(path).map(|t| import::filezilla(&t)));
            }
        } else if ui
            .button(tr!("Из файла FileZilla (sitemanager.xml)…"))
            .clicked()
            && let Some(path) = crate::system::picker::files()
                .add_filter("XML", &["xml"])
                .pick_file()
        {
            found = Some(std::fs::read_to_string(path).map(|t| import::filezilla(&t)));
        }
        if cfg!(windows) && ui.button(tr!("Из WinSCP")).clicked() {
            found = Some(Ok(import::winscp(&import::winscp_sessions())));
        }
        if ui.button(tr!("Из файла WinSCP.ini…")).clicked()
            && let Some(path) = crate::system::picker::files()
                .add_filter("INI", &["ini"])
                .pick_file()
        {
            found = Some(
                std::fs::read_to_string(path).map(|t| import::winscp(&import::winscp_ini(&t))),
            );
        }
        let Some(found) = found else {
            return;
        };
        ui.close();
        self.note = Some(match found {
            Ok(list) => {
                let added = import::merge(&mut self.hosts, list);
                if added == 0 {
                    Err(tr!("Новых подключений не найдено").to_owned())
                } else {
                    self.select(Some((Section::Hosts, self.hosts.len() - 1)));
                    Ok(tf!(
                        "Добавлено подключений: {added}. Проверьте их и нажмите «Сохранить».",
                        "Connections added: {added}. Check them and press \"Save\"."
                    ))
                }
            }
            Err(e) => Err(e.to_string()),
        });
    }

    fn header(&mut self, ui: &mut Ui, pal: &Palette, section: Section, name: &str) -> bool {
        let mut test = false;
        ui.horizontal(|ui| {
            let (rect, _) = ui.allocate_exact_size(egui::vec2(22.0, 22.0), Sense::hover());
            paint_glyph(ui.painter(), rect.center(), icon_of(section), pal.accent);
            let name = if name.trim().is_empty() {
                tr!("без имени")
            } else {
                name
            };
            ui.label(RichText::new(name).size(15.0).color(pal.text));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if self.probe.is_some() {
                    ui.spinner();
                    ui.label(RichText::new(tr!("проверка…")).small().color(pal.subtext));
                } else {
                    if ui
                        .button(tr!("Проверить"))
                        .on_hover_text(tr!("Проверить подключение"))
                        .clicked()
                    {
                        test = true;
                    }
                    if let Some(result) = &self.result {
                        let (text, color) = match result {
                            Ok(text) => (
                                tf!("Работает: {text}", "Works: {text}"),
                                crate::widgets::ok_color(ui),
                            ),
                            Err(_) => (tr!("Не удалось подключиться").to_owned(), pal.warn),
                        };
                        ui.add(
                            egui::Label::new(RichText::new(text).small().color(color)).truncate(),
                        );
                    }
                }
            });
        });
        if let Some(Err(e)) = &self.result {
            ui.label(RichText::new(e).small().color(pal.warn));
        }
        ui.add_space(6.0);
        test
    }

    fn login_rows(
        ui: &mut Ui,
        login: &mut Option<Login>,
        password: &mut String,
        key_file: &mut String,
        passphrase: &mut String,
    ) {
        let mut mode = login.unwrap_or(if !key_file.trim().is_empty() {
            Login::Key
        } else {
            Login::Password
        });
        ui.label(tr!("Вход"));
        if segments(
            ui,
            &mut mode,
            &[
                (Login::Password, tr!("Пароль")),
                (Login::Key, tr!("Ключ")),
                (Login::Agent, "ssh-agent"),
            ],
        ) {
            match mode {
                Login::Password => {
                    key_file.clear();
                    passphrase.clear();
                }
                Login::Agent => {
                    key_file.clear();
                    passphrase.clear();
                    password.clear();
                }
                Login::Key => {}
            }
            *login = Some(mode);
        }
        ui.end_row();
    }

    fn host_form(&mut self, ui: &mut Ui, pal: &Palette, index: usize) {
        let wide = 330.0;
        let tunnels: Vec<String> = {
            let name = self
                .hosts
                .get(index)
                .map(|p| p.name.clone())
                .unwrap_or_default();
            self.dbs
                .iter()
                .filter(|d| d.tunnel == name && !name.is_empty())
                .map(|d| format!("{} · {}", d.name, d.kind.label()))
                .collect()
        };
        let jumps: Vec<String> = self
            .hosts
            .iter()
            .enumerate()
            .filter(|(i, h)| {
                *i != index && h.protocol == Protocol::Sftp && !h.name.trim().is_empty()
            })
            .map(|(_, h)| h.name.clone())
            .collect();
        let Some(p) = self.hosts.get_mut(index) else {
            return;
        };
        egui::Grid::new("tror_connections_host_head")
            .num_columns(2)
            .spacing([12.0, 8.0])
            .min_col_width(LABEL_W)
            .show(ui, |ui| {
                ui.label(tr!("Название"));
                ui.add(TextEdit::singleline(&mut p.name).desired_width(wide));
                ui.end_row();
                ui.label(tr!("Протокол"));
                let mut protocol = p.protocol;
                let options: Vec<(Protocol, &str)> =
                    Protocol::ALL.iter().map(|&x| (x, x.label())).collect();
                if segments(ui, &mut protocol, &options) {
                    if p.port == p.protocol.default_port() {
                        p.port = protocol.default_port();
                    }
                    p.protocol = protocol;
                }
                ui.end_row();
            });
        ui.add_space(8.0);
        tab_bar(
            ui,
            pal,
            &mut self.tab,
            &[
                tr!("Подключение"),
                tr!("Сопоставления"),
                tr!("Дополнительно"),
            ],
        );
        ui.add_space(8.0);
        match self.tab {
            1 => mapping_tab(ui, pal, p, wide),
            2 => advanced_tab(ui, pal, p, &jumps, &tunnels, wide),
            _ => {
                let reveal = &mut self.reveal;
                let login = &mut self.login;
                connection_tab(ui, pal, p, login, reveal, wide);
            }
        }
    }

    fn term_form(&mut self, ui: &mut Ui, pal: &Palette, index: usize) {
        let wide = 330.0;
        let jumps: Vec<String> = self
            .hosts
            .iter()
            .filter(|h| h.protocol == Protocol::Sftp && !h.name.trim().is_empty())
            .map(|h| h.name.clone())
            .collect();
        let Some(p) = self.terms.get_mut(index) else {
            return;
        };
        let reveal = &mut self.reveal;
        let login = &mut self.login;
        egui::Grid::new("tror_connections_term")
            .num_columns(2)
            .spacing([12.0, 8.0])
            .show(ui, |ui| {
                ui.label(tr!("Название"));
                ui.add(TextEdit::singleline(&mut p.name).desired_width(wide));
                ui.end_row();
                ui.label(tr!("Протокол"));
                let mut protocol = p.protocol;
                let options: Vec<(TermProtocol, &str)> =
                    TermProtocol::ALL.iter().map(|&x| (x, x.label())).collect();
                if segments(ui, &mut protocol, &options) {
                    if p.port == p.protocol.default_port() {
                        p.port = protocol.default_port();
                    }
                    p.protocol = protocol;
                }
                ui.end_row();
                ui.label(tr!("Сервер"));
                ui.horizontal(|ui| {
                    ui.add(
                        TextEdit::singleline(&mut p.host)
                            .hint_text("example.org")
                            .desired_width(wide - 70.0),
                    );
                    crate::widgets::port_field(ui, &mut p.port, 60.0).on_hover_text(tr!("Порт"));
                });
                ui.end_row();
                ui.label(tr!("Пользователь"));
                ui.add(TextEdit::singleline(&mut p.user).desired_width(wide));
                ui.end_row();
                let keys = p.protocol != TermProtocol::Telnet;
                if keys {
                    Self::login_rows(
                        ui,
                        login,
                        &mut p.password,
                        &mut p.key_file,
                        &mut p.passphrase,
                    );
                }
                let mode = login.unwrap_or(if p.key_file.trim().is_empty() {
                    Login::Password
                } else {
                    Login::Key
                });
                match (keys, mode) {
                    (true, Login::Agent) => {
                        p.ask_password = false;
                        ui.label("");
                        ui.label(
                            RichText::new(tr!(
                                "Ключи из ssh-agent (на Windows — Pageant или OpenSSH Agent)."
                            ))
                            .small()
                            .color(pal.subtext),
                        );
                        ui.end_row();
                    }
                    (true, Login::Key) => {
                        p.ask_password = false;
                        key_rows(ui, pal, &mut p.key_file, &mut p.passphrase, reveal, wide)
                    }
                    (true, _) => {
                        password_rows(ui, pal, &mut p.password, &mut p.ask_password, reveal, wide)
                    }
                    _ => {
                        p.ask_password = false;
                        ui.label(tr!("Пароль"));
                        secret(ui, pal, &mut p.password, reveal, "", wide);
                        ui.end_row();
                    }
                }
                if keys {
                    jump_row(ui, &mut p.jump, &jumps, wide);
                }
                if p.protocol == TermProtocol::Mosh {
                    ui.label("mosh-server");
                    ui.add(
                        TextEdit::singleline(&mut p.mosh_server)
                            .hint_text("mosh-server")
                            .desired_width(wide),
                    );
                    ui.end_row();
                    ui.label(tr!("Порты UDP"));
                    ui.add(
                        TextEdit::singleline(&mut p.mosh_ports)
                            .hint_text("60000:61000")
                            .desired_width(wide),
                    );
                    ui.end_row();
                }
                if p.protocol == TermProtocol::Ssh {
                    ui.label(tr!("Команда при входе"));
                    ui.add(
                        TextEdit::singleline(&mut p.startup)
                            .hint_text(tr!("например: cd /var/www && ls"))
                            .desired_width(wide),
                    );
                    ui.end_row();
                }
            });
        ui.add_space(6.0);
        if egui::CollapsingHeader::new(tr!("Дополнительно"))
            .id_salt("tror_connections_more")
            .open(Some(self.more))
            .show(ui, |ui| {
                egui::Grid::new("tror_connections_term_more")
                    .num_columns(2)
                    .spacing([12.0, 8.0])
                    .show(ui, |ui| {
                        crate::widgets::appearance_rows(
                            ui,
                            pal,
                            &mut p.theme,
                            &mut p.font,
                            &mut p.font_size,
                            wide,
                        );
                    });
            })
            .header_response
            .clicked()
        {
            self.more = !self.more;
        }
        ui.add_space(4.0);
        let note = match p.protocol {
            TermProtocol::Ssh => tr!(
                "Вход по паролю, по ключу (RSA, ECDSA, Ed25519, PuTTY .ppk) или через ssh-agent."
            ),
            TermProtocol::Telnet => tr!(
                "Telnet передаёт всё, включая пароль, без шифрования — используйте его для сетевого оборудования в своей сети. Имя и пароль, если указаны, вводятся сами в ответ на приглашение входа."
            ),
            TermProtocol::Local => "",
            TermProtocol::Mosh => tr!(
                "Mosh входит по SSH, запускает на сервере mosh-server и дальше работает по UDP: сеанс переживает обрывы, смену сети и сон ноутбука. На сервере должен быть установлен mosh, а порты UDP 60000–61000 — открыты."
            ),
        };
        let color = if p.protocol == TermProtocol::Telnet {
            pal.warn
        } else {
            pal.subtext
        };
        ui.label(RichText::new(note).small().color(color));
    }

    fn db_form(&mut self, ui: &mut Ui, pal: &Palette, index: usize) {
        let wide = 330.0;
        let hosts: Vec<String> = self
            .hosts
            .iter()
            .filter(|h| h.protocol == Protocol::Sftp)
            .map(|h| h.name.clone())
            .collect();
        let Some(p) = self.dbs.get_mut(index) else {
            return;
        };
        let reveal = &mut self.reveal;
        egui::Grid::new("tror_connections_db")
            .num_columns(2)
            .spacing([12.0, 8.0])
            .show(ui, |ui| {
                ui.label(tr!("Название"));
                ui.add(TextEdit::singleline(&mut p.name).desired_width(wide));
                ui.end_row();
                ui.label(tr!("Тип"));
                let mut kind = p.kind;
                if segments(
                    ui,
                    &mut kind,
                    &[
                        (DbKind::MySql, DbKind::MySql.label()),
                        (DbKind::Postgres, DbKind::Postgres.label()),
                        (DbKind::Sqlite, DbKind::Sqlite.label()),
                    ],
                ) {
                    if p.port == p.kind.default_port() {
                        p.port = kind.default_port();
                    }
                    p.kind = kind;
                }
                ui.end_row();
                if p.kind == DbKind::Sqlite {
                    ui.label(tr!("Файл базы"));
                    ui.horizontal(|ui| {
                        ui.add(TextEdit::singleline(&mut p.file).desired_width(wide - 78.0));
                        if ui.button(tr!("Обзор…")).clicked()
                            && let Some(file) = crate::system::picker::files()
                                .add_filter("SQLite", &["db", "sqlite", "sqlite3", "db3"])
                                .add_filter(tr!("Все файлы"), &["*"])
                                .pick_file()
                        {
                            p.file = file.display().to_string();
                        }
                    });
                    ui.end_row();
                    return;
                }
                ui.label(tr!("Туннель через SSH"));
                egui::ComboBox::from_id_salt("tror_connections_tunnel")
                    .width(wide)
                    .selected_text(if p.tunnel.is_empty() {
                        tr!("нет, подключаться напрямую")
                    } else {
                        p.tunnel.as_str()
                    })
                    .show_ui(ui, |ui| {
                        ui.selectable_value(
                            &mut p.tunnel,
                            String::new(),
                            tr!("нет, подключаться напрямую"),
                        );
                        for host in &hosts {
                            ui.selectable_value(&mut p.tunnel, host.clone(), host.as_str());
                        }
                    });
                ui.end_row();
                ui.label(if p.tunnel.is_empty() {
                    tr!("Сервер")
                } else {
                    tr!("Сервер (со стороны хоста)")
                });
                ui.horizontal(|ui| {
                    ui.add(
                        TextEdit::singleline(&mut p.host)
                            .hint_text("127.0.0.1")
                            .desired_width(wide - 70.0),
                    );
                    crate::widgets::port_field(ui, &mut p.port, 60.0).on_hover_text(tr!("Порт"));
                });
                ui.end_row();
                ui.label(tr!("Пользователь"));
                ui.add(TextEdit::singleline(&mut p.user).desired_width(wide));
                ui.end_row();
                ui.label(tr!("Пароль"));
                secret(ui, pal, &mut p.password, reveal, "", wide);
                ui.end_row();
                ui.label(tr!("База"));
                ui.add(
                    TextEdit::singleline(&mut p.database)
                        .hint_text(tr!("необязательно"))
                        .desired_width(wide),
                );
                ui.end_row();
                ui.label(tr!("Шифрование TLS"));
                ui.vertical(|ui| {
                    ui.checkbox(&mut p.tls, tr!("Подключаться по TLS"));
                    if p.tls {
                        ui.checkbox(
                            &mut p.tls_any_cert,
                            tr!("Принимать любой сертификат (самоподписанный)"),
                        );
                    }
                });
                ui.end_row();
            });
        ui.add_space(6.0);
        ui.separator();
        ui.checkbox(&mut p.production, tr!("Рабочая база (PROD)"));
        ui.indent("db_production_hint", |ui| {
            ui.label(RichText::new(tr!("Запрашивать подтверждение перед выполнением SQL из редактора.")).small().color(pal.subtext));
        });
        ui.add_space(6.0);
        ui.checkbox(&mut p.read_only, tr!("Только просмотр"));
        ui.indent("db_view_hint", |ui| {
            ui.label(RichText::new(tr!("Доступны таблицы, структура и поиск. Ручной SQL, импорт и изменения отключены.")).small().color(pal.subtext));
        });
        ui.add_space(6.0);
        let note = if p.kind == DbKind::Sqlite && p.read_only {
            tr!("Для просмотра выберите существующий файл SQLite.").to_owned()
        } else if p.kind == DbKind::Sqlite {
            tr!("Файл SQLite открывается напрямую с этого компьютера. Если файла нет, он будет создан.").to_owned()
        } else if p.tunnel.is_empty() {
            tr!("Туннель через SSH нужен, когда база принимает подключения только с самого сервера — так устроен почти любой хостинг. Выберите SFTP-сервер из раздела «Серверы»: программа зайдёт на него по SSH и уже оттуда подключится к базе.").to_owned()
        } else {
            tf!(
                "Программа зайдёт на выбранный сервер по SSH и подключится к базе оттуда. В поле «Сервер» укажите адрес базы так, как его видит сам сервер — обычно 127.0.0.1, порт {}.",
                "The program will log in to the chosen server over SSH and connect to the database from there. In the \"Server\" field enter the database address as the server itself sees it — usually 127.0.0.1, port {}.",
                p.kind.default_port()
            )
        };
        ui.label(RichText::new(note).small().color(pal.subtext));
    }

    fn test(&mut self, ctx: &egui::Context) {
        let Some((section, index)) = self.pick else {
            return;
        };
        let repaint = ctx.clone();
        self.result = None;
        self.probe = match section {
            Section::Hosts => self.hosts.get(index).cloned().map(|p| {
                let known = self
                    .store
                    .known_host(&format!("{}:{}", p.host.trim(), p.port));
                crate::remote::probe(move || {
                    let result = crate::remote::test(&p, known);
                    repaint.request_repaint();
                    result
                })
            }),
            Section::Consoles => self.terms.get(index).cloned().map(|p| {
                let known = self.store.known_host(&p.address());
                crate::remote::probe(move || {
                    let result = crate::console::test_terminal(&p, known);
                    repaint.request_repaint();
                    result
                })
            }),
            Section::Databases => self.dbs.get(index).cloned().map(|p| {
                let ssh = (!p.tunnel.is_empty() && p.kind != DbKind::Sqlite)
                    .then(|| {
                        let host = self.hosts.iter().find(|h| h.name == p.tunnel)?.clone();
                        let key =
                            self.store
                                .known_host(&format!("{}:{}", host.host.trim(), host.port));
                        Some((host, key))
                    })
                    .flatten();
                crate::remote::probe(move || {
                    let result = crate::db::test_profile(p, ssh);
                    repaint.request_repaint();
                    result
                })
            }),
        };
    }

    fn save(&mut self) -> Result<(), String> {
        let empty_host = match self.pick {
            Some((Section::Hosts, i)) => self.hosts.get(i).is_some_and(|p| {
                p.host.trim().is_empty() && !self.store.iter::<Profile>().any(|q| q == p)
            }),
            Some((Section::Consoles, i)) => self.terms.get(i).is_some_and(|p| {
                p.host.trim().is_empty() && !self.store.iter::<TermProfile>().any(|q| q == p)
            }),
            _ => false,
        };
        if empty_host {
            return Err(tr!("Укажите сервер").into());
        }
        let store = &self.store;
        self.hosts
            .retain(|p| !p.host.trim().is_empty() || store.iter::<Profile>().any(|q| q == p));
        self.terms
            .retain(|p| !p.host.trim().is_empty() || store.iter::<TermProfile>().any(|q| q == p));
        self.store.replace(self.hosts.clone())?;
        self.store.replace(self.terms.clone())?;
        self.store.replace(self.dbs.clone())
    }

    fn show(&mut self, ctx: &egui::Context, pal: &Palette) -> Outcome {
        if let Some(rx) = &self.probe
            && let Ok(result) = rx.try_recv()
        {
            self.result = Some(result);
            self.probe = None;
        }
        let mut outcome = Outcome::Keep;
        let mut test = false;
        let mut save = false;
        let mut connect = false;
        let modal = crate::widgets::dialog("tror_connections", pal).show(ctx, |ui| {
            ui.set_width(780.0);
            crate::widgets::title(ui, pal, tr!("Подключения"));
            ui.add_space(8.0);
            ui.horizontal_top(|ui| {
                ui.vertical(|ui| {
                    ui.set_width(210.0);
                    self.list(ui, pal);
                });
                ui.add_space(16.0);
                ui.vertical(|ui| {
                    ui.set_width(530.0);
                    let height = (ui.ctx().content_rect().height() - 200.0).clamp(160.0, 600.0);
                    ui.set_min_height(height);
                    ScrollArea::vertical()
                        .id_salt("tror_connections_form")
                        .max_height(height)
                        .auto_shrink([false, true])
                        .show(ui, |ui| match self.pick {
                            None => {
                                ui.add_space(20.0);
                                ui.label(
                                    RichText::new(tr!(
                                        "Выберите подключение слева или добавьте новое кнопкой «+»."
                                    ))
                                    .color(pal.subtext),
                                );
                            }
                            Some((section, index)) => {
                                let (name, _, _) = self.name(section, index);
                                test = self.header(ui, pal, section, &name);
                                match section {
                                    Section::Hosts => self.host_form(ui, pal, index),
                                    Section::Consoles => self.term_form(ui, pal, index),
                                    Section::Databases => self.db_form(ui, pal, index),
                                }
                            }
                        });
                });
            });
            ui.add_space(8.0);
            ui.separator();
            ui.horizontal(|ui| {
                let vault = if crate::remote::vault::in_file() {
                    tr!("Пароли хранятся в файле подключений в замаскированном виде")
                } else {
                    tr!("Пароли хранятся в хранилище системы")
                };
                ui.label(RichText::new(vault).small().color(pal.faint));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if self.pick.is_some()
                        && crate::widgets::dialog_button(
                            ui,
                            pal,
                            tr!("Сохранить и подключить"),
                            true,
                        )
                    {
                        save = true;
                        connect = true;
                    }
                    if crate::widgets::dialog_button(ui, pal, tr!("Сохранить"), false) {
                        save = true;
                    }
                    if crate::widgets::dialog_button(ui, pal, tr!("Отмена"), false) {
                        outcome = Outcome::Close;
                    }
                });
            });
        });
        if test {
            self.test(ctx);
        }
        if save {
            let target = self
                .pick
                .map(|(section, index)| (section, self.name(section, index).0));
            match self.save() {
                Ok(()) => {
                    outcome = match target {
                        Some((section, name)) if connect => Outcome::Connect(section, name),
                        _ => Outcome::Close,
                    };
                }
                Err(e) => self.result = Some(Err(e)),
            }
        } else if modal.should_close() {
            outcome = Outcome::Close;
        }
        outcome
    }
}

impl TrorApp {
    pub(super) fn connections_modal(&mut self, ctx: &egui::Context, pal: &Palette) {
        if let Some(request) = crate::remote::asked_editor() {
            self.connections = Some(Connections::open(request));
        }
        let Some(window) = &mut self.connections else {
            return;
        };
        match window.show(ctx, pal) {
            Outcome::Keep => {}
            Outcome::Close => self.connections = None,
            Outcome::Connect(section, name) => {
                self.connections = None;
                match section {
                    Section::Hosts => {
                        if let Some(panel) = self.remotes.first_mut() {
                            panel.connect_named(ctx, &name);
                        }
                        self.settings.show_attached(&mut self.dock, Pane::hosts(0));
                    }
                    Section::Consoles => {
                        self.console.open_named(ctx, &name);
                        self.settings.show_attached(&mut self.dock, Pane::Console);
                    }
                    Section::Databases => {
                        self.db.connect_named(ctx, &name);
                        self.settings.show_attached(&mut self.dock, Pane::Db);
                    }
                }
            }
        }
    }
}

const LABEL_W: f32 = 150.0;

fn tab_bar(ui: &mut Ui, pal: &Palette, tab: &mut u8, labels: &[&str]) {
    let top = ui.cursor().top();
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 18.0;
        for (i, label) in labels.iter().enumerate() {
            let on = *tab as usize == i;
            let text = RichText::new(*label).color(if on { pal.text } else { pal.subtext });
            let response = ui
                .add(egui::Label::new(text).sense(egui::Sense::click()))
                .on_hover_cursor(egui::CursorIcon::PointingHand);
            if on {
                let r = response.rect;
                ui.painter().hline(
                    r.x_range(),
                    r.bottom() + 5.0,
                    egui::Stroke::new(2.0, pal.accent),
                );
            }
            if response.clicked() {
                *tab = i as u8;
            }
        }
    });
    let line = ui.cursor().top().max(top + 22.0);
    ui.painter().hline(
        ui.max_rect().x_range(),
        line + 1.0,
        egui::Stroke::new(1.0, pal.border),
    );
    ui.add_space(4.0);
}

fn connection_tab(
    ui: &mut Ui,
    pal: &Palette,
    p: &mut Profile,
    login: &mut Option<Login>,
    reveal: &mut bool,
    wide: f32,
) {
    egui::Grid::new("tror_connections_host")
        .num_columns(2)
        .spacing([12.0, 8.0])
        .min_col_width(LABEL_W)
        .show(ui, |ui| {
            ui.label(tr!("Сервер"));
            ui.horizontal(|ui| {
                ui.add(
                    TextEdit::singleline(&mut p.host)
                        .hint_text("example.org")
                        .desired_width(wide - 70.0),
                );
                crate::widgets::port_field(ui, &mut p.port, 60.0).on_hover_text(tr!("Порт"));
            });
            ui.end_row();
            ui.label(tr!("Пользователь"));
            ui.add(TextEdit::singleline(&mut p.user).desired_width(wide));
            ui.end_row();
            if p.protocol == Protocol::Sftp {
                Connections::login_rows(
                    ui,
                    login,
                    &mut p.password,
                    &mut p.key_file,
                    &mut p.passphrase,
                );
            }
            let mode = login.unwrap_or(if p.key_file.trim().is_empty() {
                Login::Password
            } else {
                Login::Key
            });
            match (p.protocol == Protocol::Sftp, mode) {
                (true, Login::Agent) => {
                    p.ask_password = false;
                    ui.label("");
                    ui.label(
                        RichText::new(tr!(
                            "Ключи из ssh-agent (на Windows — Pageant или OpenSSH Agent)."
                        ))
                        .small()
                        .color(pal.subtext),
                    );
                    ui.end_row();
                }
                (true, Login::Key) => {
                    p.ask_password = false;
                    key_rows(ui, pal, &mut p.key_file, &mut p.passphrase, reveal, wide)
                }
                _ => password_rows(ui, pal, &mut p.password, &mut p.ask_password, reveal, wide),
            }
            if p.protocol.tls() {
                ui.label(tr!("Сертификат"));
                ui.checkbox(&mut p.insecure_tls, tr!("не проверять (самоподписанный)"));
                ui.end_row();
            }
            ui.label(tr!("Корневой путь"));
            ui.add(
                TextEdit::singleline(&mut p.directory)
                    .hint_text(tr!("домашняя папка"))
                    .desired_width(wide),
            )
            .on_hover_text(tr!(
                "Папка, которая открывается при подключении; от неё считаются пути сопоставлений"
            ));
            ui.end_row();
            ui.label(tr!("Адрес сайта"));
            ui.add(
                TextEdit::singleline(&mut p.url)
                    .hint_text(tr!("https://example.ru — для предпросмотра (F12)"))
                    .desired_width(wide),
            );
            ui.end_row();
            ui.label(tr!("Боевой сервер"));
            ui.checkbox(
                &mut p.production,
                tr!("отмечать цветом, спрашивать перед загрузкой"),
            );
            ui.end_row();
        });
    ui.add_space(6.0);
    let (text, color) = match p.protocol {
        Protocol::Ftp => (tr!("FTP передаёт пароль и файлы без шифрования."), pal.warn),
        _ if p.insecure_tls && p.protocol.tls() => (
            tr!(
                "Соединение шифруется, но подлинность сервера не проверяется — включайте только для своего сервера с самоподписанным сертификатом."
            ),
            pal.warn,
        ),
        Protocol::Ftps => (
            tr!("FTPS с явным TLS (AUTH TLS, обычно порт 21): шифруются и команды, и данные."),
            pal.subtext,
        ),
        Protocol::FtpsImplicit => (
            tr!(
                "Неявный FTPS (обычно порт 990): TLS включается сразу при соединении. Старый способ — выбирайте его, только если хостинг не поддерживает явный FTPS."
            ),
            pal.subtext,
        ),
        Protocol::Sftp => (
            tr!("Вход по паролю, по ключу (RSA, ECDSA, Ed25519, PuTTY .ppk) или через ssh-agent."),
            pal.subtext,
        ),
    };
    ui.label(RichText::new(text).small().color(color));
}

fn jump_row(ui: &mut Ui, jump: &mut String, jumps: &[String], wide: f32) {
    ui.label(tr!("Через хост"));
    let none = tr!("нет — напрямую");
    let current = if jump.is_empty() {
        none.to_owned()
    } else {
        jump.clone()
    };
    egui::ComboBox::from_id_salt("tror_conn_jump")
        .selected_text(current)
        .width(wide)
        .show_ui(ui, |ui| {
            ui.selectable_value(jump, String::new(), none);
            for name in jumps {
                ui.selectable_value(jump, name.clone(), name);
            }
        })
        .response
        .on_hover_text(tr!(
            "Промежуточный SSH-сервер (jump host): соединение идёт через него"
        ));
    ui.end_row();
}

fn password_rows(
    ui: &mut Ui,
    pal: &Palette,
    password: &mut String,
    ask: &mut bool,
    reveal: &mut bool,
    wide: f32,
) {
    ui.label(tr!("Пароль"));
    if *ask {
        ui.add_enabled(
            false,
            TextEdit::singleline(&mut String::new())
                .hint_text(tr!("будет запрошен при подключении"))
                .desired_width(wide - 34.0),
        );
    } else {
        secret(ui, pal, password, reveal, "", wide);
    }
    ui.end_row();
    ui.label("");
    let mut save = !*ask;
    if ui
        .checkbox(&mut save, tr!("Сохранить пароль"))
        .on_hover_text(tr!(
            "Без галочки пароль не хранится нигде и спрашивается при каждом подключении"
        ))
        .changed()
    {
        *ask = !save;
        if *ask {
            password.clear();
        }
    }
    ui.end_row();
}

fn mapping_tab(ui: &mut Ui, pal: &Palette, p: &mut Profile, wide: f32) {
    let deploy = &mut p.deploy;
    if deploy.mappings.is_empty() {
        deploy.mappings.push(crate::remote::Mapping::default());
    }
    let root = if p.directory.trim().is_empty() {
        tr!("корневой путь").to_owned()
    } else {
        p.directory.trim().to_owned()
    };
    let mut drop = None;
    egui::Grid::new("tror_connections_maps")
        .num_columns(2)
        .spacing([12.0, 8.0])
        .min_col_width(LABEL_W)
        .show(ui, |ui| {
            let many = deploy.mappings.len() > 1;
            for (i, map) in deploy.mappings.iter_mut().enumerate() {
                ui.label(tr!("Локальная папка"));
                ui.horizontal(|ui| {
                    ui.add(
                        TextEdit::singleline(&mut map.local)
                            .hint_text(tr!("папка проекта на компьютере"))
                            .desired_width(wide - 78.0),
                    );
                    if ui.button(tr!("Обзор…")).clicked()
                        && let Some(dir) = crate::system::picker::files().pick_folder()
                    {
                        map.local = dir.display().to_string();
                    }
                });
                ui.end_row();
                ui.label(tr!("Путь на сервере"));
                ui.horizontal(|ui| {
                    ui.add(
                        TextEdit::singleline(&mut map.remote)
                            .hint_text(format!("/  ({root})"))
                            .desired_width(wide - 34.0),
                    )
                    .on_hover_text(tr!(
                        "Относительно корневого пути; абсолютный путь начинается с /"
                    ));
                    if many
                        && crate::widgets::icon_button(ui, pal, Icon::Close)
                            .on_hover_text(tr!("Удалить сопоставление"))
                            .clicked()
                    {
                        drop = Some(i);
                    }
                });
                ui.end_row();
            }
        });
    if let Some(i) = drop {
        deploy.mappings.remove(i);
    }
    if ui.button(tr!("+ Ещё сопоставление")).clicked() {
        deploy.mappings.push(crate::remote::Mapping::default());
    }
    ui.add_space(8.0);
    egui::Grid::new("tror_connections_deploy")
        .num_columns(2)
        .spacing([12.0, 8.0])
        .min_col_width(LABEL_W)
        .show(ui, |ui| {
            ui.label(tr!("Исключить"));
            ui.add(
                TextEdit::singleline(&mut deploy.exclude)
                    .hint_text(".git; node_modules; *.log")
                    .desired_width(wide),
            );
            ui.end_row();
            ui.label(tr!("Загрузка"));
            ui.checkbox(
                &mut deploy.upload_on_save,
                tr!("загружать файл на сервер при сохранении"),
            );
            ui.end_row();
        });
    ui.add_space(6.0);
    ui.label(
        RichText::new(tr!(
            "Файл из локальной папки после сохранения отправляется по тому же относительному пути на сервер, если хост подключён в панели хостов. Для папки из сопоставления в меню панели проекта есть «Сравнить с сервером»."
        ))
        .small()
        .color(pal.subtext),
    );
}

fn advanced_tab(
    ui: &mut Ui,
    pal: &Palette,
    p: &mut Profile,
    jumps: &[String],
    tunnels: &[String],
    wide: f32,
) {
    let tune = &mut p.tune;
    let ftp = p.protocol != Protocol::Sftp;
    egui::Grid::new("tror_connections_tune")
        .num_columns(2)
        .spacing([12.0, 8.0])
        .min_col_width(LABEL_W)
        .show(ui, |ui| {
            ui.label(tr!("Таймаут, с"));
            ui.add(
                egui::DragValue::new(&mut tune.timeout)
                    .range(0..=600)
                    .custom_formatter(|v, _| {
                        if v == 0.0 {
                            tr!("как в настройках").into()
                        } else {
                            format!("{v}")
                        }
                    }),
            );
            ui.end_row();
            ui.label(tr!("Keepalive, с"));
            ui.add(
                egui::DragValue::new(&mut tune.keepalive)
                    .range(0..=3600)
                    .custom_formatter(|v, _| {
                        if v == 0.0 {
                            "25".into()
                        } else {
                            format!("{v}")
                        }
                    }),
            )
            .on_hover_text(tr!(
                "Как часто проверять простаивающее соединение, чтобы сервер его не закрыл"
            ));
            ui.end_row();
            ui.label(tr!("Передач одновременно"));
            let mut lanes = tune.max_conn.max(1);
            if ui
                .add(egui::DragValue::new(&mut lanes).range(1..=8))
                .on_hover_text(tr!("Сколько файлов скачивать или загружать сразу; каждая передача сверх первой открывает своё соединение"))
                .changed()
            {
                tune.max_conn = lanes;
            }
            ui.end_row();
            ui.label(tr!("Файлы"));
            let mut shown = !tune.hide_dotfiles;
            if ui
                .checkbox(&mut shown, tr!("показывать скрытые (.htaccess, .env)"))
                .changed()
            {
                tune.hide_dotfiles = !shown;
            }
            ui.end_row();
        });
    ui.add_space(6.0);
    if ftp {
        ui.label(RichText::new("FTP / FTPS").small().color(pal.subtext));
        ui.separator();
        egui::Grid::new("tror_connections_ftp")
            .num_columns(2)
            .spacing([12.0, 8.0])
            .min_col_width(LABEL_W)
            .show(ui, |ui| {
                ui.label(tr!("Режим"));
                let mut active = tune.active_ftp;
                if segments(ui, &mut active, &[(false, tr!("Пассивный")), (true, tr!("Активный"))]) {
                    tune.active_ftp = active;
                }
                ui.end_row();
                ui.label(tr!("Список файлов"));
                ui.checkbox(&mut tune.list_all, tr!("команда «LIST -a»"))
                    .on_hover_text(tr!("Для серверов, которые без -a не показывают скрытые файлы"));
                ui.end_row();
                ui.label("");
                ui.checkbox(&mut tune.no_mlsd, tr!("режим совместимости (без MLSD)"))
                    .on_hover_text(tr!("Старые серверы неверно отвечают на MLSD; тогда список читается только через LIST"));
                ui.end_row();
                ui.label(tr!("Кодировка имён"));
                let current = if tune.encoding.trim().is_empty() { "UTF-8".to_owned() } else { tune.encoding.clone() };
                egui::ComboBox::from_id_salt("tror_conn_encoding").selected_text(current).width(160.0).show_ui(ui, |ui| {
                    for name in ["UTF-8", "windows-1251", "KOI8-R", "IBM866", "windows-1252", "ISO-8859-1"] {
                        let value = if name == "UTF-8" { String::new() } else { name.to_owned() };
                        ui.selectable_value(&mut tune.encoding, value, name);
                    }
                });
                ui.end_row();
                ui.label(tr!("Сдвиг времени, ч"));
                ui.add(egui::DragValue::new(&mut tune.time_shift).range(-14..=14))
                    .on_hover_text(tr!("На сколько часов время сервера в списке LIST отличается от вашего; MLSD передаёт время точно"));
                ui.end_row();
            });
    } else {
        ui.label(RichText::new("SSH").small().color(pal.subtext));
        ui.separator();
        egui::Grid::new("tror_connections_ssh")
            .num_columns(2)
            .spacing([12.0, 8.0])
            .min_col_width(LABEL_W)
            .show(ui, |ui| {
                jump_row(ui, &mut tune.jump, jumps, wide);
                ui.label(tr!("SSH-консоль"));
                ui.label(
                    RichText::new(tr!("открывается из этого профиля, отдельный не нужен"))
                        .small()
                        .color(pal.subtext),
                );
                ui.end_row();
                crate::widgets::appearance_rows(
                    ui,
                    pal,
                    &mut p.term_theme,
                    &mut p.term_font,
                    &mut p.term_font_size,
                    wide,
                );
                ui.label(tr!("Базы данных"));
                let text = if tunnels.is_empty() {
                    tr!("нет баз с туннелем через этот сервер").to_owned()
                } else {
                    tf!(
                        "через SSH-туннель: {}",
                        "via SSH tunnel: {}",
                        tunnels.join(", ")
                    )
                };
                ui.label(RichText::new(text).small().color(pal.subtext));
                ui.end_row();
            });
    }
}
