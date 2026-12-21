use super::*;

struct Ask {
    key: String,
    reply: std::sync::mpsc::Sender<Option<String>>,
}

static ASKS: std::sync::Mutex<Vec<Ask>> = std::sync::Mutex::new(Vec::new());
static SESSION: std::sync::Mutex<BTreeMap<String, String>> = std::sync::Mutex::new(BTreeMap::new());
static WAKE: std::sync::OnceLock<eframe::egui::Context> = std::sync::OnceLock::new();

pub fn wake_with(ctx: &eframe::egui::Context) {
    let _ = WAKE.set(ctx.clone());
}

fn session_key(user: &str, host: &str, port: u16) -> String {
    format!("{}@{}:{port}", user.trim(), host.trim())
}

pub fn ask_password(user: &str, host: &str, port: u16) -> Result<String, String> {
    let key = session_key(user, host, port);
    if let Some(known) = SESSION.lock().ok().and_then(|s| s.get(&key).cloned()) {
        return Ok(known);
    }
    let (reply, answer) = std::sync::mpsc::channel();
    if let Ok(mut asks) = ASKS.lock() {
        asks.push(Ask { key, reply });
    }
    if let Some(ctx) = WAKE.get() {
        ctx.request_repaint();
    }
    match answer.recv() {
        Ok(Some(password)) => Ok(password),
        _ => Err(tr!("вход отменён: пароль не введён").into()),
    }
}

pub fn forget_password(user: &str, host: &str, port: u16) {
    if let Ok(mut session) = SESSION.lock() {
        session.remove(&session_key(user, host, port));
    }
}

pub fn pending_ask() -> Option<String> {
    ASKS.lock().ok()?.first().map(|a| a.key.clone())
}

pub fn answer_ask(key: &str, password: Option<String>, remember: bool) {
    if remember
        && let Some(password) = &password
        && let Ok(mut session) = SESSION.lock()
    {
        session.insert(key.to_owned(), password.clone());
    }
    if let Ok(mut asks) = ASKS.lock() {
        asks.retain(|a| {
            if a.key == key {
                let _ = a.reply.send(password.clone());
                false
            } else {
                true
            }
        });
    }
}

pub(super) fn with_password(profile: &Profile) -> Result<std::borrow::Cow<'_, Profile>, String> {
    if profile.ask_password && profile.password.is_empty() && profile.key_file.trim().is_empty() {
        let password = ask_password(&profile.user, &profile.host, profile.port)?;
        Ok(std::borrow::Cow::Owned(Profile { password, ..profile.clone() }))
    } else {
        Ok(std::borrow::Cow::Borrowed(profile))
    }
}

pub(super) fn io_timeout(profile: &Profile) -> u32 {
    match profile.tune.timeout {
        0 => IO_TIMEOUT_MS,
        secs => (secs * 1000).max(5000),
    }
}

pub(super) fn tcp(profile: &Profile) -> Result<TcpStream, String> {
    let jump = profile.tune.jump.trim();
    if !jump.is_empty() && jump != profile.name {
        return hop(profile, jump);
    }
    let address = profile
        .address()
        .to_socket_addrs()
        .map_err(|e| tf!("не удалось найти хост: {e}", "could not resolve the host: {e}"))?
        .next()
        .ok_or(tr!("не удалось найти хост"))?;
    let limit = match profile.tune.timeout {
        0 => crate::remote::connect_timeout(),
        secs => Duration::from_secs(secs as u64),
    };
    TcpStream::connect_timeout(&address, limit).map_err(|e| tf!("нет соединения: {e}", "no connection: {e}"))
}

