//! Сайт World может отдавать старый установщик. Берём выпуск из того же
//! канала, что и electron-updater самого клиента.
use crate::download::{self, Transfer};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use sha2::{Digest, Sha512};
use std::fs;
use std::io::{Read, Write};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

const UPDATES: &str = "https://play.magic-world.life/desktop-updates/";
const LINUX: &str = "linux-x86_64.AppImage";
const WINDOWS: &str = "win-x64.exe";

struct Package {
    website: &'static str,
    local_name: &'static str,
    manifest: &'static str,
    suffix: &'static str,
}

const PACKAGE: Package = if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
    Package {
        website: "https://magic-world.life/download.php?p=Linux",
        local_name: "MagicWorld.AppImage",
        manifest: "latest-linux.yml",
        suffix: LINUX,
    }
} else if cfg!(target_os = "windows") {
    Package {
        website: "https://magic-world.life/download.php?p=Windows",
        local_name: "MagicWorldSetup.exe",
        manifest: "latest.yml",
        suffix: WINDOWS,
    }
} else {
    Package {
        website: "",
        local_name: "",
        manifest: "",
        suffix: "",
    }
};

pub fn official_url() -> &'static str {
    PACKAGE.website
}

struct Release {
    name: String,
    length: u64,
    digest: [u8; 64],
}

const INVALID: &str = "Некорректный манифест обновлений Magic World";

