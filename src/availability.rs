use crate::{Launcher, download, world};
use gpui::Context;
use std::{io::Read, time::Duration};

#[derive(Default, Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    #[default]
    Unknown,
    Checking,
    Available,
    Unavailable,
    NoSource,
}

impl State {
    pub fn label(self) -> &'static str {
        match self {
            Self::Unknown => "Источник не проверен",
            Self::Checking => "Проверяем источник обновлений…",
            Self::Available => "Источник обновлений доступен",
            Self::Unavailable => "Обновление клиента сейчас недоступно",
            Self::NoSource => "Укажите адрес загрузки для этой платформы",
        }
    }
}

#[derive(Default)]
pub struct Source {
    pub state: State,
    generation: u64,
    address: String,
}

impl Source {
    pub fn finish(&mut self, state: State) {
        self.generation += 1;
        self.state = state;
    }
}

fn recognized(bytes: &[u8]) -> bool {
    if bytes.starts_with(b"PK\x03\x04") {
        return true;
    }
    let text = String::from_utf8_lossy(bytes);
    let text = text.trim_start_matches('\u{feff}').trim_start();
    !text.starts_with('<')
        && text
            .split('\'')
            .nth(3)
            .is_some_and(|s| s.len() == 32 && s.bytes().all(|c| c.is_ascii_hexdigit()))
}

// Ответ с HTML-заглушкой даже при HTTP 200 не означает доступность раздачи.
fn probe(id: &str, address: &str) -> bool {
    let Ok((url, direct)) = download::source_urls(address) else {
        return false;
    };
    if id == "world" && address == world::official_url() {
        return world::available();
    }
    let agent = ureq::Agent::config_builder()
        .https_only(url.scheme() == "https")
        .timeout_connect(Some(Duration::from_secs(3)))
        .timeout_global(Some(Duration::from_secs(6)))
        .max_redirects(4)
        .build()
        .new_agent();
    for target in std::iter::once(url).chain(direct) {
        let Ok(res) = agent
            .get(target.as_str())
            .header("Range", "bytes=0-4095")
            .header("Accept-Encoding", "identity")
            .call()
        else {
            continue;
        };
        if !matches!(res.status().as_u16(), 200 | 206) {
            continue;
        }
        let mut bytes = Vec::new();
        if res
            .into_body()
            .into_reader()
            .take(4096)
            .read_to_end(&mut bytes)
            .is_ok()
            && recognized(&bytes)
        {
            return true;
        }
    }
    false
}

impl Launcher {
    pub fn check_updates(&mut self, index: usize, cx: &mut Context<Self>) {
        if self.downloading(index) {
            return;
        }
        let id = self.games[index].id;
        let address = self.prefs.url(id);
        let source = &mut self.updates[index];
        if address.is_empty() {
            source.finish(State::NoSource);
            return;
        }
        if source.state == State::Checking && source.address == address {
            return;
        }
        source.address = address.clone();
        source.finish(State::Checking);
        let generation = source.generation;
        let task = blocking::unblock(move || probe(id, &address));
        cx.spawn(async move |this, cx| {
            let ok = task.await;
            let _ = this.update(cx, |app, cx| {
                let current = &mut app.updates[index];
                if current.generation == generation {
                    current.state = if ok {
                        State::Available
                    } else {
                        State::Unavailable
                    };
                    cx.notify();
                }
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn checks_the_payload_not_just_success_status() {
        assert!(!recognized(b"<html>not available</html>"));
        assert!(recognized(b"PK\x03\x04"));
        assert!(recognized(
            b"var files = {\n 'a.swf': '0123456789abcdef0123456789abcdef',",
        ));
        assert!(!recognized(b"{}"));
    }
}
