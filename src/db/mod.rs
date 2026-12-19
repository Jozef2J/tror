use std::collections::BTreeMap;
use crate::widgets::Lit;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::{Duration, Instant};

use eframe::egui::{
    self, Align2, FontId, Key, RichText, ScrollArea, Sense, Stroke,
    TextEdit, Ui,
};

use crate::widgets::{dialog, dialog_button};
use crate::remote::{self, Profile, Store};
use crate::theme::Palette;
use crate::system::trace;

mod access;
mod browse;
mod compare;
mod dialogs;
mod dump;
mod editor;
mod engine;
mod grid;
mod search;
mod history;
mod import;
mod sql;
mod structure;
mod tabs;

pub use crate::remote::{DbKind, DbProfile};
pub use engine::{MAX_ROWS, Source, TIMEOUT, Table};
use engine::*;
use history::History;
use import::{Import, Job};
use sql::*;

enum Cmd {
    Query(String, Option<Source>, editor::Execution),
    Columns(Source),
    Browse(String, Option<Source>),
    Page(Source, Browse),
    Field(Box<browse::FieldRequest>),
    Databases,
    Tables(String),
    Batch(Vec<String>, String, Source, Option<Browse>, Vec<String>),
    PreviewSql(std::path::PathBuf),
    Snapshot(Source, bool),
    Export(Source, std::path::PathBuf),
    Import(Job),
    Search(Find),
    Structure(Source),
    Alter(Vec<String>, Source),
}

#[derive(Clone, Default)]
struct Find {
    schema: String,
    table: Option<String>,
    needle: String,
    case: bool,
    exact: bool,
}

impl Find {
    fn condition(&self, kind: DbKind, columns: &[String]) -> String {
        let pattern = if self.exact {
            self.needle.clone()
        } else {
            let escaped = self
                .needle
                .replace('!', "!!")
                .replace('%', "!%")
                .replace('_', "!_");
            format!("%{escaped}%")
        };
        let value = kind.literal(Some(&pattern));
        columns
            .iter()
            .map(|c| {
                let name = kind.quote(c);
                let text = match kind {
                    DbKind::MySql => format!("CAST({name} AS CHAR)"),
                    DbKind::Postgres => format!("{name}::text"),
                    DbKind::Sqlite => format!("CAST({name} AS TEXT)"),
                };
                match (self.exact, self.case, kind) {
                    (true, true, DbKind::MySql) => format!("BINARY {text} = {value}"),
                    (true, false, _) => format!("LOWER({text}) = LOWER({value})"),
                    (true, true, _) => format!("{text} = {value}"),
                    (false, true, DbKind::MySql) => {
                        format!("{text} LIKE BINARY {value} ESCAPE '!'")
                    }
                    (false, false, DbKind::Postgres) => format!("{text} ILIKE {value} ESCAPE '!'"),
                    (false, true, DbKind::Sqlite) => {
                        format!(
                            "({text} LIKE {value} ESCAPE '!' AND INSTR({text}, {}) > 0)",
                            kind.literal(Some(&self.needle))
                        )
                    }
                    (false, false, DbKind::MySql) => {
                        format!("LOWER({text}) LIKE LOWER({value}) ESCAPE '!'")
                    }
                    _ => format!("{text} LIKE {value} ESCAPE '!'"),
                }
            })
            .collect::<Vec<_>>()
            .join(" OR ")
    }
}

type Hits = Vec<(String, u64, String)>;

enum Event {
    Connected(String),
    Columns(Source, Vec<String>),
    Databases(Vec<String>),
    Tables(String, Vec<String>),
    Field(Box<browse::FieldRequest>, String),
    Result(Table, Option<Source>, Vec<String>),
    SqlReady(Box<Import>),
    Snapshot(compare::Snapshot, bool),
    Exporting(usize),
    Exported(usize),
    Imported(usize, u64, Vec<String>),
    Progress(usize, usize),
    SqlProgress(usize, usize),
    Found(String, Hits, usize),
    Structure(Box<structure::Structure>),
    Error(String),
    Closed(String),
}

struct Conn {
    tx: Sender<Cmd>,
    rx: Receiver<Event>,
}

pub fn one_shot(store: &Store, name: &str, sql: &str) -> Result<serde_json::Value, String> {
    let profile = store
        .find::<DbProfile>(name)
        .cloned()
        .ok_or_else(|| tf!("подключение «{name}» не найдено", "connection \"{name}\" not found"))?;
    if profile.read_only {
        return Err(tr!("Ручной SQL отключён в режиме «Только просмотр»").into());
    }
    let mut ssh = None;
    if !profile.tunnel.is_empty() && profile.kind != DbKind::Sqlite {
        ssh = Some(
            store
                .host_with_key(&profile.tunnel)
                .ok_or_else(|| tf!("хост «{}» для туннеля не найден", "host \"{}\" for the tunnel not found", profile.tunnel))?,
        );
    }
    let (mut engine, _, _tunnel) = link(&profile, &ssh)?;
    let table = engine.query(sql)?;
    Ok(serde_json::json!({
        "columns": table.columns,
        "rows": table.rows,
        "affected": table.affected,
        "truncated": table.truncated,
    }))
}

pub fn test_profile(profile: DbProfile, ssh: Ssh) -> Result<String, String> {
    let (mut engine, version, _tunnel) = link(&profile, &ssh)?;
    engine.query("SELECT 1")?;
    Ok(version)
}

pub type Ssh = Option<(Profile, Option<String>)>;

fn link(profile: &DbProfile, ssh: &Ssh) -> Result<(Engine, String, Option<remote::Tunnel>), String> {
    if profile.kind != DbKind::Sqlite && !profile.tunnel.is_empty() && ssh.is_none() {
        return Err(tf!("Хост «{}» для туннеля не найден", "Host \"{}\" for the tunnel not found", profile.tunnel));
    }
    let mut host = profile.host.trim().to_owned();
    let mut port = profile.port;
    let mut tunnel = None;
    if profile.kind != DbKind::Sqlite
        && let Some((ssh, known)) = ssh
    {
        let open = remote::tunnel(ssh, known.as_deref(), &host, port)
            .map_err(|e| tf!("туннель: {e}", "tunnel: {e}"))?;
        host = "127.0.0.1".into();
        port = open.port;
        tunnel = Some(open);
    }
    let (engine, version) = open_engine(profile, host, port)?;
    Ok((engine, version, tunnel))
}

const KEEPALIVE: Duration = Duration::from_secs(25);

