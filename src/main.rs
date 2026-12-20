#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]
mod availability;
mod covers;
mod download;
mod feeds;
mod interface;
#[cfg(target_os = "linux")]
mod linux_player;
mod news;
mod online;
mod projects;
mod settings;
mod url_input;
mod world;
mod world_browser;
use interface::Page;

use gpui::{prelude::*, *};
use projects::Project;
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs,
    path::PathBuf,
    sync::{Arc, mpsc},
    time::Duration,
};
use url_input::UrlInput;

const INK: u32 = 0x100f12;
const PANEL: u32 = 0x1c1a1d;
const PAPER: u32 = 0xfff3dc;
const GOLD: u32 = 0xefb85d;
const MUTED: u32 = 0xbeb5a9;
const FRAME: u32 = 0x4c3f31;
const TITLES: [&str; 4] = ["Classic", "Quest", "Reload", "World"];
const ART: [&[u8]; 4] = [
    include_bytes!(concat!(env!("OUT_DIR"), "/cover-3.jpg")),
    include_bytes!(concat!(env!("OUT_DIR"), "/port.jpg")),
    include_bytes!(concat!(env!("OUT_DIR"), "/cover-2.jpg")),
    include_bytes!(concat!(env!("OUT_DIR"), "/cover-4.jpg")),
];

fn source(id: &str) -> &'static str {
    match id {
        "world" => world::official_url(),
        "quest" => "https://api.magic-quest.ru/game/update.js",
        "classic" => "https://support.muted.top/magic/magic-classic.zip",
        "reload" => "https://magic-reload.ru/MagicReloadClient.zip",
        _ => "",
    }
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct Preferences {
    sources: BTreeMap<String, String>,
    online_endpoints: BTreeMap<String, String>,
}

