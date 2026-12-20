//! Обложки выбираются по адресу изображения, а не по позиции новости в списке.
use crate::{
    Launcher,
    interface::Page,
    news::{self, Entry},
};
use gpui::{Context, RenderImage};
use image::{DynamicImage, Frame, ImageDecoder, ImageFormat, ImageReader, Limits};
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    fs::{self, File},
    io::{self, BufReader, Seek},
    path::{Path, PathBuf},
    sync::{Arc, LazyLock},
    time::{Duration, Instant},
};

const PARALLEL: usize = 2;
const FRESH: Duration = Duration::from_secs(60 * 60);
const RETRY: Duration = Duration::from_secs(60);

fn permitted(id: &str, address: &str) -> bool {
    let Ok(url) = url::Url::parse(address) else {
        return false;
    };
    if url.scheme() != "https"
        || url.port().is_some()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.fragment().is_some()
    {
        return false;
    }
    match (id, url.host_str()) {
        ("world", Some("magic-world.life")) => {
            url.path().starts_with("/news/") || url.path().starts_with("/assets/")
        }
        ("quest", Some("api.magic-quest.ru")) => url.path().starts_with("/storage/"),
        ("reload", _) => news::reload_image_url(&url),
        _ => false,
    }
}

fn cache_path(id: &str, url: &str) -> Option<PathBuf> {
    // World присылает Cache-Control: private, no-store.
    if id == "world" {
        return None;
    }
    Some(
        dirs::cache_dir()?
            .join("magic-launcher/news/covers")
            .join(id)
            .join(format!("{:x}", Sha256::digest(url))),
    )
}

fn decode(file: &mut File, large: bool) -> Option<Arc<RenderImage>> {
    file.rewind().ok()?;
    let mut reader = ImageReader::new(BufReader::new(file))
        .with_guessed_format()
        .ok()?;
    if !matches!(
        reader.format()?,
        ImageFormat::Jpeg | ImageFormat::WebP | ImageFormat::Png
    ) {
        return None;
    }
    let mut limits = Limits::default();
    limits.max_alloc = Some(96 * 1024 * 1024);
    reader.limits(limits.clone());
    let mut decoder = reader.into_decoder().ok()?;
    let (w, h) = decoder.dimensions();
    if w == 0 || h == 0 {
        return None;
    }
    // Размер файла на диске не ограничивает размер декодированного кадра.
    limits
        .reserve(
            decoder
                .total_bytes()
                .max((u64::from(w) * u64::from(h)).saturating_mul(4)),
        )
        .ok()?;
    decoder.set_limits(limits).ok()?;
    let orientation = decoder.orientation().ok()?;
    let mut pixels = DynamicImage::from_decoder(decoder).ok()?;
    pixels.apply_orientation(orientation);
    let (width, height) = if large { (1920, 1440) } else { (224, 144) };
    if pixels.width() > width || pixels.height() > height {
        pixels = pixels.thumbnail(width, height);
    }
    let mut data = pixels.into_rgba8();
    for pixel in data.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
    }
    Some(Arc::new(RenderImage::new([Frame::new(data)])))
}

// Для следующего запуска сохраняем небольшой PNG вместе с исходником.
// В кэше нет адресов, имя привязано к SHA-256 URL конкретной обложки.
fn write_thumbnail(path: &Path, image: &RenderImage) -> Option<()> {
    use image::ImageEncoder;
    let size = image.size(0);
    let mut rgba = image.as_bytes(0)?.to_vec();
    for pixel in rgba.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
    }
    let mut file = tempfile::NamedTempFile::new_in(path.parent()?).ok()?;
    image::codecs::png::PngEncoder::new(file.as_file_mut())
        .write_image(
            &rgba,
            size.width.0 as u32,
            size.height.0 as u32,
            image::ExtendedColorType::Rgba8,
        )
        .ok()?;
    file.persist(path.with_extension("thumb.png")).ok()?;
    Some(())
}

fn read_cache(path: &Path, large: bool, fresh_only: bool) -> Option<Arc<RenderImage>> {
    let info = path.symlink_metadata().ok()?;
    if !info.is_file() || fresh_only && info.modified().ok()?.elapsed().ok()? > FRESH {
        return None;
    }
    if !large {
        let thumb = path.with_extension("thumb.png");
        if let Ok(meta) = thumb.symlink_metadata()
            && meta.is_file()
            && meta.modified().ok()? >= info.modified().ok()?
            && let Some(pic) = File::open(thumb)
                .ok()
                .and_then(|mut file| decode(&mut file, false))
        {
            return Some(pic);
        }
    }
    let image = decode(&mut File::open(path).ok()?, large)?;
    if !large {
        let _ = write_thumbnail(path, &image);
    }
    Some(image)
}

