//! У каждого проекта своя лента. Запросы и загрузка обложек не блокируют окно.
use super::{
    Launcher,
    news::{self, Entry},
};
use gpui::{Context, UniformListScrollHandle};
use std::{fs, io::Write, path::PathBuf};

#[derive(Default)]
pub struct Feed {
    pub entries: Vec<Entry>,
    pub loading: bool,
    pub offline: bool,
    incomplete: bool,
    pub preview: UniformListScrollHandle,
    pub list: UniformListScrollHandle,
}

fn cache_path(id: &str) -> Option<PathBuf> {
    Some(
        dirs::cache_dir()?
            .join("magic-launcher/news")
            .join(format!("{id}.json")),
    )
}

fn allowed_link(id: &str, link: &str) -> bool {
    let prefix = match id {
        "world" => "https://magic-world.life/news/?post=",
        "quest" => "https://magic-quest.ru/news/",
        "reload" => "https://t.me/MagicReloaded/",
        _ => return false,
    };
    link.strip_prefix(prefix).is_some_and(|s| {
        !s.is_empty()
            && s.bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
    })
}

impl Feed {
    pub fn load(id: &str) -> Self {
        if id == "classic" {
            return Self {
                entries: serde_json::from_str(include_str!("../assets/classic-news.json"))
                    .expect("classic-news.json"),
                ..Self::default()
            };
        }
        let entries = cache_path(id)
            .and_then(|path| {
                if fs::metadata(&path).ok()?.len() > 1024 * 1024 {
                    return None;
                }
                serde_json::from_slice::<Vec<Entry>>(&fs::read(path).ok()?).ok()
            })
            .unwrap_or_default()
            .into_iter()
            .filter(|entry| {
                entry
                    .url
                    .as_deref()
                    .is_some_and(|url| allowed_link(id, url))
            })
            .take(news::LIMIT)
            .collect();
        Self {
            entries,
            offline: true,
            ..Self::default()
        }
    }

    fn first_page(&mut self, result: Result<news::Page, String>) -> Refresh {
        self.loading = false;
        let Ok(page) = result else {
            self.offline = true;
            return Refresh::Unchanged;
        };
        self.offline = false;
        if !self.incomplete
            && self.entries.len() == page.total
            && self.entries.starts_with(&page.entries)
        {
            return Refresh::Unchanged;
        }
        if page.pages == 1 {
            self.entries = page.entries;
            self.incomplete = false;
            return Refresh::Changed;
        }
        self.incomplete = true;
        self.loading = true;
        let mut archive = Archive {
            fresh: 0,
            pages: page.pages,
            total: page.total,
        };
        archive.append(self, page.entries);
        Refresh::More(archive)
    }
}

enum Refresh {
    Unchanged,
    Changed,
    More(Archive),
}

// В начале списка располагаются новые страницы в порядке API, за ними —
// уже доступные записи из кеша. Сбой следующей страницы не теряет этот хвост.
struct Archive {
    fresh: usize,
    pages: usize,
    total: usize,
}

impl Archive {
    fn append(&mut self, feed: &mut Feed, entries: Vec<Entry>) {
        for entry in entries {
            if self.fresh >= self.total {
                break;
            }
            // В Quest два разных поста могут иметь одинаковый slug.
            if let Some(old) = feed
                .entries
                .iter()
                .position(|e| e.url == entry.url && e.date == entry.date)
            {
                if old < self.fresh {
                    continue;
                }
                feed.entries.remove(old);
            }
            feed.entries.insert(self.fresh, entry);
            self.fresh += 1;
        }
        feed.entries.truncate(news::LIMIT);
    }

    fn finish(&self, feed: &mut Feed) {
        feed.loading = false;
        feed.incomplete = self.fresh < self.total;
        if !feed.incomplete {
            feed.entries.truncate(self.fresh);
        }
    }
}

fn save_cache(id: &str, entries: &[Entry]) -> Option<()> {
    let path = cache_path(id)?;
    let dir = path.parent()?;
    fs::create_dir_all(dir).ok()?;
    let mut tmp = tempfile::NamedTempFile::new_in(dir).ok()?;
    tmp.write_all(&serde_json::to_vec(entries).ok()?).ok()?;
    tmp.persist(path).ok()?;
    Some(())
}

impl Launcher {
    fn news_ready(&mut self, index: usize, changed: bool, cx: &mut Context<Self>) {
        let id = self.games[index].id;
        let feed = &self.feeds[index];
        self.gallery.refresh(id, &feed.entries, cx);
        if changed && !feed.incomplete {
            let snapshot = feed.entries.clone();
            blocking::unblock(move || save_cache(id, &snapshot)).detach();
        }
    }

