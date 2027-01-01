# Release history / История версий

## [v2.3.2](https://github.com/Kansikoru/rimworld-mod-manager/releases/tag/v2.3.2)

If you translated mods with the app and your pawns lost their heads, please update. Facial Animation looks for the eyes by their English names, and the translator had translated those too. Start the new version once, it cleans the translation itself, then restart the game.

**Translations > Machine translation** now shows more. A mod that got new texts with an update is marked, and so is a mod whose ready translation leaves many texts out, as with Graphics Settings. Tick it and press **Translate**: only what is missing is added. You can also turn a mod's translation on and off in the list of installed ones, and delete a downloaded language.

If you have a mod both in the game's folder and from the Workshop, the Mods tab now shows both copies, and you choose which one to turn on.

On the Workshop tab you can type the number of a page, for mods and for collections. All tabs are on at the first start, and the ones you don't need can be turned off in Settings. The settings have fewer sections: the launch options are in **Folders and launch**, watching for updates is in **Load order**.

Если вы переводили моды программой и у пешек пропали головы, обновитесь. Facial Animation ищет глаза по английским названиям, а переводчик перевёл и их. Запустите новую версию один раз, она сама почистит перевод, и потом перезапустите игру.

**Переводы → Машинный перевод** теперь показывает больше. Мод, у которого после обновления появились новые тексты, помечен. Помечен и мод, в готовом переводе которого многого не хватает, как у Graphics Settings. Отметьте его и нажмите **Перевести**: добавится только недостающее. В списке установленных переводов можно включить или выключить перевод, а скачанный язык можно удалить.

Если мод есть и в папке игры, и из Workshop, вкладка «Моды» теперь показывает обе копии, и вы сами выбираете, какую включить.

На вкладке Workshop можно написать номер страницы, и для модов, и для коллекций. При первом запуске включены все вкладки, ненужные выключаются в Настройках. Разделов в настройках стало меньше: параметры запуска теперь в «Папки и запуск», а слежение за обновлениями в «Порядок загрузки».

## [v2.3.1](https://github.com/Kansikoru/rimworld-mod-manager/releases/tag/v2.3.1)

If you used machine translation in 2.3.0, please update. It also translated the inner names some mods use, and mods such as Mana Odyssey broke. That no longer happens, and the app cleans the translations you already have at the first start. What you changed in them by hand stays.

Press **Download** on the Workshop tab, and the app tells you at once if the mod needs others you don't have. You can download them all together. The Workshop database now comes by itself in the background, there is no button to remember.

**Settings > Companion mods** has a new card: Smart Colony QoL, one mod for RimWorld 1.7 instead of Allow Tool, Pick Up And Haul, Common Sense and some 30 more. It is optional. If you turn it on, the app offers to turn off the mods it replaces.

How many copies of a save to keep is now set in **Settings > Backups**.

Fixed: a ready translation that lists Harmony among its needs was taken for a translation of Harmony, and its mod was shown as not translated.

Если вы пользовались машинным переводом в 2.3.0, обновитесь. Он переводил и внутренние имена, которые нужны самим модам, и моды вроде Mana Odyssey ломались. Теперь такого не будет, а уже готовые переводы программа почистит сама при первом запуске. Ваши правки в них останутся.

Нажмите **Скачать** на вкладке Workshop, и программа сразу скажет, если моду нужны другие моды, которых у вас нет. Их можно скачать все вместе. База Workshop теперь загружается сама в фоне, помнить о кнопке не нужно.

В «Настройки → Моды-компаньоны» появилась карточка Smart Colony QoL. Это один мод для RimWorld 1.7 вместо Allow Tool, Pick Up And Haul, Common Sense и ещё около 30. Ставить его не обязательно. Если включите, программа предложит выключить моды, которые он заменяет.

Сколько копий сейва хранить, теперь задаётся в «Настройки → Бэкапы».

Исправили: готовый перевод, которому нужен Harmony, программа принимала за перевод самого Harmony, а его мод показывала как непереведённый.

## [v2.3.0](https://github.com/Kansikoru/rimworld-mod-manager/releases/tag/v2.3.0)

If a mod has no translation, the app can now translate it for you. Open **Settings > Translator** and download the language to translate from, mostly it is English. Then go to **Translations > Machine translation**, tick your mods and press **Translate**.

It is a machine translation, so expect mistakes, above all in short labels. If the Workshop has a ready translation, take that one. Names like AK-47 stay as they are, and the mods themselves are not changed.

