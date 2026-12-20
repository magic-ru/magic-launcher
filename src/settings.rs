use super::*;
use interface::{SiteHint, icon};

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Field {
    Source,
    Online,
}

impl Field {
    pub fn default_value(self, id: &str) -> &'static str {
        match self {
            Self::Source => source(id),
            Self::Online => online::default_url(id),
        }
    }
}

pub(super) struct Fields {
    pub source: Entity<UrlInput>,
    pub online: Entity<UrlInput>,
}

impl Fields {
    pub fn new(id: &str, prefs: &Preferences, cx: &mut Context<Launcher>) -> Self {
        let mut input = |value| {
            let field = cx.new(|cx| UrlInput::new(value, cx));
            cx.observe(&field, |_, _, cx| cx.notify()).detach();
            field
        };
        Self {
            source: input(prefs.url(id)),
            online: input(prefs.online_url(id).to_owned()),
        }
    }

    pub fn input(&self, kind: Field) -> &Entity<UrlInput> {
        match kind {
            Field::Source => &self.source,
            Field::Online => &self.online,
        }
    }
}

impl Preferences {
    fn set_source(&mut self, id: &str, value: &str) -> Result<(), String> {
        if value == source(id) {
            self.sources.remove(id);
        } else {
            download::validate_url(value)?;
            self.sources.insert(id.into(), value.into());
        }
        Ok(())
    }
}

impl Launcher {
    pub fn edited(&self, cx: &App) -> bool {
        self.games.iter().zip(&self.fields).any(|(game, fields)| {
            fields.source.read(cx).value() != self.prefs.url(game.id)
                || fields.online.read(cx).value() != self.prefs.online_url(game.id)
        })
    }

    pub fn restore_fields(&self, cx: &mut Context<Self>) {
        for (game, fields) in self.games.iter().zip(&self.fields) {
            fields
                .source
                .update(cx, |input, cx| input.set_value(self.prefs.url(game.id), cx));
            fields.online.update(cx, |input, cx| {
                input.set_value(self.prefs.online_url(game.id).to_owned(), cx)
            });
        }
    }

    pub fn save_source(&mut self, id: &str, value: &str) -> Result<(), String> {
        download::validate_url(value)?;
        if self.prefs.url(id) != value {
            let mut next = self.prefs.clone();
            next.set_source(id, value)?;
            self.commit_preferences(next)?;
        }
        Ok(())
    }

    pub fn save_addresses(&mut self, cx: &mut Context<Self>) -> Result<(), String> {
        let previous = self.prefs.clone();
        let mut next = previous.clone();
        for (i, game) in self.games.iter().enumerate() {
            let fields = &self.fields[i];
            let src = fields.source.read(cx).value();
            let online = fields.online.read(cx).value();
            if src != previous.url(game.id) {
                next.set_source(game.id, src.trim())
                    .map_err(|e| format!("{} · Обновления — {e}", TITLES[i]))?;
            }
            if online != previous.online_url(game.id) {
                next.set_online_url(game.id, &online)
                    .map_err(|e| format!("{} · Онлайн — {e}", TITLES[i]))?;
            }
        }
        self.commit_preferences(next)?;
        self.restore_fields(cx);
        for i in 0..self.games.len() {
            let id = self.games[i].id;
            if self.prefs.url(id) != previous.url(id) {
                self.check_updates(i, cx);
            }
            if self.prefs.online_url(id) != previous.online_url(id) {
                self.watch_online(i, cx);
            }
        }
        Ok(())
    }

