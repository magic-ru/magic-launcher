use serde::Serialize;
use std::collections::BTreeMap;
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::process::Command;

pub const IDS: [&str; 4] = ["classic", "quest", "reload", "world"];
type Folders = BTreeMap<String, PathBuf>;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Project {
    pub id: &'static str,
    pub game_dir: PathBuf,
    pub ready: bool,
    pub version: Option<String>,
    pub reason: Option<&'static str>,
}

impl Project {
    pub fn browser_play(&self) -> bool {
        self.id == "world" && !self.ready && self.reason != Some("installer")
    }
}

fn check_id(id: &str) -> Result<(), String> {
    IDS.contains(&id)
        .then_some(())
        .ok_or_else(|| "Неизвестный проект Magic".into())
}

fn config_file() -> Result<PathBuf, String> {
    dirs::config_dir()
        .map(|dir| dir.join("magic-launcher/projects.json"))
        .ok_or_else(|| "Не удалось определить папку настроек".into())
}

fn load_folders() -> Result<Folders, String> {
    let path = config_file()?;
    match fs::read(&path) {
        Ok(data) => serde_json::from_slice(&data).map_err(|e| format!("{}: {e}", path.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Folders::new()),
        Err(e) => Err(e.to_string()),
    }
}

// Для переносимой сборки клиенты располагаются рядом с программой, для cargo run
// — рядом с Cargo.toml. Не зашиваем в бинарник абсолютный путь к исходникам.
fn client_root(home: &Path) -> PathBuf {
    if let Ok(exe) = std::env::current_exe() {
        for parent in exe
            .ancestors()
            .skip(1)
            .take_while(|path| path.starts_with(home))
        {
            let clients = parent.join("clients");
            if clients.is_dir()
                && (Some(parent) == exe.parent()
                    || parent.join("Cargo.toml").is_file()
                        && parent.join("src/projects.rs").is_file())
            {
                return clients;
            }
        }
    }
    let renamed = home.join("Projects/magic-launcher/clients");
    if renamed.is_dir() {
        renamed
    } else {
        home.join("Projects/magic-world-launcher/clients")
    }
}

fn defaults(home: &Path, data: &Path) -> Folders {
    let clients = client_root(home);
    let reload = clients.join("reload");
    let world = data.join("MagicWorld");
    Folders::from([
        (
            "classic".into(),
            data.join("magic-launcher/clients/classic"),
        ),
        ("quest".into(), home.join("Games/MagicQuest")),
        (
            "world".into(),
            if !world.is_dir() && clients.join("world").is_dir() {
                clients.join("world")
            } else {
                world
            },
        ),
        (
            "reload".into(),
            if reload.is_dir() {
                reload
            } else {
                data.join("MagicReload")
            },
        ),
    ])
}

fn with_defaults(overrides: Folders) -> Folders {
    let mut folders = defaults(
        &dirs::home_dir().unwrap_or_default(),
        &dirs::data_local_dir().unwrap_or_default(),
    );
    folders.extend(overrides);
    folders
}

pub fn project_dir(id: &str) -> PathBuf {
    if !IDS.contains(&id) {
        return PathBuf::new();
    }
    with_defaults(load_folders().unwrap_or_default())
        .remove(id)
        .unwrap_or_default()
}

// Учитываем ссылки и в существующих родительских папках ещё не установленной игры.
fn resolved(dir: &Path) -> PathBuf {
    for parent in dir.ancestors() {
        if let Ok(real) = parent.canonicalize() {
            return real.join(dir.strip_prefix(parent).unwrap());
        }
    }
    dir.to_path_buf()
}

fn separate(dir: &Path, id: &str, dirs: &Folders) -> Result<(), String> {
    separate_with(dir, id, dirs, resolved)
}

fn separate_with<'a>(
    dir: &'a Path,
    id: &str,
    dirs: &'a Folders,
    mut resolve: impl FnMut(&'a Path) -> PathBuf,
) -> Result<(), String> {
    check_id(id)?;
    if !dir.is_absolute() || dir.components().any(|c| c == Component::ParentDir) {
        return Err("Выберите отдельную папку игры".into());
    }
    let dir = resolve(dir);
    if dir.parent().is_none() {
        return Err("Нельзя использовать корень диска как папку игры".into());
    }
    for other in IDS {
        if other == id {
            continue;
        }
        let other_dir = resolve(&dirs[other]);
        if dir.starts_with(&other_dir) || other_dir.starts_with(&dir) {
            return Err(format!("Эта папка пересекается с каталогом {other}"));
        }
    }
    Ok(())
}

fn check_location(dir: &Path, home: &Path, data: &Path) -> Result<(), String> {
    let bad = "Для установки нужна отдельная папка игры в домашнем каталоге";
    if !dir.is_absolute() || dir.components().any(|c| c == Component::ParentDir) {
        return Err(bad.into());
    }
    let private_data = data.join("magic-launcher");
    if dir == home
        || dir == data
        || dir == private_data
        || dir == private_data.join("clients")
        || dir.starts_with(private_data.join("players"))
        || dir.starts_with(private_data.join("FlashPlayer"))
        || dir == home.join("Games")
        || dir == home.join("Projects")
        || dir == client_root(home)
        || dir == home.join("Projects/magic-world-launcher/clients")
        || dir == home.join("Projects/magic-launcher/clients")
    {
        return Err(bad.into());
    }
    if !dir.starts_with(data) {
        let Ok(subdir) = dir.strip_prefix(home) else {
            return Err(bad.into());
        };
        if subdir
            .components()
            .next()
            .is_none_or(|part| part.as_os_str().to_string_lossy().starts_with('.'))
        {
            return Err(bad.into());
        }
    }
    for path in dir.ancestors() {
        match path.symlink_metadata() {
            Ok(meta) if !meta.is_dir() || meta.is_symlink() => {
                return Err(format!(
                    "Нельзя устанавливать в файл или ссылку: {}",
                    path.display()
                ));
            }
            Err(err) if err.kind() != std::io::ErrorKind::NotFound => return Err(err.to_string()),
            _ => {}
        }
    }
    Ok(())
}

// Штатный Linux-лаунчер Quest хранит плеер и скрипты в корне, а SWF,
// ресурсы и пользовательский config.txt читает только из client/.
fn quest_wrapper(id: &str, dir: &Path) -> bool {
    cfg!(target_os = "linux")
        && id == "quest"
        && dir.join("start.sh").is_file()
        && dir.join("FlashPlayer/projector").is_file()
}

fn files_dir(id: &str, root: &Path) -> PathBuf {
    // При ручной распаковке Windows-архива пользователь может выбрать родительскую папку.
    let nested = root.join("Magic Classic");
    if id == "classic"
        && !root.join("MagicStandalone.swf").is_file()
        && !nested.is_symlink()
        && nested.join("MagicStandalone.swf").is_file()
    {
        nested
    } else if quest_wrapper(id, root) {
        root.join("client")
    } else {
        root.to_path_buf()
    }
}

fn ignored_folder(root: &Path, name: &str) -> bool {
    fs::read_to_string(root.join(".gitignore")).is_ok_and(|text| {
        text.lines()
            .any(|line| line.trim().trim_start_matches('/') == name)
    })
}

pub struct Installation {
    pub root: PathBuf,
    pub files: PathBuf,
}

fn install_target(id: &str, dir: &Path, data: &Path) -> PathBuf {
    // При обновлении обёртки разрешён только исключённый из Git каталог client/.
    if dir.join(".git").exists() && !(quest_wrapper(id, dir) && ignored_folder(dir, "client/")) {
        data.join("magic-launcher/clients").join(id)
    } else {
        dir.to_path_buf()
    }
}

fn destination(id: &str, dirs: &Folders, home: &Path, data: &Path) -> Result<Installation, String> {
    check_id(id)?;
    let dir = &dirs[id];
    check_location(dir, home, data)?;
    let root = install_target(id, dir, data);
    separate(&root, id, dirs)?;
    let files = files_dir(id, &root);
    check_location(&files, home, data)?;
    let clients = client_root(home);
    for parent in files.ancestors().filter(|p| p.join(".git").exists()) {
        let ignored = (clients.parent() == Some(parent)
            && files.starts_with(&clients)
            && ignored_folder(parent, "clients/"))
            || (parent == root
                && files == root.join("client")
                && ignored_folder(parent, "client/"));
        if !ignored {
            return Err("Каталог загрузки находится внутри рабочего дерева Git".into());
        }
    }
    Ok(Installation { root, files })
}

pub fn install_dir(id: &str) -> Result<Installation, String> {
    let home = dirs::home_dir().ok_or("Недоступен домашний каталог")?;
    let data = dirs::data_local_dir().ok_or("Недоступен каталог данных")?;
    destination(id, &with_defaults(load_folders()?), &home, &data)
}

pub fn set_project_dir(id: &str, dir: PathBuf) -> Result<(), String> {
    let mut overrides = load_folders()?;
    separate(&dir, id, &with_defaults(overrides.clone()))?;
    if dir.exists() && !dir.is_dir() {
        return Err("Нужна папка игрового клиента".into());
    }
    overrides.insert(id.into(), dir);
    let path = config_file()?;
    let parent = path.parent().unwrap();
    fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    let mut tmp = tempfile::NamedTempFile::new_in(parent).map_err(|e| e.to_string())?;
    serde_json::to_writer_pretty(&mut tmp, &overrides).map_err(|e| e.to_string())?;
    tmp.persist(path).map(|_| ()).map_err(|e| e.to_string())
}

fn windows_client(id: &str, dir: &Path) -> Option<PathBuf> {
    let dir = if id == "classic" {
        files_dir(id, dir)
    } else {
        dir.to_owned()
    };
    let names: &[&str] = match id {
        "world" => &["Magic World.exe"],
        "quest" => &[
            "Magic Quest.exe",
            "MagicQuest.exe",
            "magic.ru.exe",
            "client/magic.ru.exe",
        ],
        "reload" => &["MagicReload.exe", "Magic Reload.exe"],
        "classic" => &["Magic Classic.exe", "flashplayer_11_sa.exe"],
        _ => return None,
    };
    names.iter().map(|name| dir.join(name)).find(|exe| {
        exe.is_file()
            && !exe.is_symlink()
            && (!exe.ends_with("flashplayer_11_sa.exe")
                || [
                    "MagicLoader.swf",
                    "MagicStandalone.swf",
                    "config.txt",
                    "resources/filelist.xml",
                ]
                .iter()
                .all(|asset| dir.join(asset).is_file()))
    })
}

#[cfg(target_os = "linux")]
fn local_script(id: &str, dir: &Path) -> Option<PathBuf> {
    use std::os::unix::fs::PermissionsExt;
    let (client, runtime) = match id {
        "classic" => (dir.to_path_buf(), dir.join("linux/FlashPlayer")),
        "quest" => (dir.join("client"), dir.join("FlashPlayer")),
        _ => return None,
    };
    let home = dirs::home_dir()?;
    let expected = if id == "classic" {
        home.join("Projects/magic-classic-client")
    } else {
        home.join("Games/MagicQuest")
    };
    if dir != expected || dir.is_symlink() {
        return None;
    }
    let path = dir.join("start.sh");
    let file = path.symlink_metadata().ok()?;
    // Запускать скрипты из каталога, собранного апдейтером World, нельзя.
    if !file.is_file()
        || file.permissions().mode() & 0o111 == 0
        || resolved(dir)
            .ancestors()
            .any(|d| d.join("local.md5").is_file())
        || !runtime.join("projector").is_file()
        || !runtime
            .join(format!("runtime/usr/lib/libmagic{id}-config.so"))
            .is_file()
        || ![
            "MagicLoader.swf",
            "MagicStandalone.swf",
            "config.txt",
            "resources/filelist.xml",
        ]
        .iter()
        .all(|asset| client.join(asset).is_file())
    {
        return None;
    }
    Some(path)
}

#[derive(Debug)]
enum Client {
    #[cfg(target_os = "linux")]
    Script(PathBuf),
    #[cfg(target_os = "linux")]
    Player(PathBuf),
    #[cfg(target_os = "linux")]
    AppImage(PathBuf),
    #[cfg(windows)]
    Windows(PathBuf),
    #[cfg(target_os = "macos")]
    App(PathBuf),
}

fn client(id: &str, dir: &Path) -> Result<Client, &'static str> {
    if !dir.is_dir() {
        return Err("missing");
    }
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::fs::PermissionsExt;
        if id == "world" {
            let path = dir.join("MagicWorld.AppImage");
            if path
                .symlink_metadata()
                .is_ok_and(|f| f.is_file() && f.permissions().mode() & 0o111 != 0)
            {
                return Ok(Client::AppImage(path));
            }
        }
        // Обе локальные обёртки запускают окно через compositor и импортируют
        // окружение рабочего стола. Под X11 открываем SWF на текущем DISPLAY.
        let hyprland = std::env::var_os("WAYLAND_DISPLAY").is_some()
            && std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE").is_some();
        if hyprland && let Some(script) = local_script(id, dir) {
            return Ok(Client::Script(script));
        }
        let files = files_dir(id, dir);
        if id != "world" && crate::linux_player::available(id, &files) {
            return Ok(Client::Player(files));
        }
    }
    #[cfg(target_os = "macos")]
    {
        let title = match id {
            "world" => "World",
            "quest" => "Quest",
            "reload" => "Reload",
            "classic" => "Classic",
            _ => return Err("incomplete"),
        };
        for name in [format!("Magic {title}.app"), format!("Magic{title}.app")] {
            let bundle = if dir.ends_with(&name) {
                dir.to_path_buf()
            } else {
                dir.join(name)
            };
            if bundle.join("Contents/Info.plist").is_file() {
                return Ok(Client::App(bundle));
            }
        }
    }
    // Старый World доходит только до чёрного окна. AppImage и .app
    // выше имеют приоритет, даже когда установлены рядом с файлами AIR.
    if id == "world" && dir.join("MagicStandalone.swf").is_file() {
        return Err(if installer(id, dir).is_some() {
            "installer"
        } else {
            "legacy-world"
        });
    }
    if let Some(_exe) = windows_client(id, dir) {
        #[cfg(windows)]
        return Ok(Client::Windows(_exe));
        #[cfg(not(windows))]
        return Err("windows");
    }
    if installer(id, dir).is_some() {
        return Err("installer");
    }
    Err("incomplete")
}

