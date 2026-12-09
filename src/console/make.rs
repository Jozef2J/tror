use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

use eframe::egui::{
    self, Color32, FontId, Pos2, Rect, RichText, ScrollArea, Sense, Shape, Stroke, TextEdit, Ui,
};

use crate::system::trace;
use crate::theme::Palette;
use crate::widgets::{self, Icon};

const FILES: [&str; 3] = ["Makefile", "makefile", "GNUmakefile"];
const MAX_SIZE: u64 = 2_000_000;
const MAX_LINES: usize = 2000;
const MAX_CHUNK: u64 = 8192;
const ROW: f32 = 46.0;

#[derive(Clone, Debug, PartialEq)]
pub struct Target {
    pub name: String,
    pub note: String,
    pub group: String,
}

pub fn parse(text: &str) -> Vec<Target> {
    let mut out: Vec<Target> = Vec::new();
    let mut group = String::new();
    for line in text.lines() {
        if let Some(title) = line.strip_prefix("##@") {
            group = title.trim().to_owned();
            continue;
        }
        if line.starts_with(['\t', ' ', '#']) {
            continue;
        }
        let Some((head, tail)) = line.split_once(':') else {
            continue;
        };
        if tail.trim_start_matches(':').starts_with('=')
            || head.contains(['=', '$', '%', '(', ')', '"', '\''])
        {
            continue;
        }
        let note = tail
            .split_once("##")
            .map(|(_, n)| n.trim().to_owned())
            .unwrap_or_default();
        for name in head.split_whitespace() {
            if name.starts_with('.') {
                continue;
            }
            match out.iter_mut().find(|t| t.name == name) {
                Some(found) => {
                    if !note.is_empty() {
                        found.note = note.clone();
                    }
                }
                None => out.push(Target {
                    name: name.to_owned(),
                    note: note.clone(),
                    group: group.clone(),
                }),
            }
        }
    }
    out
}

fn strip_ansi(line: &str) -> String {
    let line = line
        .rsplit('\r')
        .find(|part| !part.is_empty())
        .unwrap_or("");
    let mut out = String::with_capacity(line.len());
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        if c != '\x1b' {
            out.push(c);
            continue;
        }
        if chars.next() == Some('[') {
            for next in chars.by_ref() {
                if ('@'..='~').contains(&next) {
                    break;
                }
            }
        }
    }
    out
}

enum Event {
    Loaded(PathBuf, Result<Option<(String, Vec<Target>)>, String>),
    Line(String),
    Done(Option<i32>),
}

struct Run {
    name: String,
    started: Instant,
    stop: Arc<AtomicBool>,
}

struct Last {
    code: Option<i32>,
    secs: f32,
}

pub struct MakePanel {
    dir: Option<PathBuf>,
    file: String,
    targets: Vec<Target>,
    error: Option<String>,
    loading: bool,
    filter: String,
    last: HashMap<String, Last>,
    run: Option<Run>,
    output: Vec<String>,
    shown: Option<String>,
    tx: Sender<Event>,
    rx: Receiver<Event>,
    ctx: Option<egui::Context>,
}

impl Default for MakePanel {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for MakePanel {
    fn drop(&mut self) {
        self.stop();
    }
}

impl MakePanel {
    pub fn new() -> Self {
        let (tx, rx) = channel();
        Self {
            dir: None,
            file: String::new(),
            targets: Vec::new(),
            error: None,
            loading: false,
            filter: String::new(),
            last: HashMap::new(),
            run: None,
            output: Vec::new(),
            shown: None,
            tx,
            rx,
            ctx: None,
        }
    }

    fn wake(ctx: &Option<egui::Context>) {
        if let Some(ctx) = ctx {
            ctx.request_repaint();
        }
    }

    fn load(&mut self) {
        let Some(dir) = self.dir.clone() else {
            return;
        };
        self.loading = true;
        let tx = self.tx.clone();
        let ctx = self.ctx.clone();
        std::thread::spawn(move || {
            let found = FILES.iter().find(|name| dir.join(name).is_file());
            let result = match found {
                None => Ok(None),
                Some(name) => {
                    let path = dir.join(name);
                    match std::fs::metadata(&path) {
                        Ok(meta) if meta.len() > MAX_SIZE => Err("too large".to_owned()),
                        Ok(_) => std::fs::read_to_string(&path)
                            .map(|text| Some(((*name).to_owned(), parse(&text))))
                            .map_err(|e| e.to_string()),
                        Err(e) => Err(e.to_string()),
                    }
                }
            };
            let _ = tx.send(Event::Loaded(dir, result));
            Self::wake(&ctx);
        });
    }

