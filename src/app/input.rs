use super::*;

impl TrorApp {
    pub(super) fn shortcuts(&mut self, ctx: &egui::Context, actions: &mut Vec<Action>) {
        if self.capturing.is_some() {
            return;
        }
        self.language_key(ctx);
        let keys = self.settings.shortcuts();
        let mut extra: Vec<(String, Action)> = Vec::new();
        extra.push(("Ctrl+Shift+G".into(), Action::Scm));
        for (index, plugin) in self.plugins.external() {
            extra.push((plugin.shortcut.clone(), Action::Plugin(index)));
        }
        for (index, plugin) in self.plugins.workers() {
            for (command, def) in plugin.commands().iter().enumerate() {
                extra.push((def.key.clone(), Action::PluginCommand(index, command)));
            }
        }
        let console = self.console.focused();
        let pressed = ctx.input_mut(|i| keys.pressed(i, extra, |editing| console && editing));
        for press in pressed {
            match press {
                crate::system::keys::Pressed::Command(id) => actions.push(self.command(id)),
                crate::system::keys::Pressed::Extra(action) => actions.push(action),
            }
        }
        if (self.search.open || self.find.files)
            && self.goto.is_none()
            && self.confirm.is_none()
            && !self.complete.open
            && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape))
        {
            actions.push(Action::CloseSearch);
        }
    }
}
