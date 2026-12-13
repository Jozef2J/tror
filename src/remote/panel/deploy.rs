use super::*;

impl RemotePanel {
    fn deploy_profile(&self) -> Option<&Profile> {
        if !self.connected {
            return None;
        }
        self.store.find::<Profile>(&self.conn.as_ref()?.profile)
    }

    fn mapped(&self, local: &Path) -> Option<(String, String, String)> {
        let profile = self.deploy_profile()?;
        let base = if profile.directory.trim().is_empty() {
            self.root.clone()
        } else {
            profile.directory.trim().to_owned()
        };
        profile.deploy.mappings.iter().find_map(|map| {
            let folder = map.local.trim();
            if folder.is_empty() {
                return None;
            }
            let relative = local.strip_prefix(folder).ok()?;
            let relative: Vec<String> = relative
                .components()
                .map(|c| c.as_os_str().to_string_lossy().into_owned())
                .collect();
            let target = map.remote.trim();
            let remote = if target.starts_with('/') {
                target.to_owned()
            } else if target.is_empty() || target == "." {
                base.clone()
            } else {
                remote::join(&base, target)
            };
            Some((remote, relative.join("/"), profile.deploy.exclude.clone()))
        })
    }

    pub fn upload_saved(&mut self, local: &Path) -> bool {
        self.deploy_profile()
            .is_some_and(|p| p.deploy.upload_on_save)
            && self.upload_mapped(local)
    }

    pub fn upload_mapped(&mut self, local: &Path) -> bool {
        let Some((remote, relative, exclude)) = self.mapped(local) else {
            return false;
        };
        if relative.is_empty()
            || !crate::remote::sync::Filter::parse("", &exclude).wanted(&relative)
        {
            return false;
        }
        let dir = match relative.rsplit_once('/') {
            Some((folder, _)) => remote::join(&remote, folder),
            None => remote,
        };
        self.upload_local_to(vec![local.to_path_buf()], &dir);
        true
    }

    pub fn compare_mapped(&mut self, folder: &Path) -> bool {
        let Some((remote, relative, _)) = self.mapped(folder) else {
            return false;
        };
        let remote = if relative.is_empty() {
            remote
        } else {
            remote::join(&remote, &relative)
        };
        self.start_sync(remote, folder.to_path_buf());
        true
    }

    pub(super) fn start_sync(&mut self, remote: String, folder: PathBuf) {
        self.sync = None;
        let exclude = self.deploy_profile().map(|p| p.deploy.exclude.clone()).unwrap_or_default();
        let dialog = crate::remote::sync::Dialog::new(remote, folder, exclude, self.no_times);
        self.send(Cmd::Sync { dialog: Box::new(dialog), verify: false }, tr!("Сравнение папок…"));
    }
}
