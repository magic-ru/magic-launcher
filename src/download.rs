//! Загрузка клиента Magic из update.js или ZIP. JavaScript никогда не исполняется.
use md5::{Digest, Md5};
use serde::{Deserialize, Serialize};
use sha2::Sha256;
use std::{
    collections::HashSet,
    fs::{self, File},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    sync::{
        Mutex, OnceLock,
        atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering},
    },
    time::Duration,
};
use tempfile::NamedTempFile;
use ureq::{Agent, ResponseExt};
use url::Url;
use zip::ZipArchive;

const MAX_FILES: usize = 100_000;
const MAX_SIZE: u64 = 4 * 1024 * 1024 * 1024;
const MAX_MANIFEST: u64 = 32 * 1024 * 1024;
const WORKERS: usize = 8;
const CANCELLED: &str = "Загрузка отменена";

// Один HTTP-пул на установку, включая все потоки загрузки манифеста.
// Остановка этого пула не касается новостей, счётчиков и следующей попытки.
#[derive(Default)]
pub struct Transfer {
    pub cancelled: AtomicBool,
    agent: OnceLock<Agent>,
    source_unavailable: AtomicBool,
    archive_size: AtomicU64,
    received: AtomicU64,
}

impl Transfer {
    pub fn attach(&self, agent: &Agent) -> Result<(), String> {
        self.agent
            .set(agent.clone())
            .map_err(|_| "Загрузка уже начата")?;
        // Отмена могла прийти ещё до создания агента.
        active(&self.cancelled)
    }

    // Только ошибки получения исходной раздачи, до первых замен на диске.
    pub fn mark_unavailable(&self) {
        self.source_unavailable.store(true, Ordering::Relaxed);
    }

    pub fn source_unavailable(&self) -> bool {
        self.source_unavailable.load(Ordering::Relaxed) && !self.cancelled.load(Ordering::Relaxed)
    }

    pub fn archive_progress(&self) -> (u64, u64) {
        (
            self.received.load(Ordering::Relaxed),
            self.archive_size.load(Ordering::Relaxed),
        )
    }

    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::SeqCst);
        if let Some(agent) = self.agent.get() {
            agent.clone().shutdown();
        }
    }
}

fn parse_url(input: &str) -> Result<Url, String> {
    let url = Url::parse(input.trim()).map_err(|_| "Укажите адрес раздачи HTTP или HTTPS")?;
    if !matches!(url.scheme(), "http" | "https")
        || !url.has_host()
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return Err("Нужен адрес HTTP или HTTPS без логина и пароля".into());
    }
    Ok(url)
}

pub fn source_urls(address: &str) -> Result<(Url, Option<Url>), String> {
    let mut url = parse_url(address)?;
    url.set_fragment(None);
    let path = url.path().rsplit('/').next().unwrap_or("");
    let extensionless = !path.is_empty() && !path.contains('.') && url.query().is_none();
    let direct = url.clone();
    if path.is_empty() || extensionless {
        url.path_segments_mut()
            .map_err(|_| "Неверный адрес")?
            .pop_if_empty()
            .push("update.js");
    }
    Ok((url, extensionless.then_some(direct)))
}

pub fn validate_url(url: &str) -> Result<(), String> {
    parse_url(url).map(|_| ())
}

fn active(cancel: &AtomicBool) -> Result<(), String> {
    if cancel.load(Ordering::Relaxed) {
        Err(CANCELLED.into())
    } else {
        Ok(())
    }
}

fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

pub fn connection_error(error: ureq::Error) -> String {
    match error {
        ureq::Error::Timeout(_) => {
            "Сервер обновлений не ответил вовремя. Повторите попытку позже.".into()
        }
        ureq::Error::ConnectionFailed | ureq::Error::HostNotFound => {
            "Не удалось подключиться к серверу обновлений.".into()
        }
        ureq::Error::StatusCode(code) => format!("Сервер обновлений вернул ошибку HTTP {code}."),
        other => format!("Обновление клиента сейчас недоступно. {other}"),
    }
}

type Response = ureq::http::Response<ureq::Body>;

fn get(agent: &Agent, url: &Url, cache: Option<&ZipCache>) -> Result<Response, String> {
    let mut request = agent.get(url.as_str());
    if let Some(cache) = cache {
        if let Some(tag) = &cache.etag {
            request = request.header("If-None-Match", tag);
        } else if let Some(date) = &cache.last_modified {
            request = request.header("If-Modified-Since", date);
        }
    }
    let response = request.call().map_err(connection_error)?;
    if response.status() != 200 && !(cache.is_some() && response.status() == 304) {
        return Err(format!("Ответ сервера: {}", response.status()));
    }
    Ok(response)
}

// Временный файл создаётся рядом с целевым, чтобы заменить его одним rename.
// Размер ограничиваем и по фактически прочитанным данным, включая распаковку.
fn copy(
    mut source: impl Read,
    mut output: impl Write,
    limit: u64,
    cancel: &AtomicBool,
    received: Option<&AtomicU64>,
) -> Result<u64, String> {
    let mut buffer = [0; 64 * 1024];
    let mut bytes = 0;
    loop {
        active(cancel)?;
        let n = source.read(&mut buffer).map_err(err)?;
        if n == 0 {
            return Ok(bytes);
        }
        bytes += n as u64;
        if bytes > limit
            || received.is_some_and(|total| {
                total.fetch_add(n as u64, Ordering::Relaxed) + n as u64 > MAX_SIZE
            })
        {
            return Err("Превышен допустимый размер загрузки".into());
        }
        output.write_all(&buffer[..n]).map_err(err)?;
    }
}

