use super::*;
use std::borrow::Cow;

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Page {
    Home,
    Settings,
    News,
    Article,
}

pub(super) struct Icons;
impl AssetSource for Icons {
    fn load(&self, path: &str) -> gpui::Result<Option<Cow<'static, [u8]>>> {
        let data: &'static [u8] = match path {
            "ArrowRight" => include_bytes!("../assets/icons/ArrowRight.svg"),
            "Reset" => include_bytes!("../assets/icons/Reset.svg"),
            "External" => include_bytes!("../assets/icons/External.svg"),
            "Globe" => include_bytes!("../assets/icons/Globe.svg"),
            "ChevronRight" => include_bytes!("../assets/icons/ChevronRight.svg"),
            "Download" => include_bytes!("../assets/icons/Download.svg"),
            "FolderOpen" => include_bytes!("../assets/icons/FolderOpen.svg"),
            "Gamepad2" => include_bytes!("../assets/icons/Gamepad2.svg"),
            "Minus" => include_bytes!("../assets/icons/Minus.svg"),
            "Newspaper" => include_bytes!("../assets/icons/Newspaper.svg"),
            "Settings" => include_bytes!("../assets/icons/Settings.svg"),
            "Square" => include_bytes!("../assets/icons/Square.svg"),
            "X" => include_bytes!("../assets/icons/X.svg"),
            _ => return Ok(None),
        };
        Ok(Some(Cow::Borrowed(data)))
    }
    fn list(&self, _: &str) -> gpui::Result<Vec<SharedString>> {
        Ok(vec![])
    }
}

pub(super) fn icon(name: &'static str, sz: f32, color: u32) -> Svg {
    svg()
        .path(name)
        .size(px(sz))
        .flex_shrink_0()
        .text_color(rgb(color))
}
fn title(s: impl Into<SharedString>) -> Div {
    label(s, 13., 0xd8d4cd)
        .font_weight(FontWeight::BOLD)
        .whitespace_nowrap()
}
fn shade() -> Div {
    div().absolute().size_full().bg(linear_gradient(
        0.,
        linear_color_stop(rgba(0x100f12fc), 0.),
        linear_color_stop(rgba(0x100f1205), 0.84),
    ))
}
fn cover(pic: &Arc<Image>) -> Img {
    img(pic.clone())
        .absolute()
        .size_full()
        .object_fit(ObjectFit::Cover)
}
pub(super) struct SiteHint(pub(super) String);
impl Render for SiteHint {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        label(self.0.clone(), 13., PAPER)
            .bg(rgb(PANEL))
            .px_3()
            .py_2()
            .rounded_md()
    }
}

impl Launcher {
    fn nav(&self, compact: bool, cx: &mut Context<Self>) -> Div {
        let mut side = column()
            .h_full()
            .bg(rgb(0x151416))
            .w(px(if compact { 74. } else { 184. }))
            .flex_shrink_0()
            .border_r_1()
            .border_color(rgb(0x2d292c))
            .pt(px(if compact { 17. } else { 24. }))
            .pb(px(18.))
            .child(
                row()
                    .w_full()
                    .justify_center()
                    .mb(px(if compact { 21. } else { 30. }))
                    .child(
                        img(self.logo.clone())
                            .w(px(if compact { 55. } else { 108. }))
                            .h(px(if compact { 45. } else { 82. }))
                            .object_fit(ObjectFit::Contain),
                    ),
            );
        for (i, (pic, name, action, on)) in [
            (
                "Gamepad2",
                "Играть",
                Action::Page(Page::Home),
                self.page == Page::Home,
            ),
            (
                "Newspaper",
                "Новости",
                Action::Page(Page::News),
                matches!(self.page, Page::News | Page::Article),
            ),
            (
                "Settings",
                "Настройки",
                Action::Page(Page::Settings),
                self.page == Page::Settings,
            ),
        ]
        .into_iter()
        .enumerate()
        {
            let col = if on { GOLD } else { 0xc6c1ba };
            side = side.child(
                row()
                    .id(("nav", i))
                    .w_full()
                    .relative()
                    .h(px(47.))
                    .gap(px(12.))
                    .when(compact, |v| v.justify_center())
                    .when(!compact, |v| v.pl(px(24.)))
                    .when(on, |v| {
                        v.bg(linear_gradient(
                            90.,
                            linear_color_stop(rgba(0xefb85d24), 0.),
                            linear_color_stop(rgba(0xefb85d00), 1.),
                        ))
                        .child(
                            div()
                                .absolute()
                                .left_0()
                                .h(px(24.))
                                .w(px(3.))
                                .bg(rgb(GOLD))
                                .rounded_r_md(),
                        )
                    })
                    .cursor_pointer()
                    .hover(|v| v.bg(rgb(0x282528)))
                    .child(icon(pic, 18., col))
                    .when(!compact, |v| {
                        v.child(label(name, 14., col).font_weight(FontWeight::SEMIBOLD))
                    })
                    .on_click(cx.listener(move |s, _, w, cx| s.act(action, w, cx))),
            );
        }
        side
    }

