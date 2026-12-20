//! Запуск игровых SWF из загрузок без исполнения Windows-обёрток и сторонних скриптов.
use sha2::{Digest, Sha256};
use std::{
    env, fs,
    io::{self, Write},
    os::unix::fs::{DirBuilderExt, PermissionsExt, symlink},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::Mutex,
    thread,
    time::Duration,
};

const PROJECTOR_SHA256: &str = "703ce6b370027f69879ff6766a93ff356ed6ff141826259bf23b2388683c4821";

fn player_dir() -> Option<PathBuf> {
    let home = dirs::home_dir();
    [
        env::current_exe()
            .ok()
            .and_then(|exe| exe.parent().map(|dir| dir.join("FlashPlayer"))),
        home.as_ref()
            .map(|p| p.join("Projects/magic-classic-client/linux/FlashPlayer")),
        home.as_ref()
            .map(|p| p.join("Games/MagicQuest/FlashPlayer")),
        dirs::data_local_dir().map(|p| p.join("magic-launcher/FlashPlayer")),
    ]
    .into_iter()
    .flatten()
    .filter_map(|path| path.canonicalize().ok())
    .find(|path| {
        [
            "projector",
            "runtime/usr/lib/libphysical-keys.so",
            "fonts/fonts.conf",
        ]
        .iter()
        .all(|name| path.join(name).is_file())
    })
}

fn client_entry(id: &str, game: &Path) -> Option<(&'static str, &'static str)> {
    let title = match id {
        "world" => "Magic World",
        "reload" => "Magic Reload",
        "classic" => "Magic Classic",
        "quest" => "Magic Quest",
        _ => return None,
    };
    if ![
        "MagicStandalone.swf",
        "resources/filelist.xml",
        "resources/messages.js",
    ]
    .iter()
    .all(|name| game.join(name).is_file())
        || (id != "world" && !game.join("config.txt").is_file())
    {
        return None;
    }
    // В пакете Reload нет загрузчика. MagicStandalone у него сам читает config.txt.
    if id != "reload" && game.join("MagicLoader.swf").is_file() {
        Some((title, "MagicLoader.swf"))
    } else {
        Some((title, "MagicStandalone.swf"))
    }
}

pub fn available(id: &str, game_dir: &Path) -> bool {
    client_entry(id, game_dir).is_some() && player_dir().is_some()
}

fn link_asset(source: &Path, target: &Path) -> io::Result<()> {
    if target.is_symlink() {
        if fs::read_link(target)? == source {
            return Ok(());
        }
        fs::remove_file(target)?;
    }
    symlink(source, target)
}

// Формат Linux-проектора Flash: ELF, длина SWF, сигнатура и сам SWF.
fn prepare(root: &Path, player: &Path, game: &Path, id: &str, entry: &str) -> io::Result<PathBuf> {
    // Одновременно открытые окна читают свои старые inode после атомарной замены.
    static PREPARE: Mutex<()> = Mutex::new(());
    let _guard = PREPARE.lock().unwrap_or_else(|e| e.into_inner());
    let binary = fs::read(player.join("projector"))?;
    if format!("{:x}", Sha256::digest(&binary)) != PROJECTOR_SHA256 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Не прошла проверка Flash Projector",
        ));
    }
    let dir = root.join("client");
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&dir)?;
    let mut assets = vec!["resources", "MagicStandalone.swf", "config.txt"];
    if id == "quest" {
        assets.extend([
            "battlepass_frame.png",
            "battlepass_shanti.png",
            "battlepass_sounds",
            "battlepass_ui",
            "home03.png",
            "pve_challenges",
        ]);
    }
    for name in assets {
        let target = dir.join(name);
        let source = game.join(name);
        if source.exists() {
            link_asset(&source, &target)?;
        } else if target.is_symlink() {
            fs::remove_file(target)?;
        }
    }
    link_asset(player, &root.join("FlashPlayer"))?;
    // У штатного fonts.conf кэш задан относительно каталога плеера.
    fs::write(
        root.join("fonts.conf"),
        r#"<?xml version="1.0"?>
<fontconfig>
    <include ignore_missing="yes">/etc/fonts/fonts.conf</include>
    <dir prefix="relative">FlashPlayer/fonts</dir>
    <cachedir prefix="relative">home/.cache/fontconfig</cachedir>
</fontconfig>"#,
    )?;
    let profile = root.join("home/.macromedia/Flash_Player/#Security/FlashPlayerTrust");
    fs::create_dir_all(&profile)?;
    fs::write(profile.join("Magic.cfg"), format!("{}\n", dir.display()))?;

    let swf = fs::read(game.join(entry))?;
    if !matches!(swf.get(..3), Some(b"FWS" | b"CWS" | b"ZWS")) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("Неверный формат {entry}"),
        ));
    }
    let exe = dir.join(format!(".magic{id}"));
    let mut out = tempfile::NamedTempFile::new_in(&dir)?;
    out.write_all(&binary)?;
    out.write_all(&(swf.len() as u64).to_le_bytes())?;
    out.write_all(&[0x56, 0x34, 0x12, 0xfa, 0xff, 0xff, 0xff, 0xff])?;
    out.write_all(&swf)?;
    out.as_file()
        .set_permissions(fs::Permissions::from_mode(0o700))?;
    out.persist(&exe).map_err(|e| e.error)?;
    Ok(exe)
}

