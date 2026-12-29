use eframe::egui::{self, Color32, CornerRadius, Margin, Stroke};
use egui_stack::{DockState, NodeIndex, NodePath, Style, SurfaceIndex};
use serde::{Deserialize, Serialize};

use crate::theme::{self, Palette};


#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub enum Pane {
    Welcome,
    Doc(u64),
    Hosts,
    Hosts2,
    Console,
    Log,
    ServerSearch,
    Settings,
    Diff,
    Db,
    Make,
    Preview,
    Project,
    HostsN(u8),
    Plugin(u64),
    Project2,
    FindFiles,
    FileHistory,
    WorkLog,
    Publish,
    Navigation,
    PluginAccess,
    Snippets,
    Drafts,
    DraftSource(u64),
}

static PLUGIN_PANES: std::sync::Mutex<Vec<(u64, String, String)>> = std::sync::Mutex::new(Vec::new());

pub fn set_plugin_panes(panes: Vec<(u64, String, String)>) {
    if let Ok(mut list) = PLUGIN_PANES.lock() {
        *list = panes;
    }
}

fn plugin_pane(key: u64) -> Option<(String, String)> {
    PLUGIN_PANES
        .lock()
        .ok()?
        .iter()
        .find(|p| p.0 == key)
        .map(|p| (p.1.clone(), p.2.clone()))
}

pub fn plugin_key(plugin: &str, panel: &str) -> u64 {
    format!("{plugin}/{panel}")
        .bytes()
        .fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ b as u64).wrapping_mul(0x0100_0000_01b3))
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Preset {
    Canvas,
    Server,
    #[default]
    Focus,
}

#[derive(PartialEq)]
enum Zone {
    Center,
    Left,
    Bottom,
}

impl Pane {
    pub fn hosts(index: usize) -> Pane {
        match index {
            0 => Pane::Hosts,
            1 => Pane::Hosts2,
            n => Pane::HostsN(n.min(250) as u8),
        }
    }

    pub fn host_index(self) -> Option<usize> {
        match self {
            Pane::Hosts => Some(0),
            Pane::Hosts2 => Some(1),
            Pane::HostsN(n) => Some(n as usize),
            _ => None,
        }
    }

    pub fn min_size(self) -> (f32, f32) {
        match self {
            Pane::Welcome | Pane::Doc(_) | Pane::DraftSource(_) => (120.0, 60.0),
            Pane::Hosts | Pane::Hosts2 | Pane::HostsN(_) | Pane::Project | Pane::Project2 => (170.0, 120.0),
            Pane::Log => (200.0, 80.0),
            Pane::Console => (240.0, 100.0),
            Pane::Publish | Pane::ServerSearch => (240.0, 100.0),
            Pane::Navigation => (248.0, 180.0),
            Pane::FindFiles => (220.0, 160.0),
            Pane::Db => (300.0, 160.0),
            Pane::Make => (240.0, 160.0),
            Pane::Settings | Pane::Diff => (320.0, 160.0),
            Pane::Preview => (200.0, 120.0),
            Pane::Snippets => (280.0, 190.0),
            Pane::Drafts | Pane::PluginAccess | Pane::FileHistory | Pane::WorkLog => (248.0, 150.0),
            Pane::Plugin(_) => (180.0, 100.0),
        }
    }

    pub fn title(self) -> String {
        match self {
            Pane::Hosts2 => tr!("Подключение 2").into(),
            Pane::HostsN(n) => tf!("Подключение {}", "Connection {}", n as usize + 1),
            Pane::Plugin(key) => plugin_pane(key).map_or_else(|| tr!("Плагин").into(), |p| p.0),
            other => other.label().into(),
        }
    }

    fn label(self) -> &'static str {
        match self {
            Pane::FileHistory => tr!("История файла"),
            Pane::Publish => tr!("Выкладка"),
            Pane::Snippets => tr!("Сниппеты"),
            Pane::Drafts => tr!("Восстановление"),
            Pane::DraftSource(_) => tr!("Оригинал"),
            Pane::PluginAccess => tr!("Доступ плагинов"),
            Pane::WorkLog => tr!("Журнал работ"),
            Pane::Welcome => "TrorPad",
            Pane::Doc(_) => "",
            Pane::Hosts => tr!("Удалённые хосты"),
            Pane::Hosts2 | Pane::HostsN(_) | Pane::Plugin(_) => "",
            Pane::Project => tr!("Проект"),
            Pane::Project2 => tr!("Проект 2"),
            Pane::Console => tr!("Консоль"),
            Pane::Log => tr!("Журнал"),
            Pane::ServerSearch => tr!("Поиск на сервере"),
            Pane::Navigation => tr!("Навигация"),
            Pane::FindFiles => tr!("Поиск по файлам"),
            Pane::Settings => tr!("Настройки"),
            Pane::Diff => tr!("Сравнение"),
            Pane::Db => tr!("База данных"),
            Pane::Make => tr!("Makefile"),
            Pane::Preview => tr!("Предпросмотр"),
        }
    }

    fn zone(self) -> Zone {
        match self {
            Pane::Hosts | Pane::Hosts2 | Pane::HostsN(_) | Pane::Project | Pane::Project2 | Pane::FindFiles | Pane::FileHistory | Pane::WorkLog | Pane::Navigation => Zone::Left,
            Pane::Console | Pane::Log | Pane::ServerSearch | Pane::Publish | Pane::PluginAccess | Pane::Drafts | Pane::Snippets => Zone::Bottom,
            Pane::Plugin(key) => match plugin_pane(key).map(|p| p.1).as_deref() {
                Some("bottom") => Zone::Bottom,
                Some("center") => Zone::Center,
                _ => Zone::Left,
            },
            _ => Zone::Center,
        }
    }
}

pub fn new() -> DockState<Pane> {
    let mut dock = DockState::new(vec![Pane::Welcome]);
    translate(&mut dock);
    dock
}

pub fn translate(dock: &mut DockState<Pane>) {
    let t = &mut dock.translations;
    t.tab_context_menu.close_button = tr!("Закрыть").into();
    t.tab_context_menu.eject_button = tr!("Сделать плавающей панелью").into();
    t.tab_context_menu.hide_tab_bar_button = tr!("Скрыть заголовок").into();
    t.tab_context_menu.show_tab_bar_button = tr!("Показать заголовок").into();
    t.leaf.close_button_disabled_tooltip = tr!("Здесь есть вкладки, которые нельзя закрыть").into();
    t.leaf.close_all_button = tr!("Закрыть окно").into();
    t.leaf.close_all_button_disabled_tooltip = tr!("В окне есть вкладки, которые нельзя закрыть").into();
    t.leaf.minimize_button = tr!("Свернуть окно").into();
}

