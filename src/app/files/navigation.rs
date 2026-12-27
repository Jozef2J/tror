use super::*;
use crate::remote::{self, JournalHost, SourceIndex, SourceJob, SymbolHit};
use crate::widgets::{self, Icon};
use std::{
    collections::BTreeMap,
    sync::{Weak, atomic::AtomicBool},
};

pub(in crate::app) fn remote_symbol(doc: &Document, pos: usize) -> Option<String> {
    let (_, path) = doc.remote.as_ref()?;
    let at = doc.char_to_line(pos);
    if doc.line_len(at) > 4096 {
        return None;
    }
    crate::remote::symbol_at(path, &doc.line(at).to_string(), pos - doc.line_to_char(at))
}

type Scope = (JournalHost, String);
type Position = (u64, usize, f64, f64);
#[derive(Default)]
pub(in crate::app) struct Navigation {
    cache: BTreeMap<Scope, SourceIndex>,
    scope: Option<Scope>,
    session: Weak<AtomicBool>,
    source: String,
    query: String,
    production: bool,
    filter: u8,
    job: Option<SourceJob>,
    error: String,
    hits: Vec<SymbolHit>,
    direct: Option<u64>,
    back: Vec<Position>,
    forward: Vec<Position>,
    dirty: bool,
}
fn position(doc: &Document) -> Position {
    (doc.id, doc.sel.1, doc.scroll_x, doc.scroll_y)
}
fn root_for(cwd: &str, dir: &str, path: &str) -> String {
    for base in [dir, cwd] {
        let root = base.trim_end_matches('/');
        if root.starts_with('/') && path.strip_prefix(root).is_some_and(|s| s.starts_with('/')) {
            return root.into();
        }
    }
    remote::parent(path)
}
impl Navigation {
    fn remember(&mut self, pos: Position) {
        if self.back.last() != Some(&pos) {
            if self.back.len() >= 128 {
                self.back.remove(0);
            }
            self.back.push(pos);
        }
        self.forward.clear();
    }
    fn refresh(&mut self) {
        self.hits = self
            .scope
            .as_ref()
            .and_then(|s| self.cache.get(s))
            .map(|idx| {
                let q = self.query.trim();
                let hits = idx.lookup(q, &self.source, self.filter);
                if hits.is_empty() && self.direct.is_none() {
                    idx.suggestions(q, self.filter)
                } else {
                    hits
                }
            })
            .unwrap_or_default();
    }
    pub(in crate::app) fn changed(&mut self, host: &JournalHost, path: &str) {
        for ((key, _), index) in &mut self.cache {
            if key == host {
                index.invalidate(path)
            }
        }
        if self.scope.as_ref().is_some_and(|s| &s.0 == host) {
            self.job = None;
            self.direct = None;
            self.dirty = true;
            self.refresh();
        }
    }
    fn start(&mut self, ctx: &egui::Context, panel: &RemotePanel) {
        let Some((host, root)) = &self.scope else {
            return;
        };
        let Some((profile, known)) = panel
            .selected_profile()
            .filter(|(p, _)| JournalHost::from(*p) == *host)
        else {
            return;
        };
        let ctx = ctx.clone();
        self.error.clear();
        self.dirty = false;
        let scope = (host.clone(), root.clone());
        if !self.cache.contains_key(&scope) && self.cache.len() >= 3 {
            self.cache.pop_first();
        }
        self.job = Some(remote::index_sources(
            profile,
            known,
            root.clone(),
            self.cache.entry(scope).or_default(),
            move || ctx.request_repaint(),
        ));
    }
    fn ready(&mut self, active: Option<u64>) -> Option<(JournalHost, String, usize)> {
        let requested = self.direct.take()?;
        if active != Some(requested) {
            return None;
        }
        let mut found = self.hits.iter().filter(|h| h.kind != 2);
        let hit = found.next()?;
        if found.next().is_some() {
            return None;
        }
        Some((self.scope.as_ref()?.0.clone(), hit.path.clone(), hit.line))
    }
    pub(in crate::app) fn ui(&mut self, ui: &mut Ui, pal: &Palette, actions: &mut Vec<Action>) {
        ui.horizontal(|ui| {
            if ui
                .add_enabled(!self.back.is_empty(), widgets::secondary("←", pal))
                .on_hover_text(tr!("Назад по переходам"))
                .clicked()
            {
                actions.push(Action::Travel(false))
            }
            if ui
                .add_enabled(!self.forward.is_empty(), widgets::secondary("→", pal))
                .on_hover_text(tr!("Вперёд по переходам"))
                .clicked()
            {
                actions.push(Action::Travel(true))
            }
            if let Some((host, _)) = &self.scope {
                if self.production {
                    ui.colored_label(pal.warn, "PROD");
                }
                ui.add(egui::Label::new(&host.name).truncate());
            }
        });
        let Some((_, root)) = &self.scope else {
            ui.label(tr!("Откройте файл подключённого хоста"));
            return;
        };
        ui.add(egui::Label::new(RichText::new(root).small().color(pal.subtext)).truncate())
            .on_hover_text(root);
        if ui
            .add(
                crate::widgets::search_field(&mut self.query)
                    .hint_text(tr!("Функция или класс"))
                    .desired_width(f32::INFINITY),
            )
            .changed()
        {
            self.direct = None;
            self.refresh()
        }
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 3.0;
            for (i, label) in [tr!("Все"), tr!("Определение"), tr!("Вызовы"), tr!("Связи")]
                .iter()
                .enumerate()
            {
                if widgets::chip(ui, pal, self.filter == i as u8, None, label).clicked() {
                    self.filter = i as u8;
                    self.direct = None;
                    self.refresh()
                }
            }
        });
        ui.horizontal(|ui| {
            if self.job.is_some() {
                ui.spinner();
                ui.label(tr!("Индексация…"));
                if widgets::icon_hint(ui, pal, Icon::Close, tr!("Отмена")).clicked() {
                    self.job = None;
                    self.direct = None;
                    self.error = tr!("Индексация отменена").into();
                }
            } else {
                if widgets::icon_hint(ui, pal, Icon::Refresh, tr!("Обновить индекс")).clicked()
                {
                    self.dirty = true;
                    self.direct = None;
                }
                if let Some(idx) = self.scope.as_ref().and_then(|s| self.cache.get(s)) {
                    let n = idx.count();
                    ui.small(tf!("В индексе {n} файлов", "{n} files indexed"));
                    if idx.partial || self.hits.len() >= 1000 {
                        ui.colored_label(pal.warn, tr!("Неполный индекс"));
                    }
                }
            }
        });
        if !self.error.is_empty() {
            ui.colored_label(pal.warn, &self.error);
        }
        if self.hits.is_empty() && self.job.is_none() && self.error.is_empty() {
            ui.label(tr!("Ничего не найдено"));
        }
        let Some((host, root)) = &self.scope else {
            return;
        };
        ScrollArea::vertical()
            .auto_shrink([false, false])
            .show_rows(ui, 46., self.hits.len(), |ui, range| {
                for i in range {
                    let h = &self.hits[i];
                    let path = h
                        .path
                        .strip_prefix(root)
                        .unwrap_or(&h.path)
                        .trim_start_matches('/');
                    let label = match h.kind {
                        1 => tr!("Определение"),
                        2 => tr!("Вызов"),
                        _ => tr!("Связь"),
                    };
                    let name = format!("{path}:{}  ·  {label}", h.line);
                    let hit = ui
                        .scope_builder(egui::UiBuilder::new().sense(Sense::click()), |ui| {
                            ui.set_min_width(ui.available_width());
                            ui.add(
                                egui::Label::new(RichText::new(name).color(if h.kind == 1 {
                                    pal.accent
                                } else {
                                    pal.text
                                }))
                                .truncate(),
                            );
                            ui.add(
                                egui::Label::new(
                                    RichText::new(&h.text)
                                        .small()
                                        .monospace()
                                        .color(pal.subtext),
                                )
                                .truncate(),
                            );
                        })
                        .response
                        .on_hover_text(&h.path)
                        .on_hover_cursor(egui::CursorIcon::PointingHand);
                    if hit.clicked() {
                        self.direct = None;
                        actions.push(Action::SourceLine(host.clone(), h.path.clone(), h.line));
                    }
                }
            });
    }
}
impl TrorApp {
    pub(in crate::app) fn remember_definition(&mut self) {
        if let Some(doc) = self.docs.get(self.active) {
            self.navigation.remember(position(doc));
        }
    }
    pub(in crate::app) fn open_location(&mut self, host: JournalHost, path: String, line: usize) {
        let Some(panel) = self
            .remotes
            .iter_mut()
            .find(|p| p.journal_host() == Some(&host))
        else {
            self.notify(
                tr!("Подключите исходный хост в панели хостов"),
                self.ctx.input(|i| i.time),
            );
            return;
        };
        if let Some(doc) = self.docs.get(self.active) {
            self.navigation.remember(position(doc));
        }
        if let Some(i) = self.docs.iter().position(|d| {
            d.remote
                .as_ref()
                .is_some_and(|(p, f)| p == &host.name && f == &path)
        }) {
            self.active = i;
            self.docs[i].goto_line(line);
            self.focus_editor = true;
        } else {
            panel.open_remote_at(path, Some(line))
        }
    }
    pub(in crate::app) fn travel(&mut self, forward: bool) {
        let nav = &mut self.navigation;
        let (from, to) = if forward {
            (&mut nav.forward, &mut nav.back)
        } else {
            (&mut nav.back, &mut nav.forward)
        };
        while let Some((id, pos, x, y)) = from.pop() {
            if let Some(i) = self.docs.iter().position(|d| d.id == id) {
                if let Some(doc) = self.docs.get(self.active) {
                    to.push(position(doc));
                }
                self.active = i;
                let doc = &mut self.docs[i];
                doc.restore_location(pos, x, y);
                self.focus_editor = true;
                break;
            }
        }
    }
    pub(in crate::app) fn navigate(&mut self, ctx: &egui::Context, query: String, direct: bool) {
        self.settings.show(&mut self.dock, Pane::Navigation);
        self.navigation.direct = None;
        let Some(doc) = self.docs.get(self.active) else {
            return;
        };
        let Some((name, path)) = &doc.remote else {
            self.navigation.scope = None;
            self.navigation.job = None;
            self.notify(
                tr!("Откройте файл подключённого хоста"),
                ctx.input(|i| i.time),
            );
            return;
        };
        let Some(panel) = self
            .remotes
            .iter()
            .find(|p| p.connected_profile() == Some(name))
        else {
            self.notify(
                tr!("Подключите исходный хост в панели хостов"),
                ctx.input(|i| i.time),
            );
            return;
        };
        let Some((profile, _)) = panel.selected_profile() else {
            return;
        };
        let Some(session) = panel.source_session() else {
            return;
        };
        let host = JournalHost::from(profile);
        if panel.journal_host() != Some(&host) {
            return;
        }
        let root = root_for(panel.cwd(), &profile.directory, path);
        let scope = (host, root);
        let nav = &mut self.navigation;
        if nav.scope.as_ref() != Some(&scope) || !nav.session.ptr_eq(&session) {
            nav.job = None;
            nav.dirty = true;
        }
        nav.scope = Some(scope);
        nav.session = session;
        nav.source = path.clone();
        nav.query = if query.is_empty() {
            remote_symbol(doc, doc.sel.1).unwrap_or_default()
        } else {
            query
        };
        nav.direct = direct.then_some(doc.id);
        nav.filter = 0;
        nav.production = profile.production;
        nav.refresh();
        if nav.dirty || !nav.error.is_empty() {
            nav.start(ctx, panel);
        }
        self.poll_navigation(ctx);
    }
    pub(in crate::app) fn poll_navigation(&mut self, ctx: &egui::Context) {
        let nav = &mut self.navigation;
        let Some(scope) = &nav.scope else { return };
        if !dock::has(&self.dock, Pane::Navigation) {
            nav.direct = None;
            if nav.job.take().is_some() {
                nav.dirty = true;
            }
            return;
        }
        let Some(panel) = self.remotes.iter().find(|p| {
            p.journal_host() == Some(&scope.0)
                && p.source_session().is_some_and(|s| s.ptr_eq(&nav.session))
        }) else {
            nav.scope = None;
            nav.job = None;
            nav.direct = None;
            nav.hits.clear();
            return;
        };
        if nav.dirty {
            nav.start(ctx, panel);
        }
        if let Some(job) = &nav.job {
            let result = match job.rx.try_recv() {
                Ok(v) => v,
                Err(std::sync::mpsc::TryRecvError::Empty) => return,
                Err(_) => Err(tr!("Индексация прервана").to_owned()),
            };
            nav.job = None;
            if let Some(scope) = &nav.scope {
                match result {
                    Ok(index) => {
                        nav.cache.insert(scope.clone(), index);
                        nav.refresh()
                    }
                    Err(e) => {
                        nav.error = e;
                        nav.direct = None;
                    }
                }
            }
        }
        if let Some((host, path, line)) = nav.ready(self.docs.get(self.active).map(|d| d.id)) {
            self.open_location(host, path, line)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn root_is_a_real_parent() {
        assert_eq!(
            root_for("/srv/shop", "/srv/site", "/srv/shopper/a.php"),
            "/srv/shopper"
        );
        assert_eq!(
            root_for("/srv/shop/views", "/srv/shop", "/srv/shop/views/card.php"),
            "/srv/shop"
        );
    }
    #[test]
    fn back_history_is_bounded_and_skips_duplicates() {
        let mut nav = Navigation::default();
        for i in 0..200 {
            nav.remember((i, 1, 0., 0.));
            nav.remember((i, 1, 0., 0.))
        }
        assert_eq!(nav.back.len(), 128);
        assert_eq!(nav.back[0].0, 72);
    }

    #[test]
    #[ignore]
    fn live_navigation_panel() {
        use crate::app::uitest::{app, sandbox, wait};
        use egui_kittest::kittest::Queryable;
        sandbox("navigation_live");
        let mut h = app();
        let ctx = h.state().ctx.clone();
        let profile = remote::Profile {
            name: "shop-01".into(),
            host: "127.0.0.1".into(),
            port: 2121,
            user: "jozef".into(),
            password: "secret".into(),
            protocol: remote::Protocol::Ftp,
            directory: "/srv/shop".into(),
            production: true,
            ..Default::default()
        };
        let card = "/srv/shop/views/card.php";
        let price = "/srv/shop/src/Price.php";
        let panel = &mut h.state_mut().remotes[0];
        panel.store.profiles.push(profile.clone());
        panel.reopen(&ctx, &profile.name, card).unwrap();
        wait(&mut h, "card.php", |h| {
            h.state()
                .docs
                .iter()
                .any(|d| d.remote.as_ref().is_some_and(|r| r.1 == card))
        });
        let app = h.state_mut();
        app.docs[app.active].goto_line(3);
        app.run(Action::Navigate("formatPrice".into(), true), &ctx);
        wait(&mut h, "Price.php", |h| {
            h.state().docs[h.state().active]
                .remote
                .as_ref()
                .is_some_and(|r| r.1 == price)
        });
        h.run_steps(4);
        let app = h.state_mut();
        assert_eq!(app.docs[app.active].cursor_line_col().0, 3);
        app.run(Action::Travel(false), &ctx);
        assert_eq!(app.docs[app.active].remote.as_ref().unwrap().1, card);
        assert_eq!(app.docs[app.active].cursor_line_col().0, 3);
        app.run(Action::Travel(true), &ctx);
        assert_eq!(app.docs[app.active].remote.as_ref().unwrap().1, price);
        h.run_steps(3);
        h.get_by_label("Вызовы").click();
        h.run_steps(3);
        assert!(h.query_by_label_contains("views/card.php:3").is_some());
        let mut ssh = profile;
        ssh.protocol = remote::Protocol::Sftp;
        ssh.port = 2222;
        let known = remote::open_session(&ssh, None, &|_, _| true)
            .unwrap()
            .1
            .unwrap();
        let app = h.state_mut();
        app.console.store.known_hosts.insert(ssh.address(), known);
        app.console.store.profiles.push(ssh.clone());
        app.console.open(remote::TermProfile::from_host(&ssh), &ctx);
        app.run(Action::Show(Pane::Console), &ctx);
        wait(&mut h, "SSH", |h| h.query_by_label("Команды").is_some());
        h.run_steps(4);
        h.get_by_label("Команды").click();
        h.run_steps(4);
        h.get_by_label("Шаблоны команд");
        h.get_by_label("Вставить без запуска").click();
        h.run_steps(3);
        assert!(h.query_by_label("Шаблоны команд").is_none());
        h.event(egui::Event::Paste("pwd\nls\n".into()));
        h.run_steps(4);
        h.get_by_label("Вставить в консоль?");
        h.get_by_label("Отмена").click();
        h.run_steps(3);
        assert!(h.query_by_label("Вставить в консоль?").is_none());
    }
}
