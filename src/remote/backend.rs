use super::*;

pub(super) enum Backend {
    Sftp {
        session: ssh2::Session,
        sftp: ssh2::Sftp,
        socket: Option<TcpStream>,
        chunk: usize,
    },
    Ftp(Box<suppaftp::NativeTlsFtpStream>, FtpPaths),
}

pub(super) fn connect_sftp(
    profile: &Profile,
    known: Option<&str>,
    events: &Sender<Event>,
    cmds: &Receiver<Cmd>,
    wake: &dyn Fn(),
) -> Result<(Backend, String, Option<String>), String> {
    let confirm = |fingerprint: &str, changed: bool| {
        let _ = events.send(Event::HostKey {
            fingerprint: fingerprint.to_owned(),
            changed,
        });
        wake();
        matches!(cmds.recv(), Ok(Cmd::TrustHost(true)))
    };
    listing_for(profile);
    let stream = tcp(profile)?;
    let socket = stream.try_clone().ok();
    let (session, accepted) = handshake(stream, profile, known, &confirm)?;
    let backend = Backend::sftp(session, socket)?;
    let home = match &backend {
        Backend::Sftp { sftp, .. } => sftp
            .realpath(Path::new("."))
            .map(|p| p.to_string_lossy().replace('\\', "/"))
            .unwrap_or_else(|_| "/".into()),
        Backend::Ftp(..) => "/".into(),
    };
    Ok((backend, home, accepted))
}

pub(super) fn tls_connector(profile: &Profile) -> Result<suppaftp::NativeTlsConnector, String> {
    let connector = native_tls::TlsConnector::builder()
        .danger_accept_invalid_certs(profile.insecure_tls)
        .danger_accept_invalid_hostnames(profile.insecure_tls)
        .build()
        .map_err(|e| format!("TLS: {e}"))?;
    Ok(suppaftp::NativeTlsConnector::from(connector))
}

fn hidden(ip: std::net::IpAddr) -> bool {
    match ip {
        std::net::IpAddr::V4(v4) => {
            v4.is_private()
                || v4.is_loopback()
                || v4.is_link_local()
                || v4.is_unspecified()
                || (v4.octets()[0] == 100 && (64..128).contains(&v4.octets()[1]))
        }
        std::net::IpAddr::V6(v6) => v6.is_loopback() || v6.is_unspecified(),
    }
}

pub(super) fn data_address(offered: std::net::SocketAddr, control: std::net::SocketAddr) -> std::net::SocketAddr {
    if offered.ip() != control.ip()
        && (offered.ip().is_unspecified() || (hidden(offered.ip()) && !hidden(control.ip())))
    {
        std::net::SocketAddr::new(control.ip(), offered.port())
    } else {
        offered
    }
}

#[derive(Debug)]
struct Charset(&'static encoding_rs::Encoding);

impl suppaftp::Encoding for Charset {
    fn decode(&self, bytes: &[u8]) -> String {
        self.0.decode_without_bom_handling(bytes).0.into_owned()
    }

    fn encode(&self, text: &str) -> std::io::Result<Vec<u8>> {
        let (bytes, _, failed) = self.0.encode(text);
        if failed {
            Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, tf!("имя «{text}» не записать в кодировке {}", "\"{text}\" cannot be written in {}", self.0.name())))
        } else {
            Ok(bytes.into_owned())
        }
    }
}

#[derive(Clone, Copy, Default)]
pub(super) struct Listing {
    hide_dotfiles: bool,
    shift: i64,
    list_all: bool,
    mlsd: Option<bool>,
}

thread_local! {
    static LISTING: std::cell::Cell<Listing> = const { std::cell::Cell::new(Listing { hide_dotfiles: false, shift: 0, list_all: false, mlsd: None }) };
}

fn mlsd_entry(line: &str) -> Result<suppaftp::list::File, suppaftp::list::ParseError> {
    let facts = line.find("; ").map_or(line, |end| &line[..end]);
    let lower = facts.to_ascii_lowercase();
    let Some(start) = lower.find("type=os.unix=") else {
        return mlsd_parse(line);
    };
    let kind = &lower[start + "type=os.unix=".len()..];
    if !(kind.starts_with("symlink") || kind.starts_with("slink")) {
        return Err(suppaftp::list::ParseError::SyntaxError);
    }
    let end = line[start..].find(';').map_or(facts.len(), |i| start + i);
    mlsd_parse(&format!("{}type=link{}", &line[..start], &line[end..]))
}

fn mlsd_parse(line: &str) -> Result<suppaftp::list::File, suppaftp::list::ParseError> {
    let facts = line.find("; ").map_or(line, |end| &line[..end]);
    let Some(start) = facts.to_ascii_lowercase().find("unix.mode=") else {
        return suppaftp::list::ListParser::parse_mlsd(line);
    };
    let value_at = start + "unix.mode=".len();
    let value_end = facts[value_at..].find(';').map_or(facts.len(), |i| value_at + i);
    let value = &facts[value_at..value_end];
    if value.len() <= 4 || !value.bytes().all(|b| (b'0'..=b'7').contains(&b)) {
        return suppaftp::list::ListParser::parse_mlsd(line);
    }
    suppaftp::list::ListParser::parse_mlsd(&format!("{}{}{}", &line[..value_at], &value[value.len() - 4..], &line[value_end..]))
}

fn list_file(line: &str) -> Option<suppaftp::list::File> {
    let parsed = line.parse::<suppaftp::list::File>().ok();
    if !line.starts_with('l') || parsed.as_ref().is_some_and(|f| f.is_symlink() && !f.name().contains(" -> ")) {
        return parsed;
    }
    let (mut prefix, _) = line.split_once(" -> ")?;
    for _ in 0..8 {
        prefix = prefix.split_once(char::is_whitespace)?.1.trim_start();
    }
    if prefix.is_empty() || prefix.contains(['/', '\r', '\n']) {
        return None;
    }
    mlsd_entry(&format!("type=link; {prefix}")).ok()
}

fn ftp_target(dir: &str, name: &str, target: &str) -> Option<String> {
    if target.is_empty() || target.chars().any(char::is_control) || target.contains(" -> ") {
        return None;
    }
    let path = if target.starts_with('/') { target.to_owned() } else { join(dir, target) };
    let mut parts = Vec::new();
    for part in path.split('/') {
        match part {
            "" | "." => (),
            ".." => { parts.pop()?; }
            _ => parts.push(part),
        }
    }
    let path = format!("/{}", parts.join("/"));
    (path != join(dir, name)).then_some(path)
}

#[derive(Clone, Default)]
pub(super) struct FtpPaths(Arc<std::sync::Mutex<BTreeMap<String, Link>>>);

struct Link {
    reported: Option<String>,
    directory: String,
}