    fn start(&mut self, name: &str) {
        let Some(dir) = self.dir.clone() else {
            return;
        };
        if self.run.is_some() {
            return;
        }
        self.output.clear();
        self.shown = Some(name.to_owned());
        let stop = Arc::new(AtomicBool::new(false));
        self.run = Some(Run {
            name: name.to_owned(),
            started: Instant::now(),
            stop: stop.clone(),
        });
        trace::client(format!("make {name}"));
        let tx = self.tx.clone();
        let ctx = self.ctx.clone();
        let file = self.file.clone();
        let name = name.to_owned();
        std::thread::spawn(move || execute(&dir, &file, &name, &tx, &stop, &ctx));
    }

    pub fn stop(&mut self) {
        if let Some(run) = &self.run {
            run.stop.store(true, Ordering::Relaxed);
        }
    }

    fn poll(&mut self) {
        while let Ok(event) = self.rx.try_recv() {
            match event {
                Event::Loaded(dir, result) => {
                    if self.dir.as_deref() != Some(dir.as_path()) {
                        continue;
                    }
                    self.loading = false;
                    match result {
                        Ok(Some((file, targets))) => {
                            self.file = file;
                            self.targets = targets;
                            self.error = None;
                        }
                        Ok(None) => {
                            self.targets.clear();
                            self.error = Some(tr!("В папке проекта нет Makefile").to_owned());
                        }
                        Err(e) => {
                            self.targets.clear();
                            self.error = Some(tf!(
                                "Не удалось прочитать Makefile: {e}",
                                "Could not read the Makefile: {e}"
                            ));
                        }
                    }
                }
                Event::Line(line) => {
                    self.output.push(line);
                    if self.output.len() > MAX_LINES {
                        self.output.drain(..MAX_LINES / 4);
                    }
                }
                Event::Done(code) => {
                    if let Some(run) = self.run.take() {
                        let secs = run.started.elapsed().as_secs_f32();
                        let ok = code == Some(0);
                        let name = run.name.clone();
                        let text = if ok {
                            tf!("make {name}: готово", "make {name}: done")
                        } else if code.is_none() {
                            tf!("make {name}: остановлено", "make {name}: stopped")
                        } else {
                            tf!("make {name}: ошибка", "make {name}: failed")
                        };
                        trace::popup(text, ok);
                        self.last.insert(run.name, Last { code, secs });
                    }
                }
            }
        }
    }