    fn caption(&self, cx: &mut Context<Self>) -> Div {
        let mut bar = row().h(px(38.)).w_full().flex_shrink_0().pr_2().child(
            div()
                .h_full()
                .flex_1()
                .on_mouse_down(MouseButton::Left, |e, w, _| {
                    if e.click_count == 2 {
                        w.zoom_window()
                    } else {
                        w.start_window_move()
                    }
                }),
        );
        for (i, (name, a)) in [
            ("Minus", Action::Hide),
            ("Square", Action::Zoom),
            ("X", Action::Close),
        ]
        .into_iter()
        .enumerate()
        {
            bar = bar.child(
                row()
                    .id(("win", i))
                    .w(px(34.))
                    .h(px(28.))
                    .justify_center()
                    .rounded(px(5.))
                    .cursor_pointer()
                    .hover(move |e| {
                        e.bg(rgb(if a == Action::Close {
                            0x9a3e26
                        } else {
                            0x332f2d
                        }))
                    })
                    .child(icon(name, if i == 1 { 13. } else { 16. }, 0xd2cfc9))
                    .on_click(cx.listener(move |s, _, w, cx| s.act(a, w, cx))),
            );
        }
        bar
    }

    fn list(&self, compact: bool, short: bool, cx: &mut Context<Self>) -> Div {
        let p = self.game();
        let chosen = self.selected;
        let (subtitle, color) = match self.online[chosen] {
            online::Online::Unavailable => (online::Online::Unavailable.label(), 0xf5ae8f),
            online::Online::Loading if p.id == "reload" => ("Проверяем сервер…".into(), MUTED),
            _ => (state(p).into(), 0xf5c985),
        };
        let banner = row()
            .w_full()
            .rounded(px(10.))
            .overflow_hidden()
            .h(px(if short { 74. } else { 98. }))
            .flex_shrink_0()
            .relative()
            .child(
                cover(&self.art[chosen])
                    .h(relative(if matches!(chosen, 0 | 3) { 1.65 } else { 1.0 }))
                    .top_0(),
            )
            .child(div().absolute().size_full().bg(linear_gradient(
                90.,
                linear_color_stop(rgba(0x261d17fd), 0.),
                linear_color_stop(rgba(0x2016163a), 1.),
            )))
            .child(
                column()
                    .relative()
                    .pl(px(18.))
                    .gap_1()
                    .child(
                        label(
                            format!("Magic {}", TITLES[chosen]),
                            if compact { 22. } else { 26. },
                            PAPER,
                        )
                        .font_weight(FontWeight::BOLD),
                    )
                    .child(label(subtitle, 13., color)),
            );
        let mut pane = column().flex_1().min_w_0().h_full().child(banner).child(
            row()
                .mt(px(if short { 18. } else { 27. }))
                .mb(px(14.))
                .child(title("СЕРВЕРЫ")),
        );
        for (i, game) in self.games.iter().enumerate() {
            let active = i == chosen;
            let online = self.online[i];
            let (site, caption) = self.site(i);
            let counter = || {
                let color = match online {
                    online::Online::Players(_) => 0x9bd6ab,
                    online::Online::Unavailable => 0xf5ae8f,
                    _ => MUTED,
                };
                row()
                    .gap(px(6.))
                    .min_w_0()
                    .child(
                        div()
                            .size(px(6.))
                            .flex_shrink_0()
                            .rounded_full()
                            .bg(rgb(color)),
                    )
                    .child(
                        label(online.label(), if compact { 11.5 } else { 12. }, color).truncate(),
                    )
            };
            let downloading = self.downloading(i);
            let flag = if downloading {
                "ОТМЕНИТЬ"
            } else if game.ready || game.browser_play() {
                "ИГРАТЬ"
            } else if game.reason == Some("installer") {
                "УСТАНОВИТЬ"
            } else {
                "СКАЧАТЬ"
            };
            let col = if active { GOLD } else { 0xeae5de };
            pane = pane.child(
                row()
                    .id(("server", i))
                    .mb(px(if short { 6. } else { 10. }))
                    .w_full()
                    .h(px(if short { 54. } else { 68. }))
                    .flex_shrink_0()
                    .rounded(px(8.))
                    .relative()
                    .overflow_hidden()
                    .bg(rgb(if active { 0x2b241f } else { 0x1b1a1d }))
                    .when(active, |v| {
                        v.child(div().absolute().left_0().h_full().w(px(3.)).bg(rgb(GOLD)))
                    })
                    .px(px(if compact { 9. } else { 13. }))
                    .gap(px(if compact { 9. } else { 13. }))
                    .cursor_pointer()
                    .hover(move |e| e.bg(rgb(if active { 0x3e3022 } else { 0x2b2828 })))
                    .child(
                        img(self.portraits[i].clone())
                            .size(px(if short { 33. } else { 40. }))
                            .object_fit(ObjectFit::Cover)
                            .rounded(px(7.))
                            .flex_shrink_0(),
                    )
                    .child(
                        column()
                            .min_w_0()
                            .flex_1()
                            .gap(px(3.))
                            .child(
                                label(
                                    if compact {
                                        TITLES[i].to_string()
                                    } else {
                                        format!("Magic {}", TITLES[i])
                                    },
                                    15.,
                                    col,
                                )
                                .font_weight(FontWeight::SEMIBOLD)
                                .truncate(),
                            )
                            .child(counter()),
                    )
                    .child(
                        row()
                            .id(("website", i))
                            .size(px(32.))
                            .justify_center()
                            .flex_shrink_0()
                            .rounded(px(5.))
                            .hover(|v| v.bg(rgb(0x49413b)))
                            .child(icon("Globe", 18., if active { GOLD } else { MUTED }))
                            .tooltip(move |_, cx| {
                                cx.new(|_| SiteHint(format!("{caption} · Magic {}", TITLES[i])))
                                    .into()
                            })
                            .on_click(move |_, _, cx| {
                                cx.stop_propagation();
                                cx.open_url(site);
                            }),
                    )
                    .child(
                        row()
                            .id(("launch", i))
                            .rounded(px(5.))
                            .px(px(if compact { 9. } else { 13. }))
                            .h(px(32.))
                            .gap_2()
                            .bg(rgb(if active { GOLD } else { 0x343235 }))
                            .text_color(rgb(if active { INK } else { PAPER }))
                            .hover(move |v| v.bg(rgb(if active { 0xffd185 } else { 0x554331 })))
                            .text_size(px(11.))
                            .font_weight(FontWeight::BOLD)
                            .child(flag)
                            .on_click(cx.listener(move |s, _, w, cx| {
                                cx.stop_propagation();
                                s.act(
                                    if downloading {
                                        Action::Cancel(i)
                                    } else {
                                        Action::PlayAt(i)
                                    },
                                    w,
                                    cx,
                                )
                            })),
                    )
                    .on_click(cx.listener(move |s, _, w, cx| s.act(Action::Select(i), w, cx))),
            );
        }
        pane.when(
            matches!(
                self.updates[chosen].state,
                availability::State::Unavailable | availability::State::NoSource
            ) && !p.browser_play(),
            |v| v.child(self.update_label(chosen).mt_1()),
        )
    }