fn serve(profile: DbProfile, ssh: Ssh, cmds: Receiver<Cmd>, events: Sender<Event>, wake: &dyn Fn()) {
    let send = |event: Event| {
        let _ = events.send(event);
        wake();
    };
    let target = match profile.kind {
        DbKind::Sqlite => format!("sqlite://{}", profile.file.trim()),
        DbKind::MySql => format!(
            "mysql://{}@{}:{}/{}",
            profile.user.trim(),
            profile.host.trim(),
            profile.port,
            profile.database.trim()
        ),
        DbKind::Postgres => format!(
            "postgres://{}@{}:{}/{}",
            profile.user.trim(),
            profile.host.trim(),
            profile.port,
            profile.database.trim()
        ),
    };
    trace::line(format!("[DB] connecting to {target}"), false);
    let (mut engine, version, mut tunnel) = match link(&profile, &ssh) {
        Ok(ok) => ok,
        Err(e) => {
            trace::line(format!("[DB] {e}"), true);
            send(Event::Closed(e));
            return;
        }
    };
    trace::server(format!("[DB] connected, {version}"));
    send(Event::Connected(version));
    let mut used: Option<String> = None;
    let mut last = Instant::now();
    let mut lost = false;
    let revive = |engine: &mut Engine, tunnel: &mut Option<remote::Tunnel>, used: &Option<String>| {
        let (fresh, _, open) = link(&profile, &ssh)?;
        *engine = fresh;
        *tunnel = open;
        if let Some(sql) = used {
            let _ = engine.query(sql);
        }
        trace::line("[DB] reconnected", false);
        Ok::<(), String>(())
    };
    loop {
        let cmd = match cmds.recv_timeout(KEEPALIVE) {
            Ok(cmd) => cmd,
            Err(RecvTimeoutError::Timeout) => {
                if !lost && !engine.alive() {
                    trace::line("[DB] connection lost", true);
                    lost = revive(&mut engine, &mut tunnel, &used).is_err();
                }
                continue;
            }
            Err(RecvTimeoutError::Disconnected) => break,
        };
        if profile.read_only && !cmd.allowed_in_view() {
            send(Event::Error(tr!("Только просмотр").into()));
            continue;
        }
        if (lost || last.elapsed() > Duration::from_secs(8)) && !engine.alive() {
            trace::line("[DB] connection lost", true);
            if let Err(e) = revive(&mut engine, &mut tunnel, &used) {
                lost = true;
                trace::line(format!("[DB] {e}"), true);
                send(Event::Error(tf!("Соединение потеряно, переподключиться не удалось: {e}", "Connection lost, could not reconnect: {e}")));
                continue;
            }
        }
        lost = false;
        let result = match cmd {
            Cmd::Page(source, spec) => engine.page(source, spec),
            Cmd::Field(request) => engine.field(*request),
            Cmd::Query(ref sql, ref source, _) | Cmd::Browse(ref sql, ref source) => {
                trace::client(format!("[DB] > {}", sql.trim()));
                let result = if let Cmd::Query(_, _, request) = cmd {
                    request.execute(&mut engine, &profile, &ssh, sql)
                } else {
                    engine.query(sql)
                };
                result.map(|mut table| {
                    trace::server(format!(
                        "[DB] {} rows, {} affected, {:.1} ms",
                        table.rows.len(),
                        table.affected,
                        table.elapsed.as_secs_f64() * 1000.0
                    ));
                    if !sql.contains(';') && editor::names(engine.kind(), sql).is_empty()
                        && (sql.get(..4).is_some_and(|w| w.eq_ignore_ascii_case("use "))
                        || sql.get(..16).is_some_and(|w| w.eq_ignore_ascii_case("set search_path ")))
                    {
                        used = Some(sql.clone());
                    }
                    let keys = source
                        .as_ref()
                        .map(|s| engine.describe_result(&mut table, s))
                        .unwrap_or_default();
                    Event::Result(table, source.clone(), keys)
                })
            }
            Cmd::Columns(source) => {
                let kind = engine.kind();
                let schema = kind.quote(&source.schema);
                let table = kind.quote(&source.table);
                let sql = format!("SELECT * FROM {schema}.{table} LIMIT 0");
                engine.query(&sql).map(|result| Event::Columns(source, result.columns))
            }
            Cmd::Databases => engine.databases().map(Event::Databases),
            Cmd::Tables(db) => engine.tables(&db).map(|tables| Event::Tables(db, tables)),
            Cmd::PreviewSql(path) => Import::sql(&path, engine.kind()).map(|job| Event::SqlReady(Box::new(job))),
            Cmd::Snapshot(source, compare) => engine.structure(&source)
                .and_then(|data| compare::Snapshot::new(&profile.name, data))
                .map(|snapshot| Event::Snapshot(snapshot, compare)),
            Cmd::Export(source, path) => {
                let mut tick = Instant::now();
                dump::save(&mut engine, &source, &path, &mut |count| {
                    if tick.elapsed() > Duration::from_millis(250) {
                        tick = Instant::now();
                        send(Event::Exporting(count));
                    }
                }).map(Event::Exported)
            }
            Cmd::Import(job) => {
                let mut tick = Instant::now();
                let progress = if matches!(job, Job::Sql(_)) { Event::SqlProgress } else { Event::Progress };
                import::run(&mut engine, job, &mut |done, total| {
                    if tick.elapsed() > Duration::from_millis(250) || done == total {
                        tick = Instant::now();
                        send(progress(done, total));
                    }
                })
            }
            Cmd::Search(find) => {
                trace::client(format!("[DB] search in {}", find.schema));
                let kind = engine.kind();
                let tables = match &find.table {
                    Some(table) => Ok(vec![table.clone()]),
                    None => engine.tables(&find.schema),
                };
                tables.map(|tables| {
                    let mut found = Vec::new();
                    for table in &tables {
                        let full = match kind {
                            DbKind::Sqlite => kind.quote(table),
                            _ => format!("{}.{}", kind.quote(&find.schema), kind.quote(table)),
                        };
                        let Ok(columns) = engine.query(&format!("SELECT * FROM {full} LIMIT 0"))
                        else {
                            continue;
                        };
                        if columns.columns.is_empty() {
                            continue;
                        }
                        let condition = find.condition(kind, &columns.columns);
                        let count = engine
                            .query(&format!("SELECT COUNT(*) FROM {full} WHERE {condition}"))
                            .ok()
                            .and_then(|t| t.rows.first()?.first()?.as_deref()?.parse::<u64>().ok())
                            .unwrap_or(0);
                        if count > 0 {
                            found.push((
                                table.clone(),
                                count,
                                format!("SELECT * FROM {full} WHERE {condition} LIMIT 200"),
                            ));
                        }
                    }
                    trace::server(format!(
                        "[DB] found in {} of {} tables",
                        found.len(),
                        tables.len()
                    ));
                    Event::Found(find.schema, found, tables.len())
                })
            }
            Cmd::Structure(source) => {
                trace::client(format!("[DB] structure of {}.{}", source.schema, source.table));
                engine.structure(&source).map(|s| Event::Structure(Box::new(s)))
            }
            Cmd::Alter(statements, source) => engine.batch(&statements).and_then(|_| {
                trace::server("[DB] structure changed");
                engine.structure(&source).map(|s| Event::Structure(Box::new(s)))
            }),
            Cmd::Batch(statements, refresh, source, page, keys) => engine.save_table(&source, &keys, &statements).map(|affected| {
                trace::server(format!("[DB] committed, {affected} rows affected"));
                let refreshed = if let Some(page) = page {
                    engine.page(source.clone(), page)
                } else {
                    engine.query(&refresh).map(|mut table| {
                        let keys = engine.describe_result(&mut table, &source);
                        Event::Result(table, Some(source), keys)
                    })
                };
                refreshed.unwrap_or_else(|_| {
                    let mut empty = Table::empty();
                    empty.affected = affected;
                    empty.info = tr!("Сохранено. Откройте таблицу заново.").into();
                    Event::Result(empty, None, vec![])
                })
            }),
        };
        last = Instant::now();
        match result {
            Ok(event) => send(event),
            Err(e) => {
                trace::line(format!("[DB] {e}"), true);
                send(Event::Error(e));
            }
        }
    }
    trace::line("[DB] disconnected", false);
}

struct Schema {
    name: String,
    tables: Option<Vec<String>>,
    open: bool,
}

#[derive(Default)]
struct Edits {
    cells: BTreeMap<(usize, usize), Option<String>>,
    deleted: Vec<usize>,
    added: Vec<Vec<Option<String>>>,
    editing: Option<(usize, usize, String)>,
    confirm: Option<Vec<String>>,
    field: Option<browse::Field>,
    originals: BTreeMap<(usize, usize), String>,
}

impl Edits {
    fn count(&self) -> usize {
        self.cells.len() + self.deleted.len() + self.added.len()
    }
}

#[derive(Clone, Copy, PartialEq, Default)]
enum Mode {
    #[default]
    Query,
    Search,
    Structure,
}

#[derive(Default)]
pub struct DbPanel {
    guard: bool,
    null: String,
    risky: Option<String>,
    parameters: Option<String>,
    parameter_epoch: u64,
    hints: Option<editor::Hints>,
    editor_epoch: u64,
    values: editor::Values,
    running: Option<(editor::Stop, Instant)>,
    store: Store,
    store_seen: u64,
    selected: usize,
    conn: Option<Conn>,
    kind: DbKind,
    version: Option<String>,
    schemas: Vec<Schema>,
    current: String,
    sql: String,
    last_sql: String,
    result: Option<Table>,
    source: Option<Source>,
    keys: Vec<String>,
    edits: Edits,
    widths: Vec<f32>,
    picked: Option<(usize, usize)>,
    status: String,
    error: bool,
    busy: bool,
    scroll_x: f32,
    profile: String,
    history: Option<History>,
    import: Option<Import>,
    import_stop: Option<editor::Stop>,
    snapshot: Option<compare::Snapshot>,
    comparison: Option<compare::Comparison>,
    searching: bool,
    mode: Mode,
    structure: structure::State,
    find: Find,
    found: Option<(String, Hits)>,
    tabs: Vec<tabs::Tab>,
    active_tab: usize,
    pending: std::collections::VecDeque<Option<usize>>,
    production: bool,
    read_only: bool,
    database: String,
    session_key: String,
    drafts: BTreeMap<String, (Vec<String>, usize)>,
    search_open: bool,
    shown_at: f64,
    now: f64,
    filter: String,
    profile_filter: String,
}

impl DbPanel {
    pub fn new() -> Self {
        let path = eframe::storage_dir("Tror").map(|dir| dir.join("connections.json"));
        Self {
            store: Store::load(path),
            store_seen: Store::generation(),
            ..Default::default()
        }
    }

    fn reload(&mut self) {
        if self.store_seen != Store::generation() {
            self.store_seen = Store::generation();
            let fresh = Store::load(self.store.path().map(|p| p.to_path_buf()));
            if self.conn.is_some() {
                let active = self.store.find::<DbProfile>(&self.profile);
                if let Some(i) = fresh.iter::<DbProfile>().position(|p| Some(p) == active) {
                    self.selected = i;
                } else {
                    self.disconnect();
                }
            }
            self.store = fresh;
        }
    }

    pub fn modal_open(&self) -> bool {
        self.comparison.is_some() || self.import_stop.is_some() || self.import.is_some() || self.edits.field.is_some() || self.edits.confirm.is_some() || self.parameters.is_some() || self.risky.is_some() || self.structure_modal()
    }

    fn send(&mut self, cmd: Cmd) {
        if self.import_stop.is_some() || (self.read_only && !cmd.allowed_in_view()) {
            return;
        }
        let target = matches!(cmd, Cmd::Query(..) | Cmd::Browse(..) | Cmd::Batch(..) | Cmd::Page(..) | Cmd::Field(..)).then_some(self.active_tab);
        if let Some(conn) = &self.conn
            && conn.tx.send(cmd).is_ok()
        {
            self.pending.push_back(target);
            self.busy = true;
        }
    }