impl FtpPaths {
    fn resolve<'a>(&self, path: &'a str, directory: bool) -> std::borrow::Cow<'a, str> {
        let links = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if links.is_empty() || path.split('/').any(|p| matches!(p, "." | "..")) {
            return path.into();
        }
        let mut prefix = path;
        loop {
            if (directory || prefix != path) && let Some(link) = links.get(prefix) {
                let suffix = &path[prefix.len()..];
                if suffix.is_empty() {
                    return link.directory.clone().into();
                }
                return format!("{}{}", link.directory.trim_end_matches('/'), suffix).into();
            }
            let Some((dir, _)) = prefix.rsplit_once('/') else { break };
            prefix = dir;
        }
        path.into()
    }

    fn remember(&self, alias: &str, reported: Option<&str>, directory: &str) {
        let mut links = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if links.get(alias).is_some_and(|link| link.directory != directory) {
            let prefix = format!("{alias}/");
            links.retain(|p, _| !p.starts_with(&prefix));
        }
        if directory == alias {
            links.remove(alias);
        } else {
            links.insert(alias.to_owned(), Link {
                reported: reported.map(str::to_owned),
                directory: directory.to_owned(),
            });
        }
    }

    fn reconcile(&self, dir: &str, entries: &[Entry]) {
        let mut links = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if links.is_empty() { return; }
        let mut removed = Vec::new();
        links.retain(|path, link| {
            let keep = parent(path) != dir || entries.iter().any(|e| {
                e.link && e.is_dir && e.name == file_name(path) && e.link_target == link.reported
            });
            if !keep { removed.push(format!("{path}/")); }
            keep
        });
        if !removed.is_empty() {
            links.retain(|path, _| !removed.iter().any(|prefix| path.starts_with(prefix)));
        }
    }
}

fn link_paths(alias: &str, target: &str) -> Vec<String> {
    let Some(path) = ftp_target(&parent(alias), file_name(alias), target) else {
        return Vec::new();
    };
    let mut paths = vec![path.clone()];
    let Some((_, rest)) = path.strip_prefix("/var/www/").and_then(|p| p.split_once('/')) else {
        return paths;
    };
    let Some(site) = rest.strip_prefix("data/www/") else { return paths };
    let host = site.split('/').next().unwrap_or_default();
    if !host.contains('.') {
        return paths;
    }
    let Ok(ascii) = idna::domain_to_ascii_strict(host) else { return paths };
    let (unicode, valid) = idna::domain_to_unicode(&ascii);
    if valid.is_err() || !(host.eq_ignore_ascii_case(&ascii) || host == unicode) {
        return paths;
    }
    for domain in [host, &unicode, &ascii] {
        let candidate = format!("/{domain}{}", &site[host.len()..]);
        if candidate != alias && !paths.contains(&candidate) {
            paths.push(candidate);
        }
    }
    paths.rotate_left(1);
    paths
}

fn mlsd_target(line: &str) -> Option<&str> {
    let (facts, _) = line.split_once("; ")?;
    facts.split(';').find_map(|fact| {
        let (kind, path) = fact.split_once(':')?;
        (kind.eq_ignore_ascii_case("type=os.unix=slink") || kind.eq_ignore_ascii_case("type=os.unix=symlink"))
            .then_some(path)
    })
}

pub(super) fn link_denied(error: &str) -> bool {
    error.starts_with("Invalid response: [450]") || error.starts_with("Invalid response: [550]")
}

fn list_target(line: &str) -> Option<&str> {
    line.starts_with('l').then(|| line.split_once(" -> "))?.map(|(_, path)| path)
}

fn merge_links(files: &mut Vec<suppaftp::list::File>, lines: &[String], targets: &mut BTreeMap<String, String>) -> std::collections::HashSet<String> {
    let mut names: std::collections::HashSet<_> = files.iter().map(|f| f.name().to_owned()).collect();
    let mut links = std::collections::HashSet::new();
    for line in lines.iter().filter(|l| l.starts_with('l')) {
        if let Some(link) = list_file(line).filter(|f| f.is_symlink()) {
            links.insert(link.name().to_owned());
            if let Some(target) = list_target(line) {
                targets.insert(link.name().to_owned(), target.to_owned());
            }
            if names.insert(link.name().to_owned()) {
                files.push(link);
            }
        }
    }
    links
}

fn listing_for(profile: &Profile) {
    let ftp = profile.protocol != Protocol::Sftp;
    LISTING.set(Listing {
        hide_dotfiles: profile.tune.hide_dotfiles,
        shift: profile.tune.time_shift as i64 * 3600,
        list_all: ftp && profile.tune.list_all,
        mlsd: (!ftp || profile.tune.no_mlsd).then_some(false),
    });
}