fn valid_name(name: &str) -> Result<(), String> {
    for part in name.split('/') {
        let stem = part
            .split('.')
            .next()
            .unwrap_or("")
            .trim_end()
            .to_ascii_uppercase();
        if part.is_empty()
            || matches!(part, "." | "..")
            || part.ends_with([' ', '.'])
            || part.contains(['\\', ':', '?', '*', '"', '<', '>', '|'])
            || part.chars().any(char::is_control)
            || matches!(stem.as_str(), "CON" | "NUL" | "PRN" | "AUX")
            || matches!(
                stem.as_bytes(),
                [b'C', b'O', b'M', b'1'..=b'9'] | [b'L', b'P', b'T', b'1'..=b'9']
            )
        {
            return Err(format!("Недопустимый путь в раздаче: {name:?}"));
        }
    }
    Ok(())
}

fn personal(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.split('/').any(|p| {
        p.starts_with('.')
            || matches!(
                p,
                "__macosx"
                    | "profile"
                    | "profiles"
                    | "saves"
                    | "logs"
                    | "userdata"
                    | "user_data"
                    | "accounts"
                    | "accounts.txt"
                    | "account.txt"
                    | "login.txt"
                    | "passwords.txt"
                    | "config.json"
                    | "user.ini"
                    | "cookies.txt"
                    | "credentials.json"
                    | "settings.json"
                    | "launcher.json"
                    | "projects.json"
                    | "local.md5"
                    | "update.js"
                    | "flashplayer"
                    | "linux"
            )
    }) || [
        ".sol",
        ".log",
        ".p12",
        ".pem",
        ".key",
        ".sh",
        ".desktop",
        ".appimage",
    ]
    .iter()
    .any(|suffix| lower.ends_with(suffix))
}

// Даже корректный относительный путь может вести наружу через локальную ссылку.
fn target(root: &Path, name: &str) -> Result<Option<PathBuf>, String> {
    valid_name(name)?;
    if personal(name) {
        return Ok(None);
    }
    let mut path = root.to_path_buf();
    let mut parts = name.split('/').peekable();
    while let Some(part) = parts.next() {
        path.push(part);
        match path.symlink_metadata() {
            Ok(attr)
                if attr.is_symlink()
                    || (parts.peek().is_some() && !attr.is_dir())
                    || (parts.peek().is_none() && !attr.is_file()) =>
            {
                return Err(format!("Недопустимый файл или ссылка: {name}"));
            }
            Ok(_) if parts.peek().is_none() && name.eq_ignore_ascii_case("config.txt") => {
                return Ok(None);
            }
            Ok(_) => {}
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(err(e)),
        }
    }
    Ok(Some(path))
}

fn md5_of(path: &Path, cancel: &AtomicBool) -> Result<String, String> {
    let mut hash = Md5::new();
    copy(
        File::open(path).map_err(err)?,
        &mut hash,
        MAX_SIZE,
        cancel,
        None,
    )?;
    Ok(format!("{:x}", hash.finalize()))
}

fn matches(
    path: &Path,
    name: &str,
    expected: &str,
    quest: bool,
    cancel: &AtomicBool,
) -> Result<bool, String> {
    if md5_of(path, cancel)? == expected {
        return Ok(true);
    }
    if !quest {
        return Ok(false);
    }
    // Для двух ресурсов Quest опубликован устаревший MD5. Те же проверенные
    // варианты SHA-256, что и в обновляторе Linux, только для официального адреса.
    let known = match name {
        "resources/grafic/maps/worldmaps/plot.swf" => {
            "694a5645f346881411ec1c37e120cf81141477bc22c38041218759422be5d7f0"
        }
        "resources/grafic/utils/perks.swf" => {
            "3ba6f17b10d5d9e83966af0c451f66222fac1a805adc20a8988d28d4a683e6f6"
        }
        _ => return Ok(false),
    };
    Ok(sha256_of(path, cancel)? == known)
}

fn sha256_of(path: &Path, cancel: &AtomicBool) -> Result<String, String> {
    let mut sha = Sha256::new();
    copy(
        File::open(path).map_err(err)?,
        &mut sha,
        MAX_SIZE,
        cancel,
        None,
    )?;
    Ok(format!("{:x}", sha.finalize()))
}

fn temp_for(path: &Path) -> Result<NamedTempFile, String> {
    let parent = path.parent().ok_or("Нет папки клиента")?;
    fs::create_dir_all(parent).map_err(err)?;
    NamedTempFile::new_in(parent).map_err(err)
}

fn check_config(path: &Path) -> Result<(), String> {
    if fs::metadata(path).map_err(err)?.len() > 65536 {
        return Err("Слишком большой config.txt".into());
    }
    let text = fs::read_to_string(path).map_err(err)?;
    let mut fields = text.trim().split('&').filter_map(|s| s.split_once('='));
    if !fields.clone().any(|(k, v)| k == "host" && !v.is_empty())
        || !fields.any(|(k, v)| {
            k == "port" && v.split(',').all(|p| p.parse::<u16>().is_ok_and(|n| n > 0))
        })
    {
        return Err("В config.txt нет адреса или портов игры".into());
    }
    Ok(())
}

