use super::*;

pub(super) struct Lane {
    conn: Connection,
    ready: bool,
    running: Option<Transfer>,
}

impl Lane {
    pub(super) fn busy(&self) -> bool {
        self.running.is_some()
    }
}

impl RemotePanel {
    fn lane_limit(&self) -> usize {
        self.conn
            .as_ref()
            .and_then(|c| self.store.find::<Profile>(&c.profile))
            .map_or(1, |p| p.tune.max_conn.clamp(1, 8) as usize)
    }

    pub(super) fn fill_lanes(&mut self) {
        if self.paused || !self.connected {
            return;
        }
        let limit = self.lane_limit();
        for lane in self.lanes.split_off((limit - 1).min(self.lanes.len())) {
            if let Some(transfer) = lane.running {
                self.pending = self.pending.saturating_sub(1);
                self.transfers.push_front(transfer);
            }
        }
        for index in 0..self.lanes.len() {
            if !self.lanes[index].ready || self.lanes[index].running.is_some() {
                continue;
            }
            let Some(transfer) = self.transfers.pop_front() else {
                return;
            };
            if self.lanes[index].conn.tx.send(transfer.cmd.clone()).is_ok() {
                self.pending += 1;
                self.busy = Some(transfer.label.clone());
                self.lanes[index].running = Some(transfer);
            } else {
                self.transfers.push_front(transfer);
            }
        }
        let starting = self.lanes.iter().filter(|l| !l.ready).count();
        let wanted = self.transfers.len().saturating_sub(starting);
        if wanted == 0 || self.lanes_refused || self.lanes.len() + 1 >= limit {
            return;
        }
        let (Some((profile, known)), Some(wake)) = (self.selected_profile(), self.wake.clone())
        else {
            return;
        };
        let Some(conn) = self.conn.as_ref().filter(|c| c.profile == profile.name) else {
            return;
        };
        let paths = conn.paths.clone();
        let profile = profile.clone();
        for _ in 0..wanted.min(limit - 1 - self.lanes.len()) {
            let wake = wake.clone();
            self.lanes.push(Lane {
                conn: remote::connect_with_paths(&profile, known.clone(), move || wake.request_repaint(), paths.clone()),
                ready: false,
                running: None,
            });
        }
    }

    pub(super) fn settle_lane(&mut self, path: &str, error: Option<String>) -> bool {
        let Some(lane) = self
            .lanes
            .iter_mut()
            .find(|l| l.running.as_ref().is_some_and(|t| t.path() == path))
        else {
            return false;
        };
        if let Some(mut transfer) = lane.running.take()
            && let Some(error) = error
        {
            transfer.error = error;
            self.failed.push(transfer);
        }
        true
    }

    pub(super) fn lane_events(&mut self) -> Vec<Event> {
        let mut out = Vec::new();
        let mut index = 0;
        while index < self.lanes.len() {
            let (events, dead) = Self::drain(&self.lanes[index].conn);
            let mut closed = dead;
            for event in events {
                match event {
                    Event::Connected { .. } => self.lanes[index].ready = true,
                    Event::HostKey { .. } => {
                        let _ = self.lanes[index].conn.tx.send(Cmd::TrustHost(false));
                    }
                    Event::Closed(e) => {
                        self.push_log(
                            tf!(
                                "Дополнительное соединение закрыто: {e}",
                                "Extra connection closed: {e}"
                            ),
                            false,
                        );
                        closed = true;
                    }
                    Event::Log(text, error) => self.push_log(text, error),
                    Event::Progress { .. } | Event::Listing { .. } => {}
                    other => out.push(other),
                }
            }
            if closed {
                let lane = self.lanes.remove(index);
                self.lanes_refused |= !lane.ready;
                if let Some(transfer) = lane.running {
                    self.pending = self.pending.saturating_sub(1);
                    self.transfers.push_front(transfer);
                }
            } else {
                index += 1;
            }
        }
        out
    }
}