fn hop(profile: &Profile, jump: &str) -> Result<TcpStream, String> {
    let store = Store::load(eframe::storage_dir("Tror").map(|dir| dir.join("connections.json")));
    let mut via = store
        .find::<Profile>(jump)
        .filter(|p| p.protocol == Protocol::Sftp)
        .cloned()
        .ok_or_else(|| tf!("промежуточный хост «{jump}» не найден среди SFTP-подключений", "jump host \"{jump}\" is not among the SFTP connections"))?;
    via.tune.jump.clear();
    let known = store.known_host(&via.address());
    let fresh = known.is_none();
    let (session, _) = open_session(&via, known.as_deref(), &|_, _| false).map_err(|e| {
        if fresh {
            tf!("промежуточный хост «{jump}»: сначала подключитесь к нему и подтвердите его ключ", "jump host \"{jump}\": connect to it first and confirm its key")
        } else {
            tf!("промежуточный хост «{jump}»: {e}", "jump host \"{jump}\": {e}")
        }
    })?;
    let listener = std::net::TcpListener::bind("127.0.0.1:0").map_err(|e| e.to_string())?;
    let local = listener.local_addr().map_err(|e| e.to_string())?;
    let (host, port) = (profile.host.trim().to_owned(), profile.port);
    trace::line(format!("[SSH] via {jump}: 127.0.0.1:{} -> {host}:{port}", local.port()), false);
    let (mine, expected) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let Ok(expected) = expected.recv() else {
            return;
        };
        while let Ok((stream, peer)) = listener.accept() {
            if peer == expected {
                let stop = AtomicBool::new(false);
                if let Err(e) = forward(&session, stream, &host, port, &stop) {
                    trace::line(format!("[SSH] jump host: {e}"), true);
                }
                return;
            }
        }
    });
    let stream = TcpStream::connect_timeout(&local, crate::remote::connect_timeout())
        .map_err(|e| tf!("нет соединения: {e}", "no connection: {e}"))?;
    let _ = mine.send(stream.local_addr().map_err(|e| e.to_string())?);
    Ok(stream)
}

pub(super) fn fingerprint(session: &ssh2::Session) -> Option<String> {
    let hash = session.host_key_hash(ssh2::HashType::Sha256)?;
    Some(hash.iter().map(|b| format!("{b:02x}")).collect())
}

pub(crate) fn open_session(
    profile: &Profile,
    known: Option<&str>,
    confirm: &dyn Fn(&str, bool) -> bool,
) -> Result<(ssh2::Session, Option<String>), String> {
    handshake(tcp(profile)?, profile, known, confirm)
}

pub(super) fn handshake(
    stream: TcpStream,
    profile: &Profile,
    known: Option<&str>,
    confirm: &dyn Fn(&str, bool) -> bool,
) -> Result<(ssh2::Session, Option<String>), String> {
    let mut session = ssh2::Session::new().map_err(|e| e.to_string())?;
    session.set_tcp_stream(stream);
    session.set_timeout(io_timeout(profile));
    session
        .handshake()
        .map_err(|e| tf!("ошибка SSH: {e}", "SSH error: {e}"))?;
    if let Some(banner) = session.banner() {
        trace::server(format!("[SSH] remote version: {}", banner.trim()));
    }
    let method = |kind| session.methods(kind).unwrap_or("-").to_owned();
    trace::server(
        format!(
            "[SSH] kex: {}; host key: {}; cipher: {} / {}; mac: {} / {}",
            method(ssh2::MethodType::Kex),
            method(ssh2::MethodType::HostKey),
            method(ssh2::MethodType::CryptCs),
            method(ssh2::MethodType::CryptSc),
            method(ssh2::MethodType::MacCs),
            method(ssh2::MethodType::MacSc),
        ),
    );
    let print = fingerprint(&session).ok_or(tr!("сервер не прислал ключ"))?;
    let mut accepted = None;
    if known == Some(print.as_str()) {
        trace::server(format!("[SSH] host key SHA256:{print} (known)"));
    } else {
        let state = if known.is_some() { "CHANGED" } else { "new" };
        trace::line(
            format!("[SSH] host key SHA256:{print} ({state}), waiting for confirmation"),
            known.is_some(),
        );
        if !confirm(&print, known.is_some()) {
            trace::line("[SSH] host key rejected", true);
            return Err(tr!("ключ сервера не подтверждён").into());
        }
        trace::line("[SSH] host key accepted", false);
        accepted = Some(print);
    }
    let profile = &*with_password(profile)?;
    let user = profile.user.trim();
    if let Ok(methods) = session.auth_methods(user) {
        trace::server(format!("[SSH] auth methods: {methods}"));
    }
    let key = profile.key_file.trim();
    let mut auth = if !key.is_empty() {
        trace::client(format!("[SSH] userauth publickey ({key}) as {user}"));
        if !Path::new(key).is_file() {
            Err(ssh2::Error::new(
                ssh2::ErrorCode::Session(-16),
                tr!("файл ключа не найден"),
            ))
        } else {
            let phrase = if !profile.passphrase.is_empty() {
                Some(profile.passphrase.as_str())
            } else {
                (!profile.password.is_empty()).then_some(profile.password.as_str())
            };
            let text = std::fs::read_to_string(key).unwrap_or_default();
            if crate::remote::ppk::is_ppk(&text) {
                match crate::remote::ppk::to_openssh(&text, phrase.unwrap_or_default()) {
                    Ok(pem) => session.userauth_pubkey_memory(user, None, &pem, None),
                    Err(e) => {
                        trace::line(format!("[SSH] key file: {e}"), true);
                        return Err(tf!("вход не выполнен: {e}", "login failed: {e}"));
                    }
                }
            } else {
                let public = PathBuf::from(format!("{key}.pub"));
                let public = public.is_file().then_some(public.as_path());
                session.userauth_pubkey_file(user, public, Path::new(key), phrase)
            }
        }
    } else if !profile.password.is_empty() {
        trace::client(format!("[SSH] userauth password as {user}"));
        session.userauth_password(user, &profile.password)
    } else {
        trace::client(format!("[SSH] userauth agent as {user}"));
        session.userauth_agent(user)
    };
    if auth.is_err()
        && !key.is_empty()
        && !profile.passphrase.is_empty()
        && !profile.password.is_empty()
        && !session.authenticated()
    {
        if let Err(e) = &auth {
            trace::line(format!("[SSH] {e}"), true);
        }
        trace::client(format!("[SSH] userauth password as {user}"));
        auth = session.userauth_password(user, &profile.password);
    }
    if let Err(e) = &auth {
        trace::line(format!("[SSH] {e}"), true);
        forget_password(&profile.user, &profile.host, profile.port);
        if !key.is_empty()
            && let Err(why) = key_kind(key)
        {
            trace::line(format!("[SSH] key file: {why}"), true);
            return Err(tf!("вход не выполнен: {why}", "login failed: {why}"));
        }
    }
    auth.map_err(|e| tf!("вход не выполнен: {e}", "login failed: {e}"))?;
    trace::server("[SSH] authenticated");
    Ok((session, accepted))
}