// Адрес раздачи и путь установки могут содержать приватные параметры.
// В кэше храним их хеши, валидаторы HTTP и контрольные суммы установленных файлов.
#[derive(Serialize, Deserialize)]
struct ZipCache {
    source: String,
    etag: Option<String>,
    last_modified: Option<String>,
    files: Vec<(String, String)>,
}

impl ZipCache {
    fn path(root: &Path, dest: &Path, url: &str) -> PathBuf {
        let mut key = Sha256::new();
        key.update(dest.as_os_str().as_encoded_bytes());
        key.update([0]);
        key.update(url.as_bytes());
        root.join("magic-launcher/zip")
            .join(format!("{:x}.json", key.finalize()))
    }

    fn from_response(response: &Response) -> Option<Self> {
        let header = |name| {
            let raw = response.headers().get(name)?.to_str().ok()?.trim();
            (!raw.is_empty() && raw.len() <= 1024).then(|| raw.to_owned())
        };
        let etag = header("etag");
        let last_modified = header("last-modified");
        (etag.is_some() || last_modified.is_some()).then(|| Self {
            source: format!("{:x}", Sha256::digest(response.get_uri().to_string())),
            etag,
            last_modified,
            files: Vec::new(),
        })
    }

    fn read(path: &Path) -> Option<Self> {
        let info = path.symlink_metadata().ok()?;
        if !info.is_file() || info.len() > MAX_MANIFEST {
            return None;
        }
        let cache: Self = serde_json::from_slice(&fs::read(path).ok()?).ok()?;
        (!cache.files.is_empty()
            && cache.files.len() <= MAX_FILES
            && (cache.etag.is_some() || cache.last_modified.is_some()))
        .then_some(cache)
    }

    fn save(&self, path: &Path) -> io::Result<()> {
        let parent = path.parent().unwrap();
        fs::create_dir_all(parent)?;
        let mut tmp = NamedTempFile::new_in(parent)?;
        tmp.write_all(&serde_json::to_vec(self)?)?;
        tmp.persist(path)?;
        Ok(())
    }

    fn current(
        &self,
        response: &Response,
        dest: &Path,
        cancel: &AtomicBool,
    ) -> Result<bool, String> {
        if self.source != format!("{:x}", Sha256::digest(response.get_uri().to_string())) {
            return Ok(false);
        }
        self.files_intact(dest, cancel)
    }

    fn files_intact(&self, dest: &Path, cancel: &AtomicBool) -> Result<bool, String> {
        for (name, expected) in &self.files {
            active(cancel)?;
            match target(dest, name)? {
                // config.txt должен существовать, но его правит владелец.
                None if name.eq_ignore_ascii_case("config.txt") => continue,
                Some(path) if path.is_file() && sha256_of(&path, cancel)? == *expected => (),
                _ => return Ok(false),
            }
        }
        active(cancel)?;
        Ok(true)
    }
}

fn unpack(
    file: File,
    dir: &Path,
    cancel: &AtomicBool,
    mut cache: Option<&mut ZipCache>,
    progress: impl Fn(usize, usize),
) -> Result<usize, String> {
    let mut archive = ZipArchive::new(file).map_err(err)?;
    if archive.len() > MAX_FILES {
        return Err("Слишком много объектов в ZIP".into());
    }
    let mut files = Vec::new();
    let mut total_size = 0;
    for i in 0..archive.len() {
        active(cancel)?;
        let f = archive.by_index_raw(i).map_err(err)?;
        let name = f.name();
        valid_name(name.strip_suffix('/').unwrap_or(name))?;
        if f.is_symlink() {
            return Err(format!("В архиве есть символьная ссылка: {name}"));
        }
        if f.is_dir() || personal(name) {
            continue;
        }
        if f.size() > MAX_SIZE - total_size {
            return Err("Слишком большой ZIP после распаковки".into());
        }
        total_size += f.size();
        files.push((i, name.to_owned()));
    }
    let first = &files.first().ok_or("В ZIP нет файлов клиента")?.1;
    let prefix = first
        .find('/')
        .map(|i| &first[..=i])
        .filter(|s| files.iter().all(|(_, name)| name.starts_with(s)))
        .unwrap_or("")
        .to_owned();
    let mut jobs = Vec::new();
    let mut seen = HashSet::new();
    for (i, name) in files {
        let name = &name[prefix.len()..];
        if !seen.insert(name.to_lowercase()) {
            return Err(format!("Повторный файл: {name}"));
        }
        if let Some(path) = target(dir, name)? {
            jobs.push((i, path))
        } else if name.eq_ignore_ascii_case("config.txt")
            && let Some(cache) = &mut cache
        {
            cache.files.push((name.to_owned(), String::new()));
        }
    }
    let count = jobs.len();
    let mut changed = 0;
    progress(0, count);
    for (done, (i, path)) in jobs.into_iter().enumerate() {
        active(cancel)?;
        let mut f = archive.by_index(i).map_err(err)?;
        let size = f.size();
        let mut tmp = temp_for(&path)?;
        if copy(&mut f, &mut tmp, size, cancel, None)? != size {
            return Err(format!("Неполный файл: {}", f.name()));
        }
        let hash = sha256_of(tmp.path(), cancel)?;
        if !path.is_file() || sha256_of(&path, cancel)? != hash {
            active(cancel)?;
            tmp.persist(&path).map_err(err)?;
            changed += 1;
        }
        if let Some(cache) = &mut cache {
            cache
                .files
                .push((f.name()[prefix.len()..].to_owned(), hash));
        }
        progress(done + 1, count);
    }
    Ok(changed)
}