    pub(super) fn site(&self, index: usize) -> (&'static str, &'static str) {
        match self.games[index].id {
            "world" => ("https://magic-world.life/", "Официальный сайт"),
            "quest" => ("https://magic-quest.ru/", "Официальный сайт"),
            "reload" => ("https://magic-reload.ru/", "Официальный сайт"),
            _ => ("https://support.muted.top/magic/", "Официальный сайт"),
        }
    }

    pub(super) fn site_link(&self, index: usize) -> Stateful<Div> {
        let (url, text) = self.site(index);
        row()
            .id("project-site")
            .gap_1()
            .cursor_pointer()
            .py_1()
            .child(label(text, 13., GOLD))
            .child(icon("ArrowRight", 14., GOLD))
            .on_click(move |_, _, cx| cx.open_url(url))
    }

    pub(super) fn update_label(&self, index: usize) -> Div {
        let state = self.updates[index].state;
        label(
            state.label(),
            12.,
            if state == crate::availability::State::Unavailable {
                0xffab83
            } else {
                MUTED
            },
        )
        .line_height(px(15.))
    }

    fn news_view(&self, cx: &mut Context<Self>, full: bool, window_height: f32) -> Div {
        let short = window_height < 660.;
        let index = if full { self.news_index } else { self.selected };
        let f = &self.feeds[index];
        let feed_url = match self.games[index].id {
            "world" => Some("https://magic-world.life/news/"),
            "quest" => Some("https://magic-quest.ru/news"),
            "reload" => Some("https://t.me/s/MagicReloaded"),
            _ => None,
        };
        let heading = if full {
            "Новости".into()
        } else {
            format!("Новости Magic {}", TITLES[index])
        };
        let mut body = column()
            .h_full()
            .min_w_0()
            .when(!full, |v| v.w(relative(0.50)))
            .when(full, |v| v.w_full())
            .child(
                row()
                    .justify_between()
                    .mb_3()
                    .flex_shrink_0()
                    .when(!full, |v| v.h(px(28.)))
                    .child(
                        label(heading, if full { 26. } else { 18. }, PAPER)
                            .font_weight(FontWeight::BOLD)
                            .truncate(),
                    )
                    .when(full && feed_url.is_some(), |v| {
                        v.child(
                            row()
                                .id("reload-news")
                                .px_2()
                                .py_2()
                                .cursor_pointer()
                                .child(label(
                                    if f.loading {
                                        "Обновляем…"
                                    } else {
                                        "Обновить"
                                    },
                                    13.,
                                    GOLD,
                                ))
                                .on_click(
                                    cx.listener(|s, _, w, cx| s.act(Action::RefreshNews, w, cx)),
                                ),
                        )
                    }),
            );
        if full {
            let mut tabs = row().w_full().gap_2().mb_3().flex_shrink_0();
            for (i, name) in TITLES.iter().enumerate() {
                let active = i == index;
                tabs = tabs.child(
                    row()
                        .id(("news-server", i))
                        .flex_1()
                        .min_w_0()
                        .gap_2()
                        .h(px(if short { 40. } else { 48. }))
                        .px_3()
                        .bg(rgb(if active { 0x30271f } else { PANEL }))
                        .border_1()
                        .border_color(rgb(if active { 0x855c2c } else { 0x302d30 }))
                        .rounded(px(7.))
                        .cursor_pointer()
                        .hover(|v| v.bg(rgb(0x362c26)))
                        .child(
                            img(self.portraits[i].clone())
                                .size(px(26.))
                                .rounded(px(5.))
                                .object_fit(ObjectFit::Cover),
                        )
                        .child(
                            label(*name, 14., if active { GOLD } else { PAPER })
                                .font_weight(FontWeight::SEMIBOLD),
                        )
                        .on_click(cx.listener(move |s, _, w, cx| s.act(Action::NewsFor(i), w, cx))),
                );
            }
            body = body.child(tabs);
        }
        if f.offline && !f.loading && !f.entries.is_empty() {
            body =
                body.child(label("Новости недоступны · сохранённая копия", 12., 0xffab83).mb_2());
        }
        let Some(first) = f.entries.first() else {
            return body.child(
                column()
                    .flex_1()
                    .justify_center()
                    .items_center()
                    .gap_3()
                    .bg(rgb(PANEL))
                    .rounded_lg()
                    .child(icon("Newspaper", 30., MUTED))
                    .child(label(
                        if f.loading {
                            "Загружаем новости…"
                        } else {
                            "Новости сейчас недоступны"
                        },
                        15.,
                        PAPER,
                    ))
                    .when(!f.loading, |v| {
                        v.child(self.button("retry", "Повторить", Action::RefreshNews, false, cx))
                            .when_some(feed_url, |v, url| {
                                v.child(
                                    row()
                                        .id("feed-source")
                                        .cursor_pointer()
                                        .gap_1()
                                        .py_1()
                                        .child(label("Открыть источник", 13., GOLD))
                                        .child(icon("ArrowRight", 14., GOLD))
                                        .on_click(move |_, _, cx| cx.open_url(url)),
                                )
                            })
                            .when(full, |v| v.child(self.site_link(index)))
                    }),
            );
        };
        let art = self.gallery.get(first, true);
        let row_height = if full {
            86.
        } else if short {
            66.
        } else {
            72.
        };
        let footer = if self.visible_task().is_some()
            || self.launching.contains(&true)
            || self.note.is_some()
        {
            46.
        } else {
            18.
        };
        let stale = if f.offline && !f.loading { 26. } else { 0. };
        // Подбираем высоту обложки под целое число строк при каждом изменении окна.
        let area = window_height - 38. - footer - 40. - 36. - stale;
        let hero_height = cover_height(area, row_height, f.entries.len());
        if !full {
            let hero = column()
                .id("latest")
                .relative()
                .w_full()
                .h(px(if art.is_none() && !self.gallery.waiting(first) {
                    if f.entries.len() == 1 {
                        100.
                    } else {
                        hero_height.min(174.)
                    }
                } else {
                    hero_height
                }))
                .bg(rgb(PANEL))
                .overflow_hidden()
                .rounded_lg()
                .flex_shrink_0()
                .cursor_pointer()
                .when_some(art, |v, picture| {
                    v.child(
                        img(picture.clone())
                            .absolute()
                            .size_full()
                            .object_fit(ObjectFit::Cover),
                    )
                    .child(shade())
                })
                .child(
                    column()
                        .relative()
                        .when(art.is_some(), |v| v.mt_auto())
                        .gap_1()
                        .p_4()
                        .child(label(first.date.clone(), 12., 0xffde9d))
                        .child(
                            label(
                                summary(&first.title, 68),
                                if short { 18. } else { 21. },
                                0xffffff,
                            )
                            .font_weight(FontWeight::BOLD)
                            .line_height(px(if short { 21. } else { 26. }))
                            .line_clamp(2),
                        )
                        .when(
                            art.is_none() && !self.gallery.waiting(first) && f.entries.len() > 1,
                            |v| {
                                v.child(
                                    label(summary(&first.body, 190), 13., MUTED)
                                        .line_height(px(18.))
                                        .mt_1()
                                        .line_clamp(if short { 2 } else { 4 }),
                                )
                            },
                        ),
                )
                .hover(|v| v.opacity(0.90))
                .on_click(cx.listener(|s, _, w, cx| s.act(Action::Read(0), w, cx)));
            body = body.child(hero);
            if f.entries.len() == 1 {
                return body.child(
                    column()
                        .flex_1()
                        .min_h_0()
                        .pt_4()
                        .gap_3()
                        .child(
                            label(
                                summary(&first.body, if short { 110 } else { 205 }),
                                14.,
                                MUTED,
                            )
                            .line_height(px(20.)),
                        )
                        .child(
                            row()
                                .id("more")
                                .gap_2()
                                .cursor_pointer()
                                .child(label("Читать новость", 14., GOLD))
                                .child(icon("ArrowRight", 15., GOLD))
                                .on_click(cx.listener(|s, _, w, cx| s.act(Action::Read(0), w, cx))),
                        ),
                );
            }
        }
        let skip = usize::from(!full);
        let count = f.entries.len().saturating_sub(skip);
        let rows = uniform_list(
            (if full { "news-list" } else { "news-preview" }, index),
            count,
            cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                range
                    .map(|item| {
                        let i = item + skip;
                        let entry = &this.feeds[index].entries[i];
                        let artwork = this.gallery.get(entry, false);
                        let thumb_width = px(if short {
                            74.
                        } else if full {
                            112.
                        } else {
                            90.
                        });
                        let thumb_height = px(row_height - 18.);
                        row()
                            .id(("entry", i))
                            .w_full()
                            .gap_3()
                            .h(px(row_height))
                            .flex_shrink_0()
                            .border_b_1()
                            .border_color(rgb(0x302d30))
                            .cursor_pointer()
                            .hover(|v| v.bg(rgb(PANEL)))
                            .when(artwork.is_some() || this.gallery.waiting(entry), |v| {
                                v.child(
                                    row()
                                        .justify_center()
                                        .w(thumb_width)
                                        .h(thumb_height)
                                        .bg(rgb(PANEL))
                                        .rounded_md()
                                        .overflow_hidden()
                                        .flex_shrink_0()
                                        .when_some(artwork, |slot, picture| {
                                            let size = picture.size(0);
                                            let ratio = size.width.0 as f32 / size.height.0 as f32;
                                            let width = thumb_width.min(thumb_height * ratio);
                                            let height = thumb_height.min(thumb_width / ratio);
                                            slot.child(
                                                img(picture.clone())
                                                    .w(width)
                                                    .h(height)
                                                    .flex_shrink_0()
                                                    .object_fit(ObjectFit::Contain),
                                            )
                                        }),
                                )
                            })
                            .child(
                                column()
                                    .min_w_0()
                                    .flex_1()
                                    .gap_1()
                                    .child(label(entry.date.clone(), 11.5, MUTED))
                                    .child(
                                        label(
                                            summary(&entry.title, if full { 112 } else { 57 }),
                                            14.,
                                            PAPER,
                                        )
                                        .line_height(px(18.))
                                        .line_clamp(if full { 1 } else { 2 })
                                        .font_weight(FontWeight::MEDIUM),
                                    )
                                    .when(
                                        full && !entry.body.is_empty() && entry.body != entry.title,
                                        |v| {
                                            v.child(
                                                label(summary(&entry.body, 160), 13., MUTED)
                                                    .truncate(),
                                            )
                                        },
                                    ),
                            )
                            .child(icon("ChevronRight", 15., GOLD))
                            .on_click(cx.listener(move |s, _, w, cx| s.act(Action::Read(i), w, cx)))
                    })
                    .collect()
            }),
        )
        .track_scroll(if full { &f.list } else { &f.preview })
        .on_scroll(cx.listener(|_, _, _, cx| cx.notify()))
        .w_full()
        .flex_1()
        .min_h_0()
        .when(!full, |v| v.max_h(px(row_height * count as f32)));
        body.child(rows).when(!full, |v| {
            v.child(
                row()
                    .id("all-news")
                    .gap_2()
                    .h(px(36.))
                    .flex_shrink_0()
                    .cursor_pointer()
                    .child(label("Все новости", 13., GOLD))
                    .child(icon("ArrowRight", 15., GOLD))
                    .on_click(cx.listener(|s, _, w, cx| s.act(Action::Page(Page::News), w, cx))),
            )
        })
    }

    fn read_article(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        let Some(entry) = self.article.as_ref() else {
            return self.news_view(cx, true, 700.);
        };
        let url = entry.url.clone();
        let picture = self.gallery.get(entry, true);
        column()
            .size_full()
            .gap_3()
            .child(
                row()
                    .justify_between()
                    .child(label(
                        format!("Magic {}    /    {}", TITLES[self.news_index], entry.date),
                        14.,
                        GOLD,
                    ))
                    .child(self.button(
                        "news-back",
                        "К новостям",
                        Action::Page(Page::News),
                        false,
                        cx,
                    )),
            )
            .child(
                column()
                    .id("article")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .gap_4()
                    .pr_2()
                    .pb_4()
                    .child(
                        label(entry.title.clone(), 24., PAPER)
                            .line_height(px(31.))
                            .font_weight(FontWeight::BOLD)
                            .flex_shrink_0(),
                    )
                    .when_some(picture, |v, picture| {
                        let size = picture.size(0);
                        let height = (size.height.0 as f32)
                            .min(f32::from(window.viewport_size().height) * 0.54);
                        v.child(
                            row()
                                .w_full()
                                .h(px(height))
                                .justify_center()
                                .flex_shrink_0()
                                .child(
                                    img(picture.clone())
                                        .w_full()
                                        .h_full()
                                        .max_w(px(size.width.0 as f32))
                                        .object_fit(ObjectFit::Contain)
                                        .rounded_lg(),
                                ),
                        )
                    })
                    .when(picture.is_none() && self.gallery.waiting(entry), |v| {
                        v.child(label("Загружаем изображение…", 13., MUTED))
                    })
                    .child(
                        label(entry.body.clone(), 16., PAPER)
                            .line_height(px(25.))
                            .flex_shrink_0(),
                    ),
            )
            .child(
                row()
                    .justify_between()
                    .child(self.site_link(self.news_index))
                    .when_some(url, |v, url| {
                        v.child(
                            row()
                                .id("source")
                                .cursor_pointer()
                                .gap_2()
                                .py_2()
                                .child(label("Открыть источник", 14., GOLD))
                                .child(icon("ArrowRight", 15., GOLD))
                                .on_click(move |_, _, cx| cx.open_url(&url)),
                        )
                    }),
            )
    }

    fn bottom(&self, cx: &mut Context<Self>) -> Div {
        let mut bar = row()
            .gap_3()
            .w_full()
            .h(px(46.))
            .flex_shrink_0()
            .justify_between();
        if let Some(task) = self.visible_task() {
            let (bytes, length) = task.archive;
            let (text, frac) = if task.total != 0 {
                let phase = "Проверка";
                (
                    format!("{phase}   {} / {}", task.done, task.total),
                    task.done as f32 / task.total as f32,
                )
            } else if bytes == 0 {
                ("Проверяем обновления…".into(), 0.)
            } else if length > 0 {
                let fraction = (bytes as f32 / length as f32).min(1.);
                (
                    format!("Загрузка архива   {:.0}%", fraction * 100.),
                    fraction,
                )
            } else {
                (
                    format!("Загрузка архива   {:.1} МБ", bytes as f32 / 1048576.),
                    0.,
                )
            };
            bar = bar
                .child(label(
                    format!("{}   ·   {}", TITLES[task.project], text),
                    14.,
                    GOLD,
                ))
                .child(
                    div()
                        .flex_1()
                        .h(px(4.))
                        .rounded_full()
                        .bg(rgb(FRAME))
                        .child(
                            div()
                                .rounded_full()
                                .h_full()
                                .w(relative(frac.min(1.)))
                                .bg(rgb(GOLD)),
                        ),
                )
                .child(self.button("stop", "Отменить", Action::Cancel(task.project), false, cx));
        } else if let Some(index) = self.launching.iter().position(|v| *v) {
            bar = bar.child(label(format!("{}   ·   Запуск…", TITLES[index]), 14., GOLD));
        } else {
            let (msg, color) = match &self.note {
                Some(Ok(_)) if self.page == Page::Settings => {
                    return div().h(px(18.)).flex_shrink_0();
                }
                Some(Ok(s)) => (s.to_owned(), GOLD),
                Some(Err(e)) => (e.to_owned(), 0xff9876),
                None => return div().h(px(18.)).flex_shrink_0(),
            };
            bar = bar.child(
                label(msg, 12., color)
                    .flex_1()
                    .min_w_0()
                    .line_height(px(16.)),
            );
        }
        bar
    }
}

