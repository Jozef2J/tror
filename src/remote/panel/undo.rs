use std::collections::HashMap;

use super::{PanelEvent, Prompt, RemotePanel};
use crate::remote::{self, Cmd};

#[derive(Default)]
pub(super) struct Undo {
    group: u64,
    pending: HashMap<(String, String), (u64, bool)>,
    steps: Vec<Step>,
}

struct Step {
    group: u64,
    profile: String,
    items: Vec<(String, String, bool)>,
}

impl RemotePanel {
    pub(super) fn undo_group(&mut self) {
        self.undo.group += 1;
    }

    pub(super) fn track(&mut self, from: &str, to: &str, copy: bool) {
        let group = self.undo.group;
        self.undo
            .pending
            .insert((from.to_owned(), to.to_owned()), (group, copy));
    }

    pub(super) fn tracked(&mut self, from: String, to: String) {
        let Some((group, copy)) = self.undo.pending.remove(&(from.clone(), to.clone())) else {
            return;
        };
        let profile = self
            .conn
            .as_ref()
            .map(|c| c.profile.clone())
            .unwrap_or_default();
        match self.undo.steps.last_mut() {
            Some(step) if step.group == group && step.profile == profile => {
                step.items.push((from, to, copy))
            }
            _ => {
                if self.undo.steps.len() >= 50 {
                    self.undo.steps.remove(0);
                }
                self.undo.steps.push(Step {
                    group,
                    profile,
                    items: vec![(from, to, copy)],
                });
            }
        }
    }

    fn entry_is_dir(&self, path: &str) -> bool {
        let parent = remote::parent(path);
        let name = remote::file_name(path);
        let list = if parent == self.cwd {
            Some(&self.entries)
        } else {
            self.children.get(&parent)
        };
        list.and_then(|l| l.iter().find(|e| e.name == name))
            .is_some_and(|e| e.is_dir)
    }

    pub(super) fn undo_last(&mut self) {
        let profile = self
            .conn
            .as_ref()
            .map(|c| c.profile.clone())
            .unwrap_or_default();
        self.undo.steps.retain(|s| s.profile == profile);
        let Some(step) = self.undo.steps.pop() else {
            self.notes
                .push(PanelEvent::Toast(tr!("Нечего отменять").into()));
            return;
        };
        let copies: Vec<(String, bool)> = step
            .items
            .iter()
            .filter(|(_, _, copy)| *copy)
            .map(|(_, to, _)| (to.clone(), self.entry_is_dir(to)))
            .collect();
        for (from, to, _) in step.items.iter().rev().filter(|(_, _, copy)| !copy) {
            self.send(
                Cmd::Rename(to.clone(), from.clone()),
                tr!("Отмена перемещения…"),
            );
        }
        if !copies.is_empty() {
            self.prompt = Some(Prompt::Delete(copies));
        }
    }
}