// Трогаем только окно запущенного процесса. Flash остаётся в оконном режиме.
fn window(child: &mut Child, title: &str) -> Result<(), String> {
    let pid = child.id();
    let hypr = env::var_os("WAYLAND_DISPLAY").is_some()
        && env::var_os("HYPRLAND_INSTANCE_SIGNATURE").is_some();
    for _ in 0..60 {
        thread::sleep(Duration::from_millis(100));
        if let Some(status) = child.try_wait().map_err(|e| e.to_string())? {
            return Err(format!("{title} завершился при запуске ({status})"));
        }
        // У search без позиционного шаблона xdotool считает set_window именем окна.
        let found = Command::new("xdotool")
            .args(["search", "--onlyvisible", "--pid", &pid.to_string()])
            .output()
            .ok()
            .filter(|o| o.status.success())
            .and_then(|o| {
                String::from_utf8_lossy(&o.stdout)
                    .lines()
                    .next()?
                    .parse::<u64>()
                    .ok()
            });
        if let Some(wid) = found {
            let _ = Command::new("xdotool")
                .args(["set_window", "--name", title, &wid.to_string()])
                .output();
        }
        if !hypr {
            if found.is_some() {
                return Ok(());
            }
            continue;
        }
        let Some(list) = Command::new("hyprctl")
            .args(["clients", "-j"])
            .output()
            .ok()
            .and_then(|o| serde_json::from_slice::<Vec<serde_json::Value>>(&o.stdout).ok())
        else {
            continue;
        };
        let Some(win) = list.iter().find(|w| w["pid"] == pid && w["mapped"] == true) else {
            continue;
        };
        if win["fullscreen"] != 2 {
            let cmd = format!(
                r#"hl.dispatch(hl.dsp.window.fullscreen_state({{window="pid:{pid}", internal=2, client=0, action="set", layout_aware=false}}))"#
            );
            let _ = Command::new("hyprctl").args(["eval", &cmd]).output();
        }
        return Ok(());
    }
    Err(format!("Не удалось подтвердить открытие окна {title}"))
}