impl Preferences {
    fn path() -> Option<PathBuf> {
        Some(dirs::config_dir()?.join("magic-launcher/launcher.json"))
    }
    fn load() -> Self {
        let mut prefs: Self = Self::path()
            .and_then(|p| fs::read(p).ok())
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        prefs.migrate_classic_source();
        prefs
    }
    fn url(&self, id: &str) -> String {
        self.sources
            .get(id)
            .cloned()
            .unwrap_or_else(|| source(id).to_string())
    }
    fn online_url(&self, id: &str) -> &str {
        self.online_endpoints
            .get(id)
            .map(String::as_str)
            .unwrap_or_else(|| online::default_url(id))
    }
    fn migrate_classic_source(&mut self) {
        const OLD: &str = "http://127.0.0.1:5173/download/magic-classic.zip";
        if self.sources.get("classic").is_some_and(|url| url == OLD) {
            self.sources.remove("classic");
        }
    }
    fn set_online_url(&mut self, id: &str, value: &str) -> Result<(), String> {
        let value = value.trim();
        if value.is_empty() || value == online::default_url(id) {
            self.online_endpoints.remove(id);
        } else {
            online::validate(value)?;
            self.online_endpoints.insert(id.into(), value.into());
        }
        Ok(())
    }
    fn save(&self) -> Result<(), String> {
        let file = Self::path().ok_or("Недоступен каталог настроек")?;
        let root = file.parent().unwrap();
        fs::create_dir_all(root).map_err(|e| e.to_string())?;
        let tmp = tempfile::NamedTempFile::new_in(root).map_err(|e| e.to_string())?;
        serde_json::to_writer_pretty(tmp.as_file(), self).map_err(|e| e.to_string())?;
        tmp.persist(file).map_err(|e| e.to_string())?;
        Ok(())
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Action {
    Play,
    PlayAt(usize),
    RefreshNews,
    NewsFor(usize),
    Read(usize),
    Page(Page),
    Zoom,
    Close,
    Hide,
    Select(usize),
    Browse(usize),
    OpenDir(usize),
    SaveAddresses,
    DiscardAddresses,
    ResetAddress(usize, settings::Field),
    OpenOnline(usize),
    Install(usize),
    Cancel(usize),
}
enum Event {
    Progress(usize, usize),
    Finished(Result<(usize, PathBuf), String>),
}

struct TaskInfo {
    project: usize,
    transfer: Arc<download::Transfer>,
    archive: (u64, u64),
    done: usize,
    total: usize,
}

struct Launcher {
    selected: usize,
    news_index: usize,
    games: Vec<Project>,
    feeds: Vec<feeds::Feed>,
    online: [online::Online; projects::IDS.len()],
    online_tasks: [Option<Task<()>>; projects::IDS.len()],
    fields: Vec<settings::Fields>,
    updates: Vec<availability::Source>,
    article: Option<news::Entry>,
    prefs: Preferences,
    logo: Arc<Image>,
    art: Vec<Arc<Image>>,
    focus: FocusHandle,
    page: Page,
    portraits: Vec<Arc<Image>>,
    gallery: covers::Gallery,
    work: [Option<TaskInfo>; projects::IDS.len()],
    launching: [bool; projects::IDS.len()],
    note: Option<Result<String, String>>,
}

impl Launcher {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let games = projects::get_projects();
        let prefs = Preferences::load();
        let selected = 0;
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        let feeds = games.iter().map(|g| feeds::Feed::load(g.id)).collect();
        let mut launcher = Self {
            feeds,
            online: Default::default(),
            online_tasks: Default::default(),
            fields: games
                .iter()
                .map(|g| settings::Fields::new(g.id, &prefs, cx))
                .collect(),
            article: None,
            updates: (0..TITLES.len())
                .map(|_| availability::Source::default())
                .collect(),
            games,
            prefs,
            selected,
            news_index: selected,
            focus,
            page: Page::Home,
            portraits: [
                include_bytes!(concat!(env!("OUT_DIR"), "/human.jpg")).as_slice(),
                include_bytes!(concat!(env!("OUT_DIR"), "/cat.jpg")),
                include_bytes!(concat!(env!("OUT_DIR"), "/necrom.jpg")),
                include_bytes!(concat!(env!("OUT_DIR"), "/devolar.jpg")),
            ]
            .into_iter()
            .map(|b| Arc::new(Image::from_bytes(ImageFormat::Jpeg, b.to_vec())))
            .collect(),
            gallery: Default::default(),
            work: Default::default(),
            launching: Default::default(),
            note: None,
            logo: Arc::new(Image::from_bytes(
                ImageFormat::Png,
                include_bytes!("../assets/magic.png").to_vec(),
            )),
            art: ART
                .iter()
                .map(|b| Arc::new(Image::from_bytes(ImageFormat::Jpeg, b.to_vec())))
                .collect(),
        };
        for i in 0..launcher.games.len() {
            launcher.watch_online(i, cx);
        }
        launcher.refresh_news(selected, cx);
        if std::env::args_os().skip(1).any(|arg| arg == "--settings") {
            launcher.act(Action::Page(Page::Settings), window, cx);
        } else {
            launcher.check_updates(selected, cx);
        }
        launcher
    }

    fn game(&self) -> &Project {
        &self.games[self.selected]
    }

    fn select(&mut self, idx: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.selected = idx;
        self.games = projects::get_projects();
        self.page = Page::Home;
        self.note = None;
        self.focus.focus(window, cx);
        cx.notify();
    }

    fn downloading(&self, index: usize) -> bool {
        self.work[index].is_some()
    }

    fn visible_task(&self) -> Option<&TaskInfo> {
        self.work[self.selected]
            .as_ref()
            .or_else(|| self.work.iter().flatten().next())
    }

    fn launch(&mut self, index: usize, offline: bool, cx: &mut Context<Self>) {
        if self.launching[index] || self.downloading(index) {
            return;
        }
        let game = &self.games[index];
        let id = game.id;
        let browser = game.browser_play();
        let setup = game.reason == Some("installer");
        self.launching[index] = true;
        self.note = None;
        let launch = blocking::unblock(move || {
            if setup {
                return projects::open_installer(id).map(|_| Some("Установщик открыт"));
            }
            if !browser {
                match projects::launch_project(id) {
                    Ok(()) => return Ok(Some("Клиент запущен")),
                    Err(e) if id != "world" => return Err(e),
                    Err(_) => (),
                }
            }
            Ok(world_browser::open_window().then_some("Открываем Magic World в браузере"))
        });
        cx.spawn(async move |this, cx| {
            let result = launch.await;
            let _ = this.update(cx, |app, cx| {
                app.launching[index] = false;
                app.note = Some(result.map(|status| {
                    let text = status.unwrap_or_else(|| {
                        cx.open_url(world_browser::PLAY_URL);
                        "Открываем Magic World в браузере"
                    });
                    if offline {
                        format!("{} · Обновления недоступны. {text}", TITLES[index])
                    } else {
                        text.to_owned()
                    }
                }));
                cx.notify();
            });
        })
        .detach();
    }

    fn cancel_download(&mut self, index: usize) {
        if let Some(job) = self.work[index].take() {
            job.transfer.cancel();
            self.note = Some(Ok(format!("{} · Загрузка отменена", TITLES[job.project])));
        }
    }

    fn play(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.launching[index] || self.downloading(index) {
            return;
        }
        let game = &self.games[index];
        // Веб-версия загружается с сайта. Установленные приложения Windows и macOS
        // обновляются через встроенный механизм World, без автозапуска установщика.
        if game.browser_play()
            || game.reason == Some("installer")
            || (game.id == "world"
                && game.ready
                && !cfg!(all(target_os = "linux", target_arch = "x86_64"))
                && self.prefs.url(game.id) == world::official_url())
        {
            self.launch(index, false, cx);
        } else if game.ready || (game.id == "classic" && !self.prefs.url(game.id).is_empty()) {
            self.install(index, true, window, cx);
        } else {
            self.act(Action::Page(Page::Settings), window, cx);
            self.fields[index]
                .source
                .read(cx)
                .focus_handle(cx)
                .focus(window, cx);
        }
    }

    fn install(&mut self, index: usize, play: bool, window: &Window, cx: &mut Context<Self>) {
        if self.downloading(index) || self.launching[index] {
            return;
        }
        let id = self.games[index].id;
        // «Играть» никогда не запускает код из несохранённого черновика.
        let url = if play {
            self.prefs.url(id)
        } else {
            let url = self.fields[index]
                .source
                .read(cx)
                .value()
                .trim()
                .to_string();
            if let Err(e) = self.save_source(id, &url) {
                self.note = Some(Err(e));
                return;
            }
            url
        };
        let transfer = Arc::new(download::Transfer::default());
        self.work[index] = Some(TaskInfo {
            project: index,
            transfer: transfer.clone(),
            archive: (0, 0),
            done: 0,
            total: 0,
        });
        self.note = None;
        let (send, recv) = mpsc::channel();
        let worker = transfer.clone();
        let url_for_result = url.clone();
        std::thread::spawn(move || {
            let run = || {
                let dest = projects::install_dir(id)?;
                let report = |done, total| {
                    let _ = send.send(Event::Progress(done, total));
                };
                let count = if id == "world" && !url.is_empty() && url == world::official_url() {
                    world::fetch(&dest.files, &worker, report)
                } else {
                    download::download(&url, &dest.files, &worker, report)
                }?;
                Ok((count, dest.root))
            };
            let _ = send.send(Event::Finished(run()));
        });
        let executor = cx.background_executor().clone();
        cx.spawn_in(window, async move |this, cx| {
            loop {
                executor.timer(Duration::from_millis(80)).await;
                let tick = this.update_in(cx, |app, _, cx| {
                    // После отмены ответ старого потока не должен затронуть повторную загрузку.
                    let Some(job) = app.work[index]
                        .as_mut()
                        .filter(|job| Arc::ptr_eq(&job.transfer, &transfer))
                    else {
                        return false;
                    };
                    let previous = (job.done, job.total, job.archive);
                    job.archive = transfer.archive_progress();
                    let result = loop {
                        match recv.try_recv() {
                            Ok(Event::Progress(done, total)) => {
                                job.done = done;
                                job.total = total;
                            }
                            Ok(Event::Finished(result)) => break result,
                            Err(mpsc::TryRecvError::Empty) => {
                                if previous != (job.done, job.total, job.archive) {
                                    cx.notify();
                                }
                                return true;
                            }
                            Err(mpsc::TryRecvError::Disconnected) => {
                                break Err("Выполнение прервано".into());
                            }
                        }
                    };
                    app.work[index] = None;
                    let offline = transfer.source_unavailable();
                    if app.prefs.url(id) == url_for_result {
                        let state = if result.is_ok() {
                            availability::State::Available
                        } else {
                            availability::State::Unavailable
                        };
                        app.updates[index].finish(state);
                    } else {
                        app.check_updates(index, cx);
                    }
                    let outcome = result.and_then(|(count, root)| {
                        if root != projects::project_dir(id) {
                            projects::set_project_dir(id, root)?;
                        }
                        Ok(if count == 0 {
                            "Все файлы актуальны".into()
                        } else {
                            format!("Готово. Обновлено файлов: {count}")
                        })
                    });
                    app.games = projects::get_projects();
                    if play && app.games[index].ready && (outcome.is_ok() || offline) {
                        app.launch(index, offline, cx);
                    } else if play && outcome.is_ok() {
                        let message = if cfg!(target_os = "linux")
                            && id == "classic"
                            && app.games[index].reason == Some("windows")
                        {
                            "Клиент скачан. Для запуска нужен Flash Player для Linux в папке FlashPlayer рядом с лаунчером.".into()
                        } else {
                            format!("{} · Проверьте файлы клиента", TITLES[index])
                        };
                        app.note = Some(Err(message));
                    } else {
                        app.note = Some(outcome);
                    }
                    cx.notify();
                    false
                });
                if !tick.unwrap_or(false) {
                    break;
                }
            }
        })
        .detach();
    }

    fn commit_preferences(&mut self, next: Preferences) -> Result<(), String> {
        next.save()?;
        self.prefs = next;
        Ok(())
    }

    fn act(&mut self, a: Action, window: &mut Window, cx: &mut Context<Self>) {
        match a {
            Action::Close => {
                for i in 0..self.work.len() {
                    self.cancel_download(i);
                }
                window.remove_window();
                return;
            }
            Action::Hide => window.minimize_window(),
            Action::Zoom => window.zoom_window(),
            Action::RefreshNews => self.refresh_news(
                if self.page == Page::News {
                    self.news_index
                } else {
                    self.selected
                },
                cx,
            ),
            Action::NewsFor(index) => {
                self.news_index = index;
                self.refresh_news(index, cx);
            }
            Action::Read(i) => {
                if self.page == Page::Home {
                    self.news_index = self.selected;
                }
                if let Some(entry) = self.feeds[self.news_index].entries.get(i) {
                    self.article = Some(entry.clone());
                    self.page = Page::Article;
                    self.focus.focus(window, cx);
                    self.note = None;
                }
            }
            Action::Page(page) => {
                if page == Page::News && self.page != Page::Article {
                    if self.page != Page::News {
                        self.news_index = self.selected;
                    }
                    self.refresh_news(self.news_index, cx);
                }
                if page == Page::Settings && self.page != page {
                    self.games = projects::get_projects();
                    for i in 0..self.games.len() {
                        self.check_updates(i, cx);
                    }
                }
                self.page = page;
                self.focus.focus(window, cx);
                self.note = None;
            }
            Action::PlayAt(idx) => {
                let changed = idx != self.selected;
                self.select(idx, window, cx);
                if changed {
                    self.refresh_news(self.selected, cx);
                }
                self.act(Action::Play, window, cx);
            }
            Action::Cancel(i) => self.cancel_download(i),
            Action::Select(i) => {
                self.select(i, window, cx);
                self.check_updates(i, cx);
                self.refresh_news(self.selected, cx);
            }
            Action::Browse(index) => {
                if self.downloading(index) {
                    return;
                }
                let id = self.games[index].id;
                let paths = cx.prompt_for_paths(PathPromptOptions {
                    files: false,
                    directories: true,
                    multiple: false,
                    prompt: Some("Выбрать папку клиента".into()),
                });
                cx.spawn(async move |this, cx| {
                    let result = paths.await;
                    let _ = this.update(cx, |app, cx| {
                        if app.page != Page::Settings || app.downloading(index) {
                            return;
                        }
                        app.note = match result {
                            Ok(Ok(Some(dirs))) if !dirs.is_empty() => Some(
                                projects::set_project_dir(id, dirs[0].clone())
                                    .map(|_| "Папка выбрана".into()),
                            ),
                            Ok(Ok(_)) => None,
                            _ => Some(Err("Не удалось открыть выбор папки".into())),
                        };
                        app.games = projects::get_projects();
                        cx.notify();
                    });
                })
                .detach();
            }
            Action::OpenDir(i) => {
                self.note = projects::open_project_dir(self.games[i].id).err().map(Err);
            }
            Action::OpenOnline(i) => {
                let url = self.fields[i].online.read(cx).value();
                self.note = match online::validate(url.trim()) {
                    Ok(()) => {
                        cx.open_url(url.trim());
                        None
                    }
                    Err(error) => Some(Err(error)),
                };
            }
            Action::SaveAddresses => {
                self.note = Some(self.save_addresses(cx).map(|_| "Адреса сохранены".into()));
                self.focus.focus(window, cx);
            }
            Action::DiscardAddresses => {
                self.restore_fields(cx);
                self.note = None;
                self.focus.focus(window, cx);
            }
            Action::ResetAddress(i, kind) => {
                let field = self.fields[i].input(kind);
                let value = kind.default_value(self.games[i].id);
                field.update(cx, |input, cx| input.set_value(value.into(), cx));
                self.note = None;
            }
            Action::Play => self.play(self.selected, window, cx),
            Action::Install(i) => self.install(i, false, window, cx),
        }
        cx.notify();
    }
}

fn label(value: impl Into<SharedString>, font_size: f32, color: u32) -> Div {
    div()
        .text_size(px(font_size))
        .text_color(rgb(color))
        .child(value.into())
}
fn row() -> Div {
    div().flex().items_center()
}
fn column() -> Div {
    div().flex().flex_col()
}
fn state(game: &Project) -> &'static str {
    if game.ready {
        return "Готов к запуску";
    }
    if game.browser_play() {
        return "Игра в браузере";
    }
    match game.reason {
        Some("windows") => "Клиент для Windows",
        Some("incomplete") => "Проверьте папку",
        Some("installer") => "Открыть установщик",
        _ => "Не установлен",
    }
}