    pub fn ui(&mut self, ui: &mut Ui, pal: &Palette, root: Option<&Path>) {
        self.ctx = Some(ui.ctx().clone());
        if self.dir.as_deref() != root {
            self.stop();
            self.dir = root.map(Path::to_path_buf);
            self.targets.clear();
            self.last.clear();
            self.output.clear();
            self.shown = None;
            self.error = None;
            self.load();
        }
        self.poll();
        if self.dir.is_none() {
            ui.add_space(12.0);
            ui.label(
                RichText::new(tr!("Откройте папку проекта, чтобы увидеть цели Makefile"))
                    .color(pal.faint),
            );
            return;
        }
        let running = self.run.is_some();
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.add_space(8.0);
            ui.spacing_mut().item_spacing.x = 4.0;
            let width = (ui.available_width() - 3.0 * 30.0 - 8.0).max(60.0);
            ui.add(
                TextEdit::singleline(&mut self.filter)
                    .id_salt("tror_make_filter")
                    .hint_text(tr!("Поиск цели"))
                    .desired_width(width),
            );
            if widgets::icon_hint(ui, pal, Icon::Refresh, tr!("Обновить список")).clicked()
            {
                self.load();
            }
            ui.add_enabled_ui(running, |ui| {
                if widgets::icon_hint(ui, pal, Icon::Close, tr!("Остановить")).clicked() {
                    self.stop();
                }
            });
            ui.add_enabled_ui(!running && !self.output.is_empty(), |ui| {
                if widgets::icon_hint(ui, pal, Icon::Eraser, tr!("Очистить вывод")).clicked()
                {
                    self.output.clear();
                    self.shown = None;
                }
            });
        });
        ui.add_space(4.0);
        if self.loading && self.targets.is_empty() {
            ui.add_space(8.0);
            ui.label(RichText::new(tr!("Читаю Makefile…")).color(pal.faint));
        }
        if let Some(error) = &self.error {
            ui.add_space(8.0);
            ui.horizontal_wrapped(|ui| {
                ui.add_space(12.0);
                ui.label(RichText::new(error.as_str()).color(pal.warn));
            });
        }
        let show_output = self.shown.is_some();
        let out_h = if show_output {
            (ui.available_height() * 0.4).clamp(90.0, 280.0)
        } else {
            0.0
        };
        let list_h =
            (ui.available_height() - out_h - if show_output { 8.0 } else { 0.0 }).max(60.0);
        let needle = self.filter.trim().to_lowercase();
        let mut chosen: Option<String> = None;
        let mut halt = false;
        ScrollArea::vertical()
            .id_salt("tror_make_list")
            .max_height(list_h)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                let mut group: Option<&str> = None;
                let mut shown = 0;
                for target in &self.targets {
                    if !needle.is_empty()
                        && !target.name.to_lowercase().contains(&needle)
                        && !target.note.to_lowercase().contains(&needle)
                    {
                        continue;
                    }
                    shown += 1;
                    if !target.group.is_empty() && group != Some(target.group.as_str()) {
                        group = Some(target.group.as_str());
                        group_title(ui, pal, &target.group);
                    }
                    let state = self.run.as_ref().filter(|r| r.name == target.name);
                    match row(ui, pal, target, self.last.get(&target.name), state, running) {
                        Some(true) => chosen = Some(target.name.clone()),
                        Some(false) => halt = true,
                        None => {}
                    }
                }
                if shown == 0 && !self.targets.is_empty() {
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        ui.add_space(12.0);
                        ui.label(RichText::new(tr!("Ничего не найдено")).color(pal.faint));
                    });
                }
            });
        if halt {
            self.stop();
        }
        if let Some(name) = chosen {
            self.start(&name);
        }
        if running {
            ui.ctx().request_repaint_after(Duration::from_millis(120));
        }
        if let Some(name) = &self.shown {
            ui.add_space(4.0);
            ui.separator();
            ui.horizontal(|ui| {
                ui.add_space(8.0);
                let title = format!("make {name}");
                ui.label(RichText::new(title).size(12.0).color(pal.subtext));
                if let Some(last) = self.last.get(name).filter(|_| !running) {
                    ui.label(
                        RichText::new(status_text(last))
                            .size(12.0)
                            .color(status_color(ui, last)),
                    );
                }
            });
            ScrollArea::vertical()
                .id_salt("tror_make_output")
                .max_height(out_h)
                .auto_shrink([false, false])
                .stick_to_bottom(true)
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 1.0;
                    egui::Frame::new()
                        .inner_margin(egui::Margin::symmetric(8, 2))
                        .show(ui, |ui| {
                            for line in &self.output {
                                let lower = line.to_lowercase();
                                let color = if line.contains("***") || lower.contains("error") {
                                    widgets::DANGER
                                } else if lower.contains("warning") {
                                    pal.warn
                                } else {
                                    pal.subtext
                                };
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(line).monospace().size(12.0).color(color),
                                    )
                                    .wrap(),
                                );
                            }
                        });
                });
        }
    }
}

fn status_text(last: &Last) -> String {
    match last.code {
        Some(0) => format!("{} {}", seconds(last.secs), tr!("с")),
        Some(code) => tf!("код {code}", "code {code}"),
        None => tr!("остановлено").to_owned(),
    }
}

fn status_color(ui: &Ui, last: &Last) -> Color32 {
    match last.code {
        Some(0) => widgets::ok_color(ui),
        Some(_) => widgets::DANGER,
        None => ui.visuals().weak_text_color(),
    }
}

fn seconds(secs: f32) -> String {
    if secs < 10.0 {
        format!("{secs:.1}")
    } else {
        format!("{}", secs.round() as u32)
    }
}

