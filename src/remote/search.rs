use super::*;
pub use symbols::*;

pub struct SearchParams {
    pub root: String,
    pub query: String,
    pub content: bool,
    pub excludes: Vec<String>,
    pub case: bool,
    pub word: bool,
    pub regex: bool,
    pub files_only: bool,
    pub mask: String,
}

pub fn ere_escape(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars() {
        if "\\^$.|?*+()[]{}".contains(c) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

pub enum SearchEvent {
    Hit {
        path: String,
        line: Option<usize>,
        text: String,
    },
    Status(String),
    Done(String),
    Failed(String),
}

pub struct SearchJob {
    pub rx: Receiver<SearchEvent>,
    pub cancel: Arc<AtomicBool>,
}

pub(super) const MAX_HITS: usize = 2000;

pub(super) const MAX_GREP_FILE: u64 = 2 * 1024 * 1024;

pub(super) const BINARY: &[&str] = &[
    "png", "jpg", "jpeg", "gif", "webp", "ico", "bmp", "pdf", "zip", "gz", "tar", "rar", "7z",
    "woff", "woff2", "ttf", "eot", "otf", "mp3", "mp4", "avi", "mov", "exe", "dll", "so", "phar",
    "doc", "docx", "xls", "xlsx",
];

pub fn search_command(params: &SearchParams) -> String {
    let prunes: Vec<String> = params
        .excludes
        .iter()
        .map(|e| e.trim().trim_matches('/'))
        .filter(|e| !e.is_empty())
        .map(|e| {
            if e.contains('/') {
                format!("-path {}", quote(&format!("*/{e}")))
            } else {
                format!("-name {}", quote(e))
            }
        })
        .collect();
    let prune = if prunes.is_empty() {
        String::new()
    } else {
        format!("\\( {} \\) -prune -o ", prunes.join(" -o "))
    };
    let masks: Vec<String> = params.mask.split([',', ';', ' ']).filter(|m| !m.is_empty()).map(|m| {
        let glob = if m.starts_with('.') { format!("*{m}") } else { m.to_owned() };
        format!("-iname {}", quote(&glob))
    }).collect();
    let filter = if masks.is_empty() { String::new() } else {
        format!("-type f \\( {} \\) ", masks.join(" -o "))
    };
    let root = quote(&params.root);
    let check = "command -v find >/dev/null 2>&1 && command -v grep >/dev/null 2>&1 || exit 97; ";
    if params.content {
        let mut flags = String::from("-InH");
        if !params.case {
            flags.push_str(" -i");
        }
        if params.word {
            flags.push_str(" -w");
        }
        flags.push_str(if params.regex { " -E" } else { " -F" });
        format!(
            "{check}find -H {root} {prune}{filter}-type f -size -{}k -print0 2>/dev/null | xargs -0 grep {flags} -e {} -- 2>/dev/null | head -n {MAX_HITS}",
            MAX_GREP_FILE / 1024,
            quote(&params.query)
        )
    } else if params.regex || params.word {
        let mut re = if params.regex {
            params.query.clone()
        } else {
            ere_escape(&params.query)
        };
        if params.word {
            re = format!("(^|[^[:alnum:]_])({re})([^[:alnum:]_]|$)");
        }
        let (name, re) = if params.case {
            ("$NF", re)
        } else {
            ("tolower($NF)", re.to_lowercase())
        };
        format!(
            "{check}find -H {root} {prune}{filter}{}-print 2>/dev/null | RE={} awk -F/ '{name} ~ ENVIRON[\"RE\"]' | head -n {MAX_HITS}",
            if params.files_only { "-type f " } else { "" },
            quote(&re)
        )
    } else {
        let mut glob = String::new();
        for c in params.query.chars() {
            if matches!(c, '*' | '?' | '[' | ']' | '\\') {
                glob.push('\\');
            }
            glob.push(c);
        }
        let test = if params.case { "-name" } else { "-iname" };
        format!(
            "{check}find -H {root} {prune}{filter}{test} {} -print 2>/dev/null | head -n {MAX_HITS}",
            quote(&format!("*{glob}*"))
        )
    }
}

pub fn parse_grep_line(line: &str) -> Option<(String, usize, String)> {
    let mut from = 0;
    while let Some(i) = line[from..].find(':') {
        let colon = from + i;
        let rest = &line[colon + 1..];
        let digits = rest.chars().take_while(char::is_ascii_digit).count();
        if digits > 0 && rest[digits..].starts_with(':') {
            let number = rest[..digits].parse().ok()?;
            return Some((
                line[..colon].to_owned(),
                number,
                rest[digits + 1..].trim().chars().take(200).collect(),
            ));
        }
        from = colon + 1;
    }
    None
}

pub(super) fn excluded(path: &str, name: &str, excludes: &[String]) -> bool {
    excludes.iter().any(|e| {
        let e = e.trim().trim_matches('/');
        !e.is_empty()
            && if e.contains('/') {
                path.ends_with(&format!("/{e}"))
            } else {
                name == e
            }
    })
}

pub(super) fn search_remote_shell(
    session: &ssh2::Session,
    params: &SearchParams,
    cancel: &AtomicBool,
    emit: &dyn Fn(SearchEvent),
) -> Result<Option<usize>, String> {
    let Ok(mut channel) = session.channel_session() else {
        return Ok(None);
    };
    let command = search_command(params);
    trace::client(format!("[SSH] exec: {command}"));
    if channel.exec(&command).is_err() {
        return Ok(None);
    }
    session.set_blocking(false);
    let mut pending: Vec<u8> = Vec::new();
    let mut hits = 0;
    let mut buf = [0u8; 16 * 1024];
    let handle = |line: &str, hits: &mut usize| {
        if line.is_empty() {
            return;
        }
        if params.content {
            if let Some((path, number, text)) = parse_grep_line(line) {
                emit(SearchEvent::Hit {
                    path,
                    line: Some(number),
                    text,
                });
                *hits += 1;
            }
        } else {
            emit(SearchEvent::Hit {
                path: line.to_owned(),
                line: None,
                text: String::new(),
            });
            *hits += 1;
        }
    };
    loop {
        if cancel.load(Ordering::Relaxed) {
            session.set_blocking(true);
            let _ = channel.close();
            return Ok(Some(hits));
        }
        match channel.read(&mut buf) {
            Ok(0) if channel.eof() => break,
            Ok(0) => std::thread::sleep(Duration::from_millis(15)),
            Ok(n) => {
                pending.extend_from_slice(&buf[..n]);
                while let Some(end) = pending.iter().position(|b| *b == b'\n') {
                    let line: Vec<u8> = pending.drain(..=end).collect();
                    handle(String::from_utf8_lossy(&line).trim_end(), &mut hits);
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                if channel.eof() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(15));
            }
            Err(e) => {
                session.set_blocking(true);
                return Err(e.to_string());
            }
        }
    }
    handle(String::from_utf8_lossy(&pending).trim_end(), &mut hits);
    session.set_blocking(true);
    let _ = channel.wait_close();
    let status = channel.exit_status().unwrap_or(0);
    if hits == 0 && status != 0 {
        return Ok(None);
    }
    Ok(Some(hits))
}

pub(super) fn search_walk(
    backend: &mut Backend,
    params: &SearchParams,
    cancel: &AtomicBool,
    emit: &dyn Fn(SearchEvent),
) -> usize {
    let re = match crate::text::search::pattern(&params.query, params.regex, params.case, params.word)
    {
        Ok(re) => re,
        Err(e) => {
            emit(SearchEvent::Status(e));
            return 0;
        }
    };
    let masks: Vec<String> = params.mask.split([',', ';', ' ']).filter(|m| !m.is_empty()).map(str::to_owned).collect();
    let mut stack = vec![params.root.clone()];
    let mut hits = 0;
    let mut dirs = 0;
    while let Some(dir) = stack.pop() {
        if cancel.load(Ordering::Relaxed) || hits >= MAX_HITS {
            break;
        }
        dirs += 1;
        emit(SearchEvent::Status(tf!("просмотрено каталогов: {dirs}", "folders scanned: {dirs}"
        )));
        let Ok(entries) = backend.list(&dir) else {
            continue;
        };
        for entry in entries {
            if cancel.load(Ordering::Relaxed) || hits >= MAX_HITS {
                break;
            }
            let path = join(&dir, &entry.name);
            if excluded(&path, &entry.name, &params.excludes) {
                continue;
            }
            if entry.is_dir && !entry.link {
                stack.push(path.clone());
            }
            if !masks.is_empty() && (entry.is_dir || !super::findfiles::wanted(&entry.name, &masks)) {
                continue;
            }
            if !params.content {
                if re.is_match(&entry.name) && !(params.files_only && entry.is_dir) {
                    emit(SearchEvent::Hit {
                        path,
                        line: None,
                        text: String::new(),
                    });
                    hits += 1;
                }
                continue;
            }
            let ext = entry.name.rsplit('.').next().unwrap_or("").to_lowercase();
            if entry.is_dir || entry.size > MAX_GREP_FILE || BINARY.contains(&ext.as_str()) {
                continue;
            }
            let Ok(data) = backend.download(&path, &|_, _| {}) else {
                continue;
            };
            if data.contains(&0) {
                continue;
            }
            let text = String::from_utf8_lossy(&data);
            for (number, line) in text.lines().enumerate() {
                if re.is_match(line) {
                    emit(SearchEvent::Hit {
                        path: path.clone(),
                        line: Some(number + 1),
                        text: line.trim().chars().take(200).collect(),
                    });
                    hits += 1;
                    if hits >= MAX_HITS {
                        break;
                    }
                }
            }
        }
    }
    hits
}

pub fn search(
    profile: &Profile,
    known: Option<String>,
    params: SearchParams,
    wake: impl Fn() + Send + 'static,
) -> SearchJob {
    let (tx, rx) = channel();
    let cancel = Arc::new(AtomicBool::new(false));
    let flag = cancel.clone();
    let profile = profile.clone();
    std::thread::spawn(move || {
        let emit = |event: SearchEvent| {
            let _ = tx.send(event);
            wake();
        };
        let run = || -> Result<(usize, &'static str), String> {
            match profile.protocol {
                Protocol::Sftp => {
                    let (session, _) = open_session(&profile, known.as_deref(), &|_, _| false)?;
                    if let Some(hits) = search_remote_shell(&session, &params, &flag, &emit)? {
                        return Ok((hits, tr!("поиск командами сервера")));
                    }
                    let mut backend = Backend::sftp(session, None)?;
                    Ok((
                        search_walk(&mut backend, &params, &flag, &emit),
                        tr!("обход каталогов"),
                    ))
                }
                _ => {
                    let (mut backend, _) = connect_ftp(&profile)?;
                    Ok((
                        search_walk(&mut backend, &params, &flag, &emit),
                        tr!("обход каталогов"),
                    ))
                }
            }
        };
        match run() {
            Ok((hits, how)) => {
                let stopped = if flag.load(Ordering::Relaxed) {
                    tr!(", остановлен")
                } else if hits >= MAX_HITS {
                    tr!(", показаны первые результаты")
                } else {
                    ""
                };
                emit(SearchEvent::Done(tf!("найдено: {hits} ({how}{stopped})", "found: {hits} ({how}{stopped})"
                )));
            }
            Err(e) => emit(SearchEvent::Failed(e)),
        }
    });
    SearchJob { rx, cancel }
}

pub fn follow(profile: &Profile, known: Option<String>, path: &str, resume: bool, wake: impl Fn() + Send + 'static) -> SearchJob {
    let (tx, rx) = std::sync::mpsc::sync_channel(32);
    let cancel = Arc::new(AtomicBool::new(false));
    let flag = cancel.clone();
    let (profile, path) = (profile.clone(), path.to_owned());
    std::thread::spawn(move || {
        let emit = |mut event: SearchEvent| {
            use std::sync::mpsc::TrySendError;
            while !flag.load(Ordering::Relaxed) {
                match tx.try_send(event) {
                    Ok(()) => {
                        wake();
                        return;
                    }
                    Err(TrySendError::Disconnected(_)) => {
                        flag.store(true, Ordering::Relaxed);
                        return;
                    }
                    Err(TrySendError::Full(held)) => {
                        event = held;
                        std::thread::sleep(Duration::from_millis(25));
                    }
                }
            }
        };
        let run = || -> Result<(), String> {
            let (session, _) = open_session(&profile, known.as_deref(), &|_, _| false)?;
            let mut channel = session.channel_session().map_err(|e| e.to_string())?;
            if flag.load(Ordering::Relaxed) {
                return Ok(());
            }
            let count = if resume { 0 } else { 500 };
            let command = format!("tail -n {count} -F -- {}", quote(&path));
            trace::client(format!("[SSH] exec: {command}"));
            channel.exec(&command).map_err(|e| e.to_string())?;
            channel.handle_extended_data(ssh2::ExtendedData::Ignore).map_err(|e| e.to_string())?;
            session.set_blocking(false);
            let mut buf = [0u8; 16 * 1024];
            let mut pending: Vec<u8> = Vec::new();
            let mut pinged = std::time::Instant::now();
            while !flag.load(Ordering::Relaxed) {
                match channel.read(&mut buf) {
                    Ok(0) if channel.eof() => break,
                    Ok(0) => std::thread::sleep(Duration::from_millis(50)),
                    Ok(n) => {
                        pending.extend_from_slice(&buf[..n]);
                        if pending.len() > 64 * 1024 {
                            pending.push(b'\n');
                        }
                        if let Some(end) = pending.iter().rposition(|b| *b == b'\n') {
                            let chunk: Vec<u8> = pending.drain(..=end).collect();
                            emit(SearchEvent::Hit { path: path.clone(), line: None, text: String::from_utf8_lossy(&chunk).into_owned() });
                        }
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        if pinged.elapsed() > KEEPALIVE {
                            pinged = std::time::Instant::now();
                            let _ = session.keepalive_send();
                        }
                        std::thread::sleep(Duration::from_millis(100));
                    }
                    Err(e) => return Err(e.to_string()),
                }
            }
            if !pending.is_empty() {
                emit(SearchEvent::Hit {
                    path: path.clone(), line: None, text: String::from_utf8_lossy(&pending).into_owned(),
                });
            }
            let _ = channel.close();
            if channel.eof() && let Ok(code) = channel.exit_status() && code != 0 {
                return Err(tf!("tail завершился с кодом {code}", "tail exited with code {code}"));
            }
            Ok(())
        };
        match run() {
            Ok(()) => emit(SearchEvent::Done(String::new())),
            Err(e) => emit(SearchEvent::Failed(e)),
        }
    });
    SearchJob { rx, cancel }
}

mod symbols {
use super::*;
use regex::Regex;
use std::sync::LazyLock;

const MAX_FILES: usize = 2500;
const MAX_BYTES: u64 = 24 * 1024 * 1024;
const MAX_SIZE: u64 = 512 * 1024;
const MAX_ROWS: usize = 80000;
static DEFINITION: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\b(?:function\s*\*?|class|interface|trait|enum|def|fn|struct|impl|type|const|let|var)\s+&?\s*([\p{L}_][\w]*)").unwrap());
static LINK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(?i)\b(?:include(?:_once)?|require(?:_once)?|from|import|extends|src|href|use|mod)\b\s*(?:=|\()?\s*(__DIR__\s*\.\s*)?["']([^"'\r\n$?#]+)["']"#).unwrap());
static NAME: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[\p{L}_]\w*").unwrap());

#[derive(Clone,Debug)]
pub struct SymbolHit {
    pub path:String,
    pub line:usize,
    pub text:String,
    pub kind:u8,
}
struct Source {
    stamp:(u64,Option<u64>),
    rows:Vec<(usize,String)>,
    definitions:Vec<(usize,String)>,
    links:Vec<(usize,String)>,
}
#[derive(Default)]
pub struct SourceIndex {
    files:BTreeMap<String,Arc<Source>>,
    pub partial:bool,
}

fn under(path:&str,root:&str)->bool{
    path.starts_with('/') && path.strip_prefix(root.trim_end_matches('/')).is_some_and(|s|s.starts_with('/'))
}
fn resolve(path:&str,value:&str,relative:bool)->Option<String>{
    if value.contains([':', '\\']) || value.chars().any(char::is_control) {return None}
    let mut parts=Vec::new();
    let full=if !relative && value.starts_with('/') {value.to_owned()}else{join(&parent(path),value.trim_start_matches('/'))};
    for s in full.split('/'){
        match s {""|"."=>{}, ".."=>{parts.pop()?;},_=>parts.push(s)}
    }
    Some(format!("/{}",parts.join("/")))
}

pub fn symbol_at(path:&str,line:&str,col:usize)->Option<String>{
    let at=line.char_indices().nth(col).map_or(line.len(),|p|p.0);
    for cap in LINK.captures_iter(line){
        let target=cap.get(2)?;
        if (target.start()..target.end()).contains(&at) {
            return resolve(path,target.as_str(),cap.get(1).is_some())
        }
    }
    let word=NAME.find_iter(line).find(|m|(m.start()..m.end()).contains(&at))?;
    Some(word.as_str().to_owned())
}
fn matches_name(line:&str,q:&str)->bool{
    line.match_indices(q).any(|(start,_)|{
        let word=|c:char|c.is_alphanumeric()||c=='_';
        !line[..start].chars().next_back().is_some_and(word)&&!line[start+q.len()..].chars().next().is_some_and(word)
    })
}
impl SourceIndex{
    pub fn count(&self)->usize{self.files.len()}
    pub fn invalidate(&mut self,path:&str){self.files.remove(path);}
    fn target(&self,q:&str)->Option<String>{
        ["",".js",".ts",".jsx",".tsx",".php","/index.js","/index.ts"]
            .into_iter().map(|suffix|format!("{q}{suffix}")).find(|p|self.files.contains_key(p))
    }
    pub fn lookup(&self,q:&str,source:&str,filter:u8)->Vec<SymbolHit>{
        let mut out=Vec::new();
        if q.starts_with('/') && filter!=3 {
            if let Some(path)=self.target(q){
                out.push(SymbolHit{path,line:1,text:q.into(),kind:3});
            }
            return out;
        }
        if q.is_empty() && filter!=3{return out}
        for (path,file) in &self.files{
            if filter==3{
                for (row,value) in &file.links{
                    let Some((line,text))=file.rows.get(*row) else{continue};
                    if path==source{
                        if let Some(target)=self.target(value){
                            out.push(SymbolHit{path:target,line:1,text:text.clone(),kind:3});
                        }
                    }else if (value==source||source.starts_with(value))&&self.target(value).as_deref()==Some(source){
                        out.push(SymbolHit{path:path.clone(),line:*line,text:text.clone(),kind:3});
                    }
                    if out.len()>=1000{return out}
                }
            }else if filter!=2{
                for (row,name) in &file.definitions{
                    if name==q && let Some((line,text))=file.rows.get(*row){
                        out.push(SymbolHit{path:path.clone(),line:*line,text:text.clone(),kind:1});
                        if out.len()>=1000{return out}
                    }
                }
            }
        }
        if filter==0||filter==2{
            for (path,file) in &self.files{
                for (i,(line,text)) in file.rows.iter().enumerate(){
                    if text.contains(q)&&matches_name(text,q) && !file.definitions.iter().skip(file.definitions.partition_point(|(row,_)|*row<i)).take_while(|(row,_)|*row==i).any(|(_,name)|name==q){
                        out.push(SymbolHit{path:path.clone(),line:*line,text:text.clone(),kind:2});
                        if out.len()>=1000{return out}
                    }
                }
            }
        }
        out
    }
    pub fn suggestions(&self,q:&str,filter:u8)->Vec<SymbolHit>{
        let mut out=Vec::new();
        if q.is_empty()||q.starts_with('/')||filter>1{return out}
        let needle=q.to_lowercase();
        for (path,file) in &self.files{
            for (row,name) in &file.definitions{
                if name.to_lowercase().contains(&needle) && let Some((line,text))=file.rows.get(*row){
                    out.push(SymbolHit{path:path.clone(),line:*line,text:text.clone(),kind:1});
                    if out.len()>=1000{return out}
                }
            }
            if filter==0&&path.rsplit('/').next().is_some_and(|s|s.to_lowercase().contains(&needle)){
                out.push(SymbolHit{path:path.clone(),line:1,text:path.clone(),kind:3});
                if out.len()>=1000{return out}
            }
        }
        out
    }
}

fn allowed(name:&str)->bool{
    !name.starts_with('.') && !name.contains(['/', '\\']) && !name.chars().any(char::is_control) && name.len()<=255
}
fn source_file(name:&str)->bool{
    name.rsplit_once('.').is_some_and(|(_,ext)|matches!(ext.to_ascii_lowercase().as_str(),
    "php"|"phtml"|"inc"|"twig"|"html"|"htm"|"js"|"mjs"|"jsx"|"ts"|"tsx"|"vue"|"css"|"scss"|"py"|"rs"|"go"|"java"|"c"|"h"|"cpp"|"hpp"|"rb"|"cs"))
}
fn parse_source(path:&str,bytes:Vec<u8>,stamp:(u64,Option<u64>))->Option<Source>{
    let text=String::from_utf8(bytes).ok()?;
    if text.contains('\0'){return None}
    let rows:Vec<_>=text.lines().enumerate().filter_map(|(n,s)|{
        let s=s.trim();
        (!s.is_empty()&&s.len()<=1024&&!s.starts_with("//")&&!s.starts_with("/*")&&!s.starts_with('#')).then(||(n+1,s.to_owned()))
    }).collect();
    let mut definitions=Vec::new();
    let mut links=Vec::new();
    for (row,(_,text)) in rows.iter().enumerate(){
        for cap in DEFINITION.captures_iter(text){
            definitions.push((row,cap[1].to_owned()));
        }
        for cap in LINK.captures_iter(text){
            if let Some(value)=resolve(path,&cap[2],cap.get(1).is_some()){
                links.push((row,value));
            }
        }
    }
    Some(Source{stamp,rows,definitions,links})
}
fn scan(backend:&mut Backend,root:&str,mut old:SourceIndex,stop:&AtomicBool)->Result<SourceIndex,String>{
    let mut result=SourceIndex::default();
    let mut dirs=vec![root.to_owned()];
    let mut seen=0;
    let mut bytes=0;
    let mut rows=0;
    'walk: while let Some(dir)=dirs.pop(){
        if stop.load(Ordering::Relaxed){break}
        let list=match backend.list(&dir){
            Ok(v)=>v,
            Err(e) if dir==root=>return Err(e),
            Err(_)=>{result.partial=true;continue}
        };
        for e in list {
            if stop.load(Ordering::Relaxed){break 'walk}
            seen+=1;
            if seen>20000||result.files.len()>=MAX_FILES||rows>=MAX_ROWS{result.partial=true;break 'walk}
            if e.link || !allowed(&e.name){continue}
            let path=join(&dir,&e.name);
            if !under(&path,root)||path.len()>2048{continue}
            if e.is_dir{
                if !matches!(e.name.as_str(),"node_modules"|"vendor"|"cache"|"target"|"dist"|"build"|"uploads") && path.matches('/').count() <= root.matches('/').count()+12 {dirs.push(path)}
                continue
            }
            if !source_file(&e.name){continue}
            if e.size>MAX_SIZE{result.partial=true;continue}
            bytes+=e.size;
            if bytes>MAX_BYTES{result.partial=true;break 'walk}
            let stamp=(e.size,e.mtime);
            let entry=if let Some(f)=old.files.remove(&path).filter(|v|e.mtime.is_some()&&v.stamp==stamp){f}
            else {
                let Ok(data)=backend.download_limited(&path,&|_,_|{},MAX_SIZE as usize) else{result.partial=true;continue};
                if data.len() as u64!=e.size{result.partial=true;continue}
                let Some(f)=parse_source(&path,data,stamp) else {result.partial=true;continue};
                Arc::new(f)
            };
            rows+=entry.rows.len();
            if rows>MAX_ROWS{result.partial=true;break 'walk}
            result.files.insert(path,entry);
        }
    }
    Ok(result)
}

pub struct SourceJob{
    pub rx:Receiver<Result<SourceIndex,String>>,
    stop:Arc<AtomicBool>,
}
impl Drop for SourceJob{
    fn drop(&mut self){self.stop.store(true,Ordering::Relaxed)}
}
pub fn index_sources(profile:&Profile,known:Option<String>,root:String,old:&SourceIndex,wake:impl Fn()+Send+'static)->SourceJob{
    let profile=profile.clone();
    let old=SourceIndex{files:old.files.clone(),partial:false};
    let stop=Arc::new(AtomicBool::new(false));
    let flag=stop.clone();
    let (tx,rx)=channel();
    std::thread::spawn(move||{
        let run=||{
            if !root.starts_with('/')||root.split('/').any(|s|s=="..")||root.chars().any(char::is_control){return Err(tr!("Проверьте папку на сервере").to_owned())}
            let mut backend=match profile.protocol{
                Protocol::Sftp=>{
                    let (session,_)=open_session(&profile,known.as_deref(),&|_,_|false)?;
                    Backend::sftp(session,None)?
                }
                _=>connect_ftp(&profile)?.0,
            };
            scan(&mut backend,&root,old,&flag)
        };
        let _=tx.send(run());
        wake();
    });
    SourceJob{rx,stop}
}

}