pub fn has(dock: &DockState<Pane>, pane: Pane) -> bool {
    dock.find_tab(&pane).is_some()
}

pub fn hide(dock: &mut DockState<Pane>, pane: Pane) {
    if let Some(path) = dock.find_tab(&pane) {
        dock.remove_tab(path);
    }
}

fn zone_leaf(dock: &DockState<Pane>, zone: Zone) -> Option<NodePath> {
    let fits = |path: NodePath| {
        dock.leaf(path)
            .is_ok_and(|leaf| leaf.tabs().iter().any(|tab| tab.zone() == zone))
    };
    if let Some(path) = dock.focused_leaf()
        && fits(path)
    {
        return Some(path);
    }
    let main = dock
        .iter_leaves()
        .map(|(path, _)| path)
        .find(|path| path.surface == SurfaceIndex::main() && fits(*path));
    main.or_else(|| dock.iter_leaves().map(|(path, _)| path).find(|p| fits(*p)))
}

pub type Floats = Vec<(Pane, [f32; 4])>;

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Home {
    pub anchor: Pane,
    pub how: u8,
    pub depth: u8,
    pub share: f32,
}

thread_local! {
    static KNOWN: std::cell::RefCell<Vec<(Pane, bool, f32)>> = const { std::cell::RefCell::new(Vec::new()) };
}

fn known_px(pane: Pane, horizontal: bool) -> Option<f32> {
    KNOWN.with_borrow(|k| {
        k.iter()
            .find(|(p, h, _)| *p == pane && *h == horizontal)
            .map(|(_, _, px)| *px)
    })
}

pub fn leaf_rigid(tabs: &[Pane]) -> egui::Vec2 {
    if tabs.is_empty() || !tabs.iter().all(steady) {
        return egui::Vec2::ZERO;
    }
    let min = leaf_min(tabs) - egui::vec2(0.0, 34.0);
    let first = tabs[0];
    egui::vec2(
        known_px(first, true).unwrap_or(min.x).max(min.x),
        known_px(first, false).unwrap_or(min.y).max(min.y),
    )
    .max(egui::vec2(1.0, 1.0))
}

thread_local! {
    static HOMES: std::cell::RefCell<Vec<(Pane, Home)>> = const { std::cell::RefCell::new(Vec::new()) };
}

pub fn homes() -> Vec<(Pane, Home)> {
    HOMES.with_borrow(|h| h.clone())
}

pub fn set_homes(homes: Vec<(Pane, Home)>) {
    HOMES.with_borrow_mut(|list| *list = homes);
}

fn first_tab(tree: &egui_stack::Tree<Pane>, node: NodeIndex) -> Option<Pane> {
    match &tree[node] {
        egui_stack::Node::Leaf(leaf) => leaf.tabs().first().copied(),
        other => other.children().iter().find_map(|c| first_tab(tree, *c)),
    }
}

fn side(tree: &egui_stack::Tree<Pane>, node: NodeIndex) -> bool {
    match &tree[node] {
        egui_stack::Node::Leaf(leaf) => !leaf.tabs().is_empty() && leaf.tabs().iter().all(steady),
        egui_stack::Node::Empty => false,
        other => other.children().iter().all(|c| side(tree, *c)),
    }
}

fn steady(tab: &Pane) -> bool {
    !matches!(tab, Pane::Doc(_) | Pane::Welcome)
}

pub fn remember_homes(dock: &DockState<Pane>) {
    let tree = dock.main_surface();
    let mut found = Vec::new();
    for (path, tab) in dock.iter_all_tabs() {
        if path.surface != SurfaceIndex::main() || !steady(tab) {
            continue;
        }
        let Some(leaf) = tree[path.node].get_leaf() else {
            continue;
        };
        if leaf.tabs().len() > 1 {
            let others = leaf.tabs().iter().filter(|t| *t != tab);
            let anchor = others.clone().find(|t| steady(t)).or_else(|| others.clone().next());
            if let Some(anchor) = anchor {
                found.push((*tab, Home { anchor: *anchor, how: 0, depth: 0, share: 0.5 }));
            }
            continue;
        }
        let Some(parent) = tree.parent(path.node) else {
            continue;
        };
        let Some(linear) = tree[parent].get_linear() else {
            continue;
        };
        let Some(index) = linear.position(path.node) else {
            continue;
        };
        let (other, before) = if index + 1 < linear.len() {
            (index + 1, true)
        } else if index > 0 {
            (index - 1, false)
        } else {
            continue;
        };
        let neighbour = linear.children()[other];
        let Some(anchor) = first_tab(tree, neighbour) else {
            continue;
        };
        let Some(anchor_path) = dock.find_tab(&anchor) else {
            continue;
        };
        let mut depth = 0u8;
        let mut node = anchor_path.node;
        while node != neighbour {
            match tree.parent(node) {
                Some(up) => {
                    node = up;
                    depth += 1;
                }
                None => break,
            }
        }
        let horizontal = matches!(linear.dir, egui_stack::LinearDir::Horizontal);
        let how = match (horizontal, before) {
            (true, true) => 1,
            (true, false) => 2,
            (false, true) => 3,
            (false, false) => 4,
        };
        let shares = linear.shares();
        let share = shares[index] / (shares[index] + shares[other]).max(f32::EPSILON);
        found.push((*tab, Home { anchor, how, depth, share }));
    }
    if found.is_empty() {
        return;
    }
    HOMES.with_borrow_mut(|list| {
        for (pane, home) in found {
            list.retain(|(p, _)| *p != pane);
            list.push((pane, home));
        }
    });
}

fn go_home(dock: &mut DockState<Pane>, pane: Pane) -> bool {
    let Some(home) = homes().into_iter().find(|(p, _)| *p == pane).map(|(_, h)| h) else {
        return false;
    };
    let found = dock
        .find_tab(&home.anchor)
        .map(|p| (p.surface, p.node))
        .or_else(|| {
            (!steady(&home.anchor))
                .then(|| zone_leaf(dock, Zone::Center))
                .flatten()
                .map(|p| (p.surface, p.node))
        });
    let Some((surface, anchor_node)) = found else {
        return false;
    };
    if surface != SurfaceIndex::main() {
        return false;
    }
    let tree = dock.main_surface_mut();
    if home.how == 0 {
        if let Some(leaf) = tree[anchor_node].get_leaf_mut() {
            leaf.append_tab(pane);
            return true;
        }
        return false;
    }
    let mut node = anchor_node;
    for _ in 0..home.depth {
        match tree.parent(node) {
            Some(up) => node = up,
            None => break,
        }
    }
    let horizontal = matches!(home.how, 1 | 2);
    let span = tree[node]
        .rect()
        .filter(|r| r.is_finite())
        .map(|r| if horizontal { r.width() } else { r.height() })
        .unwrap_or(0.0);
    let share = match known_px(pane, horizontal) {
        Some(px) if span > px + 100.0 => px / span,
        _ => home.share,
    };
    let keep = (1.0 - share).clamp(0.05, 0.95);
    match home.how {
        1 => tree.split_left(node, keep, vec![pane]),
        2 => tree.split_right(node, keep, vec![pane]),
        3 => tree.split_above(node, keep, vec![pane]),
        _ => tree.split_below(node, keep, vec![pane]),
    };
    true
}