Drop a mod's folder, a .zip or a .7z on the window to install it. The Log Analyzer names the mod that most likely broke the game and can turn it off together with the mods that need it. The Mods tab has one search for both lists. The Optimizer lets you pick mods from its own list. Frozen mods are no longer updated through SteamCMD, and the app shows what has changed in a collection since you downloaded it.

Fixed: compressed textures were upside down in RimWorld 1.6. If you see such textures, open the Optimizer and flip them there. The warning about mods a save needs no longer comes up again and again.

Если у мода нет перевода, программа теперь может перевести его сама. Откройте «Настройки → Переводчик» и скачайте язык, с которого переводить, чаще всего это английский. Потом зайдите в «Переводы → Машинный перевод», отметьте моды и нажмите **Перевести**.

Перевод машинный, поэтому ошибки будут, особенно в коротких надписях. Если в Мастерской есть готовый перевод, берите его. Названия вроде AK-47 остаются как есть, а сами моды не меняются.

Перетащите на окно папку мода, .zip или .7z, и мод установится. Анализатор логов называет мод, который скорее всего сломал игру, и может отключить его вместе с теми, кому он нужен. На вкладке «Моды» один поиск по обоим спискам. В «Оптимизации» моды выбирают в её собственном списке. Замороженные моды больше не обновляются через SteamCMD, а у скачанной коллекции видно, что в ней изменилось.

Исправили: сжатые текстуры в RimWorld 1.6 были вверх ногами. Если у вас такие есть, откройте «Оптимизацию» и переверните их там. Предупреждение о модах, которые нужны сейву, больше не появляется снова и снова.

