//! Публичные ленты проектов. HTML разбирается как данные.
use chrono::{DateTime, NaiveDate};
use serde::{Deserialize, Serialize};
use std::{sync::LazyLock, time::Duration};
use tl::{HTMLTag, Node, Parser};
use url::Url;

pub const LIMIT: usize = 48;
const MAX_FEED: usize = 1024 * 1024;
const MAX_TEXT: usize = 6_000;
const MAX_PAGES: usize = 8;
const QUEST: &str = "https://api.magic-quest.ru/api/news";
const WORLD: &str = "https://magic-world.life/news/";
const RELOAD: &str = "https://t.me/s/MagicReloaded";

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Entry {
    pub title: String,
    pub date: String,
    pub body: String,
    pub url: Option<String>,
    pub image: Option<String>,
}

pub struct Page {
    pub entries: Vec<Entry>,
    pub total: usize,
    pub pages: usize,
}

// Один пул для всех страниц позволяет повторно использовать TLS-соединения.
static HTTP: LazyLock<ureq::Agent> = LazyLock::new(|| {
    ureq::Agent::config_builder()
        .https_only(true)
        .max_redirects(0)
        .timeout_connect(Some(Duration::from_secs(5)))
        .timeout_global(Some(Duration::from_secs(12)))
        .build()
        .new_agent()
});

pub fn fetch(id: &str, page: usize) -> Result<Page, String> {
    let source = match id {
        "world" => WORLD.to_owned(),
        "quest" => format!("{QUEST}?page={page}"),
        "reload" => RELOAD.to_owned(),
        _ => return Err("Неизвестный источник новостей".into()),
    };
    let mut response = HTTP
        .get(&source)
        .header("Accept-Language", "ru")
        .header("Accept-Encoding", "identity")
        .call()
        .map_err(|_| "Не удалось подключиться к ленте новостей")?;
    if response.status() != 200 {
        return Err(format!("Новости недоступны (HTTP {})", response.status()));
    }
    let body = response
        .body_mut()
        .with_config()
        .limit(MAX_FEED as u64)
        .read_to_string()
        .map_err(|_| "Не удалось прочитать ленту новостей")?;
    parse_page(id, &body)
}

fn parse_page(id: &str, body: &str) -> Result<Page, String> {
    if body.len() > MAX_FEED {
        return Err("Слишком большой ответ ленты новостей".into());
    }
    let page = if id == "quest" {
        quest(body)?
    } else {
        let entries = match id {
            "world" => world(body)?,
            "reload" => reload(body)?,
            _ => return Err("Неизвестный источник новостей".into()),
        };
        Page {
            total: entries.len(),
            pages: 1,
            entries,
        }
    };
    if page.entries.is_empty() {
        return Err("В ответе нет доступных новостей".into());
    }
    Ok(page)
}

fn moscow_date(iso: &str) -> Option<String> {
    let dt = DateTime::parse_from_rfc3339(iso).ok()?.naive_utc();
    let local = dt.checked_add_signed(chrono::TimeDelta::hours(3))?;
    Some(local.format("%d.%m.%Y").to_string())
}

fn russian_date(raw: &str) -> Option<String> {
    let months = [
        "января",
        "февраля",
        "марта",
        "апреля",
        "мая",
        "июня",
        "июля",
        "августа",
        "сентября",
        "октября",
        "ноября",
        "декабря",
    ];
    let mut parts = raw.split_whitespace();
    let day = parts.next()?.parse().ok()?;
    let name = parts.next()?.to_lowercase();
    let month = months.iter().position(|&s| s == name)? + 1;
    let year = parts.next()?.parse().ok()?;
    Some(
        NaiveDate::from_ymd_opt(year, month as u32, day)?
            .format("%d.%m.%Y")
            .to_string(),
    )
}

fn compact(text: &str, limit: usize) -> String {
    let mut result = String::new();
    let mut space = false;
    let mut newline = false;
    for c in text.chars().take(limit) {
        if c.is_whitespace() {
            newline |= c == '\n';
            space = true;
        } else if !c.is_control() {
            if space && !result.is_empty() {
                result.push(if newline { '\n' } else { ' ' });
            }
            result.push(c);
            newline = false;
            space = false;
        }
    }
    result
}