// Разбираем только таблицу "путь": "md5"; кавычки бывают одинарными или двойными.
fn quoted(s: &str) -> Option<(&str, &str)> {
    let quote = s.chars().next().filter(|c| matches!(c, '\'' | '"'))?;
    s[1..].split_once(quote)
}

fn parse_manifest(text: &str, quest: bool) -> Result<Vec<(&str, &str)>, String> {
    let invalid = "Некорректный манифест update.js";
    let (header, body) = text
        .trim_start_matches('\u{feff}')
        .split_once('{')
        .ok_or(invalid)?;
    if !matches!(
        header.split_whitespace().collect::<String>().as_str(),
        "" | "varfiles=" | "files=" | "letfiles=" | "constfiles="
    ) {
        return Err(invalid.into());
    }
    let mut body = body
        .trim_end()
        .trim_end_matches(';')
        .trim_end()
        .strip_suffix('}')
        .ok_or(invalid)?
        .trim();
    let mut files = Vec::new();
    let mut names = HashSet::new();
    while !body.is_empty() {
        let (name, rest) = quoted(body).ok_or(invalid)?;
        let (hash, rest) = quoted(
            rest.trim_start()
                .strip_prefix(':')
                .ok_or(invalid)?
                .trim_start(),
        )
        .ok_or(invalid)?;
        body = rest.trim();
        if !body.is_empty() {
            body = body.strip_prefix(',').ok_or(invalid)?.trim_start();
        }
        valid_name(name)?;
        if personal(name)
            || quest
                && (name == "1MagicStandalone.swf"
                    || (!cfg!(windows) && matches!(name, "magic.ru.exe" | "game.xml")))
        {
            continue;
        }
        if hash.len() != 32
            || !hash.bytes().all(|c| c.is_ascii_hexdigit())
            || !names.insert(name.to_lowercase())
            || names.len() > MAX_FILES
        {
            return Err(format!("{invalid}: {name}"));
        }
        files.push((name, hash));
    }
    if files.is_empty() {
        return Err("Пустой манифест update.js".into());
    }
    Ok(files)
}

fn update(
    agent: &Agent,
    source: &Url,
    bytes: &[u8],
    dir: &Path,
    cancel: &AtomicBool,
    progress: impl Fn(usize, usize) + Sync,
) -> Result<usize, String> {
    let quest = source.scheme() == "https"
        && source.host_str() == Some("api.magic-quest.ru")
        && source.path() == "/game/update.js";
    let mut files = parse_manifest(std::str::from_utf8(bytes).map_err(err)?, quest)?;
    // У Quest адрес игры лежит вне манифеста.
    if quest
        && !files
            .iter()
            .any(|(name, _)| name.eq_ignore_ascii_case("config.txt"))
    {
        files.push(("config.txt", ""));
    }
    let mut jobs = Vec::new();
    for (name, hash) in files {
        active(cancel)?;
        if let Some(path) = target(dir, name)? {
            jobs.push((name, hash.to_ascii_lowercase(), path))
        }
    }
    let total = jobs.len();
    progress(0, total);
    let next = AtomicUsize::new(0);
    let received = AtomicU64::new(0);
    let counts = Mutex::new((0usize, 0usize));
    let failure = Mutex::new(None);
    let process = |(name, hash, path): &(&str, String, PathBuf)| -> Result<bool, String> {
        active(cancel)?;
        if path.is_file() && matches(path, name, hash, quest, cancel)? {
            return Ok(false);
        }
        let mut url = source.clone();
        url.path_segments_mut()
            .map_err(|_| "Неверный адрес")?
            .pop()
            .extend(name.split('/'));
        let mut tmp = temp_for(path)?;
        let body = get(agent, &url, None)?.into_body().into_reader();
        copy(
            body,
            &mut tmp,
            if hash.is_empty() { 65536 } else { MAX_SIZE },
            cancel,
            Some(&received),
        )?;
        if hash.is_empty() {
            check_config(tmp.path())?;
        } else if !matches(tmp.path(), name, hash, quest, cancel)? {
            return Err("Не совпала контрольная сумма".into());
        }
        active(cancel)?;
        tmp.persist(path).map_err(err)?;
        Ok(true)
    };
    // Последовательность событий прогресса сохраняется и при параллельной загрузке.
    std::thread::scope(|scope| {
        for _ in 0..WORKERS.min(total) {
            scope.spawn(|| {
                while failure.lock().unwrap().is_none() {
                    let Some(job) = jobs.get(next.fetch_add(1, Ordering::Relaxed)) else {
                        break;
                    };
                    match process(job) {
                        Ok(changed) => {
                            let mut counts = counts.lock().unwrap();
                            counts.0 += 1;
                            counts.1 += usize::from(changed);
                            progress(counts.0, total);
                        }
                        Err(e) => {
                            failure
                                .lock()
                                .unwrap()
                                .get_or_insert_with(|| format!("{}: {e}", job.0));
                            break;
                        }
                    }
                }
            });
        }
    });
    active(cancel)?;
    if let Some(e) = failure.into_inner().unwrap() {
        return Err(e);
    }
    Ok(counts.into_inner().unwrap().1)
}