    fn address(
        &self,
        i: usize,
        kind: Field,
        small: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let id = self.games[i].id;
        let online = kind == Field::Online;
        let field = self.fields[i].input(kind);
        let value = field.read(cx).value();
        let focused = field.read(cx).focus_handle(cx).is_focused(window);
        let changed = if online {
            value != self.prefs.online_url(id)
        } else {
            value != self.prefs.url(id)
        };
        let tint = if focused || changed { GOLD } else { 0x3c393a };
        let mut heading = row().w_full().justify_between().child(
            label(
                if online {
                    "Счётчик онлайна"
                } else {
                    "Источник обновлений"
                },
                12.,
                MUTED,
            )
            .line_height(px(16.)),
        );
        if online {
            heading = heading.child(
                row()
                    .id(("open-counter", i))
                    .gap_1()
                    .cursor_pointer()
                    .child(
                        label(
                            if changed {
                                "Открыть".into()
                            } else {
                                self.online[i].label()
                            },
                            11.5,
                            GOLD,
                        )
                        .line_height(px(16.)),
                    )
                    .child(icon("External", 12., GOLD))
                    .tooltip(|_, cx| cx.new(|_| SiteHint("Открыть счётчик".into())).into())
                    .on_click(cx.listener(move |s, _, w, cx| s.act(Action::OpenOnline(i), w, cx))),
            );
        } else if !changed {
            let (msg, fg) = match self.updates[i].state {
                availability::State::Unavailable => ("Недоступен", 0xffab83),
                availability::State::NoSource => ("Нет адреса", MUTED),
                availability::State::Checking => ("Проверяем…", MUTED),
                _ => ("", MUTED),
            };
            heading = heading.child(label(msg, 11.5, fg).line_height(px(16.)));
        }
        let reset = value != kind.default_value(id);
        column()
            .w_full()
            .min_w_0()
            .gap(px(if small { 2. } else { 5. }))
            .child(heading)
            .child(
                row()
                    .w_full()
                    .min_w_0()
                    .h(px(if small { 28. } else { 34. }))
                    .bg(rgb(INK))
                    .border_1()
                    .border_color(rgb(tint))
                    .rounded(px(6.))
                    .pl(px(9.))
                    .pr(px(if reset { 3. } else { 9. }))
                    .child(div().min_w_0().flex_1().child(field.clone()))
                    .when(reset, |v| {
                        v.child(
                            row()
                                .id((
                                    if online {
                                        "reset-online"
                                    } else {
                                        "reset-download"
                                    },
                                    i,
                                ))
                                .size(px(24.))
                                .justify_center()
                                .rounded(px(4.))
                                .cursor_pointer()
                                .hover(|v| v.bg(rgb(0x413730)))
                                .child(icon("Reset", 14., MUTED))
                                .tooltip(|_, cx| {
                                    cx.new(|_| SiteHint("Вернуть исходный адрес".into())).into()
                                })
                                .on_click(cx.listener(move |s, _, w, cx| {
                                    s.act(Action::ResetAddress(i, kind), w, cx)
                                })),
                        )
                    }),
            )
    }

