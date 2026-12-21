use super::*;
use crate::widgets;
use std::collections::BTreeMap;

#[derive(Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct CommandBook {
    commands: Vec<(String, String, String)>,
    labels: BTreeMap<String, String>,
}

fn identity(p: &TermProfile) -> String {
    format!(
        "{:?}|{}|{}@{}|{}",
        p.protocol,
        p.name,
        p.user,
        p.address(),
        p.jump
    )
}
fn render(pattern: &str, parameter: &str) -> Option<String> {
    if pattern.trim().is_empty()
        || pattern.len() > 4096
        || pattern.chars().any(char::is_control)
        || parameter.chars().any(char::is_control)
        || parameter.len() > 1024
    {
        return None;
    }
    if !pattern.contains("{}") {
        return Some(pattern.to_owned());
    }
    if parameter.is_empty() {
        return None;
    }
    let mut quote = None;
    let mut escape = false;
    let mut iter = pattern.chars().peekable();
    while let Some(c) = iter.next() {
        if c == '{' && iter.peek() == Some(&'}') && (quote.is_some() || escape) {
            return None;
        }
        if escape {
            escape = false;
            continue;
        }
        match c {
            '\\' if quote != Some('\'') => escape = true,
            '"' | '\'' if quote == Some(c) => quote = None,
            '"' | '\'' if quote.is_none() => quote = Some(c),
            _ => {}
        }
    }
    if quote.is_some() || escape || pattern.matches("{}").count() > 16 {
        return None;
    }
    Some(pattern.replace("{}", &remote::quote(parameter)))
}
fn preview(text: &str) -> String {
    let mut out = String::new();
    for ch in text.chars() {
        match ch {
            '\n' => out.push_str("  [LF]\n"),
            '\r' => out.push_str("  [CR]"),
            '\t' => out.push_str("  [TAB]"),
            c if c.is_control() || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}') => {
                out.push_str(&format!("[U+{:04X}]", c as u32))
            }
            c => out.push(c),
        }
    }
    out
}
#[derive(Default)]
pub(super) struct Prompt {
    id: u64,
    paste: Option<String>,
    global: bool,
    name: String,
    pattern: String,
    value: String,
}
impl Prompt {
    pub(super) fn new(id: u64, paste: Option<String>) -> Self {
        Self {
            id,
            paste,
            name: tr!("Последние строки лога").into(),
            pattern: "tail -n {} -- var/app.log".into(),
            value: "50".into(),
            global: false,
        }
    }
    fn title(&self) -> &'static str {
        if self.paste.is_some() {
            tr!("Вставить в консоль?")
        } else {
            tr!("Шаблоны команд")
        }
    }
    fn form(
        &mut self,
        ui: &mut Ui,
        pal: &Palette,
        book: &mut CommandBook,
        p: &TermProfile,
    ) -> Option<String> {
        let host = identity(p);
        ui.horizontal_wrapped(|ui| {
            ui.selectable_value(&mut self.global, false, tr!("Для этого хоста"));
            ui.selectable_value(&mut self.global, true, tr!("Личные"));
        });
        let scope = if self.global { String::new() } else { host };
        egui::ComboBox::from_id_salt("saved_commands")
            .width(ui.available_width())
            .selected_text(&self.name)
            .show_ui(ui, |ui| {
                for (key, name, pattern) in &book.commands {
                    if key == &scope && ui.selectable_label(*name == self.name, name).clicked() {
                        self.name = name.clone();
                        self.pattern = pattern.clone();
                        self.value.clear();
                    }
                }
                if ui.button(tr!("Новая команда")).clicked() {
                    self.name.clear();
                    self.pattern.clear();
                    self.value.clear();
                }
            });
        let field = |ui: &mut Ui, label: &str, text: &mut String, max| {
            let id = ui.label(label).id;
            ui.add(
                TextEdit::singleline(text)
                    .char_limit(max)
                    .desired_width(f32::INFINITY),
            )
            .labelled_by(id);
        };
        field(ui, tr!("Название"), &mut self.name, 80);
        field(
            ui,
            tr!("Шаблон Bash · {} для параметра без кавычек"),
            &mut self.pattern,
            4096,
        );
        ui.small(tr!(
            "Сохраняются название и шаблон. Не вписывайте в них пароли и токены."
        ));
        let existing = book
            .commands
            .iter()
            .position(|(k, n, _)| k == &scope && n == &self.name);
        ui.horizontal_wrapped(|ui| {
            let valid = !self.name.trim().is_empty()
                && render(&self.pattern, "x").is_some()
                && (existing.is_some() || book.commands.len() < 128);
            if ui
                .add_enabled(valid, widgets::secondary(tr!("Сохранить шаблон"), pal))
                .clicked()
            {
                let item = (scope, self.name.clone(), self.pattern.clone());
                if let Some(i) = existing {
                    book.commands[i] = item
                } else {
                    book.commands.push(item)
                }
                crate::system::trace::popup(tr!("Шаблон сохранён").to_owned(), true);
            }
            if let Some(i) = existing
                && widgets::icon_hint(ui, pal, widgets::Icon::Trash, tr!("Удалить шаблон"))
                    .clicked()
            {
                book.commands.remove(i);
                self.name.clear();
                self.pattern.clear();
                self.value.clear();
            }
        });
        if self.pattern.contains("{}") {
            field(ui, tr!("Параметр · не сохраняется"), &mut self.value, 1024);
        }
        ui.label(tr!("Команда для Bash"));
        render(&self.pattern, &self.value)
    }
}
impl ConsolePanel {
    pub(super) fn environment(&self, profile: &TermProfile) -> String {
        if profile.protocol != TermProtocol::Ssh {
            return String::new();
        }
        if profile
            .origin
            .as_ref()
            .and_then(|n| self.store.find::<Profile>(n))
            .is_some_and(|p| p.production)
        {
            return "PROD".into();
        }
        self.book
            .labels
            .get(&identity(profile))
            .cloned()
            .unwrap_or_default()
    }
    pub(super) fn command_tools(&mut self, ui: &mut Ui, pal: &Palette, wide: bool) {
        let Some(session) = self.sessions.get(self.active) else {
            return;
        };
        if !session.connected {
            return;
        }
        if ui.add(widgets::secondary(tr!("Команды"), pal)).clicked() {
            self.prompt = Some(Prompt::new(session.id, None));
            if !wide {
                ui.close()
            }
        }
        if widgets::icon_hint(ui, pal, widgets::Icon::Insert, tr!("Вставить")).clicked() {
            ui.ctx()
                .memory_mut(|m| m.request_focus(egui::Id::unique(("tror_term", session.id))));
            ui.ctx()
                .send_viewport_cmd(egui::ViewportCommand::RequestPaste);
            if !wide {
                ui.close()
            }
        }
    }
    pub(super) fn label_menu(&mut self, ui: &mut Ui) {
        if let Some(s) = self
            .sessions
            .get(self.active)
            .filter(|s| s.profile.protocol == TermProtocol::Ssh)
        {
            let key = identity(&s.profile);
            let current = self.environment(&s.profile);
            if s.profile
                .origin
                .as_ref()
                .and_then(|n| self.store.find::<Profile>(n))
                .is_some_and(|p| p.production)
            {
                ui.label("PROD");
                return;
            }
            ui.menu_button(tr!("Окружение"), |ui| {
                for env in ["PROD", "DEV", "TEST", ""] {
                    if ui
                        .selectable_label(
                            env == current,
                            if env.is_empty() {
                                tr!("Без метки")
                            } else {
                                env
                            },
                        )
                        .clicked()
                    {
                        if env.is_empty() {
                            self.book.labels.remove(&key);
                        } else {
                            self.book.labels.insert(key.clone(), env.into());
                        }
                        ui.close()
                    }
                }
            });
        }
    }
    pub(super) fn prompt_dialog(&mut self, ctx: &egui::Context, pal: &Palette) {
        let Some(mut prompt) = self.prompt.take() else {
            return;
        };
        let Some(session) = self
            .sessions
            .get(self.active)
            .filter(|s| s.id == prompt.id && s.connected)
        else {
            return;
        };
        let env = self.environment(&session.profile);
        let mut cancel = false;
        let mut insert = None;
        dialog(("tror_commands",session.id),pal).show(ctx,|ui|{
            ui.set_width((ctx.content_rect().width()-64.).clamp(200.,460.));
            widgets::title(ui,pal,prompt.title());
            let p=&session.profile;
            ui.label(RichText::new(format!("{env}  {}  {}@{}",session.title(),p.user,p.address())).color(if env=="PROD"{pal.warn}else{pal.accent}));
            ui.separator();
            ScrollArea::vertical().max_height((ctx.content_rect().height()*0.58).max(100.)).show(ui,|ui|{
                let text=if let Some(raw)=&prompt.paste{
                    if raw.ends_with(['\n','\r']){ui.colored_label(pal.warn,tr!("Перевод строки в конце будет убран."));}
                    Some(raw.clone())
                }else{prompt.form(ui,pal,&mut self.book,p)};
                if let Some(text)=text{
                    egui::Frame::new().fill(pal.crust).inner_margin(8.).show(ui,|ui|{
                        ui.add(egui::Label::new(RichText::new(preview(&text)).monospace()).wrap());
                    });
                    if let Some(bytes)=session.screen.safe_insert(&text){
                        insert=Some(bytes)
                    }else{
                        ui.colored_label(pal.warn,tr!("Безопасная вставка недоступна. Уберите управляющие символы или вставляйте по одной строке."));
                    }
                }else{ui.small(tr!("Заполните параметр и проверьте шаблон."));}
            });
            ui.separator();
            ui.horizontal_wrapped(|ui|{
                cancel=dialog_button(ui,pal,tr!("Отмена"),false)||ui.input(|i|i.key_pressed(egui::Key::Escape));
                if ui.add_enabled(insert.is_some(),widgets::primary(tr!("Вставить без запуска"),pal)).clicked()
                    && !cancel && let Some(bytes)=insert.take(){
                    session.send(bytes);cancel=true;
                }
            });
        });
        if cancel {
            self.focus_active()
        } else {
            self.prompt = Some(prompt)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn template_values_are_single_arguments_and_never_persist() {
        let value = "name's folder; echo hi";
        assert_eq!(
            render("ls -- {}", value),
            Some(format!("ls -- {}", remote::quote(value)))
        );
        assert!(render("ls '{}'", value).is_none());
        assert!(render("ls {}", "a\rb").is_none());
        assert!(render("ls {}", "").is_none());
        assert_eq!(render("pwd", "").as_deref(), Some("pwd"));
        let mut commands = CommandBook::default();
        commands
            .commands
            .push(("shop".into(), "files".into(), "ls -- {}".into()));
        assert!(!serde_json::to_string(&commands).unwrap().contains(value));
    }
    #[test]
    fn paste_shows_invisible_line_endings_and_escape() {
        assert_eq!(preview("a\r\nb\n"), "a  [CR]  [LF]\nb  [LF]\n");
        assert!(preview("\x1b").contains("001B"));
    }
}