impl Launcher {
    fn button(
        &self,
        id: &'static str,
        text: impl Into<SharedString>,
        action: Action,
        primary: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let mini = matches!(action, Action::Close | Action::Hide);
        let accent = if primary { GOLD } else { PANEL };
        row()
            .id(id)
            .justify_center()
            .h(px(if mini {
                32.
            } else if primary {
                48.
            } else {
                40.
            }))
            .px(px(if mini {
                12.
            } else if primary {
                32.
            } else {
                16.
            }))
            .rounded(px(7.))
            .flex_shrink_0()
            .bg(rgb(accent))
            .text_color(rgb(if primary { INK } else { PAPER }))
            .text_size(px(if primary || mini { 17. } else { 14. }))
            .font_weight(if primary {
                FontWeight::BOLD
            } else {
                FontWeight::MEDIUM
            })
            .border_1()
            .border_color(rgb(if primary {
                0xffda92
            } else if mini {
                PANEL
            } else {
                FRAME
            }))
            .child(text.into())
            .cursor_pointer()
            .hover(move |e| {
                e.bg(rgb(if primary {
                    0xffd88f
                } else if action == Action::Close {
                    0x883222
                } else {
                    0x433322
                }))
            })
            .on_click(cx.listener(move |this, _, w, cx| this.act(action, w, cx)))
    }
}