    fn run(&mut self, sql: String) {
        let sql = sql.trim().trim_end_matches(';').trim().to_owned();
        if self.read_only || sql.is_empty() {
            return;
        }
        if self.edits.count() > 0 || self.edits.editing.is_some() {
            self.status = tr!("Сначала примените или отмените изменения таблицы").into();
            self.error = true;
            return;
        }
        self.hints = None;
        self.values = editor::names(self.kind, &sql).into_iter().map(|name| (name, Some(String::new()))).collect();
        if self.values.is_empty() {
            self.confirm_sql(sql);
        } else {
            if let Err(e) = editor::validate(self.kind, &sql, &self.values) {
                self.values.clear();
                self.status = e;
                self.error = true;
                return;
            }
            self.parameter_epoch = self.parameter_epoch.wrapping_add(1);
            self.parameters = Some(sql);
        }
    }

    fn confirm_sql(&mut self, sql: String) {
        if self.production || (self.guard && editor::risky(self.kind, &sql)) {
            self.risky = Some(sql);
            return;
        }
        self.run_now(sql);
    }

    fn run_now(&mut self, sql: String) {
        let values = std::mem::take(&mut self.values);
        if self.read_only || self.conn.is_none() {
            return;
        }
        self.status.clear();
        let source = if values.is_empty() { source_of(&sql, &self.current) } else { None };
        self.source = None;
        self.keys.clear();
        self.last_sql = sql.clone();
        let profile = self.session_key.clone();
        self.history
            .get_or_insert_with(|| {
                History::load(eframe::storage_dir("Tror").map(|d| d.join("db_history.json")))
            })
            .push(&profile, &sql);
        let request = editor::Execution::new(values);
        self.running = Some((request.handle(), Instant::now()));
        self.send(Cmd::Query(sql, source, request));
    }

    fn run_on(&mut self, sql: String, source: Option<Source>) {
        self.hints = None;
        self.status.clear();
        self.source = None;
        self.keys.clear();
        self.last_sql = sql.clone();
        self.send(Cmd::Browse(sql, source));
    }

    pub fn connect_named(&mut self, ctx: &egui::Context, name: &str) {
        self.reload();
        if let Some(index) = self.store.iter::<DbProfile>().position(|p| p.name == name) {
            if self.conn.is_some() {
                self.disconnect();
            }
            self.selected = index;
            self.connect(ctx);
        }
    }

    fn connect(&mut self, ctx: &egui::Context) {
        let store = &self.store;
        let Some(profile) = store.get::<DbProfile>(self.selected).cloned() else {
            return;
        };
        let mut ssh = None;
        if !profile.tunnel.is_empty() && profile.kind != DbKind::Sqlite {
            let Some(host) = store.host_with_key(&profile.tunnel) else {
                self.status = tf!("Хост «{}» для туннеля не найден", "Host \"{}\" for the tunnel not found", profile.tunnel);
                self.error = true;
                return;
            };
            ssh = Some(host);
        }
        let (tx, cmds) = channel();
        let (events, rx) = channel();
        let ctx = ctx.clone();
        self.enter_profile(&profile);
        self.kind = profile.kind;
        self.current = match profile.kind {
            DbKind::Sqlite => "main".into(),
            DbKind::Postgres => "public".into(),
            DbKind::MySql => profile.database.trim().to_owned(),
        };
        std::thread::spawn(move || {
            serve(profile, ssh, cmds, events, &move || ctx.request_repaint())
        });
        self.conn = Some(Conn { tx, rx });
        self.version = None;
        self.schemas.clear();
        self.result = None;
        self.structure = structure::State::default();
        self.edits = Edits::default();
        self.status = tr!("Подключение…").into();
        self.error = false;
        self.busy = true;
    }

    fn disconnect(&mut self) {
        self.save_drafts();
        if let Some(stop) = &self.import_stop {
            stop.request();
        }
        if let Some((stop, _)) = &self.running {
            stop.request();
        }
        *self = Self {
            editor_epoch: self.editor_epoch.wrapping_add(1),
            store: std::mem::take(&mut self.store),
            store_seen: self.store_seen,
            history: self.history.take(),
            selected: self.selected,
            guard: self.guard,
            null: std::mem::take(&mut self.null),
            drafts: std::mem::take(&mut self.drafts),
            snapshot: self.snapshot.take(),
            ..Default::default()
        };
    }

    pub fn poll(&mut self) {
        let Some(conn) = &self.conn else {
            return;
        };
        let events: Vec<Event> = conn.rx.try_iter().collect();
        for event in events {
            let target = match &event {
                Event::Connected(_) | Event::Exporting(_) | Event::SqlProgress(..) | Event::Progress(..) | Event::Closed(_) => None,
                _ => self.pending.pop_front().flatten(),
            };
            self.busy = !self.pending.is_empty();
            if matches!(event, Event::Imported(..) | Event::Error(_)) {
                self.import_stop = None;
            }
            if matches!(event, Event::Error(_) | Event::Result(..))
                && self.running.as_ref().is_some_and(|(stop, _)| stop.done() || !self.busy)
            {
                self.running = None;
            }
            match event {
                Event::Columns(source, columns) => {
                    if let Some(hints) = &mut self.hints {
                        hints.columns(source, columns);
                    }
                }
                Event::Connected(version) => {
                    self.status = tf!("Подключено: {version}", "Connected: {version}");
                    self.error = false;
                    self.version = Some(version);
                    self.send(Cmd::Databases);
                }
                Event::Databases(names) => {
                    let current = self.current.clone();
                    self.schemas = names
                        .into_iter()
                        .map(|name| Schema {
                            name,
                            tables: None,
                            open: false,
                        })
                        .collect();
                    if let Some(schema) = self.schemas.iter_mut().find(|s| s.name == current) {
                        schema.open = true;
                        self.send(Cmd::Tables(current));
                    } else if self.schemas.len() == 1 {
                        let name = self.schemas[0].name.clone();
                        self.schemas[0].open = true;
                        self.current = name.clone();
                        self.send(Cmd::Tables(name));
                    }
                }
                Event::Tables(db, tables) => {
                    if let Some(schema) = self.schemas.iter_mut().find(|s| s.name == db) {
                        schema.tables = Some(tables);
                    }
                }
                Event::Field(request, value) => {
                    if target == Some(self.active_tab) && !self.pending.contains(&target) {
                        self.field_loaded(*request, value);
                    }
                }
                Event::Result(table, source, keys) => {
                    if let Some(tab) = target && !self.pending.contains(&Some(tab)) {
                        self.deliver(tab, table, source, keys, self.now);
                    }
                }
                Event::Found(schema, found, total) => {
                    let hits: u64 = found.iter().map(|f| f.1).sum();
                    self.status = if found.is_empty() {
                        tf!(
                            "Ничего не найдено, таблиц просмотрено: {total}",
                            "Nothing found, tables checked: {total}"
                        )
                    } else {
                        tf!(
                            "Найдено строк: {hits}, таблиц: {} из {total}",
                            "Rows found: {hits}, tables: {} of {total}",
                            found.len()
                        )
                    };
                    self.error = false;
                    self.found = Some((schema, found));
                    self.searching = false;
                }
                Event::SqlReady(job) => {
                    self.status.clear();
                    self.import = Some(*job);
                }
                Event::Snapshot(snapshot, compare) => {
                    self.error = false;
                    if compare {
                        self.status.clear();
                        self.comparison = self.snapshot.as_ref().map(|left| left.compare(snapshot));
                    } else {
                        self.status = tf!("Структура сохранена для сравнения — {}", "Structure selected for comparison — {}", snapshot.label);
                        self.snapshot = Some(snapshot);
                    }
                }
                Event::Exporting(count) => {
                    self.status = tf!("Экспортировано строк — {count}", "Rows exported — {count}");
                }
                Event::Exported(count) => {
                    self.error = false;
                    self.status = tf!("Экспорт завершён. Строк — {count}", "Export complete. Rows — {count}");
                }
                Event::SqlProgress(done, total) => {
                    self.status = tf!("Импорт SQL · {} из {}", "SQL import · {} of {}",
                        crate::widgets::size_label(done), crate::widgets::size_label(total));
                }
                Event::Progress(done, total) => {
                    self.status = tf!("Идёт импорт: {done} из {total}", "Importing: {done} of {total}");
                }
                Event::Imported(count, affected, skipped) => {
                    self.status = tf!(
                        "Импорт выполнен: записей {count}, затронуто строк {affected}",
                        "Import done: records {count}, rows affected {affected}"
                    );
                    if !skipped.is_empty() {
                        self.status.push_str(&tf!("; пропущены столбцы: {}", "; columns skipped: {}", skipped.join(", ")));
                    }
                    self.error = false;
                    self.send(Cmd::Databases);
                }
                Event::Structure(data) => {
                    if self.structure.loading.as_ref() == Some(&data.source) {
                        self.structure.loading = None;
                    }
                    if self.status == tr!("Изменение структуры…") {
                        self.status = tr!("Структура изменена").into();
                        self.error = false;
                    }
                    if self.structure.data.as_ref().map(|d| &d.source) != Some(&data.source) {
                        self.structure.picked = None;
                    }
                    self.structure.data = Some(*data);
                }
                Event::Error(e) => {
                    self.hints = None;
                    self.status = e;
                    self.error = true;
                    self.structure.loading = None;
                }
                Event::Closed(e) => {
                    self.disconnect();
                    self.status = tf!("Нет подключения: {e}", "Not connected: {e}");
                    self.error = true;
                    return;
                }
            }
        }
    }