pub enum ShellCmd {
    TrustHost(bool),
    Input(Vec<u8>),
    Resize(u16, u16),
}

pub enum ShellEvent {
    HostKey { fingerprint: String, changed: bool },
    Connected { fingerprint: Option<String> },
    Output(Vec<u8>),
    Status(String),
    Closed(String),
}

pub struct Shell {
    pub tx: Sender<ShellCmd>,
    pub rx: Receiver<ShellEvent>,
}

pub(super) fn run_shell(
    profile: &Profile,
    known: Option<&str>,
    size: (u16, u16),
    startup: &str,
    cmds: &Receiver<ShellCmd>,
    events: &Sender<ShellEvent>,
    wake: &dyn Fn(),
) -> Result<String, String> {
    let confirm = |fingerprint: &str, changed: bool| {
        let _ = events.send(ShellEvent::HostKey {
            fingerprint: fingerprint.to_owned(),
            changed,
        });
        wake();
        matches!(cmds.recv(), Ok(ShellCmd::TrustHost(true)))
    };
    let (session, fingerprint) = open_session(profile, known, &confirm)?;
    let mut channel = session
        .channel_session()
        .map_err(|e| tf!("не удалось открыть канал: {e}", "could not open a channel: {e}"))?;
    channel
        .request_pty(
            "xterm-256color",
            None,
            Some((size.0 as u32, size.1 as u32, 0, 0)),
        )
        .map_err(|e| tf!("сервер не дал терминал: {e}", "the server gave no terminal: {e}"))?;
    channel
        .shell()
        .map_err(|e| tf!("сервер не запустил оболочку: {e}", "the server did not start a shell: {e}"))?;
    trace::client(format!(
        "[SSH] channel session: pty xterm-256color {}x{}, shell started",
        size.0, size.1
    ));
    let _ = events.send(ShellEvent::Connected { fingerprint });
    wake();
    session.set_blocking(false);

    let mut pending: Vec<u8> = Vec::new();
    let startup = startup.trim();
    if !startup.is_empty() {
        pending.extend_from_slice(startup.as_bytes());
        pending.push(b'\r');
    }
    let mut resize = None;
    let mut buf = [0u8; 16 * 1024];
    loop {
        let mut active = false;
        match channel.read(&mut buf) {
            Ok(0) => {}
            Ok(n) => {
                let _ = events.send(ShellEvent::Output(buf[..n].to_vec()));
                wake();
                active = true;
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {}
            Err(e) => return Err(tf!("соединение прервано: {e}", "connection interrupted: {e}")),
        }
        if channel.eof() {
            return Ok(tr!("сеанс завершён").into());
        }
        if !pending.is_empty() {
            match channel.write(&pending) {
                Ok(n) => {
                    pending.drain(..n);
                    active = true;
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {}
                Err(e) => return Err(tf!("соединение прервано: {e}", "connection interrupted: {e}")),
            }
        }
        if let Some((cols, rows)) = resize
            && channel
                .request_pty_size(cols as u32, rows as u32, None, None)
                .is_ok()
        {
            resize = None;
        }
        let mut handle = |cmd: ShellCmd| match cmd {
            ShellCmd::Input(bytes) => pending.extend(bytes),
            ShellCmd::Resize(cols, rows) => resize = Some((cols, rows)),
            ShellCmd::TrustHost(_) => {}
        };
        loop {
            match cmds.try_recv() {
                Ok(cmd) => {
                    handle(cmd);
                    active = true;
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => break,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    return Ok(tr!("отключено").into());
                }
            }
        }
        if !active {
            match cmds.recv_timeout(Duration::from_millis(10)) {
                Ok(cmd) => handle(cmd),
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                    return Ok(tr!("отключено").into());
                }
            }
        }
    }
}

pub fn open_shell(
    profile: &Profile,
    known: Option<String>,
    size: (u16, u16),
    startup: String,
    wake: impl Fn() + Send + 'static,
) -> Shell {
    let (tx, cmds) = channel();
    let (events, rx) = channel();
    let profile = profile.clone();
    std::thread::spawn(move || {
        let message = run_shell(&profile, known.as_deref(), size, &startup, &cmds, &events, &wake)
            .unwrap_or_else(|e| e);
        let _ = events.send(ShellEvent::Closed(message));
        wake();
    });
    Shell { tx, rx }
}

pub struct Tunnel {
    pub port: u16,
    stop: Arc<AtomicBool>,
}

impl Drop for Tunnel {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

pub(super) fn forward(
    session: &ssh2::Session,
    stream: TcpStream,
    host: &str,
    port: u16,
    stop: &AtomicBool,
) -> Result<(), String> {
    session.set_blocking(true);
    let channel = session.channel_direct_tcpip(host, port, None).map_err(|e| e.to_string())?;
    relay_channel(session,channel,stream,stop)
}

fn relay_channel(
    session:&ssh2::Session,
    mut channel:ssh2::Channel,
    mut stream:TcpStream,
    stop:&AtomicBool,
)->Result<(),String>{
    session.set_blocking(false);
    stream.set_nonblocking(true).map_err(|e| e.to_string())?;
    let limit = 1024 * 1024;
    let (mut up, mut down): (Vec<u8>, Vec<u8>) = (Vec::new(), Vec::new());
    let mut buf = [0u8; 32 * 1024];
    let mut pinged = std::time::Instant::now();
    let blocked = |e: &std::io::Error| e.kind() == std::io::ErrorKind::WouldBlock;
    let result = loop {
        if stop.load(Ordering::Relaxed) {
            break Ok(());
        }
        let mut active = false;
        if up.len() < limit {
            match stream.read(&mut buf) {
                Ok(0) => break Ok(()),
                Ok(n) => {
                    up.extend_from_slice(&buf[..n]);
                    active = true;
                }
                Err(e) if blocked(&e) => {}
                Err(e) => break Err(e.to_string()),
            }
        }
        if !up.is_empty() {
            match channel.write(&up) {
                Ok(n) => {
                    up.drain(..n);
                    active |= n > 0;
                }
                Err(e) if blocked(&e) => {}
                Err(e) => break Err(e.to_string()),
            }
        }
        if down.len() < limit {
            match channel.read(&mut buf) {
                Ok(0) if channel.eof() && down.is_empty() => break Ok(()),
                Ok(n) => {
                    down.extend_from_slice(&buf[..n]);
                    active |= n > 0;
                }
                Err(e) if blocked(&e) => {}
                Err(e) => break Err(e.to_string()),
            }
        }
        if !down.is_empty() {
            match stream.write(&down) {
                Ok(n) => {
                    down.drain(..n);
                    active |= n > 0;
                }
                Err(e) if blocked(&e) => {}
                Err(e) => break Err(e.to_string()),
            }
        }
        if !active {
            if pinged.elapsed() > KEEPALIVE {
                pinged = std::time::Instant::now();
                let _ = session.keepalive_send();
            }
            std::thread::sleep(Duration::from_millis(2));
        }
    };
    session.set_blocking(true);
    let _ = channel.close();
    result
}

pub fn tunnel(
    profile: &Profile,
    known: Option<&str>,
    host: &str,
    port: u16,
) -> Result<Tunnel, String> {
    let (session, _) = open_session(profile, known, &|_, _| false).map_err(|e| {
        tf!("{e} (для туннеля сначала подключитесь к хосту «{}» в панели хостов и подтвердите его ключ)", "{e} (for a tunnel, first connect to host \"{}\" in the hosts panel and confirm its key)", profile.name)
    })?;
    let mut session=session;
    let profile=profile.clone();
    let known=known.map(str::to_owned);
    session.set_keepalive(true,KEEPALIVE.as_secs() as u32);
    let listener = std::net::TcpListener::bind("127.0.0.1:0").map_err(|e| e.to_string())?;
    listener.set_nonblocking(true).map_err(|e| e.to_string())?;
    let local = listener.local_addr().map_err(|e| e.to_string())?.port();
    let stop = Arc::new(AtomicBool::new(false));
    let flag = stop.clone();
    let host = host.to_owned();
    trace::line(
        format!("[SSH] direct-tcpip tunnel 127.0.0.1:{local} -> {host}:{port}"),
        false,
    );
    std::thread::spawn(move || {
        let mut pinged = std::time::Instant::now();
        while !flag.load(Ordering::Relaxed) {
            match listener.accept() {
                Ok((stream, _)) => {
                    session.set_blocking(true);
                    let channel=session.channel_direct_tcpip(&host,port,None).map_err(|e|e.to_string()).or_else(|e|{
                        if !RECONNECT.load(Ordering::Relaxed)||flag.load(Ordering::Relaxed)||known.is_none(){
                            return Err(e)
                        }
                        let (new,_)=open_session(&profile,known.as_deref(),&|_,_|false)?;
                        if flag.load(Ordering::Relaxed){return Err(e)}
                        new.set_keepalive(true,KEEPALIVE.as_secs() as u32);
                        session=new;
                        trace::line(format!("[SSH] tunnel restored on 127.0.0.1:{local}"),false);
                        session.channel_direct_tcpip(&host,port,None).map_err(|e|e.to_string())
                    });
                    if let Err(e)=channel.and_then(|c|relay_channel(&session,c,stream,&flag)){
                        trace::line(format!("[SSH] tunnel: {e}"), true);
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    if pinged.elapsed() > KEEPALIVE {
                        pinged = std::time::Instant::now();
                        let _ = session.keepalive_send();
                    }
                    std::thread::sleep(Duration::from_millis(30));
                }
                Err(_) => break,
            }
        }
        trace::line(format!("[SSH] tunnel 127.0.0.1:{local} closed"), false);
    });
    Ok(Tunnel { port: local, stop })
}

pub(crate) fn ssh_probe(profile: &Profile, known: Option<&str>) -> Result<(ssh2::Session, String), String> {
    let changed_key = std::cell::Cell::new(false);
    let confirm = |_: &str, changed: bool| {
        changed_key.set(changed);
        !changed
    };
    match open_session(profile, known, &confirm) {
        Ok((session, new_key)) => {
            let note = match new_key {
                Some(print) => tf!("; ключ сервера новый (SHA-256 {}…) — при подключении его попросят подтвердить", "; the server key is new (SHA-256 {}…) — you will be asked to confirm it when connecting",
                    &print[..16.min(print.len())]
                ),
                None => String::new(),
            };
            Ok((session, note))
        }
        Err(_) if changed_key.get() => Err(
            tr!("ключ сервера изменился — подключитесь и сверьте отпечаток, пароль не отправлялся").into(),
        ),
        Err(e) => Err(e),
    }
}
