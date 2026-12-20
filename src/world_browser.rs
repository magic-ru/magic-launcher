//! Запускаем официальную игру в окне системного браузера без встроенного WebView.
use std::process::{Command, Stdio};
use std::time::Duration;

pub const PLAY_URL: &str = "https://play.magic-world.life/";

#[cfg(target_os = "linux")]
fn linux_window(desktop: &str) -> Option<Command> {
    // Только известные программы. Значение из настроек не исполняется как команда.
    let program = match desktop.trim().strip_suffix(".desktop")? {
        "chromium" | "chromium-browser" => "chromium",
        "google-chrome" | "google-chrome-stable" => "google-chrome-stable",
        "brave" | "brave-browser" => "brave-browser",
        "microsoft-edge" | "microsoft-edge-stable" => "microsoft-edge-stable",
        "vivaldi" | "vivaldi-stable" => "vivaldi",
        "firefox" | "org.mozilla.firefox" => "firefox",
        _ => return None,
    };
    Some(browser_command(program, program == "firefox"))
}

#[cfg(any(target_os = "linux", windows))]
fn browser_command(program: impl AsRef<std::ffi::OsStr>, firefox: bool) -> Command {
    let mut command = Command::new(program);
    if firefox {
        command.args(["--new-window", PLAY_URL]);
    } else {
        command.arg(format!("--app={PLAY_URL}"));
    }
    command
}

#[cfg(target_os = "linux")]
fn window() -> Option<Command> {
    let output = Command::new("xdg-settings")
        .args(["get", "default-web-browser"])
        .output()
        .ok()?;
    let desktop = String::from_utf8(output.stdout).ok()?;
    if desktop.trim() == "omarchy-browser.desktop" {
        let browser = Command::new("omarchy-cmd-default-browser").output().ok()?;
        return linux_window(std::str::from_utf8(&browser.stdout).ok()?);
    }
    linux_window(&desktop)
}

#[cfg(windows)]
fn window() -> Option<Command> {
    use std::os::windows::process::CommandExt;
    let output = Command::new("reg.exe")
        .creation_flags(0x08000000)
        .args([
            "query",
            r"HKCU\Software\Microsoft\Windows\Shell\Associations\UrlAssociations\https\UserChoice",
            "/v",
            "ProgId",
        ])
        .output()
        .ok()?;
    let value = String::from_utf8_lossy(&output.stdout);
    let id = value.split_whitespace().last()?;
    let exe = if id.starts_with("ChromeHTML") {
        r"Google\Chrome\Application\chrome.exe"
    } else if id.starts_with("MSEdgeHTM") {
        r"Microsoft\Edge\Application\msedge.exe"
    } else if id.starts_with("FirefoxURL") {
        r"Mozilla Firefox\firefox.exe"
    } else if id.starts_with("BraveHTML") {
        r"BraveSoftware\Brave-Browser\Application\brave.exe"
    } else {
        return None;
    };
    let path = ["ProgramFiles", "ProgramFiles(x86)", "LOCALAPPDATA"]
        .into_iter()
        .filter_map(std::env::var_os)
        .map(|root| std::path::PathBuf::from(root).join(exe))
        .find(|path| path.is_file())?;
    Some(browser_command(path, id.starts_with("FirefoxURL")))
}

#[cfg(target_os = "macos")]
fn window() -> Option<Command> {
    let mut command = Command::new("/usr/bin/open");
    command.args(["-n", PLAY_URL]);
    Some(command)
}

#[cfg(not(any(target_os = "linux", windows, target_os = "macos")))]
fn window() -> Option<Command> {
    None
}

// Браузер может передать URL уже работающему процессу и сразу завершиться.
pub fn open_window() -> bool {
    let Some(mut command) = window() else {
        return false;
    };
    let Ok(mut child) = command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
    else {
        return false;
    };
    for _ in 0..15 {
        std::thread::sleep(Duration::from_millis(50));
        match child.try_wait() {
            Ok(Some(status)) => return status.success(),
            Ok(None) => (),
            Err(_) => return false,
        }
    }
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    true
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    #[test]
    fn use_a_game_window_or_fall_back_to_the_system() {
        let app = linux_window("chromium.desktop\n").unwrap();
        assert_eq!(app.get_program(), "chromium");
        assert_eq!(
            app.get_args().collect::<Vec<_>>(),
            ["--app=https://play.magic-world.life/"]
        );
        let firefox = linux_window("firefox.desktop").unwrap();
        assert_eq!(
            firefox.get_args().collect::<Vec<_>>(),
            ["--new-window", PLAY_URL]
        );
        assert!(linux_window("other.desktop").is_none());
        assert!(linux_window("chromium --foo.desktop").is_none());
    }
}