fn group_title(ui: &mut Ui, pal: &Palette, title: &str) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 30.0), Sense::hover());
    let painter = ui.painter();
    let galley = painter.layout_no_wrap(title.to_owned(), FontId::proportional(12.0), pal.subtext);
    let y = rect.bottom() - 10.0;
    painter.galley(
        Pos2::new(rect.left() + 14.0, y - galley.size().y / 2.0),
        galley.clone(),
        pal.subtext,
    );
    let from = rect.left() + 14.0 + galley.size().x + 8.0;
    if from < rect.right() - 12.0 {
        painter.hline(from..=rect.right() - 12.0, y, Stroke::new(1.0, pal.border));
    }
}

fn fit(ui: &Ui, clip: Rect, text: &str, size: f32, color: Color32) {
    let mut job = egui::text::LayoutJob::simple_singleline(
        text.to_owned(),
        FontId::proportional(size),
        color,
    );
    job.wrap = egui::text::TextWrapping::truncate_at_width((clip.width() - 2.0).max(10.0));
    let galley = ui.fonts_mut(|f| f.layout_job(job));
    let pos = Pos2::new(clip.left(), clip.center().y - galley.size().y / 2.0);
    ui.painter_at(clip).galley(pos, galley, color);
}

fn row(
    ui: &mut Ui,
    pal: &Palette,
    target: &Target,
    last: Option<&Last>,
    run: Option<&Run>,
    busy: bool,
) -> Option<bool> {
    let (rect, response) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), ROW), Sense::hover());
    let painter = ui.painter();
    if run.is_some() {
        painter.rect_filled(rect, 0.0, pal.surface);
    } else if response.hovered() {
        painter.rect_filled(rect, 0.0, pal.crust);
    }
    let mark = Pos2::new(rect.left() + 22.0, rect.center().y);
    match (run, last) {
        (Some(_), _) => {
            let turn = ui.input(|i| i.time) as f32 * 5.0;
            painter.circle_stroke(mark, 6.5, Stroke::new(2.0, pal.border));
            let points: Vec<Pos2> = (0..=10)
                .map(|i| {
                    let angle = turn + i as f32 * 0.14 * std::f32::consts::PI;
                    mark + egui::vec2(angle.cos(), angle.sin()) * 6.5
                })
                .collect();
            painter.add(Shape::line(points, Stroke::new(2.0, pal.accent)));
        }
        (None, Some(Last { code: Some(0), .. })) => {
            painter.circle_filled(mark, 7.0, widgets::ok_color(ui));
            let stroke = Stroke::new(1.6, pal.crust);
            painter.line_segment(
                [mark + egui::vec2(-3.2, 0.2), mark + egui::vec2(-1.0, 2.4)],
                stroke,
            );
            painter.line_segment(
                [mark + egui::vec2(-1.0, 2.4), mark + egui::vec2(3.4, -2.4)],
                stroke,
            );
        }
        (None, Some(Last { code: Some(_), .. })) => {
            painter.circle_filled(mark, 7.0, widgets::DANGER);
            let stroke = Stroke::new(1.6, Color32::WHITE);
            painter.line_segment(
                [mark + egui::vec2(-2.6, -2.6), mark + egui::vec2(2.6, 2.6)],
                stroke,
            );
            painter.line_segment(
                [mark + egui::vec2(-2.6, 2.6), mark + egui::vec2(2.6, -2.6)],
                stroke,
            );
        }
        (None, Some(Last { code: None, .. })) => {
            painter.circle_stroke(mark, 6.5, Stroke::new(1.5, pal.warn));
        }
        (None, None) => {
            painter.circle_stroke(mark, 6.5, Stroke::new(1.5, pal.faint));
        }
    }
    let button = Rect::from_center_size(
        Pos2::new(rect.right() - 26.0, rect.center().y),
        egui::vec2(28.0, 28.0),
    );
    let time = match (run, last) {
        (Some(r), _) => {
            let s = r.started.elapsed().as_secs();
            Some((format!("{}:{:02}", s / 60, s % 60), pal.accent))
        }
        (None, Some(l)) => Some((status_text(l), status_color(ui, l))),
        _ => None,
    };
    let mut right = button.left() - 8.0;
    if let Some((text, color)) = time {
        let galley = ui
            .painter()
            .layout_no_wrap(text, FontId::proportional(12.0), color);
        let width = galley.size().x;
        ui.painter().galley(
            Pos2::new(right - width, rect.center().y - galley.size().y / 2.0),
            galley,
            color,
        );
        right -= width + 10.0;
    }
    let left = rect.left() + 40.0;
    let name_clip = Rect::from_min_max(
        Pos2::new(left, rect.top() + 6.0),
        Pos2::new(right.max(left + 20.0), rect.top() + 24.0),
    );
    fit(ui, name_clip, &target.name, 13.5, pal.text);
    let note_clip = Rect::from_min_max(
        Pos2::new(left, rect.top() + 25.0),
        Pos2::new(right.max(left + 20.0), rect.bottom() - 4.0),
    );
    fit(ui, note_clip, &target.note, 11.5, pal.subtext);
    let id = ui.scope_id().with(("tror_make_run", &target.name));
    let click = ui.interact(button, id, Sense::click());
    let active = run.is_some();
    let enabled = active || !busy;
    let hint = if active {
        tr!("Остановить")
    } else {
        tr!("Запустить")
    };
    let click = click
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(hint);
    click.widget_info(|| {
        egui::WidgetInfo::labeled(
            egui::Role::Button,
            enabled,
            format!("{hint} {}", target.name),
        )
    });
    let painter = ui.painter();
    let tone = if !enabled {
        pal.faint
    } else if active {
        pal.accent
    } else {
        pal.text
    };
    let fill = if enabled && click.hovered() {
        pal.surface_hover
    } else {
        Color32::TRANSPARENT
    };
    painter.rect(
        button,
        6.0,
        fill,
        Stroke::new(1.0, if enabled { tone } else { pal.border }),
        egui::StrokeKind::Inside,
    );
    let c = button.center();
    if active {
        painter.rect_filled(Rect::from_center_size(c, egui::vec2(10.0, 10.0)), 1.5, tone);
    } else {
        painter.add(Shape::convex_polygon(
            vec![
                c + egui::vec2(-3.0, -5.0),
                c + egui::vec2(-3.0, 5.0),
                c + egui::vec2(5.0, 0.0),
            ],
            tone,
            Stroke::NONE,
        ));
    }
    (enabled && click.clicked()).then_some(!active)
}