fn fetch(id: &str, url: &str, large: bool) -> Option<Arc<RenderImage>> {
    if !permitted(id, url) {
        return None;
    }
    let path = cache_path(id, url);
    if let Some(pic) = path.as_ref().and_then(|p| read_cache(p, large, true)) {
        return Some(pic);
    }
    let result = (|| {
        static HTTP: LazyLock<ureq::Agent> = LazyLock::new(|| {
            ureq::Agent::config_builder()
                .https_only(true)
                .max_redirects(0)
                .timeout_connect(Some(Duration::from_secs(4)))
                .timeout_global(Some(Duration::from_secs(15)))
                .build()
                .new_agent()
        });
        let response = HTTP
            .get(url)
            .header("Accept-Encoding", "identity")
            .call()
            .ok()?;
        if response.status() != 200 {
            return None;
        }
        let store = !response
            .headers()
            .get_all("cache-control")
            .iter()
            .any(|value| {
                value.to_str().is_ok_and(|s| {
                    s.split(',')
                        .any(|part| part.trim().eq_ignore_ascii_case("no-store"))
                })
            });
        let cache_dir = path
            .as_deref()
            .and_then(Path::parent)
            .filter(|dir| store && fs::create_dir_all(dir).is_ok());
        let mut file = match cache_dir {
            Some(dir) => tempfile::NamedTempFile::new_in(dir),
            None => tempfile::NamedTempFile::new(),
        }
        .ok()?;
        io::copy(&mut response.into_body().into_reader(), file.as_file_mut()).ok()?;
        let image = decode(file.as_file_mut(), large)?;
        if let Some(path) = path.as_ref().filter(|_| cache_dir.is_some())
            && file.persist(path).is_ok()
            && !large
        {
            let _ = write_thumbnail(path, &image);
        }
        Some(image)
    })();
    result.or_else(|| path.as_ref().and_then(|p| read_cache(p, large, false)))
}

#[derive(Default)]
pub struct Gallery {
    thumbs: HashMap<String, Arc<RenderImage>>,
    originals: VecDeque<(String, Arc<RenderImage>)>,
    pending: HashSet<String>,
    failed: HashMap<String, Instant>,
}

impl Gallery {
    pub fn get(&self, entry: &Entry, large: bool) -> Option<&Arc<RenderImage>> {
        let url = entry.image.as_ref()?;
        let full = self
            .originals
            .iter()
            .find(|(key, _)| key == url)
            .map(|(_, pic)| pic);
        if large {
            full
        } else {
            self.thumbs.get(url).or(full)
        }
    }

    pub fn waiting(&self, entry: &Entry) -> bool {
        entry
            .image
            .as_ref()
            .is_some_and(|url| !self.failed.contains_key(url))
    }

    pub fn refresh(&mut self, id: &str, entries: &[Entry], cx: &mut Context<Launcher>) {
        let current: HashSet<_> = entries.iter().filter_map(|e| e.image.as_deref()).collect();
        self.failed.retain(|url, _| !permitted(id, url));
        // На сайте World обложку могут заменить без изменения адреса.
        let stale = |url: &str| permitted(id, url) && (id == "world" || !current.contains(url));
        self.thumbs.retain(|url, pic| {
            if stale(url) {
                cx.drop_image(pic.clone(), None);
                false
            } else {
                true
            }
        });
        self.originals.retain(|(url, pic)| {
            if stale(url) {
                cx.drop_image(pic.clone(), None);
                false
            } else {
                true
            }
        });
    }

    fn finish(
        &mut self,
        url: String,
        large: bool,
        image: Option<Arc<RenderImage>>,
        cx: &mut Context<Launcher>,
    ) {
        self.pending.remove(&url);
        let Some(pic) = image else {
            self.failed.insert(url, Instant::now());
            return;
        };
        self.failed.remove(&url);
        if large {
            self.originals.push_front((url, pic));
            if self.originals.len() > 3
                && let Some((_, pic)) = self.originals.pop_back()
            {
                cx.drop_image(pic, None);
            }
        } else {
            self.thumbs.insert(url, pic);
        }
    }
}