fn main() {
    // glibc может поднимать порог mmap до десятков МБ после декодирования
    // обложек. Возвращаем системе временные буферы изображений при освобождении.
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    if std::env::var_os("MALLOC_MMAP_THRESHOLD_").is_none()
        && std::env::var_os("GLIBC_TUNABLES").is_none()
    {
        // SAFETY: до запуска GPUI и его потоков, только процесс лаунчера.
        unsafe {
            libc::mallopt(libc::M_MMAP_THRESHOLD, 256 * 1024);
        }
    }
    gpui_platform::application()
        .with_assets(interface::Icons)
        .run(|cx: &mut App| {
            url_input::init(cx);
            cx.on_window_closed(|cx, _| {
                if cx.windows().is_empty() {
                    cx.quit()
                }
            })
            .detach();
            let bounds = Bounds::centered(None, size(px(1140.), px(700.)), cx);
            cx.open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    window_min_size: Some(size(px(744.), px(540.))),
                    app_id: Some("magic-launcher-gpui".to_string()),
                    titlebar: None,
                    ..Default::default()
                },
                |window, cx| {
                    window.set_window_title("Magic Launcher");
                    cx.new(|cx| Launcher::new(window, cx))
                },
            )
            .detach_and_log_err(cx);
            cx.activate(true);
        })
}