#[derive(Default)]
pub struct Sizes {
    pub known: Vec<(Pane, bool, f32)>,
    pub seen: std::collections::HashMap<usize, (f32, Vec<Pane>)>,
    pub changed: bool,
    pub prepared_shares: Vec<(NodeIndex, Vec<f32>)>,
}

pub fn prepare_sizes(dock: &mut DockState<Pane>, sizes: &mut Sizes, rect: egui::Rect, pixels_per_point: f32) {
    let tree = dock.main_surface_mut();
    let mut seen = std::collections::HashMap::new();
    let root = NodeIndex::root();
    sizes.prepared_shares.clear();
    if !tree.is_empty() {
        tree[root].set_rect(rect);
        let nodes: Vec<_> = tree.breadth_first_index_iter().collect();
        for index in nodes {
            adjust_size(tree, sizes, &mut seen, index, false);
            let Some(linear) = tree[index].get_linear() else { continue; };
            sizes.prepared_shares.push((index, linear.shares().to_vec()));
            let collapsed: Vec<Option<i32>> = linear.children().iter().map(|&child| {
                (linear.dir == egui_stack::LinearDir::Vertical && tree[child].is_collapsed())
                    .then(|| tree[child].collapsed_leaf_count())
            }).collect();
            let rects = linear.child_rects(&collapsed, pixels_per_point, GAP, 34.0, rect);
            for (child, part) in rects {
                tree[child].set_rect(part);
            }
        }
    }
    sizes.seen = seen;
    KNOWN.with_borrow_mut(|k| k.clone_from(&sizes.known));
}

pub fn finish_sizes(dock: &mut DockState<Pane>, sizes: &mut Sizes) {
    let tree = dock.main_surface_mut();
    let changed: Vec<_> = sizes.prepared_shares.iter().filter_map(|(index, before)| {
        tree.iter().nth(index.0).and_then(|node| node.get_linear())
            .filter(|linear| linear.shares().len() == before.len() && linear.shares() != before.as_slice())
            .map(|_| *index)
    }).collect();
    let mut seen = sizes.seen.clone();
    for index in changed {
        adjust_size(tree, sizes, &mut seen, index, true);
    }
    sizes.seen = seen;
    KNOWN.with_borrow_mut(|k| k.clone_from(&sizes.known));
}

#[cfg(test)]
fn keep_sizes(dock: &mut DockState<Pane>, sizes: &mut Sizes, dragging: bool) {
    let tree = dock.main_surface_mut();
    let nodes: Vec<_> = tree.breadth_first_index_iter().collect();
    let mut seen = std::collections::HashMap::new();
    for index in nodes {
        adjust_size(tree, sizes, &mut seen, index, dragging);
    }
    sizes.seen = seen;
    KNOWN.with_borrow_mut(|k| k.clone_from(&sizes.known));
}

fn adjust_size(
    tree: &mut egui_stack::Tree<Pane>,
    sizes: &mut Sizes,
    seen: &mut std::collections::HashMap<usize, (f32, Vec<Pane>)>,
    index: NodeIndex,
    dragging: bool,
) {
    let Some(linear) = tree[index].get_linear() else {
        return;
    };
    let horizontal = matches!(linear.dir, egui_stack::LinearDir::Horizontal);
    let rect = linear.rect();
    let span = if horizontal { rect.width() } else { rect.height() };
    if !span.is_finite() || span < 50.0 {
        return;
    }
    let children = linear.children().to_vec();
    let shares = linear.shares().to_vec();
    let total: f32 = shares.iter().sum();
    let firsts: Vec<Pane> = children.iter().filter_map(|c| first_tab(tree, *c)).collect();
    let changed = sizes
        .seen
        .get(&index.0)
        .is_none_or(|(old, panes)| (old - span).abs() > 0.5 || *panes != firsts);
    seen.insert(index.0, (span, firsts));
    let sides: Vec<(usize, Pane)> = children
        .iter()
        .enumerate()
        .filter(|(_, c)| side(tree, **c))
        .filter_map(|(i, c)| Some((i, first_tab(tree, *c)?)))
        .collect();
    if sides.is_empty() || sides.len() == children.len() || total <= 0.0 {
        return;
    }
    let known = |known: &[(Pane, bool, f32)], pane: &Pane| {
        known
            .iter()
            .find(|(p, h, _)| p == pane && *h == horizontal)
            .map(|(_, _, px)| *px)
    };
    let mut updated = shares.clone();
    if changed || !dragging {
        let mut fixed = 0.0;
        for (i, pane) in &sides {
            if let Some(px) = known(&sizes.known, pane) {
                updated[*i] = px.max(node_min(tree, children[*i], horizontal)) / span * total;
            }
            fixed += updated[*i];
        }
        let flex_need: f32 = children
            .iter()
            .enumerate()
            .filter(|(i, _)| !sides.iter().any(|(s, _)| s == i))
            .map(|(_, c)| node_min(tree, *c, horizontal))
            .sum();
        let room = ((span - flex_need) / span * total).max(total * 0.1);
        if fixed > room {
            let scale = room / fixed;
            for (i, _) in &sides {
                updated[*i] *= scale;
            }
            fixed = room;
        }
        let flex: f32 = (0..children.len())
            .filter(|i| !sides.iter().any(|(s, _)| s == i))
            .map(|i| shares[i])
            .sum();
        for i in 0..children.len() {
            if !sides.iter().any(|(s, _)| *s == i) {
                updated[i] = if flex > 0.0 {
                    shares[i] / flex * (total - fixed)
                } else {
                    total - fixed
                };
            }
        }
        if updated != shares
            && let Some(linear) = tree[index].get_linear_mut()
        {
            linear.set_shares(updated.clone());
        }
    }
    for (i, pane) in &sides {
        if known(&sizes.known, pane).is_none() || (dragging && !changed) {
            let px = updated[*i] / total * span;
            sizes.known.retain(|(p, h, _)| !(p == pane && *h == horizontal));
            sizes.known.push((*pane, horizontal, px));
            sizes.changed = true;
        }
    }
}