pub(super) fn connect_ftp(profile: &Profile) -> Result<(Backend, String), String> {
    let profile = &*crate::remote::ssh::with_password(profile)?;
    listing_for(profile);
    let control;
    let mut local = None;
    let ftp = if profile.protocol == Protocol::FtpsImplicit {
        let address = profile
            .address()
            .to_socket_addrs()
            .map_err(|e| tf!("не удалось найти хост: {e}", "could not resolve the host: {e}"))?
            .next()
            .ok_or(tr!("не удалось найти хост"))?;
        control = address;
        trace::line(
            format!(
                "[FTPS] implicit TLS on {address}, certificate check {}",
                if profile.insecure_tls { "OFF" } else { "on" }
            ),
            profile.insecure_tls,
        );
        let ftp = suppaftp::NativeTlsFtpStream::connect_secure_implicit(
            address,
            tls_connector(profile)?,
            profile.host.trim(),
        )
        .map_err(|e| tf!("защищённое соединение не установлено: {e}", "secure connection not established: {e}"))?;
        trace::server("[FTPS] TLS session established");
        ftp
    } else {
        let stream = tcp(profile)?;
        control = stream.peer_addr().map_err(|e| e.to_string())?;
        local = stream.local_addr().ok();
        stream
            .set_read_timeout(Some(Duration::from_millis(crate::remote::ssh::io_timeout(profile) as u64)))
            .ok();
        let mut ftp = suppaftp::NativeTlsFtpStream::connect_with_stream(stream)
            .map_err(|e| tf!("ошибка FTP: {e}", "FTP error: {e}"))?;
        if profile.protocol == Protocol::Ftps {
            trace::line(
                format!(
                    "[FTPS] AUTH TLS, certificate check {}",
                    if profile.insecure_tls { "OFF" } else { "on" }
                ),
                profile.insecure_tls,
            );
            ftp = ftp
                .into_secure(tls_connector(profile)?, profile.host.trim())
                .map_err(|e| tf!("защищённое соединение не установлено: {e}", "secure connection not established: {e}"))?;
            trace::server("[FTPS] TLS session established");
        }
        ftp
    };

    let mut ftp = ftp.passive_stream_builder(move |offered| {
        let address = data_address(offered, control);
        if address != offered {
            trace::line(
                tf!(
                    "[FTP] сервер назвал для данных внутренний адрес {offered}, подключаюсь к {address}",
                    "[FTP] the server gave an internal data address {offered}, connecting to {address}"
                ),
                false,
            );
        }
        TcpStream::connect_timeout(&address, crate::remote::connect_timeout()).map_err(suppaftp::FtpError::ConnectionError)
    });
    let user = if profile.user.trim().is_empty() {
        "anonymous"
    } else {
        profile.user.trim()
    };
    if profile.tune.active_ftp {
        match local.filter(|own| hidden(own.ip()) && !hidden(control.ip())) {
            Some(own) => trace::line(
                tf!(
                    "[FTP] активный режим не сработает: ваш адрес {} — внутренний, сервер не сможет к нему подключиться. Использую пассивный",
                    "[FTP] active mode cannot work: your address {} is internal and the server cannot connect to it. Using passive mode",
                    own.ip()
                ),
                true,
            ),
            None => {
                ftp = ftp.active_mode(crate::remote::connect_timeout());
                trace::client("[FTP] active mode");
            }
        }
    }
    let charset = profile.tune.encoding.trim();
    if !charset.is_empty() && !charset.eq_ignore_ascii_case("utf-8") {
        let encoding = encoding_rs::Encoding::for_label(charset.as_bytes())
            .ok_or_else(|| tf!("неизвестная кодировка {charset}", "unknown encoding {charset}"))?;
        ftp.set_encoding(Charset(encoding));
        trace::client(format!("[FTP] file names in {}", encoding.name()));
    }
    if let Err(e) = ftp.login(user, profile.password.as_str()) {
        forget_password(&profile.user, &profile.host, profile.port);
        return Err(tf!("вход не выполнен: {e}", "login failed: {e}"));
    }
    ftp.transfer_type(suppaftp::types::FileType::Binary)
        .map_err(|e| e.to_string())?;
    let home = ftp.pwd().unwrap_or_else(|_| "/".into());
    Ok((Backend::Ftp(Box::new(ftp), FtpPaths::default()), home))
}

pub(super) const CHUNK: usize = 64 * 1024;

pub(super) struct Counting<'a> {
    data: &'a [u8],
    done: usize,
    progress: &'a dyn Fn(u64, u64),
}

impl Read for Counting<'_> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = buf.len().min(self.data.len() - self.done);
        buf[..n].copy_from_slice(&self.data[self.done..self.done + n]);
        self.done += n;
        (self.progress)(self.done as u64, self.data.len() as u64);
        Ok(n)
    }
}

impl Backend {
    pub(super) fn sftp(session: ssh2::Session, socket: Option<TcpStream>) -> Result<Backend, String> {
        let window = session
            .channel_session()
            .ok()
            .map(|mut channel| {
                let window = channel.write_window().remaining as usize;
                let _ = channel.close();
                window
            });
        let chunk = match window {
            Some(window) if window / 3 > CHUNK + 512 => CHUNK,
            Some(window) => (window / 3).saturating_sub(512).max(1024),
            None => 16 * 1024,
        };
        trace::client(format!("[SFTP] write window {}, chunk {chunk} bytes", window.map_or("?".into(), |w| w.to_string())));
        let sftp = session
            .sftp()
            .map_err(|e| tf!("SFTP недоступен: {e}", "SFTP is not available: {e}"))?;
        Ok(Backend::Sftp {
            session,
            sftp,
            socket,
            chunk,
        })
    }

    pub(super) fn list_link(
        &mut self,
        alias: &str,
        target: Option<&str>,
        direct: bool,
        expand: bool,
        alive: &dyn Fn(),
    ) -> Result<(String, Vec<Entry>), String> {
        let Backend::Ftp(ftp, paths) = self else {
            return Ok((alias.to_owned(), self.list_entries(alias, false, alive)?));
        };
        let paths = paths.clone();
        let physical = paths.resolve(alias, false);
        let details = if target.is_none() && LISTING.get().mlsd != Some(false) {
            ftp.mlst(Some(physical.as_ref())).ok()
        } else {
            None
        };
        let raw = target.or_else(|| details.as_deref().and_then(mlsd_target));
        let mut candidates = raw.map(|s| link_paths(&physical, s)).unwrap_or_default();
        if !direct {
            let at = if candidates.len() > 1 { candidates.len() - 1 } else { 0 };
            candidates.insert(at, physical.to_string());
        }
        let mut last = String::new();
        for dir in candidates {
            alive();
            if dir != alias {
                trace::client(format!("[FTP] following directory link {alias} -> {dir}"));
            }
            match self.read_entries(&dir, false, true, alive) {
                Ok(entries) if expand => {
                    paths.remember(alias, target, &dir);
                    paths.reconcile(alias, &entries);
                    return Ok((alias.to_owned(), entries));
                }
                Ok(entries) => return Ok((dir, entries)),
                Err(error) if link_denied(&error) => last = error,
                Err(error) => return Err(format!("{alias} -> {dir}: {error}")),
            }
        }
        Err(last)
    }

    pub(super) fn browse(&mut self, path: &str, alive: &dyn Fn()) -> Result<Vec<Entry>, String> {
        let Backend::Ftp(_, paths) = self else { return self.list_entries(path, false, alive) };
        let paths = paths.clone();
        let entries = self.read_entries(&paths.resolve(path, true), false, true, alive)?;
        paths.reconcile(path, &entries);
        Ok(entries)
    }

    pub(super) fn list(&mut self, path: &str) -> Result<Vec<Entry>, String> {
        self.list_entries(path, false, &|| {})
    }

    pub(super) fn list_entries(&mut self, path: &str, strict: bool, alive: &dyn Fn()) -> Result<Vec<Entry>, String> {
        if let Backend::Ftp(_, paths) = self {
            let dir = paths.resolve(path, true);
            return self.read_entries(&dir, strict, false, alive);
        }
        self.read_entries(path, strict, false, alive)
    }

