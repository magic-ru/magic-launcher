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

Для **Classic** нажмите **Скачать** на главном экране. Лаунчер установит игру и откроет окно входа. [Создайте игровой аккаунт](https://support.muted.top/magic/#register) и введите логин в поле E-mail.

При каждом нажатии **Играть** лаунчер проверяет обновления и восстанавливает недостающие файлы. В **Настройках** можно выбрать свою папку или нажать **Обновить** без запуска игры.

В архиве есть проигрыватель для Windows. На Linux поместите папку `FlashPlayer` с проигрывателем Classic рядом с исполняемым файлом лаунчера или в `~/.local/share/magic-launcher/`.

**World** открывается в браузере, если современный клиент не установлен.

**Клавиши** · `1–4` выбрать игру · `Enter` запустить · `Esc` отменить загрузку
