//! Public counters used by the original Magic server monitor.
use crate::Launcher;
use gpui::Context;
use serde_json::Value;
use std::time::Duration;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Online {
    Loading,
    #[default]
    Unknown,
    Unavailable,
    Players(u32),
}

impl Online {
    pub fn label(self) -> String {
        match self {
            Self::Loading => "Онлайн …".into(),
            Self::Unknown => "Онлайн · нет данных".into(),
            Self::Unavailable => "Сервер недоступен".into(),
            Self::Players(count) => format!("Онлайн  {count}"),
        }
    }
}

pub fn default_url(id: &str) -> &'static str {
    match id {
        "classic" => "http://46.8.221.103/api/players-online",
        "quest" => "https://api.magic-quest.ru/api/players-online",
        "reload" => "https://magic-reload.ru/register/api/status",
        "world" => "https://magic-world.life/api/players-online/",
        _ => "",
    }
}

pub fn validate(url: &str) -> Result<(), String> {
    let invalid = "Укажите адрес счётчика HTTP или HTTPS без логина и пароля";
    let parsed = url::Url::parse(url).map_err(|_| invalid)?;
    if !matches!(parsed.scheme(), "http" | "https")
        || !parsed.has_host()
        || !parsed.username().is_empty()
        || parsed.password().is_some()
        || parsed.fragment().is_some()
    {
        return Err(invalid.into());
    }
    Ok(())
}

fn parse(body: &str) -> Option<Online> {
    let json: Value = serde_json::from_str(body).ok()?;
    let count = match json.get("status") {
        Some(status) if status == "offline" => return Some(Online::Unavailable),
        Some(status) if status != "online" => return None,
        _ => json.get("data").or_else(|| json.get("online"))?,
    };
    let players = match count {
        Value::String(number) => number.parse::<u32>().ok()?,
        _ => count.as_u64()?.try_into().ok()?,
    };
    Some(Online::Players(players))
}

fn status(url: &str, response: Option<&str>) -> Online {
    match response {
        Some(body) => parse(body).unwrap_or_default(),
        // У штатного Reload это адрес статуса сервера. Ошибка другого
        // счётчика сама по себе не означает недоступность игрового сервера.
        None if url == default_url("reload") => Online::Unavailable,
        None => Online::Unknown,
    }
}

fn fetch(url: &str) -> Option<String> {
    let mut response = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(6)))
        .max_redirects(0)
        .build()
        .new_agent()
        .get(url)
        .header("Accept", "application/json")
        .call()
        .ok()?;
    if response.status() != 200 {
        return None;
    }
    response
        .body_mut()
        .with_config()
        .limit(65536)
        .read_to_string()
        .ok()
}

impl Launcher {
    pub fn watch_online(&mut self, index: usize, cx: &mut Context<Self>) {
        // Удаление прежней Task отменяет её цикл и доставку просроченного ответа.
        self.online_tasks[index] = None;
        let url = self.prefs.online_url(self.games[index].id).to_owned();
        if validate(&url).is_err() {
            self.online[index] = Online::Unknown;
            return;
        }
        self.online[index] = Online::Loading;
        let executor = cx.background_executor().clone();
        self.online_tasks[index] = Some(cx.spawn(async move |this, cx| {
            loop {
                let delay = executor.timer(Duration::from_secs(60));
                let endpoint = url.clone();
                let result =
                    blocking::unblock(move || status(&endpoint, fetch(&endpoint).as_deref())).await;
                if this
                    .update(cx, |app, cx| {
                        if app.online[index] != result {
                            app.online[index] = result;
                            cx.notify();
                        }
                    })
                    .is_err()
                {
                    return;
                }
                delay.await;
            }
        }));
    }
}

#[cfg(test)]
mod tests {
    use super::{Online, default_url, parse, status, validate};

    #[test]
    fn reload_status_recovers_on_a_successful_poll() {
        let polls = [
            None,
            Some(r#"{"status":"offline"}"#),
            Some(r#"{"status":"online","online":0}"#),
            Some(r#"{"status":"online","online":12}"#),
        ];
        assert_eq!(
            polls.map(|body| status(default_url("reload"), body)),
            [
                Online::Unavailable,
                Online::Unavailable,
                Online::Players(0),
                Online::Players(12)
            ]
        );
        assert_eq!(
            status(default_url("reload"), None).label(),
            "Сервер недоступен"
        );
        assert_eq!(status(default_url("reload"), Some("{}")), Online::Unknown);
        assert_eq!(status(default_url("quest"), None), Online::Unknown);
    }

    #[test]
    fn zero_is_a_valid_count_and_offline_is_a_distinct_state() {
        assert_eq!(
            parse(r#"{"online":"7","status":"online"}"#),
            Some(Online::Players(7))
        );
        assert_eq!(parse(r#"{"data":124}"#), Some(Online::Players(124)));
        assert_eq!(
            parse(r#"{"online":0,"status":"online"}"#),
            Some(Online::Players(0))
        );
        assert_eq!(
            parse(r#"{"online":0,"status":"offline"}"#),
            Some(Online::Unavailable)
        );
    }

    #[test]
    fn missing_or_broken_data_does_not_imply_zero() {
        for body in [
            "<html>",
            "{}",
            r#"{"data":null}"#,
            r#"{"data":-1}"#,
            r#"{"data":4294967296}"#,
        ] {
            assert_eq!(parse(body), None);
        }
        assert_eq!(parse(r#"{"status":"error","online":0}"#), None);
        assert_eq!(parse(r#"{"status":"online"}"#), None);
        assert_eq!(parse(r#"{"data":1}"#), Some(Online::Players(1)));
        assert_eq!(parse(r#"{"online":42}"#), Some(Online::Players(42)));
        assert_eq!(status("https://example.org/count", None), Online::Unknown);
    }

    #[test]
    fn all_projects_have_distinct_valid_counters() {
        let endpoints = crate::projects::IDS.map(default_url);
        for (i, url) in endpoints.iter().enumerate() {
            assert!(validate(url).is_ok());
            assert!(!endpoints[..i].contains(url));
        }
    }

    #[test]
    fn only_http_urls_without_credentials() {
        for url in [
            "https://example.org/api/players-online",
            "http://127.0.0.1:8080/count?q=1",
        ] {
            assert!(validate(url).is_ok());
        }
        for url in [
            "",
            "http://",
            "https://user:pw@example.org",
            "file:///test",
            "javascript:void(0)",
            "https://example.org/#anchor",
        ] {
            assert!(validate(url).is_err());
        }
    }
}