    fn read_entries(&mut self, path: &str, strict: bool, browse: bool, alive: &dyn Fn()) -> Result<Vec<Entry>, String> {
        let mut incomplete = false;
        let mut entries = match self {
            Backend::Sftp { sftp, .. } => sftp
                .readdir(Path::new(path))
                .map_err(|e| e.to_string())?
                .into_iter()
                .filter_map(|(p, stat)| {
                    let Some(name) = p.file_name() else {
                        incomplete = true;
                        return None;
                    };
                    let name = name.to_string_lossy().into_owned();
                    let stat = if stat.perm.unwrap_or_default() & 0o170000 == 0 {
                        sftp.lstat(&p).unwrap_or(stat)
                    } else {
                        stat
                    };
                    let link = stat.file_type().is_symlink();
                    let is_dir = stat.is_dir() || (link && match sftp.stat(&p) {
                        Ok(target) if target.perm.unwrap_or_default() & 0o170000 != 0 => target.is_dir(),
                        _ => sftp.opendir(&p).is_ok(),
                    });
                    Some(Entry {
                        name,
                        is_dir,
                        link,
                        unresolved: false,
                        link_target: None,
                        size: stat.size.unwrap_or(0),
                        mtime: stat.mtime,
                        perm: stat.perm.map(|p| p & 0o7777),
                        owner: match (stat.uid, stat.gid) {
                            (Some(u), Some(g)) => format!("{u}:{g}"),
                            _ => String::new(),
                        },
                    })
                })
                .collect::<Vec<_>>(),
            Backend::Ftp(ftp, _) => {
                let mut opts = LISTING.get();
                let mut files = None;
                let mut targets = BTreeMap::new();
                if opts.mlsd != Some(false) {
                    match ftp.mlsd(Some(path)) {
                        Ok(lines) => {
                            if opts.mlsd.is_none() {
                                trace::client("[FTP] MLSD");
                            }
                            opts.mlsd = Some(true);
                            let parsed: Result<Vec<_>, &String> =
                                lines.iter().map(|l| mlsd_entry(l).map_err(|_| l)).collect();
                            match parsed {
                                Ok(parsed) => {
                                    for (f, line) in parsed.iter().zip(&lines) {
                                        if f.is_symlink() && let Some(target) = mlsd_target(line) {
                                            targets.insert(f.name().to_owned(), target.to_owned());
                                        }
                                    }
                                    files = Some(parsed);
                                }
                                Err(line) => trace::line(format!("[FTP] MLSD line not understood, using LIST: {line}"), false),
                            }
                        }
                        Err(suppaftp::FtpError::UnexpectedResponse(r)) if opts.mlsd.is_none() && matches!(r.status.code(), 500..=504) => {
                            trace::client("[FTP] MLSD not supported, using LIST");
                            opts.mlsd = Some(false);
                        }
                        Err(suppaftp::FtpError::UnexpectedResponse(r)) if matches!(r.status.code(), 450 | 500..=504 | 550) => {
                            trace::client("[FTP] MLSD unavailable here, using LIST");
                        }
                        Err(e) => return Err(e.to_string()),
                    }
                    alive();
                    LISTING.set(opts);
                }
                let shift = if files.is_some() { 0 } else { opts.shift };
                let mut links = std::collections::HashSet::new();
                let files = match files {
                    Some(mut files) => {
                        if let Ok(lines) = ftp.list(Some(path)) {
                            links = merge_links(&mut files, &lines, &mut targets);
                        }
                        files
                    }
                    None => {
                        let all = if opts.list_all { ftp.cwd(path).and_then(|_| ftp.list(Some("-a"))).ok() } else { None };
                        match all {
                            Some(lines) => lines,
                            None if strict && opts.list_all => return Err(tf!(
                                "Не удалось получить полный список файлов: {path}",
                                "Could not list all files: {path}"
                            )),
                            None => ftp.list(Some(path)).map_err(|e| e.to_string())?,
                        }
                            .iter()
                            .filter_map(|line| {
                                let file = list_file(line);
                                if let Some(f) = &file && f.is_symlink() && let Some(target) = list_target(line) {
                                    targets.insert(f.name().to_owned(), target.to_owned());
                                }
                                if file.is_none() && !line.starts_with("total ") {
                                    incomplete = true;
                                    trace::line(format!("[FTP] LIST line not understood: {line}"), false);
                                }
                                file
                            })
                            .collect()
                    }
                };
                let known: BTreeMap<_, _> = if browse && !targets.is_empty() {
                    files.iter()
                        .filter(|f| !f.is_symlink() && !links.contains(f.name()))
                        .map(|f| (join(path, f.name()), (f.is_directory(), f.size() as u64)))
                        .collect()
                } else {
                    BTreeMap::new()
                };
                let mut moved = false;
                let mut entries = Vec::with_capacity(files.len());
                for f in files {
                    let link = f.is_symlink() || links.contains(f.name());
                    let mut is_dir = f.is_directory();
                    let mut size = f.size() as u64;
                    let mut unresolved = false;
                    let link_target = targets.get(f.name()).and_then(|target| ftp_target(path, f.name(), target));
                    if link && browse {
                        if let Some(&(dir, bytes)) = link_target.as_ref().and_then(|t| known.get(t)) {
                            is_dir = dir;
                            size = bytes;
                        } else {
                            unresolved = !is_dir && (f.is_symlink() || link_target.as_ref()
                                .is_some_and(|target| link_paths(&join(path, f.name()), target).len() > 1));
                            is_dir |= unresolved;
                        }
                    } else if link && !is_dir {
                        let alias = join(path, f.name());
                        match ftp.cwd(&alias) {
                            Ok(_) => {
                                is_dir = true;
                                moved = true;
                            }
                            Err(suppaftp::FtpError::UnexpectedResponse(r)) if r.status.code() >= 500 => {
                                alive();
                                match ftp.size(&alias) {
                                    Ok(bytes) => size = bytes as u64,
                                    Err(suppaftp::FtpError::UnexpectedResponse(r)) if r.status.code() >= 500 => {
                                        is_dir = true;
                                        unresolved = true;
                                    }
                                    Err(e) => return Err(e.to_string()),
                                }
                            }
                            Err(e) => return Err(e.to_string()),
                        }
                        alive();
                    }
                    entries.push(Entry {
                        name: f.name().to_owned(),
                        is_dir,
                        link,
                        unresolved,
                        link_target,
                        size,
                        mtime: f
                            .modified()
                            .duration_since(std::time::UNIX_EPOCH)
                            .ok()
                            .map(|d| d.as_secs())
                            .filter(|secs| *secs > 0)
                            .map(|secs| secs.saturating_add_signed(-shift)),
                        perm: ftp_mode(&f),
                        owner: match (f.uid(), f.gid()) {
                            (Some(u), Some(g)) => format!("{u}:{g}"),
                            _ => String::new(),
                        },
                    });
                }
                if moved {
                    let _ = ftp.cwd(path);
                }
                entries
            }
        };
        alive();
        let opts = LISTING.get();
        if strict && incomplete {
            return Err(tf!("Неполный список файлов: {path}", "Incomplete directory listing: {path}"));
        }
        entries.retain(|e| e.name != "." && e.name != ".." && !(opts.hide_dotfiles && e.name.starts_with('.')));
        sort(&mut entries);
        Ok(entries)
    }