pub fn arrange(dock: &mut DockState<Pane>, preset: Preset) {
    let focused = dock.find_active_focused().map(|(_, pane)| *pane);
    let active: Vec<_> = dock.iter_leaves()
        .filter(|(path, _)| path.surface == SurfaceIndex::main())
        .filter_map(|(_, leaf)| leaf.tabs().get(leaf.active.0).copied())
        .collect();
    let panels: Vec<_> = dock.iter_all_tabs()
        .filter(|(path, tab)| path.surface == SurfaceIndex::main() && tab.zone() != Zone::Center)
        .map(|(_, tab)| *tab)
        .collect();
    for &pane in &panels {
        hide(dock, pane);
    }
    for pane in panels {
        show(dock, pane, preset);
    }
    for pane in active.into_iter().chain(focused) {
        if let Some(path) = dock.find_tab(&pane) {
            let _ = dock.focus_tab(path);
        }
    }
}

pub fn show(dock: &mut DockState<Pane>, pane: Pane, preset: Preset) {
    if let Some(path) = dock.find_tab(&pane) {
        let _ = dock.focus_tab(path);
        return;
    }
    if steady(&pane) && go_home(dock, pane) {
        if let Some(path) = dock.find_tab(&pane) {
            let _ = dock.focus_tab(path);
        }
        return;
    }
    let twin = match pane {
        Pane::Hosts | Pane::Hosts2 | Pane::HostsN(_) => dock
            .iter_all_tabs()
            .map(|(_, tab)| *tab)
            .find(|tab| tab.host_index().is_some() && *tab != pane)
            .and_then(|tab| dock.find_tab(&tab)),
        _ => None,
    };
    let beside = (pane == Pane::Preview)
        .then(|| zone_leaf(dock, Zone::Center))
        .flatten()
        .filter(|path| path.surface == SurfaceIndex::main());
    if let Some(center) = beside {
        dock.main_surface_mut()
            .split_right(center.node, 0.5, vec![pane]);
    } else if let Some(twin) = twin.filter(|path| path.surface == SurfaceIndex::main()) {
        dock.main_surface_mut()
            .split_below(twin.node, 0.5, vec![pane]);
    } else if let Some(path) = zone_leaf(dock, pane.zone()) {
        if let Ok(leaf) = dock.leaf_mut(path) {
            leaf.append_tab(pane);
        }
    } else if dock.main_surface().is_empty() {
        dock.main_surface_mut().push_to_first_leaf(pane);
    } else {
        let main_leaf = |zone| zone_leaf(dock, zone)
            .filter(|path| path.surface == SurfaceIndex::main())
            .map(|path| path.node);
        let side = main_leaf(Zone::Left);
        let bottom = main_leaf(Zone::Bottom);
        let root = NodeIndex::root();
        let mut editor = main_leaf(Zone::Center).unwrap_or(root);
        let main = dock.main_surface_mut();
        while let Some(parent) = main.parent(editor) {
            if parent == root && (side.is_some() || bottom.is_some()) {
                break;
            }
            editor = parent;
        }
        match (preset, pane.zone()) {
            (Preset::Canvas, Zone::Left) => main.split_left(root, 0.23, vec![pane]),
            (Preset::Canvas, Zone::Bottom) => main.split_below(editor, 0.72, vec![pane]),
            (Preset::Server, Zone::Left) => main.split_right(editor, 0.73, vec![pane]),
            (Preset::Server, Zone::Bottom) => main.split_below(root, 0.71, vec![pane]),
            (Preset::Focus, Zone::Left) => match bottom {
                Some(node) => main.split_above(node, 0.61, vec![pane]),
                None => main.split_right(root, 0.64, vec![pane]),
            },
            (Preset::Focus, Zone::Bottom) => match side {
                Some(node) => main.split_below(node, 0.61, vec![pane]),
                None => main.split_right(root, 0.64, vec![pane]),
            },
            (Preset::Canvas, Zone::Center) => match bottom {
                Some(node) => main.split_above(node, 0.72, vec![pane]),
                None => main.split_right(root, 0.23, vec![pane]),
            },
            (Preset::Server, Zone::Center) if bottom.is_some() && side.is_none() => main.split_above(root, 0.71, vec![pane]),
            (Preset::Server, Zone::Center) => main.split_left(side.unwrap_or(root), 0.73, vec![pane]),
            (Preset::Focus, Zone::Center) => main.split_left(root, 0.64, vec![pane]),
        };
    }
    if let Some(path) = dock.find_tab(&pane) {
        let _ = dock.focus_tab(path);
    }
}

pub fn toggle(dock: &mut DockState<Pane>, pane: Pane, preset: Preset) {
    if has(dock, pane) {
        hide(dock, pane);
    } else {
        show(dock, pane, preset);
    }
}

#[cfg(test)]
pub fn sync(dock: &mut DockState<Pane>, docs: &[u64]) {
    sync_with(dock, docs, docs.is_empty(), Preset::Canvas);
}

pub fn sync_with(dock: &mut DockState<Pane>, docs: &[u64], welcome: bool, preset: Preset) {
    if welcome && !has(dock, Pane::Welcome) {
        show(dock, Pane::Welcome, preset);
    }
    for id in docs {
        if !has(dock, Pane::Doc(*id)) {
            show(dock, Pane::Doc(*id), preset);
        }
    }
    let stale: Vec<Pane> = dock
        .iter_all_tabs()
        .map(|(_, tab)| *tab)
        .filter(|tab| match tab {
            Pane::Doc(id) => !docs.contains(id),
            Pane::Welcome => !welcome,
            _ => false,
        })
        .collect();
    for pane in stale {
        hide(dock, pane);
    }
}

#[derive(Clone, Copy, Default)]
pub struct Mark {
    pub dirty: bool,
    pub pinned: bool,
    pub accent: Color32,
}

thread_local! {
    static MARK: std::cell::Cell<Mark> = const {
        std::cell::Cell::new(Mark {
            dirty: false,
            pinned: false,
            accent: Color32::TRANSPARENT,
        })
    };
}

pub fn set_mark(mark: Mark) {
    MARK.with(|m| m.set(mark));
}

pub fn pins_first(dock: &mut DockState<Pane>, pinned: &[u64]) {
    if pinned.is_empty() {
        return;
    }
    let is_pinned = |tab: &Pane| matches!(tab, Pane::Doc(id) if pinned.contains(id));
    let paths: Vec<NodePath> = dock.iter_leaves().map(|(path, _)| path).collect();
    for path in paths {
        let Ok(leaf) = dock.leaf_mut(path) else {
            continue;
        };
        if leaf.tabs.iter().skip_while(|t| is_pinned(t)).all(|t| !is_pinned(t)) {
            continue;
        }
        let active = leaf.tabs.get(leaf.active.0).copied();
        leaf.tabs.sort_by_key(|tab| !is_pinned(tab));
        if let Some(index) = active.and_then(|a| leaf.tabs.iter().position(|t| *t == a)) {
            leaf.active = egui_stack::TabIndex(index);
        }
    }
}