// Узкий формат latest*.yml у electron-updater. В списке files может быть
// ещё и DEB. Читаем размер и хеш из одного блока, URL строим сами.
fn release(text: &str, suffix: &str) -> Result<Release, String> {
    let version = text
        .lines()
        .find_map(|s| s.strip_prefix("version: "))
        .ok_or(INVALID)?;
    if version.split('.').count() != 3
        || !version
            .split('.')
            .all(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
    {
        return Err(INVALID.into());
    }
    let name = format!("Magic-{version}-{suffix}");
    let mut lines = text.lines().skip_while(|line| *line != "files:").peekable();
    lines.next();
    while let Some(line) = lines.next() {
        let Some(file) = line.strip_prefix("  - url: ") else {
            break;
        };
        let mut length = None;
        let mut digest = None;
        while let Some(field) = lines.next_if(|s| s.starts_with("    ")) {
            if let Some(size) = field.strip_prefix("    size: ") {
                length = Some(size.parse::<u64>().map_err(|_| INVALID)?);
            }
            if let Some(hash) = field.strip_prefix("    sha512: ") {
                digest = Some(
                    STANDARD
                        .decode(hash)
                        .map_err(|_| INVALID)?
                        .try_into()
                        .map_err(|_| INVALID)?,
                );
            }
        }
        if file == name {
            let length = length
                .filter(|n| (1024 * 1024..=2_147_483_648).contains(n))
                .ok_or(INVALID)?;
            return Ok(Release {
                name,
                length,
                digest: digest.ok_or(INVALID)?,
            });
        }
    }
    Err(INVALID.into())
}

fn check_cancel(cancel: &AtomicBool) -> Result<(), String> {
    if cancel.load(Ordering::Relaxed) {
        return Err("Загрузка отменена".into());
    }
    Ok(())
}

fn current(path: &Path, release: &Release, cancel: &AtomicBool) -> Result<bool, String> {
    let meta = match path.symlink_metadata() {
        Ok(meta) if meta.is_file() => meta,
        Ok(_) => return Err("Путь клиента World занят каталогом или ссылкой".into()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(e.to_string()),
    };
    if meta.len() != release.length {
        return Ok(false);
    }
    let mut file = fs::File::open(path).map_err(|e| e.to_string())?;
    let mut hash = Sha512::new();
    let mut buf = [0; 64 * 1024];
    loop {
        check_cancel(cancel)?;
        let n = file.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        hash.update(&buf[..n]);
    }
    if <[u8; 64]>::from(hash.finalize()) != release.digest {
        return Ok(false);
    }
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::fs::PermissionsExt;
        if meta.permissions().mode() & 0o111 == 0 {
            check_cancel(cancel)?;
            file.set_permissions(fs::Permissions::from_mode(0o755))
                .map_err(|e| e.to_string())?;
        }
    }
    Ok(true)
}

fn install(
    dir: &Path,
    mut body: impl Read,
    release: &Release,
    cancel: &AtomicBool,
    progress: impl Fn(usize, usize),
) -> Result<usize, String> {
    check_cancel(cancel)?;
    let mut header = [0u8; 12];
    body.read_exact(&mut header).map_err(|e| e.to_string())?;
    let valid = if cfg!(target_os = "windows") {
        header.starts_with(b"MZ")
    } else {
        header.starts_with(b"\x7fELF\x02\x01") && &header[8..11] == b"AI\x02"
    };
    if !valid {
        return Err("Вместо клиента Magic World получен файл другого формата".into());
    }

    fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let mut out = tempfile::NamedTempFile::new_in(dir).map_err(|e| e.to_string())?;
    out.write_all(&header).map_err(|e| e.to_string())?;
    let mut hash = Sha512::new();
    hash.update(header);
    let mut received = header.len() as u64;
    let mut last = 0;
    progress(0, 100);
    let mut buf = [0u8; 64 * 1024];
    loop {
        check_cancel(cancel)?;
        let n = body.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        received += n as u64;
        if received > release.length {
            break;
        }
        hash.update(&buf[..n]);
        out.write_all(&buf[..n]).map_err(|e| e.to_string())?;
        let percent = (received * 100 / release.length).min(99) as usize;
        if percent != last {
            progress(percent, 100);
            last = percent;
        }
    }
    if received != release.length {
        return Err("Размер загрузки отличается от заявленного сервером".into());
    }
    if <[u8; 64]>::from(hash.finalize()) != release.digest {
        return Err("Не совпала контрольная сумма SHA-512 клиента World".into());
    }

    #[cfg(target_os = "linux")]
    {
        use std::os::unix::fs::PermissionsExt;
        out.as_file()
            .set_permissions(fs::Permissions::from_mode(0o755))
            .map_err(|e| e.to_string())?;
    }
    out.as_file().sync_all().map_err(|e| e.to_string())?;
    check_cancel(cancel)?;
    out.persist(dir.join(PACKAGE.local_name))
        .map_err(|e| e.error.to_string())?;
    progress(100, 100);
    Ok(1)
}

fn get(
    agent: &ureq::Agent,
    file: &str,
    timeout: u64,
    transfer: &Transfer,
) -> Result<ureq::http::Response<ureq::Body>, String> {
    check_cancel(&transfer.cancelled)?;
    let response = agent
        .get(format!("{UPDATES}{file}"))
        .header("Accept-Encoding", "identity")
        .config()
        .timeout_global(Some(Duration::from_secs(timeout)))
        .build()
        .call()
        .map_err(|e| {
            transfer.mark_unavailable();
            download::connection_error(e)
        })?;
    if response.status() != 200 {
        transfer.mark_unavailable();
        return Err(format!("Magic World: HTTP {}", response.status()));
    }
    Ok(response)
}

fn latest(transfer: &Transfer) -> Result<(ureq::Agent, Release), String> {
    if official_url().is_empty() {
        return Err("У Magic World нет официального пакета для этой платформы".into());
    }
    let agent = ureq::Agent::config_builder()
        .https_only(true)
        .max_redirects(0)
        .timeout_resolve(Some(Duration::from_secs(5)))
        .timeout_connect(Some(Duration::from_secs(6)))
        .timeout_per_read(Some(Duration::from_secs(20)))
        .timeout_recv_response(Some(Duration::from_secs(30)))
        .build()
        .new_agent();
    transfer.attach(&agent)?;
    let text = get(&agent, PACKAGE.manifest, 6, transfer)?
        .body_mut()
        .with_config()
        .limit(65536)
        .read_to_string()
        .map_err(|e| {
            transfer.mark_unavailable();
            e.to_string()
        })?;
    let release = release(&text, PACKAGE.suffix)?;
    Ok((agent, release))
}

pub fn available() -> bool {
    latest(&Transfer::default()).is_ok()
}

pub fn fetch(
    dir: &Path,
    transfer: &Transfer,
    progress: impl Fn(usize, usize) + Sync,
) -> Result<usize, String> {
    let (agent, release) = latest(transfer)?;
    if current(&dir.join(PACKAGE.local_name), &release, &transfer.cancelled)? {
        return Ok(0);
    }
    let mut response = get(&agent, &release.name, 900, transfer)?;
    if response
        .body()
        .content_length()
        .is_some_and(|size| size != release.length)
    {
        return Err("Сервер World сообщил другой размер пакета".into());
    }
    install(
        dir,
        response.body_mut().as_reader(),
        &release,
        &transfer.cancelled,
        progress,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selects_matching_file_instead_of_deb() {
        for suffix in [LINUX, WINDOWS] {
            let name = format!("Magic-1.0.3-{suffix}");
            let hash = STANDARD.encode([1u8; 64]);
            let text = format!(
                "version: 1.0.3\nfiles:\n  - url: app.deb\n    sha512: {hash}\n    size: 1111111\n  - url: {name}\n    sha512: {hash}\n    size: 125822940\npath: {name}\nsha512: {hash}"
            );
            let result = release(&text, suffix).unwrap();
            assert_eq!(result.name, name);
            assert_eq!(result.length, 125822940);
            assert_eq!(result.digest, [1; 64]);
            for invalid in [
                text.replace(&name, "https://external.example/file"),
                text.replace(&name, "../client"),
                text.replace("125822940", "0"),
                text.replace(&hash, "AAAA"),
                text.replace("    sha512: ", "    other: "),
            ] {
                assert!(release(&invalid, suffix).is_err());
            }
        }
    }

    #[cfg(any(
        target_os = "windows",
        all(target_os = "linux", target_arch = "x86_64")
    ))]
    #[test]
    fn failed_or_cancelled_download_keeps_previous_file() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join(PACKAGE.local_name);
        fs::write(&file, b"old").unwrap();
        let cancel = AtomicBool::new(false);
        let mut data = vec![0u8; 1024 * 1024];
        if cfg!(target_os = "windows") {
            data[..2].copy_from_slice(b"MZ");
        } else {
            data[..11].copy_from_slice(b"\x7fELF\x02\x01\x01\x00AI\x02");
        }
        let info = Release {
            name: "sample".into(),
            length: data.len() as u64,
            digest: Sha512::digest(&data).into(),
        };
        assert!(!current(&file, &info, &cancel).unwrap());
        assert!(
            install(
                dir.path(),
                b"<html>not an app".as_slice(),
                &info,
                &cancel,
                |_, _| {}
            )
            .is_err()
        );
        assert!(install(dir.path(), &data[..99], &info, &cancel, |_, _| {}).is_err());
        assert!(
            install(dir.path(), data.as_slice(), &info, &cancel, |p, _| {
                if p > 0 {
                    cancel.store(true, Ordering::Relaxed)
                }
            })
            .is_err()
        );
        cancel.store(false, Ordering::Relaxed);
        data[400] ^= 1;
        assert!(
            install(dir.path(), data.as_slice(), &info, &cancel, |_, _| {})
                .unwrap_err()
                .contains("SHA-512")
        );
        assert_eq!(fs::read(&file).unwrap(), b"old");
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
        data[400] ^= 1;
        assert_eq!(
            install(dir.path(), data.as_slice(), &info, &cancel, |_, _| {}),
            Ok(1)
        );
        assert_eq!(fs::read(&file).unwrap(), data);
        assert!(current(&file, &info, &cancel).unwrap());
        data[400] ^= 1;
        fs::write(&file, &data).unwrap();
        assert!(!current(&file, &info, &cancel).unwrap());
    }

    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    #[test]
    #[ignore = "скачивает официальный AppImage в тестовый каталог, не запускает его"]
    fn live_world_update_then_recheck() {
        assert!(available());
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(fetch(dir.path(), &Transfer::default(), |_, _| {}), Ok(1));
        assert_eq!(
            fetch(dir.path(), &Transfer::default(), |_, _| panic!(
                "повторная загрузка"
            )),
            Ok(0)
        );
    }
}