fn plain<'a>(node: &Node<'a>, parser: &Parser<'a>) -> String {
    fn append<'a>(node: &Node<'a>, parser: &Parser<'a>, out: &mut String, depth: usize) {
        if depth > 64 || out.len() > 4 * MAX_TEXT {
            return;
        }
        match node {
            Node::Raw(bytes) => out.push_str(&bytes.as_utf8_str()),
            Node::Tag(tag) => {
                let name = tag.name().as_utf8_str().to_ascii_lowercase();
                if matches!(
                    name.as_str(),
                    "script" | "style" | "template" | "noscript" | "iframe"
                ) {
                    return;
                }
                let block = matches!(
                    name.as_str(),
                    "p" | "div" | "br" | "li" | "h1" | "h2" | "h3" | "blockquote"
                );
                if block {
                    out.push('\n')
                }
                for handle in tag.children().top().iter() {
                    if let Some(child) = handle.get(parser) {
                        append(child, parser, out, depth + 1)
                    }
                }
                if block {
                    out.push('\n')
                }
            }
            Node::Comment(_) => {}
        }
    }
    let mut out = String::new();
    append(node, parser, &mut out, 0);
    compact(&html_escape::decode_html_entities(&out), MAX_TEXT)
}

// tl 0.7 принимает слитный слеш в <br/> за часть имени и захватывает соседние узлы.
fn normalize_breaks(html: &str) -> std::borrow::Cow<'_, str> {
    if html.contains("<br/>") {
        html.replace("<br/>", "<br>").into()
    } else {
        html.into()
    }
}

fn fragment(raw: &str) -> String {
    let normalized = normalize_breaks(raw);
    let Ok(dom) = tl::parse(&normalized, tl::ParserOptions::default()) else {
        return String::new();
    };
    let parser = dom.parser();
    let mut out = String::new();
    for handle in dom.children() {
        if let Some(node) = handle.get(parser) {
            let text = plain(node, parser);
            if !text.is_empty() {
                out.push_str(&text);
                out.push('\n');
            }
        }
        if out.len() >= 4 * MAX_TEXT {
            break;
        }
    }
    compact(&out, MAX_TEXT)
}

fn attr(tag: &HTMLTag<'_>, key: &str) -> Option<String> {
    let s = tag.attributes().get(key)??.as_utf8_str();
    Some(html_escape::decode_html_entities(&s).into_owned())
}

fn image_url(base: &str, raw: &str) -> Option<String> {
    if raw.trim().is_empty() || raw.len() > 1024 {
        return None;
    }
    let origin = Url::parse(base).ok()?;
    let url = origin.join(raw.trim()).ok()?;
    (url.origin() == origin.origin() && url.username().is_empty() && url.password().is_none())
        .then(|| url.to_string())
}

fn valid_slug(slug: &str) -> bool {
    !slug.is_empty()
        && slug.len() <= 180
        && slug
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
}

fn quest(raw: &str) -> Result<Page, String> {
    let feed: serde_json::Value =
        serde_json::from_str(raw).map_err(|_| "Неверный формат ленты Magic Quest")?;
    let data = feed
        .get("data")
        .and_then(|d| d.as_array())
        .ok_or("Список Magic Quest отсутствует")?;
    let per_page = feed["meta"]["per_page"]
        .as_u64()
        .unwrap_or(data.len() as u64)
        .clamp(1, LIMIT as u64) as usize;
    let total = feed["meta"]["total"]
        .as_u64()
        .unwrap_or(data.len() as u64)
        .min(LIMIT as u64) as usize;
    let total = total.min(MAX_PAGES * per_page);
    let pages = total.div_ceil(per_page).max(1);
    let entries = data
        .iter()
        .filter_map(|post| {
            let slug = post["slug"].as_str()?;
            let title = compact(&fragment(post["title"].as_str()?), 140);
            if !valid_slug(slug) || title.is_empty() {
                return None;
            }
            let mut body = fragment(post["text"].as_str().unwrap_or_default());
            if body.is_empty() {
                body = fragment(post["short_text"].as_str().unwrap_or_default())
            }
            Some(Entry {
                title,
                body,
                date: moscow_date(post["created_at"].as_str()?)?,
                url: Some(format!("https://magic-quest.ru/news/{slug}")),
                image: post["image"]
                    .as_str()
                    .and_then(|s| image_url("https://api.magic-quest.ru/storage/", s)),
            })
        })
        .take(LIMIT)
        .collect();
    Ok(Page {
        entries,
        total,
        pages,
    })
}