    fn settings_card(
        &self,
        i: usize,
        small: bool,
        narrow: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let game = &self.games[i];
        let (site, caption) = self.site(i);
        let inset = if small || narrow { 10. } else { 16. };
        let path = &game.game_dir;
        let display = dirs::home_dir()
            .and_then(|home| path.strip_prefix(home).ok())
            .map(|tail| PathBuf::from("~").join(tail))
            .unwrap_or_else(|| path.clone());
        let hint = path.display().to_string();
        let id = game.id;
        let downloading = self.downloading(i);
        let busy = self.launching[i];
        let name = if narrow {
            TITLES[i].into()
        } else {
            format!("Magic {}", TITLES[i])
        };
        let headline = row()
            .relative()
            .w_full()
            .h(px(if small { 44. } else { 60. }))
            .flex_shrink_0()
            .overflow_hidden()
            .child(
                img(self.art[i].clone())
                    .absolute()
                    .size_full()
                    .object_fit(ObjectFit::Cover),
            )
            .child(div().absolute().size_full().bg(linear_gradient(
                90.,
                linear_color_stop(rgba(0x201c1bff), 0.),
                linear_color_stop(rgba(0x17151698), 1.),
            )))
            .child(
                row()
                    .relative()
                    .w_full()
                    .px(px(inset))
                    .gap_2()
                    .child(
                        img(self.portraits[i].clone())
                            .size(px(if small { 28. } else { 34. }))
                            .object_fit(ObjectFit::Cover)
                            .rounded(px(6.))
                            .flex_shrink_0(),
                    )
                    .child(
                        label(name, if narrow { 15. } else { 17. }, PAPER)
                            .font_weight(FontWeight::SEMIBOLD)
                            .truncate(),
                    )
                    .child(
                        row()
                            .id(("settings-site", i))
                            .cursor_pointer()
                            .size(px(22.))
                            .justify_center()
                            .child(icon("Globe", 15., MUTED))
                            .tooltip(move |_, cx| cx.new(|_| SiteHint(caption.into())).into())
                            .on_click(move |_, _, cx| cx.open_url(site)),
                    )
                    .child(
                        row()
                            .id(("update", i))
                            .ml_auto()
                            .flex_shrink_0()
                            .gap_1()
                            .bg(rgba(0x191615e8))
                            .rounded(px(6.))
                            .border_1()
                            .border_color(rgb(0x785a39))
                            .px(px(10.))
                            .h(px(if small { 26. } else { 30. }))
                            .when(busy, |b| b.opacity(0.45))
                            .when(!busy, |b| b.cursor_pointer().hover(|v| v.bg(rgb(0x483524))))
                            .child(icon(if downloading { "X" } else { "Download" }, 14., GOLD))
                            .child(
                                label(
                                    if downloading {
                                        "Отменить"
                                    } else if game.ready {
                                        "Обновить"
                                    } else {
                                        "Скачать"
                                    },
                                    12.5,
                                    GOLD,
                                )
                                .font_weight(FontWeight::SEMIBOLD),
                            )
                            .tooltip(move |_, cx| {
                                if downloading {
                                    return cx.new(|_| SiteHint("Отменить загрузку".into())).into();
                                }
                                if busy {
                                    return cx
                                        .new(|_| {
                                            SiteHint("Дождитесь завершения текущей операции".into())
                                        })
                                        .into();
                                }
                                let destination = projects::install_dir(id)
                                    .map(|p| {
                                        format!(
                                            "Загрузить и проверить файлы в {}",
                                            p.files.display()
                                        )
                                    })
                                    .unwrap_or_else(|e| e);
                                cx.new(|_| SiteHint(destination)).into()
                            })
                            .on_click(cx.listener(move |s, _, w, cx| {
                                s.act(
                                    if downloading {
                                        Action::Cancel(i)
                                    } else {
                                        Action::Install(i)
                                    },
                                    w,
                                    cx,
                                )
                            })),
                    ),
            );
        let folder = row()
            .w_full()
            .gap_2()
            .min_w_0()
            .h(px(if small { 22. } else { 28. }))
            .child(
                row()
                    .id(("open-dir", i))
                    .flex_1()
                    .min_w_0()
                    .gap_2()
                    .cursor_pointer()
                    .child(icon("FolderOpen", 16., MUTED))
                    .child(label(display.display().to_string(), 13., PAPER).truncate())
                    .tooltip(move |_, cx| {
                        cx.new(|_| SiteHint(format!("Открыть папку · {hint}")))
                            .into()
                    })
                    .on_click(cx.listener(move |s, _, w, cx| s.act(Action::OpenDir(i), w, cx))),
            )
            .child(
                row()
                    .id(("choose-dir", i))
                    .when(downloading, |b| b.opacity(0.45))
                    .when(!downloading, |b| b.cursor_pointer())
                    .py_1()
                    .child(label("Изменить", 12.5, GOLD))
                    .on_click(cx.listener(move |s, _, w, cx| s.act(Action::Browse(i), w, cx))),
            );
        column()
            .flex_1()
            .min_w_0()
            .h_full()
            .bg(rgb(PANEL))
            .border_1()
            .border_color(rgb(0x393435))
            .rounded(px(11.))
            .overflow_hidden()
            .child(headline)
            .child(
                column()
                    .flex_1()
                    .w_full()
                    .px(px(inset))
                    .pt(px(if small { 5. } else { 9. }))
                    .pb(px(if small { 8. } else { 15. }))
                    .justify_between()
                    .child(folder)
                    .child(self.address(i, Field::Source, small, window, cx))
                    .child(self.address(i, Field::Online, small, window, cx)),
            )
    }