    pub(super) fn download(&mut self, path: &str, progress: &dyn Fn(u64, u64)) -> Result<Vec<u8>, String> {
        self.download_limited(path,progress,usize::MAX)
    }

    pub(super) fn download_limited(&mut self,path:&str,progress:&dyn Fn(u64,u64),limit:usize)->Result<Vec<u8>,String>{
        self.read_editor(path, progress, limit, &AtomicBool::new(false))
    }

    pub(super) fn read_editor(&mut self, path: &str, progress: &dyn Fn(u64, u64), limit: usize, cancel: &AtomicBool) -> Result<Vec<u8>, String> {
        if cancel.load(Ordering::Relaxed) {
            return Ok(Vec::new());
        }
        let mut data = Vec::new();
        let mut buf = vec![0u8; CHUNK];
        match self {
            Backend::Sftp { sftp, .. } => {
                let mut file = sftp.open(Path::new(path)).map_err(|e| e.to_string())?;
                let total = file.stat().ok().and_then(|s| s.size).unwrap_or(0);
                while !cancel.load(Ordering::Relaxed) {
                    let n = file.read(&mut buf).map_err(|e| e.to_string())?;
                    if n == 0 {
                        break;
                    }
                    if data.len().saturating_add(n)>limit { return Err(tr!("Файл слишком большой").into()); }
                    data.extend_from_slice(&buf[..n]);
                    progress(data.len() as u64, total);
                }
            }
            Backend::Ftp(ftp, paths) => {
                let path = paths.resolve(path, false);
                let path = path.as_ref();
                let total = ftp.size(path).unwrap_or(0) as u64;
                ftp.retr(path, |reader| {
                    while !cancel.load(Ordering::Relaxed) {
                        let n = reader
                            .read(&mut buf)
                            .map_err(suppaftp::FtpError::ConnectionError)?;
                        if n == 0 {
                            break;
                        }
                        if data.len().saturating_add(n)>limit { return Err(suppaftp::FtpError::ConnectionError(std::io::Error::other(tr!("Файл слишком большой")))); }
                        data.extend_from_slice(&buf[..n]);
                        progress(data.len() as u64, total);
                    }
                    Ok(())
                })
                .or_else(|e| if cancel.load(Ordering::Relaxed) { Ok(()) } else { Err(e.to_string()) })?;
            }
        }
        Ok(data)
    }

    pub(super) fn write(
        &mut self,
        path: &str,
        data: &[u8],
        progress: &dyn Fn(u64, u64),
    ) -> Result<(), String> {
        let total = data.len() as u64;
        match self {
            Backend::Sftp { sftp, chunk, .. } => {
                let mut file = sftp.create(Path::new(path)).map_err(|e| e.to_string())?;
                let mut done = 0;
                for chunk in data.chunks(*chunk) {
                    file.write_all(chunk).map_err(|e| e.to_string())?;
                    done += chunk.len() as u64;
                    progress(done, total);
                }
                file.close().map_err(|e| e.to_string())
            }
            Backend::Ftp(ftp, paths) => {
                let path = paths.resolve(path, false);
                let mut reader = Counting {
                    data,
                    done: 0,
                    progress,
                };
                ftp.put_file(path.as_ref(), &mut reader)
                    .map(|_| ())
                    .map_err(|e| e.to_string())
            }
        }
    }

    pub(super) fn upload(
        &mut self,
        path: &str,
        data: &[u8],
        progress: &dyn Fn(u64, u64),
    ) -> Result<(), String> {
        let first = match self.write(path, data, progress) {
            Ok(()) => return Ok(()),
            Err(e) => e,
        };
        let dir = parent(path);
        if dir == "/" || self.list(&dir).is_ok() {
            return Err(first);
        }
        let mut current = String::new();
        let mut created = false;
        for part in dir.split('/').filter(|p| !p.is_empty()) {
            current = format!("{current}/{part}");
            created = self.mkdir(&current).is_ok();
        }
        if !created {
            return Err(first);
        }
        self.write(path, data, progress)
    }

    pub(super) fn walk(
        &mut self,
        root: &str,
        files: &mut Vec<(String, u64)>,
        alive: &dyn Fn(),
    ) -> Result<(), String> {
        for entry in self.list_entries(root, false, alive)? {
            let path = join(root, &entry.name);
            if entry.is_dir && entry.link {
                continue;
            }
            if entry.is_dir {
                self.walk(&path, files, alive)?;
            } else {
                files.push((path, entry.size));
            }
        }
        Ok(())
    }

    pub(super) fn mkdir(&mut self, path: &str) -> Result<(), String> {
        match self {
            Backend::Sftp { sftp, .. } => sftp
                .mkdir(Path::new(path), 0o755)
                .map_err(|e| e.to_string()),
            Backend::Ftp(ftp, paths) => ftp.mkdir(paths.resolve(path, false).as_ref()).map_err(|e| e.to_string()),
        }
    }

    pub(super) fn rename(&mut self, from: &str, to: &str) -> Result<(), String> {
        match self {
            Backend::Sftp { sftp, .. } => sftp
                .rename(Path::new(from), Path::new(to), None)
                .map_err(|e| e.to_string()),
            Backend::Ftp(ftp, paths) => ftp.rename(paths.resolve(from, false).as_ref(), paths.resolve(to, false).as_ref()).map_err(|e| e.to_string()),
        }
    }

    pub(super) fn delete(&mut self, path: &str, dir: bool) -> Result<(), String> {
        match (self, dir) {
            (Backend::Sftp { sftp, .. }, true) => {
                sftp.rmdir(Path::new(path)).map_err(|e| e.to_string())
            }
            (Backend::Sftp { sftp, .. }, false) => {
                sftp.unlink(Path::new(path)).map_err(|e| e.to_string())
            }
            (Backend::Ftp(ftp, paths), true) => ftp.rmdir(paths.resolve(path, false).as_ref()).map_err(|e| e.to_string()),
            (Backend::Ftp(ftp, paths), false) => ftp.rm(paths.resolve(path, false).as_ref()).map_err(|e| e.to_string()),
        }
    }

    pub(super) fn is_link(&mut self, path: &str) -> bool {
        match self {
            Backend::Sftp { sftp, .. } => sftp
                .lstat(Path::new(path))
                .ok().is_none_or(|s| s.file_type().is_symlink()),
            Backend::Ftp(..) => self.list(&parent(path))
                .ok()
                .and_then(|entries| entries.into_iter().find(|e| e.name == file_name(path)))
                .is_none_or(|entry| entry.link),
        }
    }