/// Передаёт число обработанных файлов и общий размер списка, возвращает число замен.
pub fn download(
    url: &str,
    dest: &Path,
    transfer: &Transfer,
    progress: impl Fn(usize, usize) + Sync,
) -> Result<usize, String> {
    download_cached(url, dest, transfer, progress, dirs::cache_dir().as_deref())
}

fn download_cached(
    url: &str,
    dest: &Path,
    transfer: &Transfer,
    progress: impl Fn(usize, usize) + Sync,
    cache_dir: Option<&Path>,
) -> Result<usize, String> {
    let cancel = &transfer.cancelled;
    active(cancel)?;
    let cache_path = cache_dir.map(|dir| ZipCache::path(dir, dest, url));
    let (url, direct) = source_urls(url)?;
    if dest.file_name().is_none()
        || dest
            .components()
            .any(|c| c == std::path::Component::ParentDir)
        || dest.ancestors().any(Path::is_symlink)
        || dest.join(".git").exists()
    {
        return Err("Укажите отдельную папку для установки клиента".into());
    }
    let agent: Agent = Agent::config_builder()
        .https_only(url.scheme() == "https")
        .timeout_resolve(Some(Duration::from_secs(5)))
        .timeout_connect(Some(Duration::from_secs(6)))
        .timeout_per_read(Some(Duration::from_secs(20)))
        .timeout_recv_response(Some(Duration::from_secs(20)))
        .build()
        .into();
    transfer.attach(&agent)?;
    let cached = cache_path.as_deref().and_then(ZipCache::read);
    let mut address = &url;
    let request = |url, cache| get(&agent, url, cache);
    // Помимо каталогов сервер может отдавать архив по адресу без расширения.
    let mut response = match request(address, cached.as_ref()) {
        Err(_) if direct.is_some() => {
            active(cancel)?;
            address = direct.as_ref().unwrap();
            request(address, cached.as_ref())
        }
        result => result,
    }
    .inspect_err(|_| {
        // При недоступной раздаче ранее проверенную установку можно открыть,
        // только если файлы по-прежнему совпадают с локальным манифестом.
        if cached
            .as_ref()
            .is_none_or(|cache| cache.files_intact(dest, cancel).unwrap_or(false))
        {
            transfer.mark_unavailable();
        }
    })?;
    if response.status() == 304 {
        if let Some(cache) = &cached
            && cache.current(&response, dest, cancel)?
        {
            return Ok(0);
        }
        active(cancel)?;
        // Данные на диске повреждены или удалены. Не разрешаем запуск даже
        // при временном отказе сети во время повторной загрузки.
        response = request(address, None)?;
    }
    let source = parse_url(&response.get_uri().to_string())?;
    let length = response.body().content_length().unwrap_or_default();
    let mut snapshot = ZipCache::from_response(&response);
    let mut body = response.into_body().into_reader();
    let mut prefix = Vec::with_capacity(4);
    (&mut body).take(4).read_to_end(&mut prefix).map_err(err)?;
    if prefix == b"PK\x03\x04" {
        transfer.archive_size.store(length, Ordering::Relaxed);
        // Размер архива может превышать пользовательскую квоту системного /tmp.
        // Временный файл удаляется при закрытии, в том числе при отмене загрузки.
        fs::create_dir_all(dest).map_err(err)?;
        let mut archive = tempfile::tempfile_in(dest).map_err(err)?;
        copy(
            prefix.as_slice().chain(body),
            &mut archive,
            MAX_SIZE,
            cancel,
            Some(&transfer.received),
        )?;
        active(cancel)?;
        let changed = unpack(archive, dest, cancel, snapshot.as_mut(), progress)?;
        active(cancel)?;
        if let (Some(cache), Some(path)) = (snapshot, cache_path) {
            // Отсутствие места для кэша не отменяет проверенную установку.
            let _ = cache.save(&path);
        }
        Ok(changed)
    } else {
        let mut bytes = prefix;
        copy(body, &mut bytes, MAX_MANIFEST, cancel, None)?;
        update(&agent, &source, &bytes, dest, cancel, progress)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::{BufRead, BufReader, Cursor},
        net::TcpListener,
    };
    use zip::{ZipWriter, write::SimpleFileOptions};

    #[test]
    fn direct_classic_zip_url_is_used_as_archive_endpoint() {
        let address = "https://support.muted.top/magic/magic-classic.zip";
        let (url, fallback) = source_urls(address).unwrap();
        assert_eq!(url.as_str(), address);
        assert!(fallback.is_none());
    }

    fn zip_content(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut archive = ZipWriter::new(Cursor::new(Vec::new()));
        for (name, data) in entries {
            archive
                .start_file(*name, SimpleFileOptions::default())
                .unwrap();
            archive.write_all(data).unwrap();
        }
        archive.finish().unwrap().into_inner()
    }

    fn server(files: Vec<(&'static str, Vec<u8>)>) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            for (name, content) in files {
                let (mut client, _) = listener.accept().unwrap();
                client
                    .set_read_timeout(Some(Duration::from_secs(3)))
                    .unwrap();
                let mut lines = BufReader::new(&client).lines().map(Result::unwrap);
                assert_eq!(lines.next().unwrap(), format!("GET {name} HTTP/1.1"));
                for line in lines {
                    if line.is_empty() {
                        break;
                    }
                }
                write!(
                    client,
                    "HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: {}\r\n\r\n",
                    content.len()
                )
                .unwrap();
                client.write_all(&content).unwrap();
            }
        });
        base
    }

    #[test]
    fn manifest_updates_only_changed_files() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        let data = b"new contents".to_vec();
        let digest = format!("{:x}", Md5::digest(&data));
        let manifest = format!(
            "var files = {{ 'my dir/a.txt':'{digest}', 'already.bin':'{digest}', 'config.txt':'{digest}', 'update.js':'ignored' }};"
        )
        .into_bytes();
        fs::write(dir.join("config.txt"), b"local settings").unwrap();
        fs::create_dir(dir.join("my dir")).unwrap();
        let file = dir.join("my dir/a.txt");
        fs::write(&file, b"broken").unwrap();
        fs::write(dir.join("already.bin"), &data).unwrap();
        fs::write(dir.join("local.md5"), format!("'my dir/a.txt':'{digest}',")).unwrap();
        let url = server(vec![
            ("/game/update.js", manifest),
            ("/game/my%20dir/a.txt", data.clone()),
        ]);
        let reports = Mutex::new(Vec::new());
        let count = download(
            &format!("{url}/game"),
            dir,
            &Transfer::default(),
            |done, total| reports.lock().unwrap().push((done, total)),
        )
        .unwrap();
        assert_eq!(count, 1);
        assert_eq!(fs::read(file).unwrap(), data);
        assert_eq!(fs::read(dir.join("config.txt")).unwrap(), b"local settings");
        assert_eq!(reports.into_inner().unwrap(), vec![(0, 2), (1, 2), (2, 2)]);
    }

    #[test]
    fn mismatch_preserves_existing_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("game.swf");
        fs::write(&path, b"old").unwrap();
        let url = server(vec![
            (
                "/update.js",
                br#"{"game.swf":"00000000000000000000000000000000"}"#.to_vec(),
            ),
            ("/game.swf", b"bad".to_vec()),
        ]);
        let error = download(
            &format!("{url}/update.js"),
            dir.path(),
            &Transfer::default(),
            |_, _| {},
        )
        .unwrap_err();
        assert!(error.contains("контрольная сумма"));
        assert_eq!(fs::read(&path).unwrap(), b"old");
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn quest_keeps_current_swf_and_platform_files() {
        let names = [
            "1MagicStandalone.swf",
            "MagicStandalone.swf",
            "magic.ru.exe",
            "game.xml",
            "update.js",
        ];
        let entries = names
            .map(|n| format!("'{n}':'00000000000000000000000000000000'"))
            .join(",");
        let manifest = format!("var files = {{{entries}}};");
        let files = parse_manifest(&manifest, true).unwrap();
        assert!(files.iter().any(|(name, _)| *name == "MagicStandalone.swf"));
        assert!(
            !files
                .iter()
                .any(|(name, _)| *name == "1MagicStandalone.swf")
        );
        assert_eq!(
            files.iter().any(|(name, _)| *name == "magic.ru.exe"),
            cfg!(windows)
        );
        assert_eq!(
            files.iter().any(|(name, _)| *name == "game.xml"),
            cfg!(windows)
        );
    }

    #[test]
    fn zip_revalidation_skips_unchanged_files_and_repairs_damage() {
        for (validator, condition) in [
            ("ETag: W/\"0123\"", "if-none-match: W/\"0123\""),
            (
                "Last-Modified: Sun, 18 Oct 2026 23:12:23 GMT",
                "if-modified-since: Sun, 18 Oct 2026 23:12:23 GMT",
            ),
        ] {
            let cache = tempfile::tempdir().unwrap();
            let dir = tempfile::tempdir().unwrap();
            let game = dir.path().join("game.swf");
            let config = dir.path().join("config.txt");
            let zip = zip_content(&[("game.swf", b"old"), ("config.txt", b"default")]);
            let updated = zip_content(&[("game.swf", b"new"), ("config.txt", b"default")]);
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let url = format!("http://{}/client.zip", listener.local_addr().unwrap());
            let server = std::thread::spawn(move || {
                // Установка, проверка, восстановление повреждённого и удалённого файлов, обновление.
                for (conditional, revision) in [
                    (false, Some(&zip)),
                    (true, None),
                    (true, None),
                    (false, Some(&zip)),
                    (true, None),
                    (false, Some(&zip)),
                    (true, Some(&updated)),
                ] {
                    let (mut client, _) = listener.accept().unwrap();
                    client
                        .set_read_timeout(Some(Duration::from_secs(3)))
                        .unwrap();
                    let mut lines = BufReader::new(&client).lines().map(Result::unwrap);
                    assert_eq!(lines.next().unwrap(), "GET /client.zip HTTP/1.1");
                    let mut sent = false;
                    for line in lines {
                        if line.is_empty() {
                            break;
                        }
                        if line.eq_ignore_ascii_case(condition) {
                            sent = true;
                        }
                    }
                    assert_eq!(sent, conditional);
                    if let Some(data) = revision {
                        write!(
                            client,
                            "HTTP/1.1 200 OK\r\nConnection: close\r\n{validator}\r\nContent-Length: {}\r\n\r\n",
                            data.len()
                        ).unwrap();
                        client.write_all(data).unwrap();
                    } else {
                        write!(
                            client,
                            "HTTP/1.1 304 Not Modified\r\nConnection: close\r\n{validator}\r\n\r\n"
                        )
                        .unwrap();
                    }
                }
            });
            let fetch = |transfer: &Transfer| {
                download_cached(&url, dir.path(), transfer, |_, _| {}, Some(cache.path()))
            };
            assert_eq!(fetch(&Transfer::default()), Ok(2));
            fs::write(&config, b"user preferences").unwrap();
            let transfer = Transfer::default();
            assert_eq!(fetch(&transfer), Ok(0));
            assert_eq!(transfer.archive_progress(), (0, 0));
            // Одинаковая длина. Одной проверки размера недостаточно.
            fs::write(&game, b"bad").unwrap();
            assert_eq!(fetch(&Transfer::default()), Ok(1));
            assert_eq!(fs::read(&game).unwrap(), b"old");
            fs::remove_file(&game).unwrap();
            assert_eq!(fetch(&Transfer::default()), Ok(1));
            assert_eq!(fetch(&Transfer::default()), Ok(1));
            assert_eq!(fs::read(&game).unwrap(), b"new");
            assert_eq!(fs::read(&config).unwrap(), b"user preferences");
            server.join().unwrap();
            // При обрыве связи не выдаём содержимое кэша за проверенное обновление.
            let offline = Transfer::default();
            assert!(fetch(&offline).is_err());
            assert!(offline.source_unavailable());
            offline.cancel();
            assert!(!offline.source_unavailable());
            fs::write(&game, b"bad").unwrap();
            let damaged = Transfer::default();
            assert!(fetch(&damaged).is_err());
            assert!(!damaged.source_unavailable());
        }
    }

    #[test]
    fn failed_install_never_writes_a_zip_cache() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path().join("game");
        let archive = zip_content(&[("game.swf", b"v1"), ("res", b"v1")]);
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/game.zip", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            let (mut client, _) = listener.accept().unwrap();
            for line in BufReader::new(&client).lines() {
                if line.unwrap().is_empty() {
                    break;
                }
            }
            write!(
                client,
                "HTTP/1.1 200 OK\r\nETag: \"v1\"\r\nContent-Length: {}\r\n\r\n",
                archive.len()
            )
            .unwrap();
            client.write_all(&archive).unwrap();
        });
        let transfer = Transfer::default();
        let result = download_cached(
            &url,
            &dir,
            &transfer,
            |n, _| {
                if n == 1 {
                    transfer.cancel();
                }
            },
            Some(temp.path()),
        );
        assert_eq!(result.unwrap_err(), CANCELLED);
        assert!(!ZipCache::path(temp.path(), &dir, &url).exists());
        assert!(!transfer.source_unavailable());
    }

    #[test]
    fn failed_repair_blocks_offline_launch_and_keeps_user_data() {
        let cache_dir = tempfile::tempdir().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let game = dir.path().join("game.swf");
        let config = dir.path().join("config.txt");
        fs::write(&game, b"damaged").unwrap();
        fs::write(&config, b"user preferences").unwrap();

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/client.zip", listener.local_addr().unwrap());
        let cache = ZipCache {
            source: format!("{:x}", Sha256::digest(url.as_bytes())),
            etag: Some("\"v1\"".into()),
            last_modified: None,
            files: vec![("game.swf".into(), format!("{:x}", Sha256::digest(b"old")))],
        };
        cache
            .save(&ZipCache::path(cache_dir.path(), dir.path(), &url))
            .unwrap();
        let server = std::thread::spawn(move || {
            for status in [
                "HTTP/1.1 304 Not Modified\r\nETag: \"v1\"\r\n",
                "HTTP/1.1 503 Service Unavailable\r\n",
            ] {
                let (mut client, _) = listener.accept().unwrap();
                for line in BufReader::new(&client).lines() {
                    if line.unwrap().is_empty() {
                        break;
                    }
                }
                write!(
                    client,
                    "{status}Connection: close\r\nContent-Length: 0\r\n\r\n"
                )
                .unwrap();
            }
        });

        let transfer = Transfer::default();
        assert!(
            download_cached(
                &url,
                dir.path(),
                &transfer,
                |_, _| {},
                Some(cache_dir.path())
            )
            .is_err()
        );
        assert!(!transfer.source_unavailable());
        assert_eq!(fs::read(game).unwrap(), b"damaged");
        assert_eq!(fs::read(config).unwrap(), b"user preferences");
        server.join().unwrap();
    }

    #[test]
    fn zip_unwraps_game_and_keeps_settings() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("config.txt"), "saved").unwrap();
        let zip = zip_content(&[
            ("Magic/game.swf", b"game"),
            ("Magic/config.txt", b"default"),
            ("Magic/profile/skip", b"personal"),
            ("Magic/account.txt", b"personal"),
        ]);
        for expected in [1, 0] {
            let url = server(vec![("/game.zip", zip.clone())]);
            let count = download(
                &format!("{url}/game.zip"),
                dir.path(),
                &Transfer::default(),
                |_, _| {},
            )
            .unwrap();
            assert_eq!(count, expected);
        }
        assert_eq!(fs::read(dir.path().join("game.swf")).unwrap(), b"game");
        assert_eq!(fs::read(dir.path().join("config.txt")).unwrap(), b"saved");
        assert!(!dir.path().join("profile").exists());
        assert!(!dir.path().join("account.txt").exists());
    }

    #[test]
    fn archive_rejects_bad_names_before_writing() {
        let dir = tempfile::tempdir().unwrap();
        let zip = zip_content(&[("Magic/a", b"ok"), ("Magic/../bad", b"no")]);
        let url = server(vec![("/client.zip", zip)]);
        assert!(
            download(
                &format!("{url}/client.zip"),
                dir.path(),
                &Transfer::default(),
                |_, _| {}
            )
            .is_err()
        );
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
    }

    #[test]
    fn rejects_bad_urls_and_paths() {
        for url in ["file:///etc", "https://a:b@test.invalid/", "no url"] {
            assert!(validate_url(url).is_err())
        }
        for path in ["../bad", "safe/../bad", "/root", "C:/a", "foo\\bar", "a//b"] {
            assert!(valid_name(path).is_err())
        }
        assert!(parse_manifest("var files = {'a': '123'};", false).is_err());
        assert!(parse_manifest("<html>404</html>", false).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn symlink_is_not_followed() {
        let dir = tempfile::tempdir().unwrap();
        std::os::unix::fs::symlink(dir.path(), dir.path().join("link")).unwrap();
        assert!(target(dir.path(), "link/file.swf").is_err());
    }

    #[test]
    fn cancellation_before_connect_does_not_start_a_request() {
        let transfer = Transfer::default();
        transfer.cancel();
        let dir = tempfile::tempdir().unwrap();
        let result = download(
            "http://127.0.0.1:1/test.zip",
            dir.path(),
            &transfer,
            |_, _| {},
        );
        assert_eq!(result.unwrap_err(), CANCELLED);
        assert!(transfer.attach(&ureq::agent()).is_err());
    }

    #[test]
    fn cancellation_closes_stalled_response_and_allows_retry() {
        use std::{sync::mpsc, thread};
        for partial_body in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let original = dir.path().join("game.swf");
            fs::write(&original, b"old").unwrap();
            let transfer = Transfer::default();
            let server_socket = TcpListener::bind("127.0.0.1:0").unwrap();
            let url = format!("http://{}/client.zip", server_socket.local_addr().unwrap());
            let (ready, waiting) = mpsc::channel();
            let (finished, result) = mpsc::channel();
            thread::scope(|scope| {
                scope.spawn(move || {
                    let (mut client, _) = server_socket.accept().unwrap();
                    client
                        .set_read_timeout(Some(Duration::from_secs(3)))
                        .unwrap();
                    for line in BufReader::new(&client).lines() {
                        if line.unwrap().is_empty() {
                            break;
                        }
                    }
                    if partial_body {
                        client
                            .write_all(
                                b"HTTP/1.1 200 OK\r\nContent-Length: 3000\r\n\r\nPK\x03\x04test",
                            )
                            .unwrap();
                    }
                    ready.send(()).unwrap();
                    // Не отправляем остаток ответа. Сам клиент должен разорвать TCP.
                    let closed = client.read(&mut [0u8; 1]);
                    assert!(
                        matches!(closed, Ok(0))
                            || closed
                                .is_err_and(|e| e.kind() == std::io::ErrorKind::ConnectionReset)
                    );
                });
                scope.spawn(|| {
                    finished
                        .send(download(&url, dir.path(), &transfer, |_, _| {}))
                        .unwrap();
                });
                waiting.recv_timeout(Duration::from_secs(3)).unwrap();
                if partial_body {
                    let deadline = std::time::Instant::now() + Duration::from_secs(2);
                    while transfer.archive_progress().0 < 8 && std::time::Instant::now() < deadline
                    {
                        thread::sleep(Duration::from_millis(5));
                    }
                    assert_eq!(transfer.archive_progress(), (8, 3000));
                }
                transfer.cancel();
                assert!(
                    result
                        .recv_timeout(Duration::from_secs(1))
                        .unwrap()
                        .is_err()
                );
            });
            assert_eq!(fs::read(&original).unwrap(), b"old");
            let zip = zip_content(&[("game.swf", b"new")]);
            let base = server(vec![("/game.zip", zip)]);
            assert_eq!(
                download(
                    &format!("{base}/game.zip"),
                    dir.path(),
                    &Transfer::default(),
                    |_, _| {}
                ),
                Ok(1)
            );
            assert_eq!(fs::read(original).unwrap(), b"new");
        }
    }

    #[test]
    fn cancellation_stops_between_files() {
        let dir = tempfile::tempdir().unwrap();
        let transfer = Transfer::default();
        let zip = zip_content(&[("a", b"one"), ("b", b"two")]);
        let url = server(vec![("/game.zip", zip)]);
        let result = download(
            &format!("{url}/game.zip"),
            dir.path(),
            &transfer,
            |done, _| {
                if done == 1 {
                    transfer.cancel()
                }
            },
        );
        assert_eq!(result.unwrap_err(), CANCELLED);
        assert!(dir.path().join("a").exists());
        assert!(!dir.path().join("b").exists());
    }
}
