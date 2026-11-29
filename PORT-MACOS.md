# Порт на macOS (папка `3.3-macos`, ветка `port/macos`)

Статус: **Experimental / Untested.** Собирается и проверяется только в GitHub Actions
(`macos-latest`, Apple Silicon); на настоящем Mac ещё не запускался. Где раскладка игры не
известна точно, пробуется несколько мест, а папки всегда можно указать вручную в Настройках.

## Что сделано

- [x] `port/macos` догнала `main` (модуль `src/platform/` уже есть).
- [x] `src/platform/macos.rs` под `#[cfg(target_os = "macos")]`, подключён в `platform/mod.rs`.
- [x] Пути:

  | Что | Где |
  |---|---|
  | Steam | `~/Library/Application Support/Steam` (+ библиотеки из `libraryfolders.vdf`, как везде) |
  | Данные игры | `~/Library/Application Support/RimWorld`, затем `~/Library/Application Support/Ludeon Studios/RimWorld by Ludeon Studios` |
  | `Player.log` | `Logs/` в папке данных (1.7) и `~/Library/Logs/Ludeon Studios/RimWorld by Ludeon Studios/` (1.6); берётся самый свежий |
  | Данные менеджера | `~/Library/Application Support/RimWorldModManager` |
  | Шрифты | `/System/Library/Fonts` (+ `Supplemental`), `/Library/Fonts`, `~/Library/Fonts`; CJK — PingFang, Hiragino, Apple SD Gothic Neo |

- [x] `RimWorldMac.app` для 1.6 и 1.7: `Data`, `Mods` и `Version.txt` ищутся и рядом с бандлом,
      и внутри него (берётся первое найденное); если выбрать сам `RimWorldMac.app` как папку игры,
      берётся папка, в которой он лежит. Движок, если по файлам не понять, — по версии (1.7+ — Waylith).
- [x] Запуск: программа внутри бандла (`Contents/MacOS/RimWorld by Ludeon Studios` для 1.6,
      `RimWorld` или единственный файл в `Contents/MacOS` иначе) с `SteamAppId`; менеджер ждёт её в
      отдельном потоке (без зомби). Если программы нет — `open steam://rungameid/294100`.
- [x] Запущена ли игра: `ps -axo pid=,stat=,comm=` — процесс из `RimWorldMac.app/Contents/MacOS/`
      или с точным именем игры; менеджер (`rimworld-mod-manager`) не совпадает, зомби (`Z`) не в счёт.
- [x] Нагрузка процесса (замер загрузки без компаньона): `ps -o time=,rss=`; чтение с диска на
      macOS не узнать — 0.
- [x] Видеопамять: `system_profiler SPDisplaysDataType` («VRAM (Total)»); на Apple Silicon 0 —
      память общая, предупреждать не о чем.
- [x] Steam API игры: `steam_api.bundle/Contents/MacOS/libsteam_api.dylib` в `PlugIns`/`Plugins`
      бандла (Unity), затем `Frameworks`, `MacOS`, `Resources`, корень папки игры.
- [x] SteamCMD: `steamcmd_osx.tar.gz`, `steamcmd.sh`, запуск с `HOME` = своя папка (моды в
      `<папка>/Library/Application Support/Steam/steamapps/...`). На Apple Silicon проверка Rosetta 2
      (`/Library/Apple/usr/share/rosetta/rosetta`) с подсказкой `softwareupdate --install-rosetta`.
- [x] Регистр в путях: на macOS не учитывается (APFS по умолчанию), как на Windows.
- [x] `build.rs`: на macOS подключается `libc++` (его требует кодек текстур).
- [x] CI: задание `macos` (`macos-latest`): clippy, тесты, сборка для Apple Silicon и Intel,
      пробная упаковка `.app` (zip остаётся в артефактах). CI можно запустить вручную для любой ветки.
- [x] Выпуск: `macos-release.yml` (из `release.yml` после Windows-релиза или вручную для тега):
      universal-программа через `lipo`, `.app` с `Info.plist` и `AppIcon.icns` (из `assets/icon.png`
      через `sips` и `iconutil`), ad-hoc подпись `codesign --force --deep --sign -`, `.zip` через
      `ditto`, SHA-256. Только GitHub, не Nexus.
- [x] README (EN, RU): статус Experimental и как обойти Gatekeeper на macOS 15+.
- [x] Файл для macOS можно добавить к уже вышедшему релизу без нового: «macOS release» вручную с
      тегом (`v2.2.2`) и веткой, из которой собирать (`main`); в описание релиза добавится строка,
      из какого коммита он собран. Оповещений о новой версии при этом нет.

## Чем отличается от исходного плана

- **`libsteam_api.dylib` не кладётся в наш `.app`, `rpath` не нужен.** Менеджер не линкуется со
  Steam API и не везёт его с собой: библиотеку игры он загружает из папки установленной игры во
  время работы (`libloading`), так же как на Windows и Linux.
- `pgrep -f` не используется: `ps` с полным путём программы и точным сравнением имени.

## Не проверено (нужен человек с Mac)

1. Сборка вообще: первая проверка — задание `macos` в GitHub Actions (кодек текстур `intel_tex_2`
   может не иметь сборки под Apple Silicon — тогда это первое, что упадёт).
2. Раскладка `RimWorldMac.app` 1.6 и 1.7: имена программ, где `Data`, `Mods`, `Version.txt`,
   `libsteam_api.dylib`.
3. Папка данных и лог 1.7 на macOS.
4. Мод-компаньон: Mono в 1.6 может писать отчёт не в `~/Library/Application Support`, а в
   `~/.local/share` — тогда менеджер его не увидит.
5. SteamCMD под Rosetta; куда он кладёт моды при `HOME` = своя папка.
6. Запуск игры, замер загрузки, Gatekeeper на скачанном `.zip`.