pub fn launch(id: &str, game_dir: &Path) -> Result<(), String> {
    let (title, entry) = client_entry(id, game_dir).ok_or("Не найдены файлы клиента")?;
    let player = player_dir().ok_or("Не найден локальный Flash Player")?;
    let data = dirs::data_local_dir().ok_or("Недоступен каталог пользовательских данных")?;
    let profiles = data.join("magic-launcher/players");
    let game = game_dir.canonicalize().map_err(|e| e.to_string())?;
    if profiles.starts_with(&game)
        || game.starts_with(&profiles)
        || profiles.starts_with(&player)
        || player.starts_with(&profiles)
        || player.starts_with(&game)
        || game.starts_with(&player)
    {
        return Err("Для игры, профиля и плеера нужны отдельные папки".into());
    }
    // Смена каталога не перенаправляет ресурсы уже работающих окон.
    let key = format!("{:x}", Sha256::digest(game.as_os_str().as_encoded_bytes()));
    let root = profiles.join(id).join(&key[..16]);
    let exe = prepare(&root, &player, &game, id, entry).map_err(|e| format!("{title}: {e}"))?;
    let mut cmd = Command::new(&exe);
    cmd.current_dir(root.join("client"))
        .env("HOME", root.join("home"))
        .env("XDG_CONFIG_HOME", root.join("home/.config"))
        .env("XDG_DATA_HOME", root.join("home/.local/share"))
        .env("XDG_CACHE_HOME", root.join("home/.cache"))
        .env("XDG_STATE_HOME", root.join("home/.local/state"))
        .env("FONTCONFIG_FILE", root.join("fonts.conf"))
        .env("LD_LIBRARY_PATH", player.join("runtime/usr/lib"))
        .env("LD_PRELOAD", "libphysical-keys.so")
        .env("GDK_NATIVE_WINDOWS", "1")
        .env("MANGOHUD", "0")
        .stdin(Stdio::null());
    // Локальный mms.cfg отключает несовместимое с XWayland/Xvfb ускорение.
    // Библиотека для этого же плеера может быть установлена вместе с Classic или Quest.
    let libs = player.join("runtime/usr/lib");
    for (library, variable) in [
        ("libmagicclassic-config.so", "MAGICCLASSIC_FLASH_CONFIG"),
        ("libmagicquest-config.so", "MAGICQUEST_FLASH_CONFIG"),
    ] {
        if libs.join(library).is_file() && player.join("mms.cfg").is_file() {
            cmd.env(variable, player.join("mms.cfg"))
                .env("LD_PRELOAD", format!("{library}:libphysical-keys.so"));
            break;
        }
    }
    if player.join("alsa-game.conf").is_file()
        && player.join("alsa-pulse.conf").is_file()
        && ["/usr/lib", "/usr/lib64", "/usr/lib/x86_64-linux-gnu"]
            .iter()
            .any(|base| {
                Path::new(base)
                    .join("alsa-lib/libasound_module_pcm_pulse.so")
                    .is_file()
            })
        && env::var_os("ALSA_CONFIG_PATH").is_none()
        && Command::new("pactl")
            .arg("info")
            .output()
            .is_ok_and(|o| o.status.success())
    {
        cmd.env("ALSA_CONFIG_PATH", "../FlashPlayer/alsa-game.conf")
            .env("PULSE_LATENCY_MSEC", "100");
    }
    let mut child = cmd.spawn().map_err(|e| format!("{title}: {e}"))?;
    let result = window(&mut child, title);
    thread::spawn(move || {
        let _ = child.wait();
    });
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn client_entry_uses_only_game_data() {
        let temp = tempfile::tempdir().unwrap();
        let base = temp.path();
        fs::create_dir(base.join("resources")).unwrap();
        for file in [
            "MagicStandalone.swf",
            "resources/filelist.xml",
            "resources/messages.js",
            "start.sh",
        ] {
            fs::write(base.join(file), "fixture").unwrap();
        }
        assert!(client_entry("invalid", base).is_none());
        assert_eq!(
            client_entry("world", base).unwrap().1,
            "MagicStandalone.swf"
        );
        for id in ["classic", "quest", "reload"] {
            assert!(client_entry(id, base).is_none());
        }
        fs::write(base.join("config.txt"), "fixture").unwrap();
        for id in ["classic", "quest", "reload"] {
            assert_eq!(client_entry(id, base).unwrap().1, "MagicStandalone.swf");
        }
        fs::write(base.join("MagicLoader.swf"), "fixture").unwrap();
        for id in ["classic", "quest", "world"] {
            assert_eq!(client_entry(id, base).unwrap().1, "MagicLoader.swf");
        }
        assert_eq!(
            client_entry("reload", base).unwrap().1,
            "MagicStandalone.swf"
        );
        fs::remove_file(base.join("MagicStandalone.swf")).unwrap();
        assert!(client_entry("quest", base).is_none());
    }
}