impl Launcher {
    pub fn request_covers(&mut self, height: f32, cx: &mut Context<Self>) {
        if self.page == Page::Settings || self.gallery.pending.len() >= PARALLEL {
            return;
        }
        let home = self.page == Page::Home;
        let index = if home { self.selected } else { self.news_index };
        let id = self.games[index].id;
        let feed = &self.feeds[index];
        let mut requests = Vec::new();
        if self.page == Page::Article {
            if let Some(entry) = &self.article {
                requests.push((entry, true));
            }
        } else {
            let (scroll, skip) = if home {
                (&feed.preview, 1)
            } else {
                (&feed.list, 0)
            };
            if home && let Some(first) = feed.entries.first() {
                requests.push((first, true));
            }
            let state = scroll.0.borrow();
            let handle = &state.base_handle;
            let row = if !home {
                86.
            } else if height < 660. {
                66.
            } else {
                72.
            };
            let start = skip + (-f32::from(handle.offset().y) / row).floor() as usize;
            let visible = f32::from(handle.bounds().size.height);
            let visible = if visible > 0. {
                visible
            } else if home {
                height * 0.52
            } else {
                height - 145.
            };
            let count = (visible / row).ceil() as usize + 2;
            requests.extend(
                feed.entries
                    .iter()
                    .skip(start)
                    .take(count)
                    .map(|e| (e, false)),
            );
        }
        for (entry, large) in requests {
            if self.gallery.pending.len() >= PARALLEL {
                break;
            }
            let Some(url) = entry.image.as_ref() else {
                continue;
            };
            if self.gallery.get(entry, large).is_some()
                || self.gallery.pending.contains(url)
                || self
                    .gallery
                    .failed
                    .get(url)
                    .is_some_and(|at| at.elapsed() < RETRY)
            {
                continue;
            }
            let url = url.clone();
            self.gallery.pending.insert(url.clone());
            cx.spawn(async move |this, cx| {
                let key = url.clone();
                let picture = blocking::unblock(move || fetch(id, &url, large)).await;
                let _ = this.update(cx, |app, cx| {
                    app.gallery.finish(key, large, picture, cx);
                    cx.notify();
                });
            })
            .detach();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn story(url: &str) -> Entry {
        Entry {
            title: "Новость".into(),
            date: "01.01.2026".into(),
            body: String::new(),
            url: Some("https://magic-quest.ru/news/shared-slug".into()),
            image: Some(url.into()),
        }
    }

    #[test]
    fn only_approved_picture_sources() {
        let quest = "https://api.magic-quest.ru/storage/news/a.jpg";
        let world = "https://magic-world.life/news/cover.php?post=example";
        assert!(permitted("quest", quest));
        assert!(permitted("world", world));
        assert!(cache_path("world", world).is_none());
        assert!(!permitted("reload", quest));
        assert!(!permitted("classic", world));
        for value in [
            "file:///etc/hosts",
            "http://api.magic-quest.ru/storage/1.png",
            "https://api.magic-quest.ru.example.org/storage/a.jpg",
            "https://api.magic-quest.ru/admin",
            "https://user:pass@api.magic-quest.ru/storage/a.jpg",
        ] {
            assert!(!permitted("quest", value));
        }
    }

    #[test]
    fn thumbnail_preserves_colors_and_falls_back_if_corrupt() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("original");
        let pixels = image::RgbaImage::from_pixel(600, 400, image::Rgba([204, 81, 12, 255]));
        pixels.save_with_format(&path, ImageFormat::Png).unwrap();
        let first = read_cache(&path, false, true).unwrap();
        let thumb = path.with_extension("thumb.png");
        assert!(thumb.is_file());
        let next = read_cache(&path, false, true).unwrap();
        assert_eq!(next.as_bytes(0), first.as_bytes(0));
        assert!(next.size(0).width.0 <= 224);
        assert_eq!(read_cache(&path, true, true).unwrap().size(0).width.0, 600);
        fs::write(&thumb, b"truncated").unwrap();
        assert_eq!(
            read_cache(&path, false, true).unwrap().as_bytes(0),
            first.as_bytes(0)
        );
    }

    #[test]
    fn pictures_follow_image_urls_not_position_or_shared_article_slugs() {
        let a = story("https://api.magic-quest.ru/storage/news/first.jpg");
        let b = story("https://api.magic-quest.ru/storage/news/second.jpg");
        let mut gallery = Gallery::default();
        let image = Arc::new(RenderImage::new([Frame::new(image::RgbaImage::new(1, 1))]));
        gallery
            .originals
            .push_front((b.image.clone().unwrap(), image.clone()));
        assert!(gallery.get(&a, true).is_none());
        assert!(gallery.get(&a, false).is_none());
        assert_eq!(gallery.get(&b, true).unwrap().id, image.id);
        let mut text_only = b;
        text_only.image = None;
        assert!(gallery.get(&text_only, false).is_none());
        assert!(!gallery.waiting(&text_only));
    }

    #[test]
    fn decode_preserves_proportions_and_rejects_broken_download() {
        let mut file = tempfile::tempfile().unwrap();
        let image = DynamicImage::new_rgb8(600, 1200);
        image.write_to(&mut file, ImageFormat::Png).unwrap();
        let thumb = decode(&mut file, false).unwrap().size(0);
        assert_eq!((thumb.width.0, thumb.height.0), (72, 144));
        let full = decode(&mut file, true).unwrap().size(0);
        assert_eq!((full.width.0, full.height.0), (600, 1200));
        file.set_len(50).unwrap();
        assert!(decode(&mut file, false).is_none());
        file.rewind().unwrap();
        file.write_all(b"<html>not an image</html>").unwrap();
        assert!(decode(&mut file, true).is_none());
    }
}
