use super::bind::Values;
use crate::db::{DbProfile, Engine, Ssh, Table, link};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};

type Interrupt = Box<dyn FnOnce() -> bool + Send>;

#[derive(Default)]
struct State {
    interrupt: Mutex<Option<Interrupt>>,
    requested: AtomicBool,
    failed: AtomicBool,
    done: AtomicBool,
}

#[derive(Default, Clone)]
pub(in crate::db) struct Stop(Arc<State>);

impl Stop {
    pub(in crate::db) fn requested(&self) -> bool {
        self.0.requested.load(Ordering::Acquire)
    }

    pub(in crate::db) fn failed(&self) -> bool {
        self.0.failed.load(Ordering::Acquire)
    }

    pub(in crate::db) fn done(&self) -> bool {
        self.0.done.load(Ordering::Acquire)
    }

    pub(in crate::db) fn request(&self) {
        if self.done() || self.0.requested.swap(true, Ordering::AcqRel) {
            return;
        }
        let state = self.0.clone();
        std::thread::spawn(move || {
            if let Ok(mut guard) = state.interrupt.lock()
                && let Some(interrupt) = guard.take()
                && !interrupt()
            {
                state.failed.store(true, Ordering::Release);
            }
        });
    }
}

#[derive(Default)]
pub(in crate::db) struct Execution {
    stop: Stop,
    values: Values,
}

impl Execution {
    pub(in crate::db) fn new(values: Values) -> Self {
        Self {
            values,
            ..Default::default()
        }
    }

    pub(in crate::db) fn handle(&self) -> Stop {
        self.stop.clone()
    }

    pub(in crate::db) fn execute(
        self,
        engine: &mut Engine,
        profile: &DbProfile,
        ssh: &Ssh,
        sql: &str,
    ) -> Result<Table, String> {
        let state = &self.stop.0;
        let interrupt = engine.interrupt(profile, ssh);
        if let Ok(mut guard) = state.interrupt.lock() {
            *guard = Some(interrupt);
        }
        let result = if self.stop.requested() {
            Err(tr!("Запрос остановлен до запуска").to_owned())
        } else if self.values.is_empty() {
            engine.query(sql)
        } else {
            engine.bound(sql, &self.values)
        };
        if let Ok(mut guard) = state.interrupt.lock() {
            *guard = None;
        }
        state.done.store(true, Ordering::Release);
        result
    }
}

impl Engine {
    fn interrupt(&mut self, profile: &DbProfile, ssh: &Ssh) -> Interrupt {
        match self {
            Self::Lite(connection) => {
                let handle = connection.get_interrupt_handle();
                Box::new(move || {
                    handle.interrupt();
                    true
                })
            }
            Self::Pg(client) if ssh.is_none() => {
                let cancel = client.cancel_token();
                let tls = profile.tls;
                let any = profile.tls_any_cert;
                Box::new(move || {
                    if tls {
                        let Ok(connector) = native_tls::TlsConnector::builder()
                            .danger_accept_invalid_certs(any)
                            .danger_accept_invalid_hostnames(any)
                            .build()
                        else {
                            return false;
                        };
                        cancel
                            .cancel_query(postgres_native_tls::MakeTlsConnector::new(connector))
                            .is_ok()
                    } else {
                        cancel.cancel_query(postgres::NoTls).is_ok()
                    }
                })
            }
            _ => {
                let command = match self {
                    Self::My(connection) => format!("KILL QUERY {}", connection.connection_id()),
                    Self::Pg(client) => {
                        let Ok(pid) = client
                            .query_one("SELECT pg_backend_pid()", &[])
                            .and_then(|row| row.try_get::<_, i32>(0))
                        else {
                            return Box::new(|| false);
                        };
                        format!("SELECT pg_cancel_backend({pid})")
                    }
                    _ => return Box::new(|| false),
                };
                let profile = profile.clone();
                let ssh = ssh.clone();
                Box::new(move || {
                    let Ok((mut control, _, _tunnel)) = link(&profile, &ssh) else {
                        return false;
                    };
                    let Ok(result) = control.query(&command) else {
                        return false;
                    };
                    matches!(control, Self::My(_))
                        || result
                            .rows
                            .first()
                            .and_then(|r| r.first())
                            .and_then(Option::as_deref)
                            == Some("t")
                })
            }
        }
    }
}