    pub fn settings(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        let size = window.viewport_size();
        let small = size.height < px(655.);
        let narrow = size.width < px(1080.);
        let gap = if small { 9. } else { 16. };
        let dirty = self.edited(cx);
        let mut top = row()
            .w_full()
            .h(px(if small { 34. } else { 40. }))
            .gap_2()
            .flex_shrink_0()
            .child(
                label("Настройки", if small { 23. } else { 28. }, PAPER)
                    .font_weight(FontWeight::BOLD),
            );
        if !dirty && let Some(Ok(message)) = &self.note {
            top = top.child(label(message.clone(), 13., GOLD).ml_auto().truncate());
        }
        if dirty {
            for (id, text, action, primary) in [
                ("discard", "Отменить", Action::DiscardAddresses, false),
                ("save", "Сохранить", Action::SaveAddresses, true),
            ] {
                top = top.child(
                    row()
                        .id(id)
                        .when(!primary, |v| v.ml_auto())
                        .px_4()
                        .h(px(if small { 30. } else { 36. }))
                        .rounded(px(7.))
                        .cursor_pointer()
                        .bg(rgb(if primary { GOLD } else { PANEL }))
                        .hover(move |e| e.bg(rgb(if primary { 0xffcf88 } else { 0x353236 })))
                        .child(
                            label(text, 14., if primary { INK } else { PAPER })
                                .font_weight(FontWeight::SEMIBOLD),
                        )
                        .on_click(cx.listener(move |s, _, w, cx| s.act(action, w, cx))),
                );
            }
        }
        let mut grid = column()
            .id("settings-grid")
            .w_full()
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .gap(px(gap));
        for first in (0..self.games.len()).step_by(2) {
            grid = grid.child(
                row()
                    .w_full()
                    .flex_1()
                    .min_h(px(if small { 178. } else { 235. }))
                    .max_h(px(284.))
                    .gap(px(gap))
                    .child(self.settings_card(first, small, narrow, window, cx))
                    .when(first + 1 < self.games.len(), |r| {
                        r.child(self.settings_card(first + 1, small, narrow, window, cx))
                    }),
            );
        }
        row().size_full().justify_center().child(
            column()
                .size_full()
                .max_w(px(1320.))
                .max_h(px(640.))
                .gap(px(gap))
                .child(top)
                .child(grid),
        )
    }
}

#[cfg(test)]
mod tests {
    use crate::{Preferences, source};

    #[test]
    fn one_save_can_update_different_games_independently() {
        let mut prefs = Preferences::default();
        prefs
            .set_source("classic", "https://example.org/classic.zip")
            .unwrap();
        prefs
            .set_online_url("world", "https://example.org/count")
            .unwrap();
        let saved: Preferences =
            serde_json::from_slice(&serde_json::to_vec(&prefs).unwrap()).unwrap();
        assert_eq!(saved.url("classic"), "https://example.org/classic.zip");
        assert_eq!(saved.url("world"), source("world"));
        assert_eq!(saved.online_url("world"), "https://example.org/count");
        assert_eq!(
            saved.online_url("classic"),
            crate::online::default_url("classic")
        );
    }

    #[test]
    fn invalid_source_preserves_previous_value_and_reset_clears_override() {
        let mut prefs = Preferences::default();
        prefs
            .set_source("quest", "https://example.org/quest.zip")
            .unwrap();
        assert!(prefs.set_source("quest", "file:///tmp/other").is_err());
        assert_eq!(prefs.url("quest"), "https://example.org/quest.zip");
        prefs.set_source("quest", source("quest")).unwrap();
        assert!(prefs.sources.is_empty());
    }
}