const GAP: f32 = 8.0;

pub struct TabPainter;

impl egui_stack::DockPainter for TabPainter {
    fn tab(&self, painter: &egui::Painter, tab: &egui_stack::TabPaint<'_>) {
        egui_stack::DockPainter::tab(&egui_stack::StylePainter, painter, tab);
        if tab.state.contains(egui_stack::PartState::SELECTED)
            && !tab.state.contains(egui_stack::PartState::DRAGGED)
            && !tab.folded
        {
            let r = f32::from(tab.tab_style.active.corner_radius.ne);
            let x = tab.rect.right();
            if r > 0.0 && x + r <= tab.bar.right() {
                let corner = egui::Rect::from_min_size(egui::pos2(x, tab.bar.bottom() - r), egui::Vec2::splat(r));
                let clip = painter.with_clip_rect(painter.clip_rect().intersect(corner));
                clip.rect_filled(corner.expand(1.0), 0.0, tab.tab_style.active.bg_fill);
                let top = egui::Rect::from_min_max(corner.min - egui::vec2(0.0, r), corner.max + egui::vec2(r, 0.0));
                clip.rect_filled(top, r, tab.style.tab_bar.bg_fill);
            }
        }
        let Some(close) = tab.close else {
            return;
        };
        let mark = MARK.with(|m| m.get());
        let center = close.rect.center();
        let lit = close.state.contains(egui_stack::PartState::HOVERED)
            || close.state.contains(egui_stack::PartState::FOCUSED);
        let shown = tab.state.contains(egui_stack::PartState::HOVERED)
            || tab.state.contains(egui_stack::PartState::SELECTED);
        let text = tab.tab_style.active.text_color;
        if lit {
            let inner = egui::Rect::from_center_size(
                center,
                egui::vec2(18.0, 18.0).min(tab.rect.size() - egui::vec2(4.0, 6.0)),
            )
            .intersect(tab.rect.shrink2(egui::vec2(2.0, 3.0)));
            painter.rect_filled(inner, 5.0, tab.style.buttons.add_tab_bg_fill);
        }
        if mark.pinned {
            let color = if lit { text } else { mark.accent };
            crate::widgets::paint_pin(painter, center, color);
        } else if mark.dirty && !lit {
            painter.circle_filled(center, 6.5, mark.accent.gamma_multiply(0.18));
            painter.circle_filled(center, 3.5, mark.accent);
        } else if lit || shown {
            let d = 3.5;
            let color = if lit {
                text
            } else {
                tab.tab_style.inactive.text_color.gamma_multiply(0.75)
            };
            let stroke = Stroke::new(1.3, color);
            painter.line_segment([center + egui::vec2(-d, -d), center + egui::vec2(d, d)], stroke);
            painter.line_segment([center + egui::vec2(d, -d), center + egui::vec2(-d, d)], stroke);
        }
    }
}

pub static TAB_PAINTER: TabPainter = TabPainter;

pub fn leaf_min(tabs: &[Pane]) -> egui::Vec2 {
    tabs.iter().fold(egui::Vec2::ZERO, |acc, tab| {
        let (w, h) = tab.min_size();
        acc.max(egui::vec2(w, h + 34.0))
    })
}

fn node_min(tree: &egui_stack::Tree<Pane>, node: NodeIndex, horizontal: bool) -> f32 {
    let item = &tree[node];
    if let Some(leaf) = item.get_leaf() {
        let min = leaf_min(leaf.tabs());
        return if horizontal { min.x } else { min.y };
    }
    let Some(linear) = item.get_linear() else {
        return 0.0;
    };
    let along = matches!(linear.dir, egui_stack::LinearDir::Horizontal) == horizontal;
    let mins = linear.children().iter().map(|c| node_min(tree, *c, horizontal));
    if along {
        mins.sum::<f32>() + 2.0 * linear.children().len() as f32
    } else {
        mins.fold(0.0, f32::max)
    }
}

pub fn enforce_min(dock: &mut DockState<Pane>) {
    let surfaces: Vec<SurfaceIndex> = dock.iter_surfaces_indexed().map(|(i, _)| i).collect();
    for surface in surfaces {
        if surface == SurfaceIndex::main() {
            continue;
        }
        let Some(tree) = dock.get_surface_mut(surface).and_then(|s| s.node_tree_mut()) else {
            continue;
        };
        let leaves: Vec<(NodeIndex, egui::Rect, egui::Vec2)> = tree
            .iter()
            .enumerate()
            .filter_map(|(i, node)| {
                let leaf = node.get_leaf()?;
                Some((NodeIndex(i), leaf.rect(), leaf_min(leaf.tabs())))
            })
            .collect();
        for (node, rect, min) in leaves {
            if !rect.is_finite() || rect.width() <= 1.0 {
                continue;
            }
            for (horizontal, have, need) in [
                (true, rect.width(), min.x),
                (false, rect.height(), min.y),
            ] {
                if have + 3.0 >= need {
                    continue;
                }
                let mut child = node;
                while let Some(parent) = tree.parent(child) {
                    let crowded = tree[parent].get_linear().is_some_and(|l| {
                        let span = if horizontal {
                            l.rect().width()
                        } else {
                            l.rect().height()
                        };
                        node_min(tree, parent, horizontal) > span
                    });
                    let Some(linear) = tree[parent].get_linear_mut() else {
                        child = parent;
                        continue;
                    };
                    let along = matches!(linear.dir, egui_stack::LinearDir::Horizontal) == horizontal;
                    if !along || linear.len() < 2 {
                        child = parent;
                        continue;
                    }
                    let Some(index) = linear.position(child) else {
                        break;
                    };
                    let span = if horizontal {
                        linear.rect().width()
                    } else {
                        linear.rect().height()
                    };
                    if span <= need * 1.1 || crowded {
                        break;
                    }
                    let shares = linear.shares().to_vec();
                    let total: f32 = shares.iter().sum();
                    let wanted = (need + 2.0) / span * total;
                    let current = shares[index];
                    if wanted > current {
                        let rest = total - current;
                        let left = (total - wanted).max(total * 0.1);
                        let scale = if rest > 0.0 { left / rest } else { 1.0 };
                        let updated: Vec<f32> = shares
                            .iter()
                            .enumerate()
                            .map(|(i, s)| if i == index { total - left } else { s * scale })
                            .collect();
                        linear.set_shares(updated);
                    }
                    break;
                }
            }
        }
    }
}