    pub fn refresh_news(&mut self, index: usize, cx: &mut Context<Self>) {
        let id = self.games[index].id;
        if id == "classic" || self.feeds[index].loading {
            return;
        }
        self.feeds[index].loading = true;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = blocking::unblock(move || news::fetch(id, 1)).await;
            let Ok(Some(mut archive)) = this.update(cx, |app, cx| {
                let feed = &mut app.feeds[index];
                let refresh = feed.first_page(result);
                cx.notify();
                match refresh {
                    Refresh::More(archive) => Some(archive),
                    _ => {
                        if !feed.offline {
                            app.news_ready(index, matches!(refresh, Refresh::Changed), cx);
                        }
                        None
                    }
                }
            }) else {
                return;
            };

            // Одновременно выполняется не более двух сетевых запросов. Задачи
            // запускаются сразу, но результаты применяются в порядке страниц.
            for first in (2..=archive.pages).step_by(2) {
                let last = (first + 1).min(archive.pages);
                let tasks: Vec<_> = (first..=last)
                    .map(|p| blocking::unblock(move || news::fetch(id, p)))
                    .collect();
                let mut entries = Vec::new();
                let mut done = last == archive.pages;
                for task in tasks {
                    match task.await {
                        Ok(page) if page.total == archive.total => entries.extend(page.entries),
                        _ => {
                            done = true;
                            break;
                        }
                    }
                }
                let tick = this.update(cx, |app, cx| {
                    let feed = &mut app.feeds[index];
                    archive.append(feed, entries);
                    if done {
                        archive.finish(feed);
                        app.news_ready(index, true, cx);
                    }
                    cx.notify();
                });
                if done || tick.is_err() {
                    break;
                }
            }
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn entry(day: u8) -> Entry {
        Entry {
            title: format!("Запись {day}"),
            body: String::new(),
            date: format!("{day:02}.01.2026"),
            url: Some("https://magic-quest.ru/news/shared-slug".into()),
            image: None,
        }
    }

    fn first(start: u8) -> Result<news::Page, String> {
        Ok(news::Page {
            entries: vec![entry(start), entry(start - 1)],
            total: 6,
            pages: 3,
        })
    }

    #[test]
    fn complete_cache_needs_only_first_request_and_no_write() {
        let mut feed = Feed {
            entries: (1..=6).rev().map(entry).collect(),
            offline: true,
            ..Feed::default()
        };
        assert!(matches!(feed.first_page(first(6)), Refresh::Unchanged));
        assert_eq!(feed.entries.len(), 6);
        assert!(!feed.loading && !feed.incomplete && !feed.offline);
    }

    #[test]
    fn failed_archive_keeps_old_posts_and_retries_on_next_refresh() {
        let mut feed = Feed {
            entries: (1..=6).rev().map(entry).collect(),
            ..Feed::default()
        };
        let Refresh::More(mut a) = feed.first_page(first(7)) else {
            panic!()
        };
        assert_eq!(feed.entries[0], entry(7));
        assert!(feed.loading);
        a.append(&mut feed, vec![entry(5), entry(4)]);
        a.finish(&mut feed);
        assert_eq!(feed.entries, (1..=7).rev().map(entry).collect::<Vec<_>>());
        assert!(!feed.loading && feed.incomplete);
        let Refresh::More(mut a) = feed.first_page(first(7)) else {
            panic!()
        };
        a.append(
            &mut feed,
            vec![entry(5), entry(4), entry(4), entry(3), entry(2)],
        );
        a.finish(&mut feed);
        assert_eq!(feed.entries, (2..=7).rev().map(entry).collect::<Vec<_>>());
        assert!(!feed.loading && !feed.incomplete);
        assert!(matches!(feed.first_page(first(7)), Refresh::Unchanged));
    }

    #[test]
    fn incomplete_snapshot_never_masquerades_as_a_full_cache() {
        let mut feed = Feed {
            entries: (1..=6).rev().map(entry).collect(),
            ..Feed::default()
        };
        let mut changed = first(6).unwrap();
        changed.entries[0].body = "Исправлено".into();
        let Refresh::More(a) = feed.first_page(Ok(changed)) else {
            panic!()
        };
        a.finish(&mut feed);
        assert_eq!(feed.entries.len(), 6);
        assert_eq!(feed.entries[0].body, "Исправлено");
        let mut again = first(6).unwrap();
        again.entries[0].body = "Исправлено".into();
        assert!(matches!(feed.first_page(Ok(again)), Refresh::More(_)));
    }

    #[test]
    fn unavailable_feed_keeps_saved_entries() {
        let mut feed = Feed::load("classic");
        let saved = feed.entries.clone();
        assert_eq!(saved.len(), 3);
        feed.first_page(Err("offline".into()));
        assert!(feed.offline && !feed.loading);
        assert_eq!(feed.entries, saved);
    }
    #[test]
    fn cache_does_not_accept_unrelated_links() {
        assert!(allowed_link("reload", "https://t.me/MagicReloaded/18"));
        assert!(!allowed_link("quest", "https://t.me/MagicReloaded/18"));
        assert!(!allowed_link("world", "file:///tmp/other"));
    }
}