    pub(super) fn delete_tree(&mut self, path: &str, dir: bool, removed: &mut usize) -> Result<(), String> {
        let dir = dir && !self.is_link(path);
        if dir {
            for entry in self.list(path)? {
                self.delete_tree(&join(path, &entry.name), entry.is_dir && !entry.link, removed)?;
            }
        }
        self.delete(path, dir)?;
        *removed += 1;
        Ok(())
    }

    pub(super) fn stat(&mut self, path: &str) -> Result<Attrs, String> {
        match self {
            Backend::Sftp { sftp, .. } => {
                let stat = sftp.stat(Path::new(path)).map_err(|e| e.to_string())?;
                Ok(Attrs {
                    perm: stat.perm.map(|p| p & 0o7777),
                    uid: stat.uid,
                    gid: stat.gid,
                    size: stat.size,
                    mtime: stat.mtime,
                    atime: stat.atime,
                    is_dir: stat.is_dir(),
                })
            }
            Backend::Ftp(..) => {
                let dir = parent(path);
                let name = file_name(path).to_owned();
                let entry = self
                    .list(&dir)?
                    .into_iter()
                    .find(|e| e.name == name)
                    .ok_or(tr!("объект не найден"))?;
                let mut ids = entry.owner.split(':').map(|v| v.parse().ok());
                Ok(Attrs {
                    perm: entry.perm,
                    uid: ids.next().flatten(),
                    gid: ids.next().flatten(),
                    size: Some(entry.size),
                    mtime: entry.mtime,
                    atime: None,
                    is_dir: entry.is_dir,
                })
            }
        }
    }

    pub(super) fn chmod_one(&mut self, path: &str, mode: u32) -> Result<(), String> {
        match self {
            Backend::Sftp { sftp, .. } => sftp
                .setstat(
                    Path::new(path),
                    ssh2::FileStat {
                        size: None,
                        uid: None,
                        gid: None,
                        perm: Some(mode & 0o7777),
                        atime: None,
                        mtime: None,
                    },
                )
                .map_err(|e| e.to_string()),
            Backend::Ftp(ftp, paths) => ftp
                .site(format!("CHMOD {:o} {}", mode & 0o7777, paths.resolve(path, false)))
                .map(|_| ())
                .map_err(|e| e.to_string()),
        }
    }

    pub(super) fn chmod(
        &mut self,
        path: &str,
        mode: u32,
        recursive: bool,
        dirs: bool,
        files: bool,
        changed: &mut usize,
    ) -> Result<(), String> {
        let is_dir = self.stat(path).map(|a| a.is_dir).unwrap_or(false);
        if recursive && self.is_link(path) {
            return Ok(());
        }
        if !recursive || (is_dir && dirs) || (!is_dir && files) {
            self.chmod_one(path, mode)?;
            *changed += 1;
        }
        if recursive && is_dir {
            for entry in self.list(path)? {
                if entry.link {
                    continue;
                }
                let child = join(path, &entry.name);
                if entry.is_dir {
                    self.chmod(&child, mode, true, dirs, files, changed)?;
                } else if files {
                    self.chmod_one(&child, mode)?;
                    *changed += 1;
                }
            }
        }
        Ok(())
    }

    pub(super) fn extract(&mut self, path: &str, dest: Option<&str>) -> Result<(), String> {
        let command = extract_command(path, dest).ok_or(tr!("неизвестный формат архива"))?;
        self.exec(&command, tr!("распаковка"))
    }

    pub(super) fn exec(&mut self, command: &str, what: &str) -> Result<(), String> {
        let (code, _, err) = self.run(command, what)?;
        match code {
            0 => Ok(()),
            code => {
                let text = err.trim();
                Err(if text.is_empty() {
                    tf!("код завершения {code}", "exit code {code}")
                } else {
                    text.to_owned()
                })
            }
        }
    }

    pub(super) fn run(&mut self, command: &str, what: &str) -> Result<(i32, String, String), String> {
        let Backend::Sftp { session, .. } = self else {
            return Err(tf!("{what}: доступно только по SFTP", "{what}: available over SFTP only"));
        };
        let mut channel = session.channel_session().map_err(|e| e.to_string())?;
        channel.exec(command).map_err(|e| e.to_string())?;
        let _ = channel.send_eof();
        let out = drain(&mut channel);
        let err = drain(&mut channel.stderr());
        let _ = channel.wait_close();
        let code = channel.exit_status().map_err(|e| e.to_string())?;
        Ok((
            code,
            String::from_utf8_lossy(&out).into_owned(),
            String::from_utf8_lossy(&err).into_owned(),
        ))
    }

    pub(super) fn touch(&mut self, path: &str, mtime: u64) -> Result<(), String> {
        match self {
            Backend::Sftp { sftp, .. } => {
                let atime = sftp.stat(Path::new(path)).ok().and_then(|s| s.atime);
                sftp.setstat(
                    Path::new(path),
                    ssh2::FileStat {
                        size: None,
                        uid: None,
                        gid: None,
                        perm: None,
                        atime: Some(atime.unwrap_or(mtime)),
                        mtime: Some(mtime),
                    },
                )
                .map_err(|e| e.to_string())
            }
            Backend::Ftp(ftp, paths) => {
                let path = paths.resolve(path, false);
                let stamp = chrono::DateTime::from_timestamp(mtime as i64, 0)
                    .map(|d| d.format("%Y%m%d%H%M%S").to_string())
                    .unwrap_or_default();
                ftp.custom_command(
                    format!("MFMT {stamp} {path}"),
                    &[suppaftp::Status::File],
                )
                .map(|_| ())
                .map_err(|e| e.to_string())
            }
        }
    }

    pub(super) fn socket(&self) -> Option<TcpStream> {
        match self {
            Backend::Sftp { socket, .. } => socket.as_ref().and_then(|s| s.try_clone().ok()),
            Backend::Ftp(ftp, _) => ftp.get_ref().try_clone().ok(),
        }
    }

    pub(super) fn abandon(&self) {
        if let Backend::Sftp { session, .. } = self {
            session.set_timeout(1);
        }
    }

    pub(super) fn close(&mut self) {
        match self {
            Backend::Sftp { session, .. } => {
                session.set_timeout(3000);
                let _ = session.disconnect(None, "bye", None);
            }
            Backend::Ftp(ftp, _) => {
                let _ = ftp.quit();
            }
        }
    }

    pub(super) fn ping(&mut self) -> Result<(), String> {
        match self {
            Backend::Sftp { sftp, .. } => sftp
                .realpath(Path::new("."))
                .map(|_| ())
                .map_err(|e| e.to_string()),
            Backend::Ftp(ftp, _) => trace::ftp_keepalive(|| ftp.noop()),
        }
    }
}

