use super::*;
use crate::remote::{JournalHost, SavedChange};

struct Record {
    original: Option<u64>,
    latest: u64,
    doc: u64,
}

#[derive(Default)]
pub(in crate::app) struct Journal {
    hosts: BTreeMap<JournalHost, BTreeMap<String, Record>>,
    connected: Vec<JournalHost>,
    selected: Option<JournalHost>,
    tab: Option<u64>,
}

impl Journal {
    pub(in crate::app) fn uploaded(&mut self, change: SavedChange, path: &str, id: u64) {
        let entries = self.hosts.entry(change.host).or_default();
        let entry = entries.entry(path.into()).or_insert(Record {
            original: change.before,
            latest: change.after,
            doc: id,
        });
        entry.latest = change.after;
        entry.doc = id;
        if entry.original == Some(entry.latest) {
            entries.remove(path);
        }
    }

    fn select(&mut self, now: Vec<JournalHost>, active: Option<&Document>) {
        let first_new = now.iter().find(|h| !self.connected.contains(h));
        let switched = self.tab != active.map(|d| d.id);
        let doc_host = active
            .and_then(|d| d.remote.as_ref())
            .and_then(|(name, _)| now.iter().find(|h| h.name == *name));
        let current = self.selected.as_ref().filter(|h| now.contains(h));
        self.selected = first_new
            .or(if switched { doc_host } else { None })
            .or(current)
            .or(doc_host)
            .or(now.first())
            .cloned();
        self.tab = active.map(|d| d.id);
        self.connected = now;
    }

    pub(in crate::app) fn follow(&mut self, panels: &[RemotePanel], active: Option<&Document>) {
        if self.connected.is_empty() && panels.iter().all(|p| p.journal_host().is_none()) {
            return;
        }
        if self.tab == active.map(|doc| doc.id)
            && panels
                .iter()
                .filter_map(RemotePanel::journal_host)
                .eq(self.connected.iter())
        {
            return;
        }
        let mut now = Vec::new();
        for host in panels.iter().filter_map(RemotePanel::journal_host) {
            if !now.contains(host) {
                now.push(host.clone());
            }
        }
        self.select(now, active);
    }

    fn visible(&self) -> Option<&BTreeMap<String, Record>> {
        let selected = self.selected.as_ref()?;
        self.hosts.get(selected)
    }

    pub(in crate::app) fn ui(
        &mut self,
        ui: &mut Ui,
        pal: &Palette,
        docs: &[Document],
        active: usize,
        actions: &mut Vec<Action>,
    ) {
        if let Some(selected) = self.selected.clone() {
            if self.connected.len() > 1 {
                egui::ComboBox::from_id_salt("journal_hosts")
                    .width(ui.available_width())
                    .selected_text(format!("{} · {}", selected.name, selected.host))
                    .show_ui(ui, |ui| {
                        for host in &self.connected {
                            ui.selectable_value(
                                &mut self.selected,
                                Some(host.clone()),
                                format!("{} · {}", host.name, host.host),
                            );
                        }
                    });
            } else {
                widgets::title(ui, pal, &selected.name);
                caption(ui, pal, &selected.host);
            }
            ui.separator();
            let entries = self.visible();
            let count = entries.map_or(0, BTreeMap::len);
            caption(
                ui,
                pal,
                tf!("Сохранено на хосте · {count}", "Saved on host · {count}"),
            );
            for (path, record) in entries.into_iter().flatten() {
                let open = docs.iter().find(|d| {
                    d.id == record.doc
                        && d.remote.as_ref().is_some_and(|(name, p)| {
                            p == path && self.selected.as_ref().is_some_and(|h| h.name == *name)
                        })
                });
                if line(
                    ui,
                    pal,
                    crate::remote::file_name(path),
                    if open.is_some() {
                        tr!("Открыть")
                    } else {
                        tr!("Закрыт")
                    },
                    docs.get(active).is_some_and(|d| d.id == record.doc),
                ) && open.is_some()
                {
                    actions.push(Action::Goto(record.doc, 1));
                }
                ui.add(egui::Label::new(RichText::new(path).small().color(pal.faint)).truncate())
                    .on_hover_text(path);
                ui.separator();
            }
            if count == 0 {
                caption(ui, pal, tr!("На этом хосте пока нет изменений."));
            }
            caption(
                ui,
                pal,
                tr!("Только подтверждённые сохранения за этот сеанс."),
            );
            return;
        }
        caption(ui, pal, tr!("Подключите хост для просмотра журнала."));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::remote::Profile;

    #[test]
    fn separate_hosts_confirmed_saves_only() {
        let host = |addr: &str| {
            JournalHost::from(&Profile {
                name: "Site".into(),
                host: addr.into(),
                port: 22,
                user: "user".into(),
                ..Default::default()
            })
        };
        let a = host("a.test");
        let b = host("b.test");
        let mut j = Journal::default();
        let change = |k: &JournalHost, before, after| SavedChange {
            host: k.clone(),
            before: Some(before),
            after,
        };
        let path = "/theme/header.php";
        j.select(vec![a.clone()], None);
        assert!(j.visible().is_none());
        j.uploaded(change(&a, 1, 1), path, 1);
        assert!(j.visible().unwrap().is_empty());
        j.uploaded(change(&a, 1, 2), path, 1);
        j.select(vec![a.clone(), b.clone()], None);
        assert!(j.visible().is_none());
        j.uploaded(change(&a, 2, 3), path, 1);
        assert!(j.visible().is_none());
        j.uploaded(change(&b, 8, 9), path, 2);
        assert_eq!(j.visible().unwrap()[path].latest, 9);
        j.select(vec![], None);
        assert!(j.visible().is_none());
        j.select(vec![a.clone()], None);
        assert_eq!(j.visible().unwrap()[path].latest, 3);
        j.uploaded(change(&a, 3, 1), path, 3);
        assert!(j.visible().unwrap().is_empty());
        j.select(vec![b], None);
        assert_eq!(j.visible().unwrap()[path].latest, 9);
    }
}