pub fn style(pal: &Palette, egui_style: &egui::Style, radius: u8) -> Style {
    let mut style = Style::from_egui(egui_style);
    let round = CornerRadius {
        nw: radius,
        ne: radius,
        sw: 0,
        se: 0,
    };
    style.dock_area_padding = None;
    style.main_surface_border_stroke = Stroke::NONE;

    style.separator.width = GAP;
    style.separator.extra_interact_width = 0.0;
    style.separator.color_idle = pal.crust;
    style.separator.color_hovered = theme::blend(pal.border, pal.accent, 0.45);
    style.separator.color_dragged = theme::blend(pal.border, pal.accent, 0.8);

    style.tab_bar.bg_fill = pal.mantle;
    style.tab_bar.height = 34.0;
    style.tab_bar.hline_color = Color32::TRANSPARENT;
    style.tab_bar.corner_radius = round;
    style.tab_bar.fill_tab_bar = false;
    style.tab_bar.show_scroll_bar_on_overflow = false;
    style.tab_bar.inner_margin = Margin {
        left: 0,
        right: 6,
        top: 0,
        bottom: 0,
    };

    let state = |fill: Color32, text: Color32, outline: Color32| egui_stack::TabInteractionStyle {
        outline_color: outline,
        corner_radius: round,
        bg_fill: fill,
        text_color: text,
    };
    style.tab.active = state(pal.base, pal.text, Color32::TRANSPARENT);
    style.tab.focused = state(pal.base, pal.text, Color32::TRANSPARENT);
    style.tab.inactive = state(Color32::TRANSPARENT, pal.subtext, Color32::TRANSPARENT);
    style.tab.hovered = state(pal.crust, pal.text, Color32::TRANSPARENT);
    style.tab.active_with_kb_focus = style.tab.active.clone();
    style.tab.focused_with_kb_focus = style.tab.focused.clone();
    style.tab.inactive_with_kb_focus = style.tab.inactive.clone();
    style.tab.hline_below_active_tab_name = false;
    style.tab.spacing = 2.0;
    style.tab.tab_body.inner_margin = Margin::ZERO;
    style.tab.tab_body.stroke = Stroke::NONE;
    style.tab.tab_body.corner_radius = CornerRadius::same(radius);
    style.tab.tab_body.bg_fill = pal.base;

    style.buttons.close_tab_color = Color32::TRANSPARENT;
    style.buttons.close_tab_active_color = Color32::TRANSPARENT;
    style.buttons.close_tab_bg_fill = Color32::TRANSPARENT;
    style.buttons.add_tab_bg_fill = pal.surface_hover;

    style.overlay.selection_color = pal.accent.gamma_multiply(0.22);
    style.overlay.button_color = pal.accent.gamma_multiply(0.6);
    style.overlay.button_border_stroke = Stroke::new(1.0, pal.accent);
    style
}

#[cfg(test)]
mod tests {
    use super::*;

    fn layout(tree: &mut egui_stack::Tree<Pane>, node: NodeIndex, rect: egui::Rect) {
        tree[node].set_rect(rect);
        let Some(linear) = tree[node].get_linear() else {
            return;
        };
        let horizontal = matches!(linear.dir, egui_stack::LinearDir::Horizontal);
        let children = linear.children().to_vec();
        let shares = linear.shares().to_vec();
        let total: f32 = shares.iter().sum();
        let mut start = if horizontal { rect.left() } else { rect.top() };
        for (child, share) in children.into_iter().zip(shares) {
            let len = share / total * if horizontal { rect.width() } else { rect.height() };
            let part = if horizontal {
                egui::Rect::from_min_size(egui::pos2(start, rect.top()), egui::vec2(len, rect.height()))
            } else {
                egui::Rect::from_min_size(egui::pos2(rect.left(), start), egui::vec2(rect.width(), len))
            };
            layout(tree, child, part);
            start += len;
        }
    }