pub(super) fn ftp_mode(file: &suppaftp::list::File) -> Option<u32> {
    use suppaftp::list::PosixPexQuery as Who;
    let bits = |who: Who| {
        (file.can_read(who) as u32) << 2
            | (file.can_write(who) as u32) << 1
            | file.can_execute(who) as u32
    };
    Some(bits(Who::Owner) << 6 | bits(Who::Group) << 3 | bits(Who::Others))
}

fn drain(reader: &mut impl Read) -> Vec<u8> {
    let mut kept = Vec::new();
    let mut buffer = [0u8; 16384];
    while let Ok(read) = reader.read(&mut buffer) {
        if read == 0 {
            break;
        }
        let room = (1usize << 20).saturating_sub(kept.len());
        kept.extend_from_slice(&buffer[..read.min(room)]);
    }
    kept
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ftp(port: u16) -> Profile {
        Profile {
            name: "t".into(),
            protocol: Protocol::Ftp,
            host: "127.0.0.1".into(),
            port,
            user: "jozef".into(),
            password: "secret".into(),
            ..Default::default()
        }
    }

    #[test]
    #[ignore]
    fn live_ftp_keepalive_only_hides_successful_checks() {
        use std::io::{BufRead, BufReader, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            let (mut socket, _) = listener.accept().unwrap();
            socket.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
            let mut reader = BufReader::new(socket.try_clone().unwrap());
            socket.write_all(b"220 Ready\r\n").unwrap();
            for (expected, reply) in [
                ("USER jozef", "230 Logged in"),
                ("TYPE I", "200 Binary"),
                ("PWD", "257 \"/\""),
                ("NOOP", "200 NOOP command successful"),
                ("TYPE I", "200 Binary"),
                ("NOOP", "421 Session expired"),
            ] {
                let mut cmd = String::new();
                reader.read_line(&mut cmd).unwrap();
                assert_eq!(cmd.trim_end(), expected);
                write!(socket, "{reply}\r\n").unwrap();
            }
        });
        trace::install();
        let (mut backend, _) = connect_ftp(&ftp(port)).unwrap();
        trace::take();
        backend.ping().unwrap();
        let success = trace::take();
        if let Backend::Ftp(client, _) = &mut backend {
            client.transfer_type(suppaftp::types::FileType::Binary).unwrap();
        }
        let ordinary = trace::take();
        assert!(backend.ping().is_err());
        let failure = trace::take();
        server.join().unwrap();
        assert!(success.is_empty(), "{success:?}");
        assert_eq!(ordinary.len(), 2);
        assert!(ordinary[0].0.ends_with("-> TYPE I"));
        assert!(ordinary[1].0.ends_with("200 Binary"));
        assert!(failure.iter().any(|(s, kind)| s.contains("421 Session expired") && *kind == trace::Kind::Error));
    }

    fn names(profile: &Profile) -> Vec<String> {
        let (mut backend, home) = connect_ftp(profile).unwrap();
        let mut list: Vec<String> = backend.list(&home).unwrap().into_iter().map(|e| e.name).collect();
        list.sort();
        list
    }

    #[test]
    #[ignore]
    fn live_aliases_on_restricted_ftp() {
        for no_mlsd in [false, true] {
            let mut profile = ftp(2124);
            profile.tune.no_mlsd = no_mlsd;
            let (mut backend, _) = connect_ftp(&profile).unwrap();
            let entries = backend.list("/").unwrap();
            let entry = |name: &str| entries.iter().find(|e| e.name == name).unwrap();
            for name in ["shared", "assets"] {
                let folder = entry(name);
                assert!(folder.link && folder.is_dir && folder.unresolved);
            }
            assert!(entry("file").link && !entry("file").is_dir && !entry("file").unresolved);
            assert!(entry("folder").link && entry("folder").is_dir && !entry("folder").unresolved);
            assert!(backend.list("/shared").unwrap().iter().any(|e| e.name == "index.php"));
            assert!(backend.list("/assets").is_err());
            assert_eq!(backend.download("/file", &|_, _| {}).unwrap(), b"hello");
        }
    }

    #[test]
    #[ignore]
    fn live_ftp_listing_options() {
        let all = names(&ftp(2121));
        assert!(all.contains(&".hidden".to_owned()) && all.contains(&"Привет.txt".to_owned()));
        let mut hidden = ftp(2121);
        hidden.tune.hide_dotfiles = true;
        assert!(!names(&hidden).iter().any(|n| n.starts_with('.')));
        let mut old = ftp(2122);
        old.tune.encoding = "windows-1251".into();
        old.tune.list_all = true;
        assert_eq!(names(&old), all);
        let mut active = ftp(2121);
        active.tune.active_ftp = true;
        active.tune.no_mlsd = true;
        assert_eq!(names(&active), all);
        assert!(!names(&ftp(2122)).contains(&"Привет.txt".to_owned()));
    }

    #[test]
    fn list_recovers_hidden_links_and_keeps_mlsd_directory_metadata() {
        let mut files = vec![mlsd_entry("type=dir; shop").unwrap()];
        let lines = [
            "lrwxrwxrwx 1 root root 8 Dec 01 12:00 shop -> /var/www".to_owned(),
            "lrwxrwxrwx 1 root root 8 Dec 01 12:00 my shop -> /other path".to_owned(),
            "drwxr-xr-x 1 root root 8 Dec 01 12:00 extra".to_owned(),
        ];
        let mut targets = BTreeMap::new();
        let links = merge_links(&mut files, &lines, &mut targets);
        assert_eq!(targets["my shop"], "/other path");
        assert!(links.contains("shop") && links.contains("my shop"));
        assert!(files[0].is_directory());
        assert_eq!(files.len(), 2);
        assert_eq!(files[1].name(), "my shop");
    }

    #[test]
    fn ftp_link_targets_stay_in_the_ftp_root() {
        let target = mlsd_target("type=OS.unix=slink:../общий сайт/bitrix;size=10; bitrix").unwrap();
        assert_eq!(ftp_target("/магазин.рф", "bitrix", target).as_deref(), Some("/общий сайт/bitrix"));
        assert_eq!(ftp_target("/site", "upload", "/data/upload").as_deref(), Some("/data/upload"));
        for invalid in ["../../outside", "./bitrix", "bad\r\nPWD", "", "a -> b"] {
            assert!(ftp_target("/site", "bitrix", invalid).is_none());
        }
        assert!(mlsd_target("type=file; type=OS.unix=slink:/test").is_none());
    }

    #[test]
    fn ftp_link_paths_are_scoped_to_the_session_and_only_redirect_children() {
        let paths = FtpPaths::default();
        let lane = paths.clone();
        let alias = "/магазин.рф/bitrix";
        let target = "/var/www/account/data/www/xn--80aidl4ailj4g.xn--p1ai/bitrix";
        let candidates = link_paths(alias, target);
        assert_eq!(candidates[0], "/xn--80aidl4ailj4g.xn--p1ai/bitrix");
        paths.remember(alias, Some(target), &candidates[0]);
        assert_eq!(paths.resolve(alias, false), alias);
        assert_eq!(lane.resolve(alias, true), candidates[0]);
        let nested = join(alias, "modules");
        paths.remember(&nested, Some("/other"), "/other");
        assert_eq!(lane.resolve(&nested, false), join(&candidates[0], "modules"));
        let file = join(&nested, "main.php");
        assert_eq!(lane.resolve(&file, false), "/other/main.php");
        assert_eq!(FtpPaths::default().resolve(&file, false), file);
        for p in ["/магазин.рф/bitrix2/file", "/магазин.рф/bitrix/../file"] {
            assert_eq!(paths.resolve(p, false), p);
        }
        let mut entry = Entry { name:"bitrix".into(), link:true, is_dir:true, link_target:Some(target.into()), ..Default::default() };
        paths.reconcile("/магазин.рф", std::slice::from_ref(&entry));
        assert_eq!(paths.resolve(&file, false), "/other/main.php");
        entry.link_target = Some("/new".into());
        paths.reconcile("/магазин.рф", &[entry]);
        assert_eq!(lane.resolve(&file, false), file);
        paths.remember(alias, Some("/"), "/");
        assert_eq!(lane.resolve(alias, true), "/");
        assert_eq!(lane.resolve(&file, false), "/modules/main.php");
        paths.reconcile("/магазин.рф", &[]);
        assert_eq!(lane.resolve(&file, false), file);
    }

    #[test]
    fn ftp_link_candidates_keep_the_site_and_the_entire_suffix() {
        let path = "/shop/upload";
        let target = "/var/www/account/data/www/xn--80aswg.xn--p1ai/upload/photo 1";
        assert_eq!(link_paths(path, target), ["/xn--80aswg.xn--p1ai/upload/photo 1", "/сайт.рф/upload/photo 1", target]);
        for literal in ["/var/shared/site.org/upload", "/var/www/u/data/www/local/upload", "/var/www/u/data/www/xn--.org/f"] {
            assert_eq!(link_paths(path, literal), [literal]);
        }
        assert!(link_paths(path, "../shop/upload").is_empty());
        assert!(link_paths(path, "../../outside").is_empty());
        assert!(link_paths(path, "/some/dir\r\nPWD").is_empty());
        assert!(!link_denied("connection error [550]"));
        assert!(!link_denied("Invalid response: [530]"));
    }

    #[test]
    #[ignore]
    fn live_ftp_link_target_after_denied_alias() {
        let port = std::env::var("TROR_TEST_LINK_PORT").unwrap().parse().unwrap();
        for no_mlsd in [false, true] {
            let mut profile = ftp(port);
            profile.tune.no_mlsd = no_mlsd;
            let (mut backend, _) = connect_ftp(&profile).unwrap();
            let entries = backend.list("/магазин.рф").unwrap();
            let alias = entries.iter().find(|e| e.name == "bitrix").unwrap();
            assert!(alias.link && alias.unresolved && alias.is_dir);
            assert!(backend.list("/магазин.рф/bitrix").is_err());
            backend.ping().unwrap();
            let target = alias.link_target.as_deref().unwrap();
            assert_eq!(target, "/общий/bitrix");
            assert!(backend.list(target).unwrap().iter().any(|e| e.name == "index.php"));
        }
    }

    #[test]
    fn mlsd_symlinks_are_kept() {
        let link = mlsd_entry("modify=20261204131003;perm=adfrw;size=16;type=OS.unix=symlink;UNIX.mode=0777; shop").unwrap();
        assert_eq!(link.name(), "shop");
        assert!(link.is_symlink());
        let slink = mlsd_entry("type=OS.unix=slink:/var/www/site;size=10; site; v2").unwrap();
        assert_eq!(slink.name(), "site; v2");
        assert!(slink.is_symlink());
        assert!(mlsd_entry("type=OS.unix=chr-13/29; tty").is_err());
        assert_eq!(mlsd_entry("type=dir;modify=20201019151930; type=OS.unix=x").unwrap().name(), "type=OS.unix=x");
        let setgid = mlsd_entry("modify=20261204135054;perm=flcdmpe;type=dir;unique=801U3F422;UNIX.group=1010;UNIX.groupname=1010;UNIX.mode=02770;UNIX.owner=33;UNIX.ownername=seooptim; mod-tmp").unwrap();
        assert!(setgid.is_directory());
        assert_eq!(setgid.name(), "mod-tmp");
        assert!(mlsd_entry("type=file;UNIX.mode=0644; a").unwrap().is_file());
    }

    #[test]
    #[ignore]
    fn live_restricted_sftp_lists_links_without_target_stat() {
        let session = {
            let mut session = ssh2::Session::new().unwrap();
            session.set_tcp_stream(TcpStream::connect("127.0.0.1:22124").unwrap());
            session.set_timeout(5000);
            session.handshake().unwrap();
            session.userauth_password("sftpu", "pw").unwrap();
            session
        };
        let mut backend = Backend::sftp(session, None).unwrap();
        let entries = backend.list("/ftpsite/www").unwrap();
        assert!(entries.iter().any(|e| e.name == "shop2" && e.link && e.is_dir));
        assert!(entries.iter().any(|e| e.name == "link.php" && e.link && !e.is_dir));
    }

    #[test]
    #[ignore]
    fn live_proftpd_shows_symlinked_folders() {
        let port = std::env::var("TROR_PROFTPD_PORT").ok().and_then(|p| p.parse().ok()).unwrap_or(2123);
        let profile = Profile {
            user: "sftpu".into(),
            password: "pw".into(),
            ..ftp(port)
        };
        let (mut backend, _) = connect_ftp(&profile).unwrap();
        let entries = backend.list("/ftpsite/www").unwrap();
        let shop = entries.iter().find(|e| e.name == "shop2").unwrap();
        assert!(shop.link && shop.is_dir);
        assert!(entries.iter().any(|e| e.name == "test-data" && e.is_dir && !e.link));
        assert!(backend.list("/ftpsite/www/shop2").unwrap().iter().any(|e| e.name == "index.php"));
        let mut old = profile.clone();
        old.tune.no_mlsd = true;
        let (mut backend, _) = connect_ftp(&old).unwrap();
        let entries = backend.list("/ftpsite/www").unwrap();
        assert!(entries.iter().any(|e| e.name == "shop2" && e.is_dir));
        assert!(entries.iter().any(|e| e.name == "link.php" && !e.is_dir));
    }
}
