# RimWorld Mod Manager

[English](README.md) | **Русский**

Менеджер модов для RimWorld 1.6 и 1.7. Настройте порядок загрузки, проверьте зависимости и сохраните отдельную сборку для каждой колонии. Интерфейс доступен на русском, английском и упрощённом китайском.

[Скачать](https://github.com/Kansikoru/rimworld-mod-manager/releases/latest) · [Руководство](https://github.com/Kansikoru/rimworld-mod-manager/wiki#русский) · [История версий](CHANGELOG.md)

![Главное окно](docs/screenshot-ru.png)

## Скачать

Выберите файл на [странице последнего релиза](https://github.com/Kansikoru/rimworld-mod-manager/releases/latest).

- **Windows** — запустите `rimworld-mod-manager.exe`. Установка не нужна.
- **Linux** — разрешите запуск файла `.AppImage` в его свойствах. Архив `.tar.gz` также содержит значок и файл `.desktop`. Менеджер поддерживает нативную версию RimWorld и запуск через Proton. Для SteamCMD нужны 32-битные библиотеки. Если их нет, менеджер подскажет, какой пакет установить.
- **macOS (экспериментальная версия)** — распакуйте архив `-macos.zip` и откройте `RimWorldModManager.app`. Сборка подходит для Intel и Apple Silicon. На Apple Silicon для SteamCMD нужна Rosetta 2.

Начиная с 2.2.8 программа для Windows и AppImage обновляются сами. Когда выйдет новая версия, нажмите на неё в боковой панели, затем на **Обновить**. Прошлую версию можно вернуть в разделе **Настройки → Программа**. Архив `.tar.gz` и версию для macOS обновляют вручную.

Сборку Linux проверяли в CachyOS через WSL. Проверка на Steam Deck ещё предстоит. Сборка macOS проходит тесты в GitHub Actions. На физическом Mac её пока не проверяли.

Приложение для macOS не подписано. Если система блокирует первый запуск, закройте предупреждение. Если доверяете скачанному файлу, откройте **Системные настройки → Конфиденциальность и безопасность** и подтвердите запуск приложения.

## Что умеет

На вкладке **Моды** включите нужные моды, нажмите **Авто-сортировка** и проверьте предупреждения. Нажмите **Сохранить порядок**, затем **Играть**. Дополнительные вкладки можно включить в разделе **Настройки → Вкладки**. Поиск по программе открывается сочетанием **Ctrl+K**.

| Раздел Wiki | Что можно сделать |
|---|---|
| [Моды и сортировка](https://github.com/Kansikoru/rimworld-mod-manager/wiki/Моды-и-сортировка) | Настроить порядок загрузки, исправить зависимости, узнать, что обновилось с последнего сейва, и вернуть прежнюю версию мода. |
| [Сохранения](https://github.com/Kansikoru/rimworld-mod-manager/wiki/Сохранения) | Вернуть список модов из сохранения. |
| [Сборки](https://github.com/Kansikoru/rimworld-mod-manager/wiki/Сборки) | Сохранить отдельные списки для разных колоний, сравнить их, экспортировать или отправить в коллекцию Steam. |
| [Workshop и SteamCMD](https://github.com/Kansikoru/rimworld-mod-manager/wiki/Workshop-и-SteamCMD) | Найти моды и скачать их через Steam или SteamCMD. |
| [Настройки](https://github.com/Kansikoru/rimworld-mod-manager/wiki/Настройки) | Указать папки, выбрать тему и свои цвета, перенести настройки на другой компьютер. |
| [Мод компаньон](https://github.com/Kansikoru/rimworld-mod-manager/wiki/Мод-компаньон) | Измерить время загрузки игры. |
| [Оптимизатор текстур](https://github.com/Kansikoru/rimworld-mod-manager/wiki/Оптимизатор-текстур) | Уменьшить размер текстур и расход видеопамяти. |
| [Переводы](https://github.com/Kansikoru/rimworld-mod-manager/wiki/Переводы) | Найти переводы для активных модов. |
| [Анализатор логов и поиск сломанного мода](https://github.com/Kansikoru/rimworld-mod-manager/wiki/Анализатор-логов-и-поиск-сломанного-мода) | Проверить журнал игры и найти причину вылета. |
| [Частые проблемы](https://github.com/Kansikoru/rimworld-mod-manager/wiki/Частые-проблемы) | Разобраться с запуском, загрузкой и сохранением порядка. |

## Нашли ошибку?

Откройте **Настройки → Программа → Нашёл баг** и сохраните отчёт. В одном файле будут версии, список модов и журналы, имя пользователя программа из них убирает. Приложите файл к [сообщению об ошибке](https://github.com/Kansikoru/rimworld-mod-manager/issues/new?template=bug_report.yml) и напишите, как её повторить.

Если менеджер не запускается, возьмите `crash_log.txt` из [папки данных](https://github.com/Kansikoru/rimworld-mod-manager/wiki/Настройки) и проверьте перед публикацией, нет ли в нём личных данных. Если вылетает сама игра, начните с [анализатора логов](https://github.com/Kansikoru/rimworld-mod-manager/wiki/Анализатор-логов-и-поиск-сломанного-мода).

## Помощь с переводами

Китайский перевод сделан автоматически. Особенно полезны исправления игровых терминов. Для перевода на другой язык достаточно заполнить таблицу с текстами интерфейса. Знание программирования не требуется.

中文界面为机器翻译。如果你的母语是中文，欢迎帮助校对。

[Предложить помощь на GitHub](https://github.com/Kansikoru/rimworld-mod-manager/issues/new?template=translation.yml) или напишите в комментариях на Nexus Mods.

## Сборка

Нужен [Rust](https://rustup.rs/) 1.95 или новее.

```bash
cargo build --release
```

Готовая программа: `target/release/rimworld-mod-manager.exe` на Windows, `target/release/rimworld-mod-manager` на Linux и macOS.

На Linux для сборки нужны компилятор C и библиотеки окна, например в Debian или Ubuntu:

```bash
sudo apt install build-essential libxkbcommon-dev libwayland-dev libx11-dev libgl1-mesa-dev
```

## Тесты

```bash
cargo test
```

Проверки на установленной игре, их нужно запускать вручную:

```bash
cargo test -- --ignored --nocapture
```

## Авторы

- [Kansikoru](https://github.com/Kansikoru)
- [Anry2323](https://github.com/Anry2323)

## Лицензия

MIT — см. [LICENSE](LICENSE).