fn pump<R: Read + Send + 'static>(
    source: R,
    tx: Sender<Event>,
    ctx: Option<egui::Context>,
) -> std::thread::JoinHandle<()> {
    std::thread::spawn(move || {
        let mut reader = BufReader::new(source);
        let mut buf = Vec::new();
        loop {
            buf.clear();
            match (&mut reader).take(MAX_CHUNK).read_until(b'\n', &mut buf) {
                Ok(0) | Err(_) => break,
                Ok(_) => {}
            }
            let text = String::from_utf8_lossy(&buf);
            let line = strip_ansi(text.trim_end_matches(['\n', '\r']));
            if tx.send(Event::Line(line)).is_err() {
                break;
            }
            MakePanel::wake(&ctx);
        }
    })
}

#[cfg(windows)]
fn quiet(command: &mut Command) {
    use std::os::windows::process::CommandExt;
    command.creation_flags(0x0800_0000);
}

#[cfg(not(windows))]
fn quiet(_: &mut Command) {}

fn execute(
    dir: &Path,
    file: &str,
    name: &str,
    tx: &Sender<Event>,
    stop: &AtomicBool,
    ctx: &Option<egui::Context>,
) {
    let mut command = Command::new("make");
    command
        .arg("-f")
        .arg(file)
        .arg("--")
        .arg(name)
        .current_dir(dir)
        .env("NO_COLOR", "1")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    quiet(&mut command);
    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(e) => {
            let text = tf!(
                "Не удалось запустить make: {e}",
                "Could not start make: {e}"
            );
            let _ = tx.send(Event::Line(text));
            let _ = tx.send(Event::Done(Some(-1)));
            MakePanel::wake(ctx);
            return;
        }
    };
    let mut readers = Vec::new();
    if let Some(out) = child.stdout.take() {
        readers.push(pump(out, tx.clone(), ctx.clone()));
    }
    if let Some(err) = child.stderr.take() {
        readers.push(pump(err, tx.clone(), ctx.clone()));
    }
    let code = loop {
        if stop.load(Ordering::Relaxed) {
            let _ = child.kill();
            let _ = child.wait();
            break None;
        }
        match child.try_wait() {
            Ok(Some(status)) => break Some(status.code().unwrap_or(-1)),
            Ok(None) => std::thread::sleep(Duration::from_millis(40)),
            Err(_) => break None,
        }
    };
    for reader in readers {
        let _ = reader.join();
    }
    let _ = tx.send(Event::Done(code));
    MakePanel::wake(ctx);
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "\
CC := gcc
FLAGS = -O2
.PHONY: build test