    fn frame(dock: &mut DockState<Pane>, sizes: &mut Sizes, dragging: bool) {
        let area = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(1200.0, 800.0));
        layout(dock.main_surface_mut(), NodeIndex::root(), area);
        keep_sizes(dock, sizes, dragging);
        layout(dock.main_surface_mut(), NodeIndex::root(), area);
        remember_homes(dock);
    }

    fn width(dock: &DockState<Pane>, pane: Pane) -> f32 {
        let path = dock.find_tab(&pane).unwrap();
        dock.main_surface()[path.node].rect().unwrap().width()
    }

    #[test]
    fn presets_keep_their_geometry_in_both_opening_orders() {
        for preset in [Preset::Canvas, Preset::Server, Preset::Focus] {
            for order in [[Pane::Hosts, Pane::Console], [Pane::Console, Pane::Hosts]] {
                set_homes(Vec::new());
                let mut dock = new();
                for pane in order {
                    show(&mut dock, pane, preset);
                }
                let area = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1280.0, 800.0));
                layout(dock.main_surface_mut(), NodeIndex::root(), area);
                let rect = |pane| dock.main_surface()[dock.find_tab(&pane).unwrap().node].rect().unwrap();
                let editor = rect(Pane::Welcome);
                let hosts = rect(Pane::Hosts);
                let term = rect(Pane::Console);
                match preset {
                    Preset::Focus => assert!(hosts.left() == term.left() && editor.height() == area.height()),
                    Preset::Canvas => assert!(hosts.height() == area.height() && editor.left() == term.left()),
                    Preset::Server => assert!(term.width() == area.width() && hosts.left() > editor.left()),
                }
            }
        }
    }

    #[test]
    fn side_panels_keep_their_width() {
        let mut dock = new();
        sync(&mut dock, &[1]);
        show(&mut dock, Pane::Project, Preset::Canvas);
        let doc = dock.find_tab(&Pane::Doc(1)).unwrap().node;
        dock.main_surface_mut().split_right(doc, 0.6, vec![Pane::Db]);
        let mut sizes = Sizes::default();
        frame(&mut dock, &mut sizes, false);
        let db = width(&dock, Pane::Db);
        let root = NodeIndex::root();
        if let Some(linear) = dock.main_surface_mut()[root].get_linear_mut() {
            let mut shares = linear.shares().to_vec();
            let delta = shares[0] * 0.6;
            shares[0] += delta;
            shares[1] -= delta;
            linear.set_shares(shares);
        }
        frame(&mut dock, &mut sizes, true);
        frame(&mut dock, &mut sizes, true);
        let project = width(&dock, Pane::Project);
        assert!((width(&dock, Pane::Db) - db).abs() < 1.0, "{db} -> {}", width(&dock, Pane::Db));
        frame(&mut dock, &mut sizes, false);
        let area = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(1200.0, 800.0));
        hide(&mut dock, Pane::Db);
        keep_sizes(&mut dock, &mut sizes, false);
        layout(dock.main_surface_mut(), NodeIndex::root(), area);
        assert!((width(&dock, Pane::Project) - project).abs() < 1.0, "{project} -> {}", width(&dock, Pane::Project));
        frame(&mut dock, &mut sizes, false);
        show(&mut dock, Pane::Db, Preset::Canvas);
        keep_sizes(&mut dock, &mut sizes, false);
        layout(dock.main_surface_mut(), NodeIndex::root(), area);
        assert!((width(&dock, Pane::Db) - db).abs() < 1.0, "{db} -> {}", width(&dock, Pane::Db));
        assert!((width(&dock, Pane::Project) - project).abs() < 1.0);
    }

    #[test]
    fn resize_keeps_side_width_before_rendering() {
        let mut dock = new();
        sync(&mut dock, &[1]);
        show(&mut dock, Pane::Project, Preset::Canvas);
        let mut sizes = Sizes::default();
        frame(&mut dock, &mut sizes, false);
        let original = width(&dock, Pane::Project);
        for span in [1250.0, 1450.0, 1100.0, 1200.0] {
            let area = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(span, 800.0));
            prepare_sizes(&mut dock, &mut sizes, area, 1.0);
            layout(dock.main_surface_mut(), NodeIndex::root(), area);
            assert!((width(&dock, Pane::Project) - original).abs() < 1.0);
        }
    }

    #[test]
    fn window_resize_does_not_feed_back_into_host_width() {
        let mut dock = new();
        sync(&mut dock, &[1]);
        show(&mut dock, Pane::Hosts, Preset::Canvas);
        let mut sizes = Sizes::default();
        let area = |w| egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(w, 800.0));
        prepare_sizes(&mut dock, &mut sizes, area(1200.0), 1.0);
        let original = width(&dock, Pane::Hosts);
        for span in [1200.0, 1201.0, 1202.0, 1201.0, 900.0, 1200.0] {
            let linear = dock.main_surface_mut()[NodeIndex::root()].get_linear_mut().unwrap();
            let mut shares = linear.shares().to_vec();
            let drift = shares[1] * 0.02;
            shares[0] += drift;
            shares[1] -= drift;
            linear.set_shares(shares);
            prepare_sizes(&mut dock, &mut sizes, area(span), 1.0);
            assert!((width(&dock, Pane::Hosts) - original).abs() <= 0.5);
        }
    }

    #[test]
    fn deliberate_host_divider_change_is_remembered() {
        let mut dock = new();
        sync(&mut dock, &[1]);
        show(&mut dock, Pane::Hosts, Preset::Canvas);
        let mut sizes = Sizes::default();
        let area = |width| egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, 800.0));
        prepare_sizes(&mut dock, &mut sizes, area(1200.0), 1.0);
        let original = width(&dock, Pane::Hosts);
        let root = NodeIndex::root();
        let linear = dock.main_surface_mut()[root].get_linear_mut().unwrap();
        let mut shares = linear.shares().to_vec();
        let shift = shares[1] * 0.1;
        shares[0] += shift;
        shares[1] -= shift;
        linear.set_shares(shares);
        finish_sizes(&mut dock, &mut sizes);
        prepare_sizes(&mut dock, &mut sizes, area(1200.0), 1.0);
        let chosen = width(&dock, Pane::Hosts);
        assert!(chosen > original + 1.0);
        prepare_sizes(&mut dock, &mut sizes, area(1400.0), 1.0);
        assert!((width(&dock, Pane::Hosts) - chosen).abs() <= 0.5);
    }

    #[test]
    fn resize_keeps_nested_panel_width_in_the_same_frame() {
        let mut dock = new();
        sync(&mut dock, &[1]);
        show(&mut dock, Pane::Project, Preset::Canvas);
        let doc = dock.find_tab(&Pane::Doc(1)).unwrap().node;
        dock.main_surface_mut().split_right(doc, 0.6, vec![Pane::Db]);
        let mut sizes = Sizes::default();
        let area = |w| egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(w, 800.0));
        prepare_sizes(&mut dock, &mut sizes, area(1300.0), 1.0);
        let original = width(&dock, Pane::Db);
        for w in [1350.0, 1500.0, 1200.0, 1300.0, 1300.0] {
            prepare_sizes(&mut dock, &mut sizes, area(w), 1.0);
            assert!((width(&dock, Pane::Db) - original).abs() < 1.0, "{w}: {original} -> {}", width(&dock, Pane::Db));
        }
    }

    #[test]
    fn resize_nested_panels_one_physical_pixel_at_fractional_dpi() {
        for ppi in [1.0_f32, 1.25, 1.5, 2.0] {
            let mut dock = new();
            sync(&mut dock, &[1]);
            show(&mut dock, Pane::Hosts, Preset::Canvas);
            let doc = dock.find_tab(&Pane::Doc(1)).unwrap().node;
            dock.main_surface_mut().split_right(doc, 0.6, vec![Pane::Db]);
            let mut sizes = Sizes::default();
            let area = |pixels| egui::Rect::from_min_size(egui::pos2(0.0, 34.0), egui::vec2(pixels as f32 / ppi, 800.0));
            let start = (1300.0 * ppi) as i32;
            prepare_sizes(&mut dock, &mut sizes, area(start), ppi);
            let wanted = [width(&dock, Pane::Hosts), width(&dock, Pane::Db)];
            for pixels in (start..start + 120).chain((start..start + 120).rev()) {
                prepare_sizes(&mut dock, &mut sizes, area(pixels), ppi);
                finish_sizes(&mut dock, &mut sizes);
                for (i, pane) in [Pane::Hosts, Pane::Db].into_iter().enumerate() {
                    let drift = (width(&dock, pane) - wanted[i]).abs() * ppi;
                    assert!(drift <= 1.01, "{ppi}: {pixels}, {pane:?}, drift {drift}");
                }
            }
        }
    }

    #[test]
    fn side_panels_and_separators_stay_aligned_when_only_width_changes() {
        struct Probe(std::sync::Mutex<Vec<egui::Rect>>);

        impl egui_stack::DockPainter for Probe {
            fn separator(&self, _: &egui::Painter, part: &egui_stack::SeparatorPaint<'_>) {
                self.0.lock().unwrap().push(part.rect);
            }
        }

        struct Viewer;

        impl egui_stack::TabViewer for Viewer {
            type Tab = Pane;

            fn id(&mut self, tab: &mut Pane) -> egui::Id {
                egui::Id::unique(*tab)
            }

            fn title(&mut self, tab: &mut Pane) -> egui::WidgetText {
                tab.title().into()
            }

            fn ui(&mut self, _: &mut egui::Ui, _: &mut Pane) {}
        }

        let pal = crate::theme::palette(true, 0, &Default::default());
        for ppi in [1.0_f32, 1.25, 1.5, 1.75, 2.0] {
            let ctx = egui::Context::default();
            let probe = Probe(Default::default());
            let mut dock = new();
            sync(&mut dock, &[1]);
            show(&mut dock, Pane::Hosts, Preset::Canvas);
            let doc = dock.find_tab(&Pane::Doc(1)).unwrap().node;
            dock.main_surface_mut().split_right(doc, 0.6, vec![Pane::Db]);
            let mut sizes = Sizes {
                known: vec![(Pane::Hosts, true, 320.0), (Pane::Db, true, 340.0)],
                ..Default::default()
            };
            let mut fixed = None;
            for step in (0..128).chain((0..128).rev()) {
                let pixels = (1250.0 * ppi).round() + step as f32;
                let mut input = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(pixels / ppi, 800.0))),
                    ..Default::default()
                };
                input.viewports.get_mut(&egui::ViewportId::ROOT).unwrap().native_pixels_per_point = Some(ppi);
                let mut output = ctx.run_ui(input, |ui| {
                    probe.0.lock().unwrap().clear();
                    prepare_sizes(&mut dock, &mut sizes, ui.available_rect_before_wrap(), ppi);
                    egui_stack::DockArea::new(&mut dock)
                        .style(style(&pal, ui.style(), 0))
                        .painter(&probe)
                        .leaf_min_size(&|tabs: &[Pane]| leaf_min(tabs) - egui::vec2(0.0, 34.0))
                        .leaf_rigid_size(&leaf_rigid)
                        .show_inside(ui, &mut Viewer);
                    finish_sizes(&mut dock, &mut sizes);
                });
                output.textures_delta.clear();
                let widths = [Pane::Hosts, Pane::Db].map(|pane| (width(&dock, pane) * ppi).round() as i32);
                assert_eq!(widths, *fixed.get_or_insert(widths), "{ppi}, {step}");
                let tree = dock.main_surface();
                let separators = probe.0.lock().unwrap();
                assert_eq!(separators.len(), 2);
                for node in tree.iter().filter_map(|n| n.get_linear()) {
                    let a = tree[node.children()[0]].rect().unwrap();
                    let b = tree[node.children()[1]].rect().unwrap();
                    let gap = egui::Rect::from_min_max(a.right_top(), b.left_bottom());
                    assert!(separators.contains(&gap), "{ppi}, {step}: {gap:?} vs {separators:?}");
                }
            }
        }
    }

    fn zones(dock: &DockState<Pane>) -> Vec<Vec<Pane>> {
        dock.iter_leaves()
            .map(|(_, leaf)| leaf.tabs().to_vec())
            .collect()
    }

    #[test]
    fn panes_land_in_their_zones_and_group_together() {
        let mut dock = new();
        sync(&mut dock, &[1, 2]);
        assert_eq!(zones(&dock), [vec![Pane::Doc(1), Pane::Doc(2)]]);
        show(&mut dock, Pane::Hosts, Preset::Canvas);
        show(&mut dock, Pane::Console, Preset::Canvas);
        show(&mut dock, Pane::Log, Preset::Canvas);
        show(&mut dock, Pane::Settings, Preset::Canvas);
        let mut leaves = zones(&dock);
        leaves.sort_by_key(|l| format!("{l:?}"));
        assert_eq!(
            leaves,
            [
                vec![Pane::Console, Pane::Log],
                vec![Pane::Doc(1), Pane::Doc(2), Pane::Settings],
                vec![Pane::Hosts],
            ]
        );
        toggle(&mut dock, Pane::Hosts, Preset::Canvas);
        assert!(!has(&dock, Pane::Hosts));
        sync(&mut dock, &[]);
        assert!(has(&dock, Pane::Welcome) && !has(&dock, Pane::Doc(1)));
        let welcome = dock.find_tab(&Pane::Welcome).unwrap();
        let settings = dock.find_tab(&Pane::Settings).unwrap();
        assert_eq!(welcome.node, settings.node);
        sync(&mut dock, &[7]);
        assert!(!has(&dock, Pane::Welcome));
        assert_eq!(dock.find_tab(&Pane::Doc(7)).unwrap().node, settings.node);
    }

    #[test]
    fn hidden_pane_returns_to_its_place() {
        set_homes(Vec::new());
        let mut dock = new();
        sync(&mut dock, &[1]);
        show(&mut dock, Pane::Hosts, Preset::Canvas);
        show(&mut dock, Pane::Project, Preset::Canvas);
        let project = dock.find_tab(&Pane::Project).unwrap();
        let hosts = dock.find_tab(&Pane::Hosts).unwrap();
        assert_eq!(project.node, hosts.node);
        remember_homes(&dock);
        hide(&mut dock, Pane::Project);
        show(&mut dock, Pane::Log, Preset::Canvas);
        show(&mut dock, Pane::Project, Preset::Canvas);
        let back = dock.find_tab(&Pane::Project).unwrap();
        assert_eq!(back.node, dock.find_tab(&Pane::Hosts).unwrap().node);
        let log = dock.find_tab(&Pane::Log).unwrap();
        remember_homes(&dock);
        let before = dock.main_surface()[log.node].rect();
        hide(&mut dock, Pane::Log);
        show(&mut dock, Pane::Log, Preset::Canvas);
        let again = dock.find_tab(&Pane::Log).unwrap();
        assert_ne!(again.node, back.node);
        assert_eq!(dock.main_surface()[again.node].rect().is_some(), before.is_some());
    }

    #[test]
    fn layout_survives_serialization() {
        let mut dock = new();
        sync(&mut dock, &[3]);
        show(&mut dock, Pane::Hosts, Preset::Canvas);
        show(&mut dock, Pane::Log, Preset::Canvas);
        let text = ron::ser::to_string(&dock).unwrap();
        let back: DockState<Pane> = ron::from_str(&text).unwrap();
        assert_eq!(zones(&back), zones(&dock));
    }

    #[test]
    fn pinned_tabs_move_to_the_front_and_keep_their_order() {
        let mut dock = DockState::new(vec![
            Pane::Doc(1),
            Pane::Doc(2),
            Pane::Doc(3),
            Pane::Doc(4),
        ]);
        let path = dock.iter_leaves().next().unwrap().0;
        dock.leaf_mut(path).unwrap().active = egui_stack::TabIndex(1);
        pins_first(&mut dock, &[4, 3]);
        let leaf = dock.leaf_mut(path).unwrap();
        assert_eq!(
            leaf.tabs,
            vec![Pane::Doc(3), Pane::Doc(4), Pane::Doc(1), Pane::Doc(2)]
        );
        assert_eq!(leaf.tabs[leaf.active.0], Pane::Doc(2));
    }
}