fn world(raw: &str) -> Result<Vec<Entry>, String> {
    let normalized = normalize_breaks(raw);
    let doc = tl::parse(&normalized, tl::ParserOptions::default())
        .map_err(|_| "Неверный формат ленты Magic World")?;
    let parser = doc.parser();
    let mut result = Vec::new();
    for node in doc.nodes() {
        let Some(card) = node.as_tag().filter(|t| t.name().as_utf8_str() == "a") else {
            continue;
        };
        let Some(href) = attr(card, "href") else {
            continue;
        };
        let Some(slug) = href.strip_prefix("/news/?post=").filter(|s| valid_slug(s)) else {
            continue;
        };
        let Some(head) = card
            .query_selector(parser, "h2")
            .and_then(|mut it| it.next())
            .and_then(|h| h.get(parser))
        else {
            continue;
        };
        let title = compact(&plain(head, parser), 140);
        if title.is_empty() {
            continue;
        }
        let Some(mut rows) = card.query_selector(parser, "p") else {
            continue;
        };
        let Some(date) = rows
            .next()
            .and_then(|h| h.get(parser))
            .and_then(|n| russian_date(&plain(n, parser)))
        else {
            continue;
        };
        let body = rows
            .next()
            .and_then(|h| h.get(parser))
            .map(|n| plain(n, parser))
            .unwrap_or_default();
        let image = card
            .query_selector(parser, "img")
            .and_then(|mut it| it.next())
            .and_then(|h| h.get(parser)?.as_tag())
            .and_then(|tag| attr(tag, "src"))
            .and_then(|src| image_url(WORLD, &src));
        result.push(Entry {
            title,
            date,
            body,
            url: Some(format!("{WORLD}?post={slug}")),
            image,
        });
        if result.len() == LIMIT {
            break;
        }
    }
    Ok(result)
}

pub(crate) fn reload_image_url(link: &Url) -> bool {
    let Some(cdn) = link
        .host_str()
        .and_then(|host| host.strip_prefix("cdn")?.strip_suffix(".telesco.pe"))
    else {
        return false;
    };
    link.scheme() == "https"
        && link.as_str().len() <= 1024
        && link.username().is_empty()
        && link.password().is_none()
        && link.port().is_none()
        && link.fragment().is_none()
        && (1..=2).contains(&cdn.len())
        && cdn.bytes().all(|b| b.is_ascii_digit())
        && link.path().strip_prefix("/file/").is_some_and(|file| {
            !file.is_empty()
                && file
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
        })
}

// В Telegram фотография поста — фон ссылки на сам пост. Обычные img
// содержат аватар канала, а другие фоновые изображения могут быть эмодзи.
fn reload_photo<'a>(msg: &HTMLTag<'a>, parser: &Parser<'a>, post: &str) -> Option<String> {
    msg.query_selector(parser, ".tgme_widget_message_photo_wrap")?
        .find_map(|handle| {
            let tag = handle.get(parser)?.as_tag()?;
            if tag.name().as_utf8_str() != "a" || attr(tag, "href")? != post {
                return None;
            }
            let style = attr(tag, "style")?;
            let css = style.split(';').find_map(|item| {
                let (key, value) = item.split_once(':')?;
                (key.trim() == "background-image").then(|| value.trim())
            })?;
            let value = css.strip_prefix("url(")?.strip_suffix(')')?.trim();
            let raw = match value.as_bytes().first()? {
                b'\'' => value.strip_prefix('\'')?.strip_suffix('\'')?,
                b'"' => value.strip_prefix('"')?.strip_suffix('"')?,
                _ => value,
            };
            let link = Url::parse(raw).ok()?;
            reload_image_url(&link).then(|| link.into())
        })
}

