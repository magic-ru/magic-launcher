# Magic Launcher

Четыре игры в одном окне — **Classic, Quest, Reload и World**. Лаунчер показывает онлайн и новости, проверяет обновления и запускает каждый клиент в отдельном окне.

![Magic Launcher — выбор игры, онлайн и новости Magic Quest](docs/launcher.png)

## Запуск из исходников

Нужны Rust с rustup и системные зависимости GPUI. На Linux требуется Vulkan и Wayland или X11, на Windows — Windows SDK, на macOS — Xcode и Metal.

```sh
git clone https://github.com/magic-ru/magic-launcher.git
cd magic-launcher
cargo run --release --locked
```

## Первый запуск

1. Откройте **Настройки** и выберите игру.
2. Укажите папку установленного клиента или источник обновлений и нажмите **Скачать**.
3. Вернитесь на главный экран и нажмите **Играть**.

**Classic** по умолчанию загружает архив с [support.muted.top](https://support.muted.top/magic/magic-classic.zip). Для Flash-версий нужен отдельный проигрыватель.

**World** открывается в браузере, если современный клиент не установлен.

**Клавиши** · `1–4` выбрать игру · `Enter` запустить · `Esc` отменить загрузку
