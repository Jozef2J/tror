# Privacy Policy

**English** · [Русский](#русский)

Last updated: 28 December 2026. Applies to TrorPad and other apps of the Tror project (the "software").

TrorPad is free software. It is distributed at no cost and runs entirely on your computer. There is no account, no sign-up and no server of ours that your work passes through.

## What we collect

Nothing. The software contains no analytics, no telemetry, no crash reporting and no advertising. The developers do not receive any information about you, your files or how you use the software.

## Network connections the software makes

The software connects only where you tell it to, plus one optional update check:

- **Servers you add yourself** — SFTP, FTP, FTPS, SSH, Telnet, Mosh and database servers. Data goes directly between your computer and those servers.
- **Update check** — once at startup, unless turned off in the settings, the software requests `https://api.github.com/repos/Jozef2J/tror/releases/latest` to learn the latest version number. When you choose to update, the files are downloaded from GitHub. GitHub receives the usual technical data of any web request (such as your IP address) under the [GitHub Privacy Statement](https://docs.github.com/en/site-policy/privacy-policies/github-general-privacy-statement).
- **Preview in a browser** — opens the page you chose in your browser.
- **Plugins** — a plugin can reach the network only if you grant it that permission.
- **Local code analysis** downloads pinned tools from registry.npmjs.org via npm on first use. With approval, TrorPad stages the current document, including unsaved edits, and any selected source folders in temporary local storage for these tools. Tools remain installed locally. Use trusted projects only.
- **Deployment** transfers selected files between two connected servers via your computer. Previous file contents, server labels, paths, checksums and the history of deployments and rollbacks stay on your computer under `backups/deploy`. They may contain sensitive data.
- **PHP language server** — when you approve a project, TrorPad starts Intelephense over SSH on that host. It receives the PHP documents you open within the project, including unsaved edits, and may index the project. Revoke access in the PHP · LSP panel or disconnect.
- **AI agents (MCP)** — off by default. When you turn it on, the software listens only on `127.0.0.1` (this computer) and answers only programs that present the access key. What an agent reads is sent wherever that agent sends your requests, under that agent's own policy.

## Data stored on your computer

All of this stays on your device, in the software's data folder (for example `%APPDATA%\Tror` on Windows):

- settings, recent files and window layout;
- connection profiles; passwords are kept in the operating system's credential store, or masked in `connections.json` if you choose the portable mode;
- copies of unsaved documents for crash recovery;
- backup copies of files that were overwritten on servers (the last 10 versions of each file);
- database query history;
- installed plugins and their data.

You can delete any of it at any time. The Windows uninstaller offers to remove it.

## Plugins

Plugins run in a sandbox and can only use the permissions you grant them (files, network, servers, databases). Plugins never receive your passwords. Third-party plugins are not made by us; check where a plugin comes from before you install it.

**Plugin access** controls direct web requests for each WebAssembly plugin. You can override declared domains, allow a request once, grant access until the app closes, or save a decision. Saved rules stay with the plugin. The local decision log keeps up to 100 entries in memory for the current session, including the time, plugin name, domain and decision. Clearing it preserves the rules. External programs such as Git and language servers have their own network connections.

### AI Assistant

The optional Assistant plugin sends chat requests to the configured model provider after you review and approve each request. Check the preview, including any earlier messages. Automatic masking can miss secrets. TrorPad limits attachments and insertion by host profile. On PROD, whole-file attachments and direct insertion are disabled. The provider handles submitted data under its own policy.

The plugin keeps chat history locally. Only verified turns from the current session with matching profile, destination and attachment scope can accompany a new request. TrorPad stores profile permissions and a separate local log of up to 100 decisions without message text or code. Clearing this log leaves the chat history intact.

## Children

The software is a developer tool and is not directed at children. It does not knowingly collect data from anyone, including children.

## Changes

If this policy changes, the new version will be published in this file in the repository, with a new date.

## Contact

Questions: open an issue at https://github.com/Jozef2J/tror/issues.

---

# Политика конфиденциальности

<a id="русский"></a>

[English](#privacy-policy) · **Русский**

Дата обновления: 28 декабря 2026 г. Относится к TrorPad и другим программам проекта Tror (далее — «программа»).

TrorPad — бесплатная программа. Она распространяется свободно и полностью работает на вашем компьютере. Нет учётной записи, регистрации и нашего сервера, через который проходила бы ваша работа.

## Что мы собираем

Ничего. В программе нет аналитики, телеметрии, отчётов о сбоях и рекламы. Разработчики не получают никаких сведений о вас, ваших файлах и о том, как вы пользуетесь программой.

## Какие подключения делает программа

Программа подключается только туда, куда скажете вы, плюс необязательная проверка обновлений:

- **Серверы, которые вы добавили сами** — SFTP, FTP, FTPS, SSH, Telnet, Mosh и серверы баз данных. Данные идут напрямую между вашим компьютером и этими серверами.
- **Проверка обновлений** — один раз при запуске, если не выключена в настройках, программа запрашивает `https://api.github.com/repos/Jozef2J/tror/releases/latest`, чтобы узнать номер последней версии. Когда вы решаете обновиться, файлы скачиваются с GitHub. GitHub получает обычные технические данные любого веб-запроса (например, IP-адрес) по своим [правилам конфиденциальности](https://docs.github.com/ru/site-policy/privacy-policies/github-general-privacy-statement).
- **Предпросмотр в браузере** — открывает выбранную вами страницу в браузере.
- **Плагины** — плагин выходит в сеть, только если вы дали ему это разрешение.
- **Локальный анализ кода** при первом запуске скачивает инструменты фиксированных версий с registry.npmjs.org через npm. С вашего согласия TrorPad создаёт для них временную копию текущего документа с несохранёнными правками и выбранных папок на компьютере. Сами инструменты остаются на компьютере. Открывайте только доверенные проекты.
- **Выкладка** передаёт выбранные файлы между двумя подключёнными серверами через ваш компьютер. Прежнее содержимое файлов, подписи серверов, пути, контрольные суммы и история выкладок и откатов сохраняются на компьютере в `backups/deploy`. Они могут содержать конфиденциальные данные.
- **Языковой сервер PHP** — с вашего разрешения TrorPad запускает Intelephense через SSH на выбранном хосте. Он получает открываемые PHP-файлы проекта, включая несохранённые изменения, и может индексировать проект. Отозвать доступ можно в панели PHP · LSP или при отключении хоста.
- **ИИ-агенты (MCP)** — выключено по умолчанию. Если включить, программа принимает подключения только на `127.0.0.1` (этот компьютер) и только от программ с ключом доступа. То, что прочитал агент, уходит туда же, куда агент отправляет ваши запросы, по правилам самого агента.

## Что хранится на вашем компьютере

Всё это остаётся на вашем устройстве, в папке данных программы (например, `%APPDATA%\Tror` в Windows):

- настройки, недавние файлы и расположение окон;
- профили подключений; пароли — в системном хранилище учётных данных или замаскированными в `connections.json`, если выбран переносной режим;
- копии несохранённых документов для восстановления после сбоя;
- резервные копии файлов, перезаписанных на серверах (последние 10 версий каждого файла);
- история запросов к базам данных;
- установленные плагины и их данные.

Любые из этих данных можно удалить в любой момент. Деинсталлятор Windows предлагает их удалить.

## Плагины

Плагины работают в изолированной среде и пользуются только теми разрешениями, которые вы дали (файлы, сеть, серверы, базы данных). Пароли плагинам не передаются никогда. Сторонние плагины сделаны не нами — проверяйте источник плагина перед установкой.

В разделе **«Доступ плагинов»** можно изменить правила для прямых веб-запросов каждого WebAssembly-плагина, включая адреса из его манифеста. Доступ можно разрешить один раз, до закрытия приложения или постоянно. Постоянные правила хранятся вместе с плагином. Журнал в памяти приложения содержит до 100 решений за текущий сеанс. В него попадают время, имя плагина, домен и решение. Очистка журнала сохраняет правила. Внешние программы, включая Git и языковые серверы, устанавливают собственные соединения.

### ИИ-ассистент

Дополнительный плагин «ИИ-ассистент» отправляет запросы чата выбранному провайдеру модели после вашего подтверждения каждого запроса. Проверьте текст, включая предыдущие сообщения. Автоматическая маскировка может пропустить секреты. Права на вложения и вставку задаются для каждого профиля хоста. На PROD запрещены вложение файла целиком и прямая вставка ответа. Провайдер обрабатывает полученные данные по своим правилам.

Плагин хранит историю чата локально. В новый запрос могут попасть только проверенные сообщения текущего сеанса с тем же профилем, адресом и режимом вложения. TrorPad сохраняет права профилей и отдельный локальный журнал последних 100 решений без текста сообщений и кода. При очистке журнала история чата сохраняется.

## Дети

Программа — инструмент разработчика и не предназначена для детей. Она сознательно не собирает данные ни о ком, в том числе о детях.

## Изменения

Если политика изменится, новая версия будет опубликована в этом файле репозитория с новой датой.

## Связь

Вопросы — через issue: https://github.com/Jozef2J/tror/issues.