##@ Основное
build: deps ## Сборка release
\tcargo build --release

test: ## Запуск тестов
\tcargo test

%.o: %.c
\t$(CC) -c $<

##@ Релиз
release windows: ## Установщик
\techo

build: ## Сборка заново
\techo
";

    #[test]
    fn parses_targets_notes_and_groups() {
        let list = parse(SAMPLE);
        let names: Vec<&str> = list.iter().map(|t| t.name.as_str()).collect();
        assert_eq!(names, ["build", "test", "release", "windows"]);
        assert_eq!(list[0].note, "Сборка заново");
        assert_eq!(list[0].group, "Основное");
        assert_eq!(list[1].note, "Запуск тестов");
        assert_eq!(list[2].group, "Релиз");
        assert_eq!(list[3].note, "Установщик");
    }

    #[test]
    fn skips_variables_patterns_and_specials() {
        let list = parse("A := 1\nB ::= 2\n%.o: %.c\n.PHONY: x\nifeq ($(A),1)\nall:\n");
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].name, "all");
        assert!(list[0].note.is_empty());
    }

    #[test]
    fn strips_color_codes_and_progress() {
        assert_eq!(
            strip_ansi("\x1b[1;32m   Compiling\x1b[0m foo"),
            "   Compiling foo"
        );
        assert_eq!(strip_ansi("10%\r50%\r100%"), "100%");
    }

    #[test]
    fn runs_a_target_and_reports_exit_code() {
        if Command::new("make").arg("--version").output().is_err() {
            return;
        }
        let dir = std::env::temp_dir().join(format!("tror_make_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("Makefile"), "ok:\n\t@echo hello\nbad:\n\t@false\n").unwrap();
        let run = |name: &str| {
            let (tx, rx) = channel();
            execute(&dir, "Makefile", name, &tx, &AtomicBool::new(false), &None);
            let mut lines = Vec::new();
            let mut code = None;
            while let Ok(event) = rx.try_recv() {
                match event {
                    Event::Line(line) => lines.push(line),
                    Event::Done(c) => code = c,
                    Event::Loaded(..) => {}
                }
            }
            (lines, code)
        };
        let (lines, code) = run("ok");
        assert_eq!(lines, ["hello"]);
        assert_eq!(code, Some(0));
        assert_eq!(run("bad").1, Some(2));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    #[ignore]
    fn ui_narrow_panel_lists_targets_and_runs_one() {
        use egui_kittest::Harness;
        use egui_kittest::kittest::Queryable;
        if Command::new("make").arg("--version").output().is_err() {
            return;
        }
        let dir = std::env::temp_dir().join(format!("tror_make_ui_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let text = "##@ Основное\nbuild: ## Сборка очень длинного названия, которое не помещается в узкую панель\n\t@echo built\nrelease-windows-installer-and-portable-with-a-very-long-name:\n\t@true\n";
        std::fs::write(dir.join("Makefile"), text).unwrap();
        let pal = crate::theme::palette(true, 0, &Default::default());
        let root = dir.clone();
        let mut harness = Harness::builder()
            .with_size(egui::vec2(240.0, 500.0))
            .build_ui_state(
                move |ui, panel: &mut MakePanel| panel.ui(ui, &pal, Some(root.as_path())),
                MakePanel::new(),
            );
        for _ in 0..100 {
            harness.run_steps(1);
            if harness.query_by_label("Запустить build").is_some() {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        harness.get_by_label("Запустить build").click();
        for _ in 0..100 {
            harness.run_steps(1);
            if harness.query_by_label("built").is_some() && harness.state().run.is_none() {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        harness.run_steps(2);
        harness.get_by_label("built");
        harness
            .get_by_label("Запустить release-windows-installer-and-portable-with-a-very-long-name");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