impl Render for Launcher {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.request_covers(window.viewport_size().height.into(), cx);
        let compact = window.viewport_size().width < px(975.);
        let short = window.viewport_size().height < px(660.);
        let pad = px(if compact { 18. } else { 28. });
        let body = match self.page {
            Page::Home => row()
                .size_full()
                .gap(pad * 0.65)
                .child(self.list(window.viewport_size().width < px(1140.), short, cx))
                .child(div().w(px(1.)).h_full().bg(rgb(0x2b2829)).flex_shrink_0())
                .child(self.news_view(cx, false, window.viewport_size().height.into())),
            Page::Settings => self.settings(window, cx),
            Page::News => self.news_view(cx, true, window.viewport_size().height.into()),
            Page::Article => self.read_article(window, cx),
        };
        row()
            .size_full()
            .bg(rgb(0x101012))
            .text_color(rgb(PAPER))
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|s, e: &KeyDownEvent, w, cx| {
                let key = e.keystroke.key.as_str();
                let count = s.games.len();
                let action = match key {
                    "escape" if let Some(task) = s.visible_task() => Action::Cancel(task.project),
                    "escape" if s.page == Page::Article => Action::Page(Page::News),
                    "escape" => Action::Page(Page::Home),
                    "enter" if s.page == Page::Settings && s.edited(cx) => Action::SaveAddresses,
                    "tab" if s.page == Page::Settings => {
                        if e.keystroke.modifiers.shift {
                            w.focus_prev(cx)
                        } else {
                            w.focus_next(cx)
                        }
                        return;
                    }
                    "left" if s.page == Page::Home => {
                        Action::Select((s.selected + count - 1) % count)
                    }
                    "right" | "tab" if s.page == Page::Home => {
                        Action::Select((s.selected + 1) % count)
                    }
                    "enter" if s.page == Page::Home => Action::Play,
                    "1" | "2" | "3" | "4" if s.page == Page::Home => {
                        Action::Select((key.as_bytes()[0] - b'1') as usize)
                    }
                    _ => return,
                };
                if !e.is_held {
                    s.act(action, w, cx)
                }
            }))
            .child(self.nav(compact, cx))
            .child(
                column()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .child(self.caption(cx))
                    .child(
                        column()
                            .flex_1()
                            .min_h_0()
                            .px(pad)
                            .child(div().flex_1().min_h_0().child(body))
                            .child(self.bottom(cx)),
                    ),
            )
    }
}