    pub(super) fn show_result(&mut self, table: Table, source: Option<Source>, keys: Vec<String>, now: f64) {
        self.status = if table.columns.is_empty() {
            tf!("Выполнено: затронуто строк {}, {:.1} мс. {}", "Done: rows affected {}, {:.1} ms. {}",
                table.affected,
                table.elapsed.as_secs_f64() * 1000.0,
                table.info
            )
        } else {
            tf!("Строк: {}{} · {:.0} мс", "Rows: {}{} · {:.0} ms",
                table.rows.len(),
                if table.truncated {
                    tf!(" (показаны первые {})", " (first {} shown)", max_rows())
                } else {
                    String::new()
                },
                table.elapsed.as_secs_f64() * 1000.0
            )
        };
        self.error = false;
        self.widths = table
            .columns
            .iter()
            .enumerate()
            .map(|(i, name)| {
                let widest = table
                    .rows
                    .iter()
                    .take(300)
                    .map(|row| row[i].as_deref().map_or(4, |c| c.chars().count()))
                    .max()
                    .unwrap_or(0);
                widest.max(name.chars().count() + 5).clamp(6, 48) as f32
            })
            .collect();
        self.picked = None;
        self.keys = if keys.iter().all(|key| table.columns.iter().filter(|c| *c == key).count() == 1) {
            keys
        } else {
            Vec::new()
        };
        self.source = source;
        self.edits = Edits::default();
        self.result = Some(table);
        self.shown_at = now;
    }

    fn editable(&self) -> bool {
        !self.read_only
            && !self.busy
            && self.source.is_some()
            && !self.keys.is_empty()
            && self
                .result
                .as_ref()
                .is_some_and(|t| !t.columns.is_empty() && !t.truncated)
    }

    fn set_cell(&mut self, row: usize, col: usize, value: Option<String>) {
        let Some(table) = &self.result else {
            return;
        };
        if row >= table.rows.len() {
            if let Some(added) = self.edits.added.get_mut(row - table.rows.len()) {
                added[col] = value;
            }
            return;
        }
        let original = self
            .edits
            .originals
            .get(&(row, col))
            .map(String::as_str)
            .or(table.rows[row][col].as_deref());
        if original == value.as_deref() {
            self.edits.cells.remove(&(row, col));
        } else {
            self.edits.cells.insert((row, col), value);
        }
    }

    pub fn configure(&mut self, guard: bool, null: &str) {
        self.guard = guard;
        if self.null != null {
            self.null = null.to_owned();
        }
    }

