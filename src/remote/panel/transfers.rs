use super::*;

impl RemotePanel {
    pub(super) fn transfers_ui(&mut self, ui: &mut Ui, pal: &Palette) {
        if self.transfers.is_empty() && self.failed.is_empty() {
            return;
        }
        let waiting = self
            .transfers
            .iter()
            .filter(|t| !matches!(t.cmd, Cmd::Touch { .. }))
            .count();
        ui.add_space(4.0);
        if waiting > 0 {
            ui.horizontal(|ui| {
                let text = if self.paused {
                    tf!("Пауза · ждут {waiting}", "Paused · waiting {waiting}")
                } else {
                    tf!("Ждут передачи: {waiting}", "Waiting to transfer: {waiting}")
                };
                ui.label(RichText::new(text).small().color(pal.subtext));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.add(crate::widgets::secondary(tr!("Отменить"), pal).small()).clicked() {
                        if self.batch.as_ref().is_some_and(|b| b.cleanup.is_some()) {
                            self.cancel_batch();
                        }
                        let dropped: Vec<Transfer> = self.transfers.drain(..).collect();
                        self.forget(dropped);
                        self.paused = false;
                    }
                    let label = if self.paused { tr!("Продолжить") } else { tr!("Пауза") };
                    if ui.add(crate::widgets::secondary(label, pal).small()).clicked() {
                        self.paused = !self.paused;
                        self.pump();
                    }
                });
            });
        }
        if !self.failed.is_empty() {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(tf!("Не передано: {}", "Not transferred: {}", self.failed.len()))
                        .small()
                        .color(pal.warn),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.add(crate::widgets::secondary(tr!("Убрать"), pal).small()).clicked() {
                        let dropped = std::mem::take(&mut self.failed);
                        self.forget(dropped);
                    }
                    if ui.add(crate::widgets::primary(tr!("Повторить"), pal).small()).lit(ui).clicked() {
                        self.retry_failed();
                    }
                });
            });
            for transfer in self.failed.iter().take(4) {
                ui.add(
                    egui::Label::new(
                        RichText::new(format!(
                            "{} — {}",
                            remote::file_name(transfer.path()),
                            transfer.error
                        ))
                        .small()
                        .color(pal.faint),
                    )
                    .truncate(),
                );
            }
            if self.failed.len() > 4 {
                ui.label(
                    RichText::new(tf!("и ещё {}", "and {} more", self.failed.len() - 4))
                        .small()
                        .color(pal.faint),
                );
            }
        }
    }

    pub(super) fn batch_tick(&mut self) -> Option<String> {
        let batch = self.batch.as_mut()?;
        if batch.finished.is_some() {
            return None;
        }
        let lost = !self.connected || batch.lost;
        if !lost && (!batch.idle() || batch.cleaning.is_some()) {
            return None;
        }
        let complete = !lost && !batch.cancelled && batch.folder_errors == 0 && batch.failed.is_empty();
        if batch.cleanup.is_some() && complete
            && (self.paused || self.running.is_some() || !self.transfers.is_empty() || self.lanes.iter().any(|lane| lane.busy()))
        {
            return None;
        }
        if let Some(dialog) = batch.cleanup.take() {
            if complete && batch.done == batch.files
                && let Some(conn) = &self.conn
            {
                let cancelled = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
                if conn.tx.send(Cmd::CleanSync { dialog, cancelled: cancelled.clone() }).is_ok() {
                    batch.cleaning = Some(cancelled);
                    self.pending += 1;
                    self.busy = Some(tr!("Проверка перед удалением…").to_owned());
                    return None;
                }
            }
            batch.cleanup_failed = true;
        }
        batch.lost = lost;
        let spent = batch.start.elapsed();
        batch.finished = Some(spent);
        let failed = batch.failed.len() + batch.folder_errors + usize::from(batch.cleanup_failed);
        let summary = tf!("{} из {}, {} за {}", "{} of {}, {} in {}",
            batch.done,
            batch.files,
            size_label(batch.bytes as usize),
            duration_label(spent)
        );
        let what = batch.noun();
        let (text, error) = if lost {
            (tf!("{what}: прервано, соединение закрыто ({summary})", "{what}: interrupted, connection closed ({summary})"), true)
        } else if batch.cancelled {
            (tf!("{what}: отменено ({summary})", "{what}: cancelled ({summary})"), false)
        } else if batch.folder_errors > 0 && batch.files == 0 {
            (tf!("{what}: не удалось прочитать папки ({failed})", "{what}: could not read folders ({failed})"), true)
        } else if failed > 0 {
            (tf!("{what}: завершено с ошибками ({failed}), {summary}", "{what}: finished with errors ({failed}), {summary}"), true)
        } else {
            (tf!("{what}: завершено, {summary}", "{what}: finished, {summary}"), false)
        };
        let open = batch.open;
        self.push_log(text.clone(), error);
        (!open).then_some(text)
    }

    pub(super) fn cancel_batch(&mut self) {
        let Some(batch) = &mut self.batch else {
            return;
        };
        batch.cancelled = true;
        batch.stop_cleanup();
        let (drop, keep): (Vec<Transfer>, Vec<Transfer>) = self
            .transfers
            .drain(..)
            .partition(|t| batch.sizes.contains_key(t.path()));
        self.transfers = keep.into();
        for t in &drop {
            batch.sizes.remove(t.path());
        }
        let roots: Vec<String> = self
            .walks
            .iter()
            .filter(|(_, w)| matches!(w, Walk::Download(_)))
            .map(|(r, _)| r.clone())
            .collect();
        for root in roots {
            self.walks.remove(&root);
        }
        batch.walking = 0;
        self.forget(drop);
        self.paused = false;
        self.pump();
    }

    pub(super) fn batch_window(&mut self, ctx: &egui::Context, pal: &Palette) {
        let Some(batch) = &self.batch else {
            return;
        };
        if !batch.open || batch.drag {
            return;
        }
        let running = self
            .running
            .as_ref()
            .filter(|t| batch.sizes.contains_key(t.path()))
            .map(|t| remote::file_name(t.path()).to_owned());
        let current = if running.is_some() {
            self.progress.map_or(0, |(done, _)| done)
        } else {
            0
        };
        let bytes = batch.bytes + current;
        let finished = batch.finished;
        let elapsed = finished.unwrap_or_else(|| batch.start.elapsed());
        let speed = bytes as f64 / elapsed.as_secs_f64().max(0.5);
        let fraction = if batch.total > 0 {
            (bytes as f64 / batch.total as f64).min(1.0) as f32
        } else if batch.files > 0 {
            batch.done as f32 / batch.files as f32
        } else {
            0.0
        };
        let failed = batch.failed.len() + batch.folder_errors + usize::from(batch.cleanup_failed);
        let outcome = if batch.lost {
            tr!("Прервано: соединение закрыто")
        } else if batch.cancelled {
            tr!("Отменено")
        } else if failed > 0 {
            tr!("Завершено с ошибками")
        } else {
            tr!("Готово")
        };
        let walking = batch.walking > 0;
        let cleaning = batch.cleaning.is_some();
        let retry = !batch.failed.is_empty() && !self.failed.is_empty();
        let folder = batch.folder.clone();
        let target = batch.target.clone();
        let open_files = !batch.downloads && batch.uploaded_files.as_ref().is_some_and(|(host, paths)| {
            !paths.is_empty() && self.journal_host() == Some(host)
        });
        let remote_dir = batch.uploads && !batch.downloads && batch.uploaded_files.is_none();
        let open_label = if open_files {
            Some(tr!("Открыть"))
        } else if folder.is_some() || remote_dir {
            Some(tr!("Открыть папку"))
        } else {
            None
        };
        let title = batch.noun();
        let (files, done, total) = (batch.files, batch.done, batch.total);
        let mut action = None;
        let mut open = true;
        let drag = batch.drag;
        let paused = self.paused;
        let bounds = ctx.content_rect();
        crate::widgets::dialog(("tror_batch", self.id), pal).show(ctx, |ui| {
            ui.set_width((bounds.width() - 56.0).clamp(1.0, 380.0));
            egui::ScrollArea::vertical()
                .max_height((bounds.height() - 56.0).max(1.0))
                .show(ui, |ui| {
                    if crate::widgets::window_header(ui, pal, title, true) {
                        open = false;
                    }
                    ui.add_space(2.0);
                    ui.spacing_mut().item_spacing.y = 6.0;
                    ui.add(
                        egui::Label::new(
                            RichText::new(tf!("Куда: {target}", "To: {target}")).color(pal.subtext),
                        )
                        .truncate(),
                    );
                    let state = if let Some(spent) = finished {
                        format!("{outcome} · {}", duration_label(spent))
                    } else if cleaning {
                        tr!("Проверка перед удалением…").to_owned()
                    } else if walking {
                        tr!("Подсчёт объёма…").to_owned()
                    } else if paused {
                        tr!("Пауза").to_owned()
                    } else {
                        running.clone().unwrap_or_else(|| tr!("Ожидание…").to_owned())
                    };
                    let success = finished.is_some() && outcome == tr!("Готово");
                    let (state, tone) = if success && drag {
                        (tr!("✓ Готово — отпустите файлы в нужном месте").to_owned(), crate::widgets::ok_color(ui))
                    } else if success {
                        (format!("✓ {state}"), crate::widgets::ok_color(ui))
                    } else if finished.is_some() {
                        (state, pal.warn)
                    } else {
                        (state, pal.text)
                    };
                    ui.add(egui::Label::new(RichText::new(state).color(tone)).truncate());
                    ui.add(
                        egui::ProgressBar::new(fraction)
                            .desired_height(8.0)
                            .fill(if success { tone } else { pal.accent })
                            .corner_radius(4.0),
                    );
                    let volume = if total > 0 {
                        tf!("{} из {} · {}%", "{} of {} · {}%",
                            size_label(bytes as usize),
                            size_label(total as usize),
                            (fraction * 100.0) as u32
                        )
                    } else {
                        size_label(bytes as usize)
                    };
                    ui.label(RichText::new(volume).small().color(pal.subtext));
                    let mut line = tf!("Файлы: {done} из {files}", "Files: {done} of {files}");
                    if failed > 0 {
                        line.push_str(&tf!(" · ошибок: {failed}", " · errors: {failed}"));
                    }
                    if finished.is_none() && speed > 0.0 {
                        line.push_str(&tf!(" · {}/с", " · {}/s", size_label(speed as usize)));
                        if total > bytes && !walking {
                            let left = (total - bytes) as f64 / speed;
                            line.push_str(&tf!(" · осталось ~{}", " · about {} left",
                                duration_label(std::time::Duration::from_secs_f64(left))
                            ));
                        }
                    }
                    let color = if failed > 0 { pal.warn } else { pal.subtext };
                    ui.label(RichText::new(line).small().color(color));
                    ui.add_space(4.0);
                    ui.horizontal_wrapped(|ui| {
                        if finished.is_none() {
                            let label = if paused { tr!("Продолжить") } else { tr!("Остановить") };
                            if !cleaning && ui.add(crate::widgets::primary(label, pal).min_size(crate::widgets::ACTION)).lit(ui).clicked() {
                                action = Some(0);
                            }
                            if ui.add(crate::widgets::secondary(tr!("Отменить"), pal).min_size(crate::widgets::ACTION)).clicked() {
                                action = Some(1);
                            }
                            if ui.add(crate::widgets::secondary(tr!("Скрыть"), pal).min_size(crate::widgets::ACTION)).clicked() {
                                action = Some(2);
                            }
                        } else {
                            if retry
                                && ui.add(crate::widgets::primary(tr!("Повторить"), pal).min_size(crate::widgets::ACTION)).lit(ui).clicked()
                            {
                                action = Some(3);
                            }
                            if let Some(label) = open_label
                                && ui.add(crate::widgets::secondary(label, pal).min_size(crate::widgets::ACTION)).clicked()
                            {
                                action = Some(4);
                            }
                            if ui.add(crate::widgets::secondary(tr!("Закрыть"), pal).min_size(crate::widgets::ACTION)).clicked() {
                                action = Some(5);
                            }
                        }
                    });
                });
        });
        if !open {
            action = Some(if finished.is_some() { 5 } else { 2 });
        }
        match action {
            Some(0) => {
                self.paused = !self.paused;
                self.pump();
            }
            Some(1) => self.cancel_batch(),
            Some(2) => {
                if let Some(batch) = &mut self.batch {
                    batch.open = false;
                }
            }
            Some(3) => {
                if let Some(batch) = &mut self.batch {
                    for transfer in &self.failed {
                        batch.failed.remove(transfer.path());
                    }
                    batch.finished = None;
                    batch.cancelled = false;
                }
                self.retry_failed();
            }
            Some(4) if open_files => {
                if let Some((_, files)) = self.batch.take().and_then(|mut b| b.uploaded_files.take()) {
                    for path in files {
                        self.open_remote(path);
                    }
                }
            }
            Some(4) => {
                if let Some(folder) = &folder {
                    let _ = crate::text::preview::open_folder(folder);
                } else if remote_dir {
                    self.list(target);
                }
            }
            Some(5) => self.batch = None,
            _ => {}
        }
        if self.batch.as_ref().is_some_and(|b| b.finished.is_none()) {
            ctx.request_repaint_after(std::time::Duration::from_millis(250));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, atomic::{AtomicBool, Ordering}, mpsc::channel};

    #[test]
    fn failed_walk_only_finishes_the_matching_folder() {
        let mut panel = RemotePanel::new(9);
        let (tx, _commands) = channel();
        let (events, rx) = channel();
        let profile = Profile::new("test".into());
        panel.conn = Some(remote::Connection {
            profile: profile.name.clone(),
            journal_host: remote::JournalHost::from(&profile),
            tx, rx, paths: Default::default(), hangup: Default::default(),
        });
        panel.connected = true;
        let dir = tempfile::tempdir().unwrap();
        panel.download_into(vec![("/a".into(), true), ("/b".into(), true)], dir.path());
        events.send(Event::Error("unrelated".into())).unwrap();
        panel.poll();
        assert_eq!(panel.walks.len(), 2);
        events.send(Event::WalkFailed { root: "/b".into(), error: "timeout".into() }).unwrap();
        panel.poll();
        panel.batch_tick();
        assert!(panel.walks.contains_key("/a") && !panel.walks.contains_key("/b"));
        assert!(panel.batch.as_ref().unwrap().finished.is_none());
        events.send(Event::Walked { root: "/a".into(), files: Vec::new() }).unwrap();
        panel.poll();
        let batch = panel.batch.as_mut().unwrap();
        batch.open = false;
        assert_eq!(batch.folder_errors, 1);
        assert_eq!(batch.walking, 0);
        let summary = panel.batch_tick().unwrap();
        assert!(summary.contains("(1)") && !summary.contains("0 из 0") && !summary.contains("0 of 0"), "{summary}");
    }

    #[test]
    #[ignore]
    fn live_recursive_folder_download() {
        let mut panel = RemotePanel::new(9);
        panel.store = Store::default();
        panel.store.profiles.push(Profile {
            protocol: Protocol::Ftp,
            host: "127.0.0.1".into(),
            port: 2121,
            user: "jozef".into(),
            password: "secret".into(),
            ..Profile::new("ftp".into())
        });
        panel.selected = 0;
        panel.connect(&egui::Context::default());
        let start = std::time::Instant::now();
        let poll = |panel: &mut RemotePanel| {
            assert!(start.elapsed().as_secs() < 100);
            panel.poll();
            std::thread::sleep(std::time::Duration::from_millis(10));
        };
        while !panel.connected || panel.pending > 0 {
            poll(&mut panel);
        }
        let dir = tempfile::tempdir().unwrap();
        panel.download_into(vec![("/www".into(), true)], dir.path());
        while panel.batch.as_ref().unwrap().finished.is_none() {
            poll(&mut panel);
            panel.batch_tick();
        }
        let batch = panel.batch.as_ref().unwrap();
        assert_eq!(batch.folder_errors, 0);
        assert!(!batch.lost && batch.failed.is_empty() && batch.done > 0);
        assert_eq!(batch.done, batch.files);
        assert!(dir.path().join("www/index.php").is_file());
        eprintln!("{} files, {} bytes in {:?}", batch.done, batch.bytes, start.elapsed());
        panel.download_into(vec![("/missing-directory".into(), true)], dir.path());
        while panel.batch.as_ref().unwrap().finished.is_none() {
            poll(&mut panel);
            panel.batch_tick();
        }
        assert_eq!(panel.batch.as_ref().unwrap().folder_errors, 1);
    }

    #[test]
    fn mirror_waits_for_confirmed_download_and_dispatches_cleanup_once() {
        let root = std::env::temp_dir().join(format!("tror-sync-order-{}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        let mut panel = RemotePanel::new(9);
        let (tx, commands) = channel();
        let (events, rx) = channel();
        let profile = Profile::new("test".into());
        panel.conn = Some(remote::Connection {
            profile: profile.name.clone(),
            journal_host: remote::JournalHost::from(&profile),
            tx, rx, paths: Default::default(), hangup: Arc::new(AtomicBool::new(false)),
        });
        panel.connected = true;
        let mut dialog = remote::sync::Dialog::new("/site".into(), root.clone(), String::new(), false);
        dialog.mode = remote::sync::Mode::Down;
        dialog.remove = true;
        dialog.remote.insert("one".into(), (1, None));
        dialog.remote.insert("two".into(), (1, None));
        dialog.local.insert("extra".into(), (1, None));
        panel.apply_sync(dialog);
        for name in ["one", "two"] {
            panel.batch_tick();
            let path = format!("/site/{name}");
            assert!(matches!(commands.try_recv(), Ok(Cmd::Download(p)) if p == path));
            assert!(commands.try_recv().is_err());
            events.send(Event::Downloaded { path, data: vec![1] }).unwrap();
            panel.poll();
        }
        panel.paused = true;
        panel.batch_tick();
        assert!(commands.try_recv().is_err());
        panel.paused = false;
        panel.batch_tick();
        let Cmd::CleanSync { cancelled, .. } = commands.try_recv().unwrap() else { panic!("нет проверки") };
        panel.batch_tick();
        assert!(commands.try_recv().is_err());
        assert!(panel.batch.as_ref().unwrap().finished.is_none());
        panel.cancel_batch();
        assert!(cancelled.load(Ordering::Relaxed));
        std::fs::remove_dir_all(&root).unwrap();
    }
}