fn reload(raw: &str) -> Result<Vec<Entry>, String> {
    let normalized = normalize_breaks(raw);
    let doc = tl::parse(&normalized, tl::ParserOptions::default())
        .map_err(|_| "Неверный формат ленты Magic Reload")?;
    let parser = doc.parser();
    let mut result = Vec::new();
    for node in doc.nodes().iter().rev() {
        let Some(msg) = node
            .as_tag()
            .filter(|t| t.attributes().is_class_member("tgme_widget_message"))
        else {
            continue;
        };
        let Some(id) = attr(msg, "data-post")
            .and_then(|s| s.strip_prefix("MagicReloaded/")?.parse::<u64>().ok())
        else {
            continue;
        };
        let url = format!("https://t.me/MagicReloaded/{id}");
        let image = reload_photo(msg, parser, &url);
        let body = msg
            .query_selector(parser, ".tgme_widget_message_text")
            .and_then(|mut it| {
                it.find_map(|h| {
                    h.get(parser).filter(|n| {
                        n.as_tag()
                            .is_some_and(|t| t.attributes().is_class_member("js-message_text"))
                    })
                })
            })
            .map(|text| plain(text, parser))
            .unwrap_or_default();
        if (body.is_empty() && image.is_none()) || body == "Channel created" {
            continue;
        }
        let Some(date) = msg
            .query_selector(parser, ".tgme_widget_message_date")
            .and_then(|mut it| it.next())
            .and_then(|h| h.get(parser)?.as_tag())
            .and_then(|d| d.query_selector(parser, "time")?.next())
            .and_then(|h| attr(h.get(parser)?.as_tag()?, "datetime"))
            .and_then(|t| moscow_date(&t))
        else {
            continue;
        };
        let title = match id {
            _ if body.is_empty() => "Фотография",
            18 => "Как идёт работа над обновлением",
            17 => "Переезд и большое обновление",
            16 => "Способности нового персонажа",
            15 => "Календарь наград и ежедневные задания",
            14 => "Боты для арен и турниров",
            _ => body
                .lines()
                .next()
                .unwrap_or("Новости Magic Reload")
                .trim_matches(|c: char| !c.is_alphanumeric()),
        };
        let title = if title.is_empty() {
            "Новости Magic Reload".into()
        } else {
            compact(title, 90)
        };
        result.push(Entry {
            title,
            date,
            body,
            url: Some(url),
            image,
        });
        if result.len() == LIMIT {
            break;
        }
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(id: &str, text: &str) -> Result<Vec<Entry>, String> {
        parse_page(id, text).map(|page| page.entries)
    }

    #[test]
    fn quest_pagination_uses_the_same_response_and_bounds_requests() {
        let payload = |total, per_page| {
            serde_json::json!({
                "meta":{"total":total,"per_page":per_page},
                "data":[{"slug":"news-1","title":"A","created_at":"2026-01-03T11:00:00Z"}]
            })
            .to_string()
        };
        for (total, size, expected) in [
            (36, 6, (36, 6)),
            (13, 6, (13, 3)),
            (1000, 6, (48, 8)),
            (1000, 0, (8, 8)),
        ] {
            let page = parse_page("quest", &payload(total, size)).unwrap();
            assert_eq!((page.total, page.pages), expected);
        }
    }

    #[test]
    fn quest_text_and_urls() {
        let raw = r#"{"data":[{"slug":"a-1","title":"A &amp; B","text":"<p>First<br>Second</p><script>hidden</script><p>Third</p>","image":"news/a.jpg","created_at":"2026-08-07T23:43:50.000000Z"}]}"#;
        let entries = parse("quest", raw).unwrap();
        assert_eq!(entries[0].title, "A & B");
        assert_eq!(entries[0].body, "First\nSecond\nThird");
        assert_eq!(entries[0].date, "08.08.2026");
        assert_eq!(
            entries[0].image.as_deref(),
            Some("https://api.magic-quest.ru/storage/news/a.jpg")
        );
        assert_eq!(
            entries[0].url.as_deref(),
            Some("https://magic-quest.ru/news/a-1")
        );
    }
    #[test]
    fn world_card_only() {
        let raw = r#"<a href="/news/?lang=ru">Ru</a><a href="/news/?post=patch"><img src="/news/cover.php?post=patch"><p>14 ноября 2026</p><h2>Патч</h2><p>Текст <b>поста</b></p></a>"#;
        let entries = parse("world", raw).unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].date, "14.11.2026");
        assert_eq!(entries[0].body, "Текст поста");
        assert_eq!(
            entries[0].image.as_deref(),
            Some("https://magic-world.life/news/cover.php?post=patch")
        );
    }
    #[test]
    fn reload_channel_and_dates() {
        let raw = r#"<div class="tgme_widget_message" data-post="MagicReloaded/1"><div class="tgme_widget_message_text js-message_text">Channel created</div><a class="tgme_widget_message_date"><time datetime="2026-01-03T11:00:00Z">ago</time></a></div>
        <div class="tgme_widget_message" data-post="Other/2"><div class="tgme_widget_message_text js-message_text">Other</div><a class="tgme_widget_message_date"><time datetime="2026-01-03T11:00:00Z">ago</time></a></div>
        <div class="tgme_widget_message" data-post="MagicReloaded/18"><div class="tgme_widget_message_text js-message_text">Title<br/>Paragraph</div><a class="tgme_widget_message_date"><time datetime="2026-07-14T22:00:00Z">ago</time></a></div>"#;
        let entries = parse("reload", raw).unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].date, "15.07.2026");
        assert_eq!(entries[0].title, "Как идёт работа над обновлением");
        assert_eq!(entries[0].body, "Title\nParagraph");
    }

    #[test]
    fn reload_pictures_belong_to_their_own_post() {
        let raw = r#"
        <div class="tgme_widget_message" data-post="MagicReloaded/4">
          <a class="tgme_widget_message_photo_wrap 123" href="https://t.me/MagicReloaded/4" style="width:671px;background-image:url('https://cdn4.telesco.pe/file/a.jpg')"></a>
          <a class="tgme_widget_message_date"><time datetime="2026-05-06T12:10:09Z"></time></a>
        </div>
        <div class="tgme_widget_message" data-post="MagicReloaded/17">
          <img src="https://cdn4.telesco.pe/file/avatar.jpg">
          <a class="tgme_widget_message_photo_wrap" href="https://t.me/MagicReloaded/17" style="background-image: url(&quot;https://cdn2.telesco.pe/file/b.jpg&quot;);"></a>
          <div class="tgme_widget_message_text js-message_text">News</div>
          <a class="tgme_widget_message_date"><time datetime="2026-06-26T17:51:04Z"></time></a>
        </div>
        <div class="tgme_widget_message" data-post="MagicReloaded/18">
          <img src="https://cdn4.telesco.pe/file/avatar.jpg">
          <i class="emoji" style="background-image:url('https://cdn4.telesco.pe/file/icon.jpg')"></i>
          <a class="tgme_widget_message_photo_wrap" href="https://t.me/Other/18" style="background-image:url('https://cdn4.telesco.pe/file/other.jpg')"></a>
          <a class="tgme_widget_message_photo_wrap" href="https://t.me/MagicReloaded/17" style="background-image:url('https://cdn4.telesco.pe/file/previous.jpg')"></a>
          <div class="tgme_widget_message_text js-message_text">No picture</div>
          <a class="tgme_widget_message_date"><time datetime="2026-07-14T18:50:53Z"></time></a>
        </div>"#;
        let entries = parse("reload", raw).unwrap();
        assert_eq!(entries.len(), 3);
        assert!(entries[0].image.is_none());
        assert_eq!(
            entries[1].image.as_deref(),
            Some("https://cdn2.telesco.pe/file/b.jpg")
        );
        assert_eq!(
            entries[2].image.as_deref(),
            Some("https://cdn4.telesco.pe/file/a.jpg")
        );
        assert_eq!(entries[2].title, "Фотография");
        assert_eq!(entries[2].date, "06.05.2026");
        assert!(entries[2].body.is_empty());
    }

    #[test]
    fn reload_only_accepts_telegram_photo_hosts() {
        for value in [
            "http://cdn4.telesco.pe/file/a.jpg",
            "https://cdn4.telesco.pe.invalid/file/a.jpg",
            "https://guest@cdn4.telesco.pe/file/a.jpg",
            "https://cdn4.telesco.pe:8443/file/a.jpg",
            "https://cdn4.telesco.pe/notfile/a.jpg",
            "https://cdn4.telesco.pe/file/a.jpg#fragment",
            "https://cdn4.telesco.pe/file/dir/a.jpg",
            "https://cdn.telesco.pe/file/a.jpg",
            "https://cdnfoo.telesco.pe/file/a.jpg",
        ] {
            assert!(!reload_image_url(&Url::parse(value).unwrap()));
        }
    }

    #[test]
    fn restrict_remote_data() {
        for value in [
            "//elsewhere.invalid/a.jpg",
            "https://guest@magic-world.life/x",
            "http://magic-world.life/x",
            "javascript:alert(1)",
            "https://magic-world.life:4545/",
        ] {
            assert!(image_url(WORLD, value).is_none());
        }
        assert!(parse("world", "<html></html>").is_err());
        assert!(parse("reload", &"X".repeat(MAX_FEED + 1)).is_err());
        assert!(parse("quest", "{}").is_err());
    }
}