    pub fn ui(&mut self, ui: &mut Ui, pal: &Palette, font_size: f32) {
        let ctx = ui.ctx().clone();
        self.reload();
        self.poll();
        self.now = ui.input(|i| i.time);
        let count = self.store.count::<DbProfile>();
        if count > 0 {
            self.selected = self.selected.min(count - 1);
        }
        let active = self.conn.is_some();
        let names: Vec<(String, String)> = self
            .store
            .iter::<DbProfile>()
            .map(|p| {
                let address = if p.kind == DbKind::Sqlite {
                    p.file.clone()
                } else {
                    format!("{}:{}", p.host, p.port)
                };
                let prod = if p.production { "PROD · " } else { "" };
                let view = if p.read_only { format!("{} · ", tr!("Только просмотр")) } else { String::new() };
                (p.name.clone(), format!("{prod}{view}{} · {address}", p.kind.label()))
            })
            .collect();
        let list_id = egui::Id::unique("tror_db_profile");
        let mut action = crate::widgets::profile_dialogs(&ctx, pal, list_id, &names);
        if !active {
            egui::Frame::new().inner_margin(egui::Margin::symmetric(8, 0)).show(ui, |ui| {
                if let Some(next) = self.chooser(ui, pal, &names, list_id) {
                    action = Some(next);
                }
            });
            if let Some(action) = action {
                self.profile_action(&ctx, action);
            }
            return;
        }
        let mut refresh = false;
        let mut import_sql = false;
        let mut disconnect = false;
        egui::Frame::new()
            .inner_margin(egui::Margin::symmetric(8, 6))
            .show(ui, |ui| {
                let compact = ui.available_width() < 480.0 && (self.production || self.read_only);
                if compact {
                    ui.horizontal(|ui| {
                        if self.production {
                            ui.colored_label(pal.warn, "PROD");
                        }
                        if self.read_only {
                            ui.colored_label(pal.accent, tr!("Только просмотр"));
                        }
                    });
                }
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 2.0;
                    if count > 0 {
                        let name = names[self.selected].0.clone();
                        let place = if self.version.is_some() && !self.current.is_empty() {
                            format!("  / {}", self.current)
                        } else {
                            String::new()
                        };
                        let tools = if self.version.is_none() { 2.0 } else if self.read_only { 4.0 } else { 5.0 };
                        let width = (ui.available_width() - tools * 28.0).max(42.0);
                        let (rect, chip) = ui.allocate_exact_size(egui::vec2(width, 26.0), Sense::click());
                        let chip = chip.on_hover_cursor(egui::CursorIcon::PointingHand);
                        ui.painter().rect_filled(rect, 6.0, if chip.hovered() { pal.surface_hover } else { pal.surface });
                        let (dot, pulse) = if self.version.is_some() {
                            (crate::widgets::ok_color(ui), false)
                        } else if self.busy && active {
                            (pal.accent, true)
                        } else if self.error {
                            (pal.warn, false)
                        } else {
                            (pal.faint, false)
                        };
                        let alpha = if pulse { 0.45 + 0.55 * (self.now * 4.0).sin().abs() as f32 } else { 1.0 };
                        ui.painter().circle_filled(egui::pos2(rect.left() + 12.0, rect.center().y), 3.5, dot.gamma_multiply(alpha));
                        let mut job = egui::text::LayoutJob::default();
                        if self.production && !compact {
                            job.append("PROD  ", 0.0, egui::TextFormat::simple(FontId::proportional(13.0), pal.warn));
                        }
                        if self.read_only && !compact {
                            job.append(tr!("Только просмотр"), 0.0, egui::TextFormat::simple(FontId::proportional(13.0), pal.accent));
                            job.append("  ", 0.0, egui::TextFormat::default());
                        }
                        job.append(&name, 0.0, egui::TextFormat::simple(FontId::proportional(13.0), pal.text));
                        job.append(&place, 0.0, egui::TextFormat::simple(FontId::proportional(13.0), pal.faint));
                        job.wrap = egui::text::TextWrapping::truncate_at_width((width - 42.0).max(0.0));
                        let galley = ui.painter().layout_job(job);
                        ui.painter_at(egui::Rect::from_min_max(egui::pos2(rect.left() + 22.0, rect.top()), egui::pos2(rect.right() - 20.0, rect.bottom()))).galley(egui::pos2(rect.left() + 22.0, rect.center().y - galley.size().y / 2.0), galley, pal.text);
                        crate::widgets::chevron(ui.painter(), egui::pos2(rect.right() - 11.0, rect.center().y), true, pal.faint);
                        if pulse {
                            ui.ctx().request_repaint();
                        }
                        egui::Popup::menu(&chip)
                            .width(rect.width().max(240.0))
                            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
                            .show(|ui| {
                                if let Some(a) = crate::widgets::profile_list(ui, pal, list_id, &names, Some(self.selected), tr!("Добавить подключение…")) {
                                    action = Some(a);
                                    ui.close();
                                }
                                if active {
                                    ui.separator();
                                    if ui.button(tr!("Отключить")).clicked() {
                                        disconnect = true;
                                        ui.close();
                                    }
                                }
                            });
                        if let Some(a) = crate::widgets::profile_context(ui, pal, list_id, &chip, self.selected, &name) {
                            action = Some(a);
                        }
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        use crate::widgets::{Icon, icon_button};
                        let more = icon_button(ui, pal, Icon::More);
                        egui::Popup::menu(&more)
                            .close_behavior(egui::PopupCloseBehavior::CloseOnClick)
                            .show(|ui| {
                                ui.set_min_width(220.0);
                                if ui.button(tr!("Добавить подключение…")).clicked() {
                                    action = Some(crate::widgets::ProfileAction::Add);
                                }
                                if count > 0 && ui.button(tr!("Изменить подключение…")).clicked() {
                                    action = Some(crate::widgets::ProfileAction::Edit(self.selected));
                                }
                                if self.version.is_some() {
                                    if !self.read_only && ui.button(tr!("Импорт SQL…")).on_hover_text(tr!("Выполнить запросы из файла .sql (например, дамп базы) в одной транзакции")).clicked() {
                                        import_sql = true;
                                    }
                                    ui.separator();
                                    if ui.button(tr!("Отключить")).clicked() {
                                        disconnect = true;
                                    }
                                }
                            });
                        if icon_button(ui, pal, Icon::Unplug).clicked() {
                            disconnect = true;
                        }
                        if self.version.is_some() {
                            if icon_button(ui, pal, Icon::Refresh).clicked() {
                                refresh = true;
                            }
                            if crate::widgets::icon_hint(ui, pal, Icon::Search, tr!("Поиск по базе")).clicked()
                            {
                                self.search_open = true;
                                self.mode = Mode::Search;
                            }
                            if !self.read_only && crate::widgets::icon_hint(ui, pal, Icon::Plus, tr!("Новый запрос")).clicked() {
                                self.new_query_tab();
                            }
                        }
                    });
                });
                if self.error && !self.status.is_empty() {
                    ui.add(egui::Label::new(RichText::new(&self.status).small().color(pal.warn)).wrap());
                }
            });
        let y = ui.cursor().top();
        ui.painter().hline(ui.max_rect().x_range(), y, Stroke::new(1.0, pal.border));
        if let Some(action) = action {
            self.profile_action(&ctx, action);
        }
        if disconnect {
            self.disconnect();
            self.status = tr!("Отключено").into();
            self.error = false;
        }
        if refresh {
            self.send(Cmd::Databases);
        }
        if import_sql
            && let Some(path) = crate::system::picker::files().add_filter("SQL", &["sql", "txt"]).pick_file()
        {
            self.error = false;
            self.status = tr!("Чтение файла SQL…").into();
            self.send(Cmd::PreviewSql(path));
        }
        if self.version.is_none() {
            if self.conn.is_some() && self.busy {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(RichText::new(tr!("Подключение…")).color(pal.subtext));
                });
            }
            return;
        }
        let rect = ui.available_rect_before_wrap();
        let (tree_rect, main_rect) = if rect.width() < 520.0 {
            let (top, bottom) = rect.split_top_bottom_at_fraction(0.32);
            ui.painter().line_segment(
                [top.left_bottom(), top.right_bottom()],
                Stroke::new(1.0, pal.border),
            );
            (top, bottom.shrink2(egui::vec2(0.0, 4.0)))
        } else {
            let tree_w = (rect.width() * 0.24).clamp(150.0, 280.0);
            let (left, right) = rect.split_left_right_at_x(rect.left() + tree_w);
            ui.painter().line_segment(
                [left.right_top(), left.right_bottom()],
                Stroke::new(1.0, pal.border),
            );
            (left, right)
        };
        let mut tree_ui =
            ui.new_child(egui::UiBuilder::new().max_rect(tree_rect.shrink2(egui::vec2(8.0, 0.0))));
        self.tree(&mut tree_ui, pal);
        let mut main_ui =
            ui.new_child(egui::UiBuilder::new().max_rect(main_rect.shrink2(egui::vec2(8.0, 0.0))));
        self.main(&mut main_ui, pal, font_size);
        ui.advance_cursor_after_rect(rect);
    }

    fn profile_action(&mut self, ctx: &egui::Context, action: crate::widgets::ProfileAction) {
        use crate::widgets::ProfileAction;
        match action {
            ProfileAction::Select(i) => {
                if self.conn.is_some() {
                    if i == self.selected {
                        return;
                    }
                    self.disconnect();
                }
                self.selected = i;
                self.profile_filter.clear();
                self.connect(ctx);
            }
            ProfileAction::Edit(i) => {
                let name = self.store.get::<DbProfile>(i).map(|p| p.name.clone());
                remote::ask_editor(remote::Section::Databases, name, false);
            }
            ProfileAction::Rename(i, name) => {
                if self.store.rename::<DbProfile>(i, name.clone()).is_ok() && self.conn.is_some() && i == self.selected {
                    self.profile = name;
                    if let Some(profile) = self.store.get::<DbProfile>(i) {
                        self.session_key = access::scope(profile);
                    }
                }
            }
            ProfileAction::Delete(i) => {
                if i < self.store.count::<DbProfile>() && !(self.conn.is_some() && i == self.selected) {
                    let _ = self.store.remove::<DbProfile>(i);
                    if self.selected > i {
                        self.selected -= 1;
                    }
                    self.selected = self.selected.min(self.store.count::<DbProfile>().saturating_sub(1));
                }
            }
            ProfileAction::Add => self.open_editor(true),
        }
    }

    fn table_queries(&self, schema: &str, table: &str) -> Vec<(&'static str, String)> {
        let kind = self.kind;
        let full = format!("{}.{}", kind.quote(schema), kind.quote(table));
        let first = (tr!("Первые 200 строк"), format!("SELECT * FROM {full} LIMIT 200"));
        let count = (tr!("Число строк"), format!("SELECT COUNT(*) FROM {full}"));
        match kind {
            DbKind::MySql => vec![
                first,
                (tr!("Столбцы"), format!("SHOW FULL COLUMNS FROM {full}")),
                (tr!("Индексы"), format!("SHOW INDEX FROM {full}")),
                (tr!("SQL создания"), format!("SHOW CREATE TABLE {full}")),
                count,
            ],
            DbKind::Postgres => vec![
                first,
                (
                    tr!("Столбцы"),
                    format!(
                        "SELECT column_name, data_type, is_nullable, column_default FROM information_schema.columns WHERE table_schema = {} AND table_name = {} ORDER BY ordinal_position",
                        kind.literal(Some(schema)),
                        kind.literal(Some(table))
                    ),
                ),
                (
                    tr!("Индексы"),
                    format!(
                        "SELECT indexname, indexdef FROM pg_indexes WHERE schemaname = {} AND tablename = {}",
                        kind.literal(Some(schema)),
                        kind.literal(Some(table))
                    ),
                ),
                count,
            ],
            DbKind::Sqlite => vec![
                first,
                (
                    tr!("Столбцы"),
                    format!("PRAGMA {}.table_info({})", kind.quote(schema), kind.quote(table)),
                ),
                (
                    tr!("Индексы"),
                    format!("PRAGMA {}.index_list({})", kind.quote(schema), kind.quote(table)),
                ),
                (
                    tr!("SQL создания"),
                    format!(
                        "SELECT sql FROM {}.sqlite_master WHERE name = {}",
                        kind.quote(schema),
                        kind.literal(Some(table))
                    ),
                ),
                count,
            ],
        }
    }

    fn tree(&mut self, ui: &mut Ui, pal: &Palette) {
        let refresh = false;
        let mut snapshot = None;
        let mut export = None;
        let mut csv_into: Option<(String, String)> = None;
        let kind = self.kind;
        ui.add_space(6.0);
        ui.add(
            egui::TextEdit::singleline(&mut self.filter)
                .hint_text(RichText::new(tr!("Найти таблицу")).color(pal.faint))
                .desired_width(f32::INFINITY)
                .margin(egui::Margin::symmetric(8, 4)),
        );
        ui.add_space(4.0);
        let filter = self.filter.trim().to_lowercase();
        let mut toggle = None;
        let mut run: Option<(String, String, bool)> = None;
        let mut show: Option<(String, String)> = None;
        let mut open: Option<(String, String)> = None;
        let single = self.schemas.len() == 1;
        let active_table = self.source.clone();
        ScrollArea::vertical()
            .id_salt("tror_db_tree")
            .auto_shrink(false)
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                for (index, schema) in self.schemas.iter().enumerate() {
                    let current = schema.name == self.current;
                    if !single {
                        let (rect, response) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 24.0), Sense::click());
                        let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
                        if response.hovered() {
                            ui.painter().rect_filled(rect, 5.0, pal.surface);
                        }
                        let glyph = if schema.open { crate::widgets::Icon::Down } else { crate::widgets::Icon::Up };
                        let arrow = egui::pos2(rect.left() + 9.0, rect.center().y);
                        if schema.open {
                            crate::widgets::paint_glyph(ui.painter(), arrow, glyph, pal.faint);
                        } else {
                            let s = Stroke::new(1.4, pal.faint);
                            ui.painter().line_segment([arrow + egui::vec2(-2.0, -4.0), arrow + egui::vec2(2.5, 0.0)], s);
                            ui.painter().line_segment([arrow + egui::vec2(2.5, 0.0), arrow + egui::vec2(-2.0, 4.0)], s);
                        }
                        ui.painter().text(
                            egui::pos2(rect.left() + 20.0, rect.center().y),
                            egui::Align2::LEFT_CENTER,
                            &schema.name,
                            FontId::new(13.0, crate::theme::medium()),
                            if current { pal.text } else { pal.subtext },
                        );
                        if response.clicked() {
                            toggle = Some(index);
                        }
                    }
                    if !schema.open && !single {
                        continue;
                    }
                    let indent = if single { 0.0 } else { 14.0 };
                    match &schema.tables {
                        None => {
                            ui.label(RichText::new("   …").color(pal.faint));
                        }
                        Some(tables) => {
                            for table in tables.iter().filter(|t| filter.is_empty() || t.to_lowercase().contains(&filter)) {
                                let (rect, response) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 24.0), Sense::click());
                                let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
                                response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, table.as_str()));
                                let chosen = active_table.as_ref().is_some_and(|s| s.schema == schema.name && &s.table == table);
                                if chosen || response.hovered() {
                                    ui.painter().rect_filled(rect, 5.0, if chosen { pal.surface } else { pal.crust });
                                }
                                crate::widgets::paint_glyph(
                                    ui.painter(),
                                    egui::pos2(rect.left() + indent + 11.0, rect.center().y),
                                    crate::widgets::Icon::Table,
                                    if chosen { pal.accent } else { pal.faint },
                                );
                                let mut job = egui::text::LayoutJob::simple_singleline(table.clone(), FontId::proportional(13.0), if chosen { pal.text } else { pal.subtext });
                                job.wrap = egui::text::TextWrapping::truncate_at_width(rect.width() - indent - 30.0);
                                let galley = ui.painter().layout_job(job);
                                ui.painter().galley(egui::pos2(rect.left() + indent + 22.0, rect.center().y - galley.size().y / 2.0), galley, pal.text);
                                let queries = self.table_queries(&schema.name, table);
                                if response.clicked() {
                                    if self.mode == Mode::Structure {
                                        show = Some((schema.name.clone(), table.clone()));
                                    } else {
                                        open = Some((schema.name.clone(), table.clone()));
                                    }
                                }
                                response.context_menu(|ui| {
                                    if ui.button(tr!("Структура")).clicked() {
                                        show = Some((schema.name.clone(), table.clone()));
                                        ui.close();
                                    }
                                    ui.separator();
                                    let source = || Source { schema: schema.name.clone(), table: table.clone() };
                                    if ui.add_enabled(!self.busy, egui::Button::new(tr!("Запомнить структуру"))).clicked() {
                                        snapshot = Some((source(), false));
                                        ui.close();
                                    }
                                    let first = self.snapshot.as_ref().map(|s| s.label.as_str());
                                    if ui.add_enabled(!self.busy && first.is_some(), egui::Button::new(tr!("Сравнить структуру…")))
                                        .on_hover_text(first.unwrap_or_default()).clicked() {
                                        snapshot = Some((source(), true));
                                        ui.close();
                                    }
                                    if ui.add_enabled(!self.busy, egui::Button::new(tr!("Экспорт данных в SQL…"))).clicked() {
                                        export = Some(source());
                                        ui.close();
                                    }
                                    ui.separator();
                                    for (label, sql) in &queries {
                                        if ui.button(*label).clicked() {
                                            run = Some((schema.name.clone(), sql.clone(), true));
                                            ui.close();
                                        }
                                    }
                                    ui.separator();
                                    if !self.read_only && ui.button(tr!("Импорт CSV в эту таблицу…")).clicked() {
                                        csv_into = Some((schema.name.clone(), table.clone()));
                                        ui.close();
                                    }
                                });
                            }
                        }
                    }
                }
            });
        if let Some((source, compare)) = snapshot {
            self.status = tr!("Чтение структуры…").into();
            self.error = false;
            self.send(Cmd::Snapshot(source, compare));
        }
        if let Some(source) = export {
            self.export_table(source);
        }
        if let Some((schema, table)) = open {
            let sql = self.table_queries(&schema, &table)[0].1.clone();
            self.current = schema.clone();
            self.open_table_tab(Source { schema, table }, sql);
        }
        if refresh {
            self.send(Cmd::Databases);
        }
        if let Some(index) = toggle {
            let schema = &mut self.schemas[index];
            schema.open = !schema.open;
            if schema.open {
                let name = schema.name.clone();
                self.current = name.clone();
                self.send(Cmd::Tables(name.clone()));
                if kind == DbKind::MySql {
                    self.run_on(format!("USE {}", kind.quote(&name)), None);
                }
            }
        }
        if let Some((schema, table)) = csv_into
            && let Some(path) = crate::system::picker::files()
                .add_filter("CSV", &["csv", "tsv", "txt"])
                .pick_file()
        {
            let full = match kind {
                DbKind::Sqlite => kind.quote(&table),
                _ => format!("{}.{}", kind.quote(&schema), kind.quote(&table)),
            };
            match Import::csv(&path, &table, full) {
                Ok(import) => self.import = Some(import),
                Err(e) => {
                    self.status = tf!("CSV не импортирован: {e}", "CSV not imported: {e}");
                    self.error = true;
                }
            }
        }
        if let Some((schema, table)) = show {
            self.current = schema.clone();
            self.mode = Mode::Structure;
            self.open_structure(Source { schema, table });
        }
        if let Some((schema, sql, show)) = run {
            self.current = schema;
            if show {
                self.sql = sql.clone();
            }
            let source = source_of(&sql, &self.current);
            self.run_on(sql, source);
        }
    }

    fn main(&mut self, ui: &mut Ui, pal: &Palette, font_size: f32) {
        ui.add_space(4.0);
        self.tab_strip(ui, pal);
        ui.add_space(6.0);
        if self.mode != Mode::Query && !self.status.is_empty() && !self.error {
            ui.add(egui::Label::new(RichText::new(&self.status).small().color(pal.subtext)).truncate());
            ui.add_space(4.0);
        }
        if self.mode == Mode::Search {
            self.search_view(ui, pal);
            return;
        }
        if self.mode == Mode::Structure {
            self.structure_view(ui, pal, font_size);
            return;
        }
        let font = FontId::monospace(font_size - 1.0);
        let mut export = None;
        let mut apply = false;
        let mut discard = false;
        let mut add_row = false;
        if !self.read_only {
            self.sql_editor(ui, pal, &font);
        } else if self.result.is_none() {
            ui.label(RichText::new(tr!("Выберите таблицу или откройте поиск по базе.")).small().color(pal.subtext));
        }
        ui.add_space(6.0);
        let has_table = self.result.as_ref().is_some_and(|t| !t.columns.is_empty());
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            ui.add(
                egui::Label::new(RichText::new(&self.status).small().color(if self.error { pal.warn } else { pal.subtext }))
                    .truncate(),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                use crate::widgets::Icon;
                if has_table {
                    if crate::widgets::icon_hint(ui, pal, Icon::Insert, tr!("Экспорт: CSV, JSON или SQL — формат выбирается в окне сохранения")).clicked()
                    {
                        export = Some(true);
                    }
                    if crate::widgets::icon_hint(ui, pal, Icon::Copy, tr!("Вся таблица результата в буфер обмена")).clicked()
                    {
                        export = Some(false);
                    }
                }
                if self.editable() && crate::widgets::icon_hint(ui, pal, Icon::Plus, tr!("Добавить строку в таблицу")).clicked() {
                    add_row = true;
                }
            });
        });
        self.page_bar(ui, pal);
        if add_row && let Some(table) = &self.result {
            self.edits.added.push(vec![None; table.columns.len()]);
        }
        if export.is_some() && self.result.as_ref().is_some_and(|t| !t.previews.is_empty()) {
            self.status = tr!("В результате есть неполные или двоичные поля. Экспорт недоступен.").into();
            self.error = true;
        } else if let (Some(to_file), Some(table)) = (export, &self.result) {
            if to_file {
                let name = self
                    .source
                    .as_ref()
                    .map_or_else(|| "result".to_owned(), |s| s.table.clone());
                if let Some(path) = crate::system::picker::files()
                    .set_file_name(format!("{name}.csv"))
                    .add_filter(tr!("CSV, разделитель «;»"), &["csv"])
                    .add_filter("JSON", &["json"])
                    .add_filter(tr!("SQL — команды INSERT"), &["sql"])
                    .save_file()
                {
                    let text = match path.extension().and_then(|e| e.to_str()) {
                        Some(e) if e.eq_ignore_ascii_case("json") => json(table),
                        Some(e) if e.eq_ignore_ascii_case("sql") => inserts(table, self.kind, &name),
                        _ => csv(table, ';'),
                    };
                    match std::fs::write(&path, text) {
                        Ok(()) => self.status = tf!("Сохранено: {}", "Saved: {}", path.display()),
                        Err(e) => {
                            self.status = tf!("Не сохранено: {e}", "Not saved: {e}");
                            self.error = true;
                        }
                    }
                }
            } else {
                ui.ctx().copy_text(csv(table, '\t'));
            }
        }
        if let Some(table) = &self.result
            && !table.columns.is_empty()
            && self.source.is_some()
            && !self.read_only && self.keys.is_empty()
        {
            ui.label(
                RichText::new(tr!("У таблицы нет первичного ключа — правка в сетке недоступна, меняйте данные запросами."))
                    .small()
                    .color(pal.faint),
            );
        }
        ui.add_space(4.0);
        let fade = ((self.now - self.shown_at) / 0.25).clamp(0.0, 1.0) as f32;
        if fade < 1.0 {
            ui.ctx().request_repaint();
        }
        let pending = self.edits.count();
        let room = ui.available_height() - if pending > 0 { 40.0 } else { 0.0 };
        ui.allocate_ui(egui::vec2(ui.available_width(), room.max(60.0)), |ui| {
            ui.set_opacity(fade);
            self.grid(ui, pal, &font, font_size);
        });
        if pending > 0 {
            egui::Frame::new()
                .fill(pal.warn.gamma_multiply(0.14))
                .corner_radius(6.0)
                .inner_margin(egui::Margin::symmetric(10, 4))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(tf!("Не сохранено изменений: {pending}", "Unsaved changes: {pending}"))
                                .small()
                                .color(pal.warn),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.add(crate::widgets::primary(tr!("Применить"), pal)).lit(ui).clicked() {
                                apply = true;
                            }
                            if ui.button(tr!("Отменить")).clicked() {
                                discard = true;
                            }
                        });
                    });
                });
        }
        if discard {
            self.edits = Edits::default();
        }
        if apply {
            match self.statements() {
                Ok(statements) if !statements.is_empty() => self.edits.confirm = Some(statements),
                Err(e) => { self.status = e; self.error = true; }
                _ => {}
            }
        }
    }

}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn statements_without_where_are_caught() {
        assert!(editor::risky(DbKind::MySql, "DELETE FROM users"));
        assert!(editor::risky(DbKind::MySql, "update goods set price = 0"));
        assert!(!editor::risky(DbKind::MySql, "UPDATE goods SET price = 0 WHERE id = 5"));
        assert!(!editor::risky(DbKind::MySql, "select * from users"));
        assert!(!editor::risky(DbKind::MySql, "delete from `users` where `id`=1"));
    }

    #[test]
    fn names_are_quoted_and_csv_is_escaped() {
        assert_eq!(quote_name("b_user"), "`b_user`");
        assert_eq!(quote_name("we`ird"), "`we``ird`");
        assert_eq!(DbKind::Postgres.quote("a\"b"), "\"a\"\"b\"");
        assert_eq!(DbKind::MySql.literal(Some("it's \\")), "'it''s \\\\'");
        assert_eq!(DbKind::Sqlite.literal(Some("it's \\")), "'it''s \\'");
        assert_eq!(DbKind::Sqlite.literal(None), "NULL");
        let table = Table {
            columns: vec!["id".into(), "title".into()],
            rows: vec![
                vec![Some("1".into()), Some("a;b".into())],
                vec![Some("2".into()), None],
                vec![Some("3".into()), Some("say \"hi\"".into())],
            ],
            affected: 0,
            info: String::new(),
            elapsed: Duration::ZERO,
            truncated: false,
            ..Table::empty()
        };
        assert_eq!(
            csv(&table, ';'),
            "id;title\n1;\"a;b\"\n2;\n3;\"say \"\"hi\"\"\"\n"
        );
    }

    #[test]
    fn result_exports_as_json_and_inserts() {
        let table = Table {
            columns: vec!["id".into(), "name".into()],
            rows: vec![
                vec![Some("1".into()), Some("O'Neil".into())],
                vec![Some("2".into()), None],
            ],
            ..Table::empty()
        };
        let parsed: serde_json::Value = serde_json::from_str(&json(&table)).unwrap();
        assert_eq!(parsed[0]["name"], "O'Neil");
        assert!(parsed[1]["name"].is_null());
        assert_eq!(
            inserts(&table, DbKind::MySql, "users"),
            "INSERT INTO `users` (`id`, `name`) VALUES ('1', 'O''Neil');\nINSERT INTO `users` (`id`, `name`) VALUES ('2', NULL);\n"
        );
    }

    #[test]
    fn values_become_text() {
        assert_eq!(cell(mysql::Value::NULL), None);
        assert_eq!(cell(mysql::Value::Int(-5)).as_deref(), Some("-5"));
        assert_eq!(
            cell(mysql::Value::Bytes("привет".as_bytes().to_vec())).as_deref(),
            Some("привет")
        );
        assert_eq!(
            cell(mysql::Value::Date(2026, 3, 9, 4, 5, 6, 0)).as_deref(),
            Some("2026-03-09 04:05:06")
        );
        let long = cell(mysql::Value::Bytes(vec![b'x'; MAX_CELL + 50])).unwrap();
        assert_eq!(long.chars().count(), MAX_CELL + 1);
    }

    #[test]
    fn sources_are_found_in_simple_selects() {
        assert_eq!(
            source_of("SELECT * FROM `shop`.`goods` LIMIT 200", "x"),
            Some(Source {
                schema: "shop".into(),
                table: "goods".into()
            })
        );
        assert_eq!(
            source_of("select * from b_iblock_element where ID > 5;", "site"),
            Some(Source {
                schema: "site".into(),
                table: "b_iblock_element".into()
            })
        );
        assert_eq!(source_of("SELECT id FROM t", "x"), None);
        assert_eq!(source_of("SELECT * FROM a JOIN b ON 1", "x"), None);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn mysql_sha256_password_only_over_tls() {
        use std::io::{Read, Write};
        use std::net::TcpListener;
        use std::time::Duration;

        fn packet(stream: &mut impl Write, seq: u8, data: &[u8]) {
            let len = data.len() as u32;
            let mut header = len.to_le_bytes();
            header[3] = seq;
            stream.write_all(&header).unwrap();
            stream.write_all(data).unwrap();
            stream.flush().unwrap();
        }

        fn receive(stream: &mut impl Read) -> Vec<u8> {
            let mut header = [0; 4];
            stream.read_exact(&mut header).unwrap();
            header[3] = 0;
            let mut data = vec![0; u32::from_le_bytes(header) as usize];
            stream.read_exact(&mut data).unwrap();
            data
        }

        let dir = std::env::temp_dir().join(format!("tror-db-tls-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let cert = dir.join("cert.pem");
        let key = dir.join("key.pem");
        assert!(std::process::Command::new("openssl")
            .args(["req", "-x509", "-newkey", "rsa:2048", "-nodes", "-days", "1", "-subj", "/CN=localhost", "-addext", "subjectAltName=DNS:localhost,IP:127.0.0.1", "-keyout"])
            .arg(&key).arg("-out").arg(&cert)
            .stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null())
            .status().unwrap().success());
        let identity = native_tls::Identity::from_pkcs8(
            &std::fs::read(&cert).unwrap(), &std::fs::read(&key).unwrap()
        ).unwrap();
        let acceptor = native_tls::TlsAcceptor::new(identity).unwrap();
        for (tls, switch) in [(false, false), (true, false), (true, true)] {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let port = listener.local_addr().unwrap().port();
            let acceptor = acceptor.clone();
            let server = std::thread::spawn(move || {
                let (mut stream, _) = listener.accept().unwrap();
                stream.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
                stream.set_write_timeout(Some(Duration::from_secs(5))).unwrap();
                let mut handshake = b"\x0a8.0.35\0\x01\0\0\0abcdefgh\0".to_vec();
                handshake.extend_from_slice(&[0x05, 0x8a, 45, 2, 0, 8, 0, 21]);
                handshake.extend_from_slice(&[0; 10]);
                handshake.extend_from_slice(b"ijklmnopqrst\0");
                handshake.extend_from_slice(if switch { b"mysql_native_password\0".as_slice() } else { b"sha256_password\0".as_slice() });
                packet(&mut stream, 0, &handshake);
                if !tls {
                    let mut bytes = Vec::new();
                    stream.read_to_end(&mut bytes).unwrap();
                    assert!(bytes.is_empty() || bytes == [1, 0, 0, 1, 1] || bytes == [1, 0, 0, 0, 1], "{bytes:?}");
                    return;
                }
                let ssl_request = receive(&mut stream);
                assert_eq!(ssl_request.len(), 32);
                let mut stream = acceptor.accept(stream).unwrap();
                let response = receive(&mut stream);
                if switch {
                    packet(&mut stream, 3, b"\xfesha256_password\0abcdefghijklmnopqrst\0");
                    assert_eq!(receive(&mut stream), b"test-password\0");
                    packet(&mut stream, 5, &[0, 0, 0, 2, 0, 0, 0]);
                } else {
                    assert!(response.windows(14).any(|w| w == b"test-password\0"));
                    packet(&mut stream, 3, &[0, 0, 0, 2, 0, 0, 0]);
                }
                let _ = receive(&mut stream);
            });
            let opts = mysql::OptsBuilder::new()
                .ip_or_hostname(Some("127.0.0.1")).tcp_port(port).user(Some("test"))
                .pass(Some("test-password")).prefer_socket(false)
                .max_allowed_packet(Some(1024 * 1024))
                .tcp_connect_timeout(Some(Duration::from_secs(5)))
                .read_timeout(Some(Duration::from_secs(5)))
                .ssl_opts(tls.then(|| mysql::SslOpts::default().with_root_cert_path(Some(cert.clone()))));
            let connection = mysql::Conn::new(opts);
            if tls {
                drop(connection.unwrap());
            } else {
                assert!(matches!(&connection, Err(mysql::Error::DriverError(mysql::DriverError::UnknownAuthPlugin(name))) if name == "sha256_password"), "{:?}", connection.err());
            }
            server.join().unwrap();
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn sqlite_editing_roundtrip() {
        let dir = std::env::temp_dir().join(format!("tror-db-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("shop.db");
        let _ = std::fs::remove_file(&path);
        let profile = DbProfile {
            kind: DbKind::Sqlite,
            file: path.display().to_string(),
            ..Default::default()
        };
        let (mut engine, version) = open_engine(&profile, String::new(), 0).unwrap();
        assert!(version.starts_with("SQLite"));
        engine
            .query("CREATE TABLE goods (id INTEGER PRIMARY KEY, title TEXT, price REAL); INSERT INTO goods (title, price) VALUES ('Чайник', 990.5), ('Кружка', NULL)")
            .unwrap();
        assert_eq!(engine.databases().unwrap(), vec!["main"]);
        assert_eq!(engine.tables("main").unwrap(), vec!["goods"]);
        let source = Source {
            schema: "main".into(),
            table: "goods".into(),
        };
        assert_eq!(engine.primary_key(&source), vec!["id"]);
        let mut panel = DbPanel {
            kind: DbKind::Sqlite,
            source: Some(source.clone()),
            keys: vec!["id".into()],
            result: Some(engine.query("SELECT * FROM goods").unwrap()),
            ..Default::default()
        };
        assert_eq!(panel.result.as_ref().unwrap().rows[0][1].as_deref(), Some("Чайник"));
        panel.set_cell(1, 2, Some("150".into()));
        panel.set_cell(0, 1, Some("Чайник 'Ретро'".into()));
        panel.set_cell(0, 1, Some("Чайник".into()));
        panel.edits.deleted.push(0);
        panel.edits.added.push(vec![None, Some("Ложка".into()), Some("12".into())]);
        let statements = panel.statements().unwrap();
        assert_eq!(
            statements,
            vec![
                r#"UPDATE "main"."goods" SET "price" = '150' WHERE typeof("id") = 'integer' AND "id" = CAST('2' AS INTEGER) AND "price" IS NULL"#.to_owned(),
                r#"DELETE FROM "main"."goods" WHERE typeof("id") = 'integer' AND "id" = CAST('1' AS INTEGER) AND typeof("title") = 'text' AND "title" COLLATE BINARY = 'Чайник' AND typeof("price") = 'real' AND "price" = CAST('990.5' AS REAL)"#.to_owned(),
                "INSERT INTO \"main\".\"goods\" (\"title\", \"price\") VALUES ('Ложка', '12')".to_owned(),
            ]
        );
        engine.batch(&statements).unwrap();
        let after = engine.query("SELECT title, price FROM goods ORDER BY id").unwrap();
        assert_eq!(
            after.rows,
            vec![
                vec![Some("Кружка".into()), Some("150".into())],
                vec![Some("Ложка".into()), Some("12".into())],
            ]
        );
        assert!(engine.batch(&["UPDATE nope SET x = 1".into()]).is_err());
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    #[ignore]
    fn live_mysql_server() {
        let profile = DbProfile {
            user: std::env::var("TROR_TEST_DB_USER").unwrap(),
            password: std::env::var("TROR_TEST_DB_PASSWORD").unwrap(),
            ..Default::default()
        };
        let (mut engine, _) = open_engine(&profile, "127.0.0.1".into(), 3307).unwrap();
        let dbs = engine.databases().unwrap();
        assert!(dbs.iter().any(|d| d == "shop"), "{dbs:?}");
        let table = engine.query("SELECT id, title, price FROM shop.goods").unwrap();
        assert_eq!(table.columns, ["id", "title", "price"]);
        assert_eq!(table.rows.len(), 3);
        assert_eq!(table.rows[1][1].as_deref(), Some("Чайник"));
        assert_eq!(table.rows[2][2], None);
        assert!(engine.query("SELEC nonsense").is_err());
    }

    #[test]
    #[ignore]
    fn live_postgres_server() {
        let profile = DbProfile {
            kind: DbKind::Postgres,
            user: std::env::var("TROR_TEST_DB_USER").unwrap(),
            password: std::env::var("TROR_TEST_DB_PASSWORD").unwrap(),
            database: "shop".into(),
            ..Default::default()
        };
        let (mut engine, version) = open_engine(&profile, "127.0.0.1".into(), 5432).unwrap();
        assert!(version.starts_with("PostgreSQL"), "{version}");
        engine
            .query("DROP TABLE IF EXISTS goods; CREATE TABLE goods (id serial PRIMARY KEY, title text, price numeric); INSERT INTO goods (title, price) VALUES ('Чайник', 990.5), ('Кружка', NULL)")
            .unwrap();
        assert!(engine.databases().unwrap().contains(&"public".to_owned()));
        assert!(engine.tables("public").unwrap().contains(&"goods".to_owned()));
        let source = Source {
            schema: "public".into(),
            table: "goods".into(),
        };
        assert_eq!(engine.primary_key(&source), vec!["id"]);
        let table = engine.query("SELECT * FROM goods ORDER BY id").unwrap();
        assert_eq!(table.rows[0][1].as_deref(), Some("Чайник"));
        assert_eq!(table.rows[1][2], None);
        engine
            .batch(&["UPDATE \"public\".\"goods\" SET \"price\" = '5' WHERE \"id\" = '2'".into()])
            .unwrap();
        let table = engine.query("SELECT price FROM goods WHERE id = 2").unwrap();
        assert_eq!(table.rows[0][0].as_deref(), Some("5"));
        assert!(engine.query("SELEC nonsense").is_err());
    }
}
#[cfg(test)]
mod idle {
    use super::*;

    #[test]
    #[ignore]
    fn live_idle_reconnect() {
        let profile = DbProfile {
            user: std::env::var("TROR_TEST_DB_USER").unwrap(),
            password: std::env::var("TROR_TEST_DB_PASSWORD").unwrap(),
            port: 3306,
            ..Default::default()
        };
        let (mut raw, _) = open_engine(&profile, "127.0.0.1".into(), 3306).unwrap();
        std::thread::sleep(Duration::from_secs(7));
        eprintln!("raw after idle: {:?}", raw.query("SELECT 1").err());
        let (tx, cmds) = channel();
        let (events, rx) = channel();
        std::thread::spawn(move || serve(profile, None, cmds, events, &|| {}));
        assert!(matches!(rx.recv().unwrap(), Event::Connected(_)));
        tx.send(Cmd::Query("USE demo".into(), None, Default::default())).unwrap();
        assert!(matches!(rx.recv().unwrap(), Event::Result(..)));
        tx.send(Cmd::Query("SELECT v FROM x".into(), None, Default::default())).unwrap();
        assert!(matches!(rx.recv().unwrap(), Event::Result(..)));
        std::thread::sleep(Duration::from_secs(9));
        tx.send(Cmd::Query("SELECT v FROM x".into(), None, Default::default())).unwrap();
        match rx.recv().unwrap() {
            Event::Result(t, ..) => assert_eq!(t.rows[0][0].as_deref(), Some("a")),
            Event::Error(e) => panic!("{e}"),
            _ => panic!(),
        }
    }
}
#[cfg(test)]
mod idle_pg {
    use super::*;

    #[test]
    #[ignore]
    fn live_pg_idle_reconnect() {
        let profile = DbProfile {
            kind: DbKind::Postgres,
            user: "postgres".into(),
            port: 5433,
            database: "postgres".into(),
            ..Default::default()
        };
        let (mut raw, _) = open_engine(&profile, "127.0.0.1".into(), 5433).unwrap();
        std::thread::sleep(Duration::from_secs(7));
        eprintln!("raw after idle: {:?}", raw.query("SELECT 1").err());
        let (tx, cmds) = channel();
        let (events, rx) = channel();
        std::thread::spawn(move || serve(profile, None, cmds, events, &|| {}));
        assert!(matches!(rx.recv().unwrap(), Event::Connected(_)));
        std::thread::sleep(Duration::from_secs(9));
        tx.send(Cmd::Query("SELECT v FROM x".into(), None, Default::default())).unwrap();
        match rx.recv().unwrap() {
            Event::Result(t, ..) => assert_eq!(t.rows[0][0].as_deref(), Some("a")),
            Event::Error(e) => panic!("{e}"),
            _ => panic!(),
        }
    }
}

#[cfg(test)]
mod sql_tests {
    use super::*;

    #[test]
    fn csv_becomes_inserts() {
        let rows = parse_csv("\u{feff}id;name;note\r\n1;\"Иван; мл.\";\n2;\"\";\"say \"\"hi\"\"\"\n");
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[1], [Some("1".into()), Some("Иван; мл.".into()), None]);
        assert_eq!(rows[2], [Some("2".into()), Some(String::new()), Some("say \"hi\"".into())]);
        let header: Vec<String> = rows[0].iter().map(|c| c.clone().unwrap_or_default()).collect();
        let (inserts, _) = import::csv_batches(&header, &header, &rows[1..], DbKind::Sqlite, "\"t\"").unwrap();
        assert_eq!(inserts[0], "INSERT INTO \"t\" (\"id\", \"name\", \"note\") VALUES ('1', 'Иван; мл.', NULL), ('2', '', 'say \"hi\"')");
        let mut statements: Vec<String> = rows[1..].iter().map(|r| format!("INSERT INTO t VALUES ({})", r.iter().map(|c| DbKind::Sqlite.literal(c.as_deref())).collect::<Vec<_>>().join(", "))).collect();
        let path = std::env::temp_dir().join(format!("tror-import-{}.db", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let profile = DbProfile {
            kind: DbKind::Sqlite,
            file: path.display().to_string(),
            ..Default::default()
        };
        let (mut engine, _) = open_engine(&profile, String::new(), 0).unwrap();
        engine
            .query("CREATE TABLE t (id INTEGER, name TEXT, note TEXT)")
            .unwrap();
        assert_eq!(engine.import(&statements, &mut |_, _| {}).unwrap(), 2);
        statements.push("INSERT INTO nowhere VALUES (1)".into());
        let error = engine.import(&statements, &mut |_, _| {}).unwrap_err();
        assert!(error.contains("3"), "{error}");
        let count = engine.query("SELECT COUNT(*), SUM(note IS NULL) FROM t").unwrap();
        assert_eq!(count.rows[0][0].as_deref(), Some("2"));
        assert_eq!(count.rows[0][1].as_deref(), Some("1"));
        drop(engine);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn search_conditions_per_engine() {
        let cols = vec!["a".to_owned(), "b".to_owned()];
        let find = |case, exact| Find {
            needle: "50%_x".into(),
            case,
            exact,
            ..Default::default()
        };
        assert_eq!(
            find(false, false).condition(DbKind::MySql, &cols),
            "LOWER(CAST(`a` AS CHAR)) LIKE LOWER('%50!%!_x%') ESCAPE '!' OR LOWER(CAST(`b` AS CHAR)) LIKE LOWER('%50!%!_x%') ESCAPE '!'"
        );
        assert_eq!(
            find(true, false).condition(DbKind::Postgres, &cols[..1]),
            "\"a\"::text LIKE '%50!%!_x%' ESCAPE '!'"
        );
        assert_eq!(
            find(false, false).condition(DbKind::Postgres, &cols[..1]),
            "\"a\"::text ILIKE '%50!%!_x%' ESCAPE '!'"
        );
        assert_eq!(
            find(true, true).condition(DbKind::MySql, &cols[..1]),
            "BINARY CAST(`a` AS CHAR) = '50%_x'"
        );
    }
}