fn cover_height(available: f32, row: f32, entries: usize) -> f32 {
    if entries <= 3 {
        return (available * 0.56).clamp(145., 360.);
    }
    let target = (available * 0.40).clamp(145., 276.);
    let rows = ((available - target) / row)
        .round()
        .clamp(1., (entries - 1) as f32);
    (available - rows * row).clamp(128., 320.)
}

fn summary(text: &str, limit: usize) -> String {
    // Для анонса достаточно начала текста, не копируем пост целиком.
    let mut line = String::with_capacity(text.len().min(limit * 2));
    let mut remaining = limit;
    for word in text.split_whitespace() {
        let space = usize::from(!line.is_empty());
        let length = word.chars().take(remaining + 1).count();
        if length + space > remaining {
            if line.is_empty() {
                line.extend(word.chars().take(remaining));
            }
            line.push('…');
            break;
        }
        if space > 0 {
            line.push(' ');
        }
        line.push_str(word);
        remaining -= length + space;
    }
    line
}

#[cfg(test)]
mod layout_tests {
    use super::{cover_height, summary};
    #[test]
    fn short_titles_keep_whole_words() {
        assert_eq!(summary("  Май   в  игре", 10), "Май в игре");
        assert_eq!(summary("Первое обновление", 9), "Первое…");
        assert_eq!(summary("Новый", 3), "Нов…");
    }
    #[test]
    fn preview_fits_more_complete_rows_on_taller_windows() {
        let visible = |h: f32| (h - cover_height(h, 72., 36)) / 72.;
        assert_eq!(visible(568.), 5.);
        assert_eq!(visible(896.), 9.);
        assert!(cover_height(400., 66., 1) < 280.);
    }
}