[Full changelog / Все изменения](https://github.com/Kansikoru/rimworld-mod-manager/compare/v2.2.9...v2.3.0)

## [v2.2.9](https://github.com/Kansikoru/rimworld-mod-manager/releases/tag/v2.2.9)

Translations now go with their mods. Turn a mod off and its translation goes off too. Turn a mod on and a translation you already have, in the game's language, comes on with it. Auto-fix no longer brings back a mod that conflicts with an active one.

The mod card fits on the right in a smaller window, and a button moves it under the list and back. You can drag the border between the two lists. Right-click a mod and choose **Versions of the mod** to see its updates and go back to a version you had before.

On the first start the app speaks your system's language and offers a short tour. You can open the tour later in Settings > App. Downloaded collections are now also kept next to the game's data, so they stay if the app's folder is deleted. Settings show which mod copies are hidden.

Fixed: mods can be dragged by their names, and the **Find the culprit** button works after its window was closed.

Переводы теперь включаются и выключаются вместе с модом. Выключили мод - выключится и его перевод. Включили - включится перевод на язык игры, если он уже скачан. «Авто-исправление» больше не возвращает мод, который конфликтует с включённым.

Карточка мода справа помещается в окне поменьше, а кнопка переносит её под список и обратно. Границу между списками можно двигать. Нажмите на мод правой кнопкой и выберите **Версии мода**: там видно обновления и можно вернуть версию, которая у вас уже стояла.

При первом запуске программа открывается на языке системы и предлагает короткий гайд. Позже его можно открыть в «Настройки → Программа». Скачанные коллекции хранятся ещё и рядом с данными игры и не пропадут, если удалить папку программы. В настройках видно, какие копии модов скрыты.

Исправили: моды можно перетаскивать за название, а кнопка **Найти виновника** работает и после того, как закрыли её окно.

[Full changelog / Все изменения](https://github.com/Kansikoru/rimworld-mod-manager/compare/v2.2.8...v2.2.9)

## [v2.2.8](https://github.com/Kansikoru/rimworld-mod-manager/releases/tag/v2.2.8)

The manager can now update itself: click the new version in the side bar, read what has changed and press **Update**. The version before is kept, so you can go back. The Mods tab shows which mods were updated since your last save, with the authors' notes, and brings back the version you had before. Windows can be moved outside the program, and the mod card or a whole tab can be detached into its own window. Also new: notes on mods and your own names for color marks, RimSaves folders and compressed saves, sending a modpack to your Steam collection, your own accent color and program icon, and a bug report in one file. Saves, Optimizer, Translations, Log Analyzer and Settings are redesigned to match Modpacks.

Менеджер теперь обновляется сам: нажмите на новую версию в боковой панели, прочитайте, что изменилось, и нажмите **Обновить**. Прошлая версия сохраняется, к ней можно вернуться. На вкладке «Моды» видно, какие моды обновились с последнего сейва, с заметками авторов, и можно вернуть версию, которая стояла раньше. Окна можно вынести за пределы программы, а карточку мода или целую вкладку открепить в отдельное окно. Ещё появились заметки к модам и свои названия цветных меток, папки RimSaves и сжатые сейвы, отправка сборки в коллекцию Steam, свой цвет акцента и иконка программы, отчёт об ошибке одним файлом. «Сохранения», «Оптимизация», «Переводы», «Анализатор логов» и «Настройки» переделаны в стиле «Сборок».

[Full changelog / Все изменения](https://github.com/Kansikoru/rimworld-mod-manager/compare/v2.2.7...v2.2.8)

## [v2.2.7](https://github.com/Kansikoru/rimworld-mod-manager/releases/tag/v2.2.7)

Settings > Program now has buttons to check for a new version of the manager and to open its GitHub page, and the check itself is more reliable. A new Backups section in Settings lists the saved copies of load orders, saves, mod settings and textures and brings them back. The Log Analyzer shows the summary and the errors on one page, and the seasonal look is redrawn in pixel art.

В «Настройках → Программа» появились кнопки «Проверить сейчас» и «Страница на GitHub», а сама проверка новой версии стала надёжнее. В новом разделе «Бэкапы» видны сохранённые копии порядка модов, сейвов, настроек модов и текстур, их можно восстановить. В анализаторе логов сводка и ошибки теперь на одной странице, а сезонное оформление перерисовано в пиксель-арте.

[Full changelog / Все изменения](https://github.com/Kansikoru/rimworld-mod-manager/compare/v2.2.6...v2.2.7)

## [v2.2.6](https://github.com/Kansikoru/rimworld-mod-manager/releases/tag/v2.2.6)

The manager now reads the mods' own files: it finds mods that won't work without another mod's code even when their authors don't say so, shows which mods override each other, counts what a save would lose when you turn a mod off, explains why a mod stands where it does, and offers replacements for abandoned mods. Added a seasonal look with snow and a New Year garland, which can be turned off. Calmer theme colors, and previews that stayed blank now show.

Менеджер теперь читает файлы самих модов: находит моды, которые не заработают без чужого кода, даже если автор об этом не написал, показывает, какие моды перекрывают друг друга, считает, что пропадёт из сейва при выключении мода, объясняет, почему мод стоит на своём месте, и предлагает замену заброшенным модам. Появилось сезонное оформление со снегом и новогодней гирляндой, его можно выключить. Цвета тем стали спокойнее, а превью, которые раньше не показывались, теперь видны.

[Full changelog / Все изменения](https://github.com/Kansikoru/rimworld-mod-manager/compare/v2.2.5...v2.2.6)

## [v2.2.5](https://github.com/Kansikoru/rimworld-mod-manager/releases/tag/v2.2.5)

The manager now detects circular dependencies and lets you hide individual order warnings. Improved settings import and small-window layouts.

Менеджер распознаёт циклические зависимости и позволяет скрывать отдельные предупреждения о порядке загрузки. Улучшили импорт настроек и интерфейс в небольших окнах.

[Full changelog / Все изменения](https://github.com/Kansikoru/rimworld-mod-manager/compare/v2.2.4...v2.2.5)

## [v2.2.4](https://github.com/Kansikoru/rimworld-mod-manager/releases/tag/v2.2.4)

Fixed false dependency warnings caused by requirements for older RimWorld versions.

Исправили ложные предупреждения о зависимостях, указанных для старых версий RimWorld.

[Full changelog / Все изменения](https://github.com/Kansikoru/rimworld-mod-manager/compare/v2.2.3...v2.2.4)

## [v2.2.3](https://github.com/Kansikoru/rimworld-mod-manager/releases/tag/v2.2.3)

Improved Workshop download recovery and added the option to delete a modpack with its mods. Includes experimental macOS support.

Улучшили восстановление загрузок Workshop. Теперь можно удалить сборку вместе с модами. Версия для macOS экспериментальная.

[Full changelog / Все изменения](https://github.com/Kansikoru/rimworld-mod-manager/compare/v2.2.2...v2.2.3)

## [v2.2.2](https://github.com/Kansikoru/rimworld-mod-manager/releases/tag/v2.2.2)

Added native Linux builds in AppImage and tar.gz formats.

Вышла нативная версия для Linux в форматах AppImage и tar.gz.

**macOS (experimental)** was added to this release later, built from commit b50535c (main); it is not tested on a real Mac yet.

[Full changelog / Все изменения](https://github.com/Kansikoru/rimworld-mod-manager/compare/v2.2.1...v2.2.2)

## [v2.2.1](https://github.com/Kansikoru/rimworld-mod-manager/releases/tag/v2.2.1)

Added a sidebar and global search. Fixed modpack and dependency handling.

Добавили боковую панель и поиск по программе. Исправили ошибки в сборках и зависимостях.

[Full changelog / Все изменения](https://github.com/Kansikoru/rimworld-mod-manager/compare/v2.2.0...v2.2.1)

## [v2.2.0](https://github.com/Kansikoru/rimworld-mod-manager/releases/tag/v2.2.0)

Added themes, settings export, undo for active mods and a warning when disabling mods used by the latest save.

Добавили темы, экспорт настроек, отмену правок и предупреждение при отключении модов из последнего сохранения.

[Full changelog / Все изменения](https://github.com/Kansikoru/rimworld-mod-manager/compare/v2.1.9...v2.2.0)

## [v2.1.9](https://github.com/Kansikoru/rimworld-mod-manager/releases/tag/v2.1.9)

Added custom load order rules. Right-click a mod to remember its position.

Добавили собственные правила сортировки. Положение мода можно запомнить через контекстное меню.

[Full changelog / Все изменения](https://github.com/Kansikoru/rimworld-mod-manager/compare/v2.1.8...v2.1.9)

## [v2.1.8](https://github.com/Kansikoru/rimworld-mod-manager/releases/tag/v2.1.8)

Freeze mod versions, compare packs and save mod settings with a pack. The companion can measure work per game tick.

Теперь можно замораживать версии модов, сравнивать сборки и сохранять их настройки. Мод-компаньон измеряет нагрузку за игровой тик.

[Pull request #2](https://github.com/Kansikoru/rimworld-mod-manager/pull/2)

[Full changelog / Все изменения](https://github.com/Kansikoru/rimworld-mod-manager/compare/v2.1.7...v2.1.8)

## [v2.1.7](https://github.com/Kansikoru/rimworld-mod-manager/releases/tag/v2.1.7)

Added Workshop collections and retries after Steam server errors.

Добавили коллекции Workshop и повторные запросы при ошибках сервера Steam.

[Full changelog / Все изменения](https://github.com/Kansikoru/rimworld-mod-manager/compare/v2.1.6...v2.1.7)

## [v2.1.6](https://github.com/Kansikoru/rimworld-mod-manager/releases/tag/v2.1.6)

Added modpack tags and a warning when a mod does not list your game version.

Добавили метки сборок и предупреждение для модов без заявленной поддержки вашей версии игры.

[Full changelog / Все изменения](https://github.com/Kansikoru/rimworld-mod-manager/compare/v2.1.5...v2.1.6)

## [v2.1.5](https://github.com/Kansikoru/rimworld-mod-manager/releases/tag/v2.1.5)

The companion mod now supports RimWorld 1.7 and provides an in-game report.

Мод-компаньон теперь поддерживает RimWorld 1.7 и показывает отчёт в игре.

[Full changelog / Все изменения](https://github.com/Kansikoru/rimworld-mod-manager/compare/v2.1.4...v2.1.5)

## [v2.1.4](https://github.com/Kansikoru/rimworld-mod-manager/releases/tag/v2.1.4)

Added a companion mod to measure game loading time.

Добавили мод-компаньон для измерения времени загрузки игры.

[Full changelog / Все изменения](https://github.com/Kansikoru/rimworld-mod-manager/compare/v2.1.3...v2.1.4)

## [v2.1.3](https://github.com/Kansikoru/rimworld-mod-manager/releases/tag/v2.1.3)

Completed the Chinese interface translation and fixed issues in the previous release.

Завершили перевод интерфейса на китайский и исправили ошибки предыдущей версии.

[Full changelog / Все изменения](https://github.com/Kansikoru/rimworld-mod-manager/compare/v2.1.2...v2.1.3)

## [v2.1.2](https://github.com/Kansikoru/rimworld-mod-manager/releases/tag/v2.1.2)

Improved load time tracking, save backup rotation and responsiveness when editing lists.

Уточнили замеры времени загрузки, исправили ротацию копий сохранений и ускорили редактирование списков.

[Full changelog / Все изменения](https://github.com/Kansikoru/rimworld-mod-manager/compare/v2.1.1...v2.1.2)

## [v2.1.1](https://github.com/Kansikoru/rimworld-mod-manager/releases/tag/v2.1.1)

Added ZIP modpacks with settings, Steam download progress and log error indicators.

Добавили ZIP-сборки с настройками модов, индикатор загрузки Steam и отметки об ошибках в логе.

[Full changelog / Все изменения](https://github.com/Kansikoru/rimworld-mod-manager/compare/v2.1.0...v2.1.1)

## [v2.1.0](https://github.com/Kansikoru/rimworld-mod-manager/releases/tag/v2.1.0)

Browse Workshop, download with SteamCMD and find missing mods by name.

Теперь можно искать моды в Workshop, скачивать их через SteamCMD и находить недостающие моды по названию.

[Full changelog / Все изменения](https://github.com/Kansikoru/rimworld-mod-manager/compare/v2.0.9...v2.1.0)

## [v2.0.9](https://github.com/Kansikoru/rimworld-mod-manager/releases/tag/v2.0.9)

Added single-mod rollback, video memory estimates and translation hints.

Добавили откат отдельного мода, оценку расхода видеопамяти и подсказки о переводах.

[Full changelog / Все изменения](https://github.com/Kansikoru/rimworld-mod-manager/compare/v2.0.8...v2.0.9)

## [v2.0.8](https://github.com/Kansikoru/rimworld-mod-manager/releases/tag/v2.0.8)

The window now fits 640×480. You can hide unused tabs.

Окно можно уменьшить до 640×480 и скрыть ненужные вкладки.

[Full changelog / Все изменения](https://github.com/Kansikoru/rimworld-mod-manager/compare/v2.0.7...v2.0.8)

## [v2.0.7](https://github.com/Kansikoru/rimworld-mod-manager/releases/tag/v2.0.7)

Added modpack import and export, saved game mod lists and a step-by-step search for faulty mods.

Добавили импорт и экспорт сборок, просмотр модов сохранения и пошаговый поиск проблемного мода.

[Full changelog / Все изменения](https://github.com/Kansikoru/rimworld-mod-manager/compare/v2.0.6...v2.0.7)

## [v2.0.6](https://github.com/Kansikoru/rimworld-mod-manager/releases/tag/v2.0.6)

Fixed upside-down textures in RimWorld 1.7 and wrapped warnings in narrow windows.

Исправили перевёрнутые текстуры в RimWorld 1.7 и перенос текста предупреждений в узких окнах.

[Full changelog / Все изменения](https://github.com/Kansikoru/rimworld-mod-manager/compare/v2.0.5...v2.0.6)

## [v2.0.5](https://github.com/Kansikoru/rimworld-mod-manager/releases/tag/v2.0.5)

Added drag and drop, load order history, update checks and translation search across mods.

Добавили перетаскивание модов, историю порядка загрузки, проверку обновлений и поиск переводов.

[Full changelog / Все изменения](https://github.com/Kansikoru/rimworld-mod-manager/compare/v2.0.4...v2.0.5)

## [v2.0.4](https://github.com/Kansikoru/rimworld-mod-manager/releases/tag/v2.0.4)

Added scrolling to Settings and Optimizer and adjusted Workshop search for narrow windows.

Добавили прокрутку в настройках и оптимизаторе. Поиск Workshop теперь помещается в узком окне.

[Full changelog / Все изменения](https://github.com/Kansikoru/rimworld-mod-manager/compare/v2.0.3...v2.0.4)

## [v2.0.3](https://github.com/Kansikoru/rimworld-mod-manager/releases/tag/v2.0.3)

Fixed unsaved load order handling and rollback. Mod IDs now use lowercase when saved.

Исправили работу с несохранённым порядком и откатом. Идентификаторы модов сохраняются в нижнем регистре.

[Full changelog / Все изменения](https://github.com/Kansikoru/rimworld-mod-manager/compare/v2.0.2...v2.0.3)

## [v2.0.2](https://github.com/Kansikoru/rimworld-mod-manager/releases/tag/v2.0.2)

Kept Play inside the window and clarified the icons for bulk actions.

Кнопка «Играть» больше не выходит за край окна. Обновили значки массового включения и отключения модов.

[Full changelog / Все изменения](https://github.com/Kansikoru/rimworld-mod-manager/compare/v2.0.1...v2.0.2)

## [v2.0.1](https://github.com/Kansikoru/rimworld-mod-manager/releases/tag/v2.0.1)

Fixed mod ID matching, links, thumbnails and translation lookup.

Исправили сравнение идентификаторов модов, ссылки, миниатюры и поиск переводов.

[Full changelog / Все изменения](https://github.com/Kansikoru/rimworld-mod-manager/compare/v2.0.0...v2.0.1)

## [v2.0.0](https://github.com/Kansikoru/rimworld-mod-manager/releases/tag/v2.0.0)

RimWorld Mod Manager 2.0 for Windows. Updated the build for newer Rust versions.

Версия 2.0 для Windows. Обновлена сборка с новыми версиями Rust.

[Full changelog / Все изменения](https://github.com/Kansikoru/rimworld-mod-manager/commits/v2.0.0)