#[cfg(test)]
mod settings_tests {
    use super::{Preferences, source};
    #[test]
    fn online_preferences_are_independent_and_resettable() {
        let mut prefs = Preferences::default();
        let initial = prefs.online_url("quest").to_owned();
        let source = prefs.url("quest");
        prefs
            .set_online_url("quest", "https://example.com/count")
            .unwrap();
        prefs
            .set_online_url("world", "http://localhost:8000/players")
            .unwrap();
        let mut saved: Preferences =
            serde_json::from_slice(&serde_json::to_vec(&prefs).unwrap()).unwrap();
        assert_eq!(saved.online_url("quest"), "https://example.com/count");
        assert_eq!(source, saved.url("quest"));
        assert!(saved.set_online_url("quest", "file:///foo").is_err());
        assert_eq!(saved.online_url("quest"), "https://example.com/count");
        saved.set_online_url("quest", "").unwrap();
        assert_eq!(initial, saved.online_url("quest"));
        assert_eq!(saved.online_url("world"), "http://localhost:8000/players");
    }

    #[test]
    fn old_preferences_keep_addresses_and_drop_obsolete_options() {
        let prefs: Preferences = serde_json::from_str(
            r#"{"project":"quest","remember_project":true,"minimize_after_launch":true,"sources":{"world":"https://example.org/world.zip"}}"#,
        )
        .unwrap();
        assert_eq!(prefs.url("world"), "https://example.org/world.zip");
        assert_eq!(prefs.url("quest"), source("quest"));
        let json = serde_json::to_value(&prefs).unwrap();
        assert_eq!(json.as_object().unwrap().len(), 2);
        assert!(json.get("sources").is_some());
        assert!(json.get("online_endpoints").is_some());
    }

    #[test]
    fn classic_default_migration_only_removes_the_shipped_localhost_value() {
        let old = "http://127.0.0.1:5173/download/magic-classic.zip";
        let mut prefs: Preferences = serde_json::from_str(&format!(
            r#"{{"sources":{{"classic":"{old}","quest":"https://custom.example/quest.zip"}}}}"#
        ))
        .unwrap();
        prefs.migrate_classic_source();
        assert_eq!(prefs.url("classic"), source("classic"));
        assert_eq!(prefs.url("quest"), "https://custom.example/quest.zip");

        prefs.sources.insert(
            "classic".into(),
            "https://custom.example/classic.zip".into(),
        );
        prefs.migrate_classic_source();
        assert_eq!(prefs.url("classic"), "https://custom.example/classic.zip");
    }
}

#[cfg(test)]
mod order_tests {
    use super::{TITLES, projects};

    #[test]
    fn server_names_match_alphabetical_keyboard_order() {
        assert!(projects::IDS.is_sorted());
        assert_eq!(TITLES.map(str::to_ascii_lowercase), projects::IDS);
    }
}