fn installer(id: &str, dir: &Path) -> Option<PathBuf> {
    if id != "world" {
        return None;
    }
    let name = match std::env::consts::OS {
        "windows" => "MagicWorldSetup.exe",
        "macos" => "MagicWorld.dmg",
        _ => return None,
    };
    let path = dir.join(name);
    (path.is_file() && !path.is_symlink()).then_some(path)
}

fn spawn(cmd: &mut Command) -> Result<(), String> {
    let mut child = cmd.spawn().map_err(|e| e.to_string())?;
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

pub fn open_installer(id: &str) -> Result<(), String> {
    check_id(id)?;
    let dirs = with_defaults(load_folders()?);
    let dir = &dirs[id];
    separate(dir, id, &dirs)?;
    let setup = installer(id, dir).ok_or("Установщик не найден")?;
    if cfg!(target_os = "macos") {
        spawn(Command::new("open").arg(setup))
    } else {
        spawn(Command::new(setup).current_dir(dir))
    }
}

fn client_version(dir: &Path) -> Option<String> {
    ["META-INF/AIR/application.xml", "game.xml"]
        .iter()
        .find_map(|file| {
            let text = fs::read_to_string(dir.join(file)).ok()?;
            let version = text
                .split_once("<versionNumber>")?
                .1
                .split_once("</versionNumber>")?
                .0
                .trim();
            (!version.is_empty()).then(|| version.to_owned())
        })
}

pub fn get_projects() -> Vec<Project> {
    let saved = load_folders();
    let valid = saved.is_ok();
    let dirs = with_defaults(saved.unwrap_or_default());
    // Каждый путь участвует в проверке каждого профиля. Результаты живут
    // только до конца этого обхода. При запуске и установке пути проверяем заново.
    let mut paths = BTreeMap::new();
    IDS.into_iter()
        .map(|id| {
            let dir = &dirs[id];
            let actual = if valid
                && separate_with(dir, id, &dirs, |path| {
                    paths.entry(path).or_insert_with(|| resolved(path)).clone()
                })
                .is_ok()
            {
                client(id, dir)
            } else {
                Err("incomplete")
            };
            let version = match &actual {
                // AppImage может лежать рядом со старой сборкой AIR другой версии.
                #[cfg(target_os = "linux")]
                Ok(Client::AppImage(_)) => None,
                _ => client_version(dir),
            };
            Project {
                id,
                game_dir: dir.clone(),
                ready: actual.is_ok(),
                version,
                reason: actual.err(),
            }
        })
        .collect()
}

pub fn open_project_dir(id: &str) -> Result<(), String> {
    check_id(id)?;
    let dir = &with_defaults(load_folders()?)[id];
    if !dir.is_absolute() || !dir.is_dir() {
        return Err("Папка игры не найдена".into());
    }
    let opener = if cfg!(windows) {
        "explorer"
    } else if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    spawn(Command::new(opener).arg(dir))
}

// У каждого нажатия свой процесс. При повторном запуске не закрываем другие окна.
pub fn launch_project(id: &str) -> Result<(), String> {
    check_id(id)?;
    let dirs = with_defaults(load_folders()?);
    let dir = &dirs[id];
    separate(dir, id, &dirs)?;
    match client(id, dir).map_err(str::to_owned)? {
        #[cfg(target_os = "linux")]
        Client::Player(files) => crate::linux_player::launch(id, &files),
        #[cfg(target_os = "linux")]
        Client::AppImage(path) => {
            let mut command = Command::new(path);
            command.current_dir(dir);
            if !Path::new("/dev/fuse").exists() {
                command.env("APPIMAGE_EXTRACT_AND_RUN", "1");
            }
            let mut child = command.spawn().map_err(|e| e.to_string())?;
            // AppImage может завершиться сразу, например при отказе FUSE.
            for _ in 0..10 {
                std::thread::sleep(std::time::Duration::from_millis(100));
                if let Some(status) = child.try_wait().map_err(|e| e.to_string())? {
                    return if status.success() {
                        Ok(())
                    } else {
                        Err(format!("Не удалось открыть Magic World ({status})"))
                    };
                }
            }
            std::thread::spawn(move || {
                let _ = child.wait();
            });
            Ok(())
        }
        #[cfg(target_os = "linux")]
        Client::Script(script) => {
            let output = Command::new(script)
                .current_dir(dir)
                .output()
                .map_err(|e| e.to_string())?;
            if !output.status.success() {
                let message = String::from_utf8_lossy(&output.stderr);
                return Err(message
                    .lines()
                    .last()
                    .unwrap_or("Не удалось запустить игру")
                    .to_owned());
            }
            Ok(())
        }
        #[cfg(windows)]
        Client::Windows(exe) => {
            let mut cmd = Command::new(&exe);
            if exe.ends_with("flashplayer_11_sa.exe") {
                cmd.arg(exe.with_file_name("MagicLoader.swf"));
            }
            spawn(cmd.current_dir(exe.parent().unwrap()))
        }
        #[cfg(target_os = "macos")]
        Client::App(bundle) => spawn(Command::new("open").arg("-n").arg(bundle)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    fn scratch() -> TempDir {
        tempfile::tempdir_in(env!("CARGO_MANIFEST_DIR")).unwrap()
    }

    #[test]
    fn four_distinct_defaults_and_reload_fallback() {
        let home = scratch();
        let data = home.path().join("data");
        let before = defaults(home.path(), &data);
        assert_eq!(before.len(), IDS.len());
        assert_eq!(before["world"], data.join("MagicWorld"));
        assert_eq!(before["reload"], data.join("MagicReload"));
        assert_eq!(
            before["classic"],
            data.join("magic-launcher/clients/classic")
        );
        let repo = home
            .path()
            .join("Projects/magic-world-launcher/clients/reload");
        fs::create_dir_all(&repo).unwrap();
        let dirs = defaults(home.path(), &data);
        assert_eq!(dirs["reload"], repo);
        let renamed = home.path().join("Projects/magic-launcher");
        fs::rename(home.path().join("Projects/magic-world-launcher"), &renamed).unwrap();
        let world = renamed.join("clients/world");
        fs::create_dir_all(&world).unwrap();
        let moved = defaults(home.path(), &data);
        assert_eq!(moved["world"], world);
        assert_eq!(moved["reload"], renamed.join("clients/reload"));
        fs::create_dir_all(data.join("MagicWorld")).unwrap();
        assert_eq!(
            defaults(home.path(), &data)["world"],
            data.join("MagicWorld")
        );
        for id in IDS {
            assert!(separate(&dirs[id], id, &dirs).is_ok());
        }
    }

    #[test]
    fn reject_unknown_nested_and_shared_folders() {
        let home = scratch();
        let dirs = defaults(home.path(), &home.path().join("data"));
        assert!(separate(&dirs["world"], "unknown", &dirs).is_err());
        assert!(separate(&dirs["quest"], "world", &dirs).is_err());
        assert!(separate(&dirs["quest"].join("client"), "world", &dirs).is_err());
        assert!(separate(dirs["classic"].parent().unwrap(), "reload", &dirs).is_err());
        assert!(separate(Path::new("../client"), "classic", &dirs).is_err());
    }

    #[test]
    fn forbid_installing_into_broad_and_system_paths() {
        let home = scratch();
        let data = home.path().join(".local/share");
        for name in [
            "",
            "Games",
            "Projects",
            ".config",
            ".ssh",
            "Games/../other",
            "Projects/magic-world-launcher/clients",
        ] {
            assert!(check_location(&home.path().join(name), home.path(), &data).is_err());
        }
        assert!(check_location(&data, home.path(), &data).is_err());
        assert!(check_location(&data.join("MagicWorld"), home.path(), &data).is_ok());
        assert!(check_location(Path::new("/usr"), home.path(), &data).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn reject_symlinked_parents_even_before_install() {
        let home = scratch();
        let data = home.path().join("data");
        let dirs = defaults(home.path(), &data);
        fs::create_dir_all(&dirs["quest"]).unwrap();
        let alias = home.path().join("alias");
        std::os::unix::fs::symlink(&dirs["quest"], &alias).unwrap();
        let sub = alias.join("client");
        assert!(check_location(&sub, home.path(), &data).is_err());
        assert!(separate(&sub, "classic", &dirs).is_err());
    }

    #[test]
    fn downloads_never_overwrite_a_checkout() {
        let home = scratch();
        let data = home.path().join("data");
        let mut dirs = defaults(home.path(), &data);
        dirs.insert(
            "classic".into(),
            home.path().join("Projects/magic-classic-client"),
        );
        for id in ["classic", "quest"] {
            let dir = &dirs[id];
            fs::create_dir_all(dir.join(".git")).unwrap();
            assert_eq!(
                install_target(id, dir, &data),
                data.join("magic-launcher/clients").join(id)
            );
        }
        let mut nested = dirs.clone();
        nested.insert("classic".into(), dirs["classic"].join("nested"));
        assert!(destination("classic", &nested, home.path(), &data).is_err());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn quest_updates_the_data_used_by_its_wrapper() {
        let home = tempfile::tempdir().unwrap();
        let data = home.path().join("data");
        let dirs = defaults(home.path(), &data);
        let root = &dirs["quest"];
        let client = root.join("client");
        // Обычная установка без обёртки остаётся плоской.
        assert_eq!(
            destination("quest", &dirs, home.path(), &data)
                .unwrap()
                .files,
            *root
        );
        fs::create_dir_all(root.join("FlashPlayer")).unwrap();
        fs::write(root.join("start.sh"), b"").unwrap();
        fs::write(root.join("FlashPlayer/projector"), b"").unwrap();
        assert_eq!(
            destination("quest", &dirs, home.path(), &data)
                .unwrap()
                .files,
            client
        );
        fs::create_dir(root.join(".git")).unwrap();
        // Без явного исключения исходники защищены.
        assert_eq!(
            destination("quest", &dirs, home.path(), &data)
                .unwrap()
                .root,
            data.join("magic-launcher/clients/quest")
        );
        fs::write(root.join(".gitignore"), "/client/\n").unwrap();
        let install = destination("quest", &dirs, home.path(), &data).unwrap();
        assert_eq!(install.root, *root);
        assert_eq!(install.files, client);
        std::os::unix::fs::symlink(&data, &client).unwrap();
        assert!(destination("quest", &dirs, home.path(), &data).is_err());
    }

    #[test]
    fn read_version_from_air_or_project() {
        let root = scratch();
        let path = root.path();
        assert_eq!(client_version(path), None);
        fs::write(
            path.join("game.xml"),
            "<versionNumber> 1.0 </versionNumber>",
        )
        .unwrap();
        assert_eq!(client_version(path).as_deref(), Some("1.0"));
        fs::create_dir_all(path.join("META-INF/AIR")).unwrap();
        fs::write(
            path.join("META-INF/AIR/application.xml"),
            "<versionNumber>2.0</versionNumber>",
        )
        .unwrap();
        assert_eq!(client_version(path).as_deref(), Some("2.0"));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn legacy_world_uses_browser_until_appimage_is_installed() {
        use std::os::unix::fs::PermissionsExt;
        let temp = scratch();
        let dir = temp.path();
        fs::create_dir_all(dir.join("META-INF/AIR")).unwrap();
        fs::write(
            dir.join("META-INF/AIR/application.xml"),
            "<versionNumber>1.0.1</versionNumber>",
        )
        .unwrap();
        fs::create_dir(dir.join("resources")).unwrap();
        for file in [
            "Magic World.exe",
            "MagicLoader.swf",
            "MagicStandalone.swf",
            "resources/filelist.xml",
            "resources/messages.js",
        ] {
            fs::write(dir.join(file), "old").unwrap();
        }
        assert_eq!(client("world", dir).unwrap_err(), "legacy-world");
        let app = dir.join("MagicWorld.AppImage");
        fs::write(&app, b"app").unwrap();
        fs::set_permissions(&app, fs::Permissions::from_mode(0o755)).unwrap();
        assert!(matches!(client("world", dir), Ok(Client::AppImage(path)) if path == app));
        fs::remove_file(app).unwrap();
        assert_eq!(client("world", dir).unwrap_err(), "legacy-world");
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn only_world_can_use_the_official_appimage() {
        use std::os::unix::fs::PermissionsExt;
        let root = scratch();
        let path = root.path();
        let app = path.join("MagicWorld.AppImage");
        fs::write(path.join("Magic World.exe"), b"").unwrap();
        assert_eq!(client("world", path).unwrap_err(), "windows");
        fs::write(&app, b"").unwrap();
        fs::set_permissions(&app, fs::Permissions::from_mode(0o755)).unwrap();
        assert!(matches!(client("world", path), Ok(Client::AppImage(_))));
        for id in ["classic", "quest", "reload"] {
            assert!(client(id, path).is_err());
        }
    }

    #[test]
    fn world_is_playable_without_local_files_or_with_only_flash() {
        let mut game = Project {
            id: "world",
            game_dir: PathBuf::new(),
            ready: false,
            version: None,
            reason: Some("missing"),
        };
        assert!(game.browser_play());
        game.reason = Some("legacy-world");
        assert!(game.browser_play());
        game.ready = true;
        assert!(!game.browser_play());
        game.ready = false;
        game.id = "quest";
        assert!(!game.browser_play());
    }

    #[test]
    fn windows_clients_are_not_interchangeable() {
        let root = scratch();
        let path = root.path();
        fs::create_dir(path.join("client")).unwrap();
        fs::write(path.join("client/magic.ru.exe"), b"").unwrap();
        assert_eq!(
            windows_client("quest", path),
            Some(path.join("client/magic.ru.exe"))
        );
        for id in ["world", "classic", "reload"] {
            assert!(windows_client(id, path).is_none());
        }
    }

    #[test]
    fn classic_loader_is_found_in_root_or_single_zip_wrapper() {
        let root = scratch();
        let write_client = |dir: &Path| {
            fs::create_dir_all(dir.join("resources")).unwrap();
            for file in [
                "MagicLoader.swf",
                "MagicStandalone.swf",
                "config.txt",
                "resources/filelist.xml",
            ] {
                fs::write(dir.join(file), b"fixture").unwrap();
            }
        };
        let wrapped = root.path().join("Magic Classic");
        write_client(&wrapped);
        fs::write(wrapped.join("flashplayer_11_sa.exe"), b"fixture").unwrap();
        assert_eq!(files_dir("classic", root.path()), wrapped);
        assert_eq!(
            windows_client("classic", root.path()),
            Some(wrapped.join("flashplayer_11_sa.exe"))
        );
        write_client(root.path());
        assert_eq!(files_dir("classic", root.path()), root.path());
        assert!(windows_client("classic", root.path()).is_none());
    }
}
