# TrorPad plugin SDK

`trorpad-plugin` is the Rust SDK for TrorPad plugins. A plugin is compiled to WebAssembly (`wasm32-unknown-unknown`) and runs in a sandbox inside TrorPad (the [wasmi](https://github.com/wasmi-labs/wasmi) interpreter, no JIT). A plugin can only reach what its permissions allow, and TrorPad keeps saved passwords in the OS credential store.

- SDK crate: [`trorpad-plugin/`](trorpad-plugin/)
- Full example: [`examples/text-tools/`](examples/text-tools/) — sorting, JSON formatting, wrapping in a tag, case changes, a word-frequency panel, a TODO table and editor decorations. It is built in CI and attached to every release as `trorpad-plugin-text-tools.zip`.

## Quick start

```toml
# Cargo.toml
[package]
name = "hello"
version = "0.1.0"
edition = "2024"

[lib]
crate-type = ["cdylib"]

[dependencies]
trorpad-plugin = { git = "https://github.com/Jozef2J/tror" }
```

```rust
// src/lib.rs
use trorpad_plugin::{Answer, Plugin, Value, host, ui};

#[derive(Default)]
struct Hello;

impl Plugin for Hello {
    fn command(&mut self, _id: &str) -> Result<(), String> {
        host::prompt("tag", "Tag", "div")
    }

    fn answer(&mut self, _id: &str, answer: Answer) -> Result<(), String> {
        let text = host::selected_text()?;
        host::replace_selection(&format!("<{0}>{text}</{0}>", answer.value))
    }

    fn panel_open(&mut self, panel: &str) -> Result<(), String> {
        host::panel(panel, ui::column(vec![ui::heading("Hello"), ui::primary("go", "Press me")]))
    }

    fn panel_event(&mut self, _panel: &str, id: &str, _value: &Value) -> Result<(), String> {
        host::notify(id)
    }
}

trorpad_plugin::export!(Hello);
```

```
rustup target add wasm32-unknown-unknown
cargo build --release --target wasm32-unknown-unknown
```

Put `plugin.json` and the built file (renamed to `plugin.wasm`) into a zip and install it with **Plugins → Manage plugins… → Install from zip…**, or copy the folder into `<data folder>/plugins/<name>/`.

## Manifest: `plugin.json`

```json
{
  "id": "hello",
  "name": "Hello",
  "version": "0.1.0",
  "wasm": "plugin.wasm",
  "permissions": ["fs"],
  "events": ["saved", "opened", "changed", "activeChanged"],
  "commands": [{ "id": "wrap", "title": "Wrap in tag…", "key": "Ctrl+Alt+W" }],
  "panels": [{ "id": "words", "title": "Frequent words", "dock": "left" }],
  "settings": [{ "key": "indent", "title": "JSON indent", "type": "choice", "options": ["2", "4", "tab"], "default": "4" }]
}
```

| Field | Meaning |
| --- | --- |
| `id`, `name`, `version` | Identity shown in the plugin manager. `id` must be unique. |
| `wasm` | The module file inside the plugin folder. |
| `min_trorpad` | Optional minimum app version, such as `"0.65.0"`. TrorPad 0.65 and later validate this field on installation and startup. |
| `permissions` | `sources`, `fs`, `network`, `hosts`, `db`, `git`, `console` — see below. Shown to the user before installation. |
| `domains` | Addresses the plugin calls over HTTP, e.g. `["api.github.com", "*.gitlab.com"]`. Users can override declared hosts in **Plugins → Plugin access**. Exact user rules take precedence over wildcard rules, then the manifest. Other hosts require approval once, for this app session or permanently. Cancellation leaves rules unchanged. |
| `events` | Events the plugin subscribes to: `saved`, `opened`, `changed` (0.4 s after the last edit, once per version), `activeChanged`. |
| `commands` | Menu items under **Plugins**. `key` is an optional shortcut. |
| `panels` | Dockable panels. Since 0.62, a browser tab can name a declared panel with the optional <code>panel</code> property. Its context menu opens that panel using the normal <code>panel_open</code> callback. A tree with <code>pinned: true</code> hides the tab strip. Publishing it after closing sends a <code>panel_closed</code> event with its panel ID. `dock`: `left` (default), `bottom` or `center`. |
| `settings` | Typed settings (`text`, `bool`, `number`, `choice`, `secret`) edited in **Settings…** of the plugin; read with `host::setting`. A `secret` (token, API key) is kept in the OS credential store and never given to the plugin: `host::setting` returns only `true`/`false`, and TrorPad puts the value in place of `{secret:key}` in the URL, headers or body of `host::http`. |

## Package updates

The catalog can supply `category`, `min_trorpad`, `changelog` and `changelog_ru` strings. Without a category, the manager groups plugins by their declared permissions. Catalog packages must match the advertised SHA-256, ID and version. Local ZIP files do not have a catalog checksum. Keep user data files (`settings.json`, `storage.json`, `grants.json`, `secrets.json`) out of the ZIP.

When updating an enabled plugin, TrorPad initializes the new module with a copy of the current settings and storage before switching versions. Disabled modules are checked without running their code. The manager can restore the previous version and its saved settings and storage once. This discards data written since the update. Current secrets and domain decisions remain in effect. Removing a plugin also removes its saved version.

## Permissions

| Permission | SDK functions | What it gives |
| --- | --- | --- |
| *(none)* | text, selection, panels, dialogs, notifications, own storage | Everything that only touches the active document and the plugin's own data. |
| `sources` | `host::Sources` | List, read and navigate to local project source files without granting filesystem writes. |
| `fs` | `host::read_file`, `host::write_file` | Read and write files inside the open project folder only. Paths are resolved, symbolic links included; escaping the folder is refused. |
| `network` | `host::http`, `host::get`, `host::http_timeout` | HTTP and HTTPS only, subject to per-plugin domain rules. Redirects are returned as 3xx. Request the new URL separately to check its domain. The HTTP client sets the Host header. 20 s timeout (`http_timeout`: up to 600 s), responses up to 10 MB. 4xx/5xx are returned, not treated as errors. |
| `hosts` | `host::hosts`, `remote_list`, `remote_read`, `remote_write` | Server profiles (name, protocol, host, folder). TrorPad connects with the password from the OS credential store; the plugin never sees it. Unknown SFTP host keys are refused. `remote_write` asks the user first. |
| `db` | `host::databases`, `host::db_query` | Run SQL on saved database profiles: `{columns, rows, affected, truncated}`. Every query asks the user first. |
| `git` | `host::git(&["status"])` | Git commands in the project folder (Git must be installed). Reading commands run at once; commit, push, pull, merge and other changes ask the user first. Options that run other programs are refused. |
| `lsp` | `host::language(panel, provider)` | Ask TrorPad to offer its language server panel. The user approves the server and project in TrorPad. |
| `console` | `host::exec("local" or host name, command)` | Runs a command on this computer or on a host over SSH, always after the user agrees: `{code, stdout, stderr}`. |

**Confirmations.** TrorPad itself shows what will be done (the exact command, SQL or file) and why. Set the reason before the call with `host::because("…")`. The user can allow once, allow until TrorPad is closed, or refuse; a refusal comes back as an error.

## API overview

- **`Plugin` trait:** `command` (required), `event`, `answer`, `panel_open`, `panel_event` (optional, empty by default).
- **`host`:**
  - document: `text`, `selection`, `selected_text`, `info`, `replace`, `replace_selection`, `select`;
  - messages: `notify`, `log`, `log_error`;
  - files and data: `open_tab`, `read_file`, `write_file`, `storage_get`, `storage_set`, `setting`;
  - dialogs: `prompt`, `pick` (the result arrives in `Plugin::answer`);
  - panels: `panel`, `show_panel`;
  - decorations: `decorate(key, &[Decoration])`, `clear_decorations(key)` — `Decoration::highlight`, `underline`, `gutter`, with `.color("#rrggbb")` and `.message(...)` (hover text); up to 5000 per key;
  - API 2: `http`, `get`, `hosts`, `remote_list`, `remote_read`, `remote_write`, `databases`, `db_query`;
  - API 3: `http_timeout`, `git`, `exec`, `because`.
- **`ui`** (panel elements): `column`, `row`, `heading`, `text`, `strong`, `small`, `code`, `button`, `primary`, `input`, `multiline`, `checkbox`, `select`, `list`, `progress`, `separator`, `space`, `table`, `tree`, `node`. Inputs send an event on Enter or when focus leaves with a changed value; checkboxes, selects, lists, tables and trees send events at once. Since TrorPad 0.36, a panel (and notifications) sent before `http`, `git`, `exec`, a server or a database call appears at once, so a plugin can show "Working…" while it waits.
- **`ui::chat`** (TrorPad 0.37, API 4; check `host::api() >= 4`): a whole-panel chat drawn by TrorPad — scrolling conversation with Markdown and code blocks, an input at the bottom (Enter sends, Shift+Enter is a new line), animations. Fields: `title`, `messages` (`id`, `role` = `user` / `assistant` / `error`, `text`, `note`), `busy` (text shown with a spinner while the plugin works), `placeholder`, `busy_placeholder`, `chips` (`id`, `label`, `icon` = `file` / `selection`, `on`), `model` (`value`, `label`, `options` with `value`, `label`, `group`), `suggestions` (`id`, `label`), `empty`, `history` (`id`, `title`, `note`), `agents` (true to show what connected AI agents do). Events: `send` {text}, `chip` {id}, `model` {value}, `models`, `suggest` {id}, `new`, `history` {id}, `insert` {code, lang}, `tab` {code, lang}. Messages typed while `busy` are queued and sent in order.
- **`ui::scm`** (TrorPad 0.38, API 5): a whole-panel source-control view in the style of VS Code. Fields: `branch`, `branches`, `ahead`, `behind`, `busy` (`refresh` / `pull` / `push` / `commit`), `placeholder`, `commit_label`, `commit_menu`, `commits` (a counter; when it grows the message box is cleared), `groups` (`id` = `staged` / `changes`, `title`, `empty`, `files` with `path`, `status`), `sections` (`id`, `title`, `count`, `empty`, `items` with `id`, `label`, `note`, `tip`, `state` = `ok` / `fail` / `pending` / `head`, `actions`), `menu`, `notice`, `problem`, `problem_actions`. Events: `refresh`, `pull`, `push`, `branch` {name}, `new_branch`, `menu` {id}, `commit` {message, action}, `stage` / `unstage` / `discard` / `open` / `diff` {path, staged}, `stage_all`, `unstage_all`, `discard_all`, `item` {section, id}, `section_action` {section, id}.
- **`host::status(text, tip)`** (API 5): an item in the status bar; a click sends the event `status`. **`host::peek(spec)`**: a small popup at the gutter mark the user clicked (`title`, `text`, `diff`, `actions` with `id`, `label`, `primary`); clicking a gutter decoration sends the event `gutter` {line, key}, an action sends `peek` {id, line}. **`host::open_file(path)`** opens a project file in the editor.
- **API 6** (TrorPad 0.51; check `host::api() >= 6`):
  - `host::git_as(args, &Login { url, user, secret })` runs Git with a token from one of the plugin's `secret` settings for `push`, `pull`, `fetch` over HTTPS. TrorPad passes the token to Git itself (as an HTTP header for addresses starting with `url`, not saved in any config); the plugin never sees it. `url` must start with `https://` and be in `domains` or allowed by the user. Typical `user`: `x-access-token` for GitHub, `oauth2` for GitLab.
  - `host::git_clone(url, name, dir, login)` downloads a repository into `dir/name` (empty `dir` = `host::clone_dir()`, which is Documents/TrorPad/repos) after the user agrees, and returns the folder. If the folder already holds a repository, it is returned without asking. `name` may contain only Latin letters, digits, `.`, `_`, `-`.
  - `host::open_folder(path)` opens a folder as the project (an empty path asks the user to choose one); then the plugin receives the event `folder` {path}. `host::open_url(url)` opens a page in the browser (the address must be in `domains` or allowed by the user). `host::secret_clear(key)` deletes a stored secret.
  - `host::open_doc(uri, name, label, text)` opens an editor tab that belongs to the plugin (`uri` must contain `://`; `label` is shown next to the tab name). Saving such a tab does not write a file: the plugin receives the event `doc_saved` {uri, text}. Opening the same `uri` again switches to the open tab.
  - `host::git(&["version"])` works without an open project folder.
- **API 7** (TrorPad 0.52): a secret can also be kept under a named slot `key:name`, where `key` is a declared `secret` setting and `name` is up to 40 Latin letters, digits, `.`, `_`, `-` (for example `github_token:2`). Slots work everywhere a secret key does: `{secret:key:name}` in HTTP headers, `host::setting::<bool>("key:name")`, `login.secret`, `secret_clear`, and the `secret` field of `ui::connect`. Use them to keep several accounts and switch between them. `ui::connect` also takes `back` (true) with `back_hint`, which shows a link back and sends the event `back`.
- **API 8** (TrorPad 0.53): `ui::connect` can list saved connections above the token field: `saved` (items with `id`, `label`, `note`), `saved_title`, `new_title`, `saved_button`, `remove_hint`; events `saved_connect` {id} and `saved_remove` {id}. Items of the `menu` of `ui::repos` can have `separator` (a line above) and `danger` (red text).
- **Whole-panel views for Git hosting** (API 6), all with `busy` (text with a spinner) and `notice`:
  - `ui::connect`: `title`, `forges` (segmented choice) and `forge`, `secret` (the setting key the token goes to), `label`, `hint`, `button`, `address` {label, value} (an extra field sent as `address` {value} before the token), `help_title`, `help` (steps with `text`, `link`, `url`, `after`, or `rights` = rows of [name, value, true for write]), `local_title`, `local_button`, `footer`. The token typed here is saved by TrorPad straight into the secret; the plugin receives only `connected` {key, ok, error}. Other events: `forge` {index}, `link` {url}, `open_folder`.
  - `ui::repos`: `account`, `filters` and `filter`, `search_hint` (the search works inside TrorPad), `items` (`id`, `name`, `private`, `language`, `tag`, `line`, `state`, `description`), `selected`, `open_label`, `remote_label`, `empty`, `buttons`, `foot`, `menu`. Events: `filter` {index}, `select` {id}, `open` {id} (also on double click), `remote` {id}, `button` {id}, `menu` {id}, `refresh`.
  - `ui::remote`: files of a repository on the site with a queue of unsent edits. Fields: `repo`, `tag`, `branch`, `branches`, `back_hint`, `files` (all paths; TrorPad builds the tree), `changed_label`, `empty`, `queue` (`path`, `code`), `queue_title`, `message_hint`, `targets` and `target`, `commit_label`, `discard_label`, `sent` (a counter; when it grows the message is cleared). Events: `back`, `refresh`, `branch` {name}, `open` {path}, `commit` {message, target}, `discard`.
  - `ui::scm` also takes `repo` {name, note, back, back_hint, web_hint} (events `back`, `web`), `tabs` (`id`, `label`, `count` or `dot` = `ok` / `fail` / `pending`) with `tab` (event `tab` {id}), and for a tab other than `changes` a `page` instead of the usual view: `filters` and `filter`, `action` {id, label, primary}, `empty`, `cards` (`id`, `number`, `title`, `line`, `checks` with `state` and `text`, `meta`, `state`, `note`, `body`, `open`, `buttons` with `id`, `label`, `primary`). Events: `page_filter` {index}, `page_action` {id}, `card` {id}, `card_button` {card, id}.
- **`text`:** helpers for character positions (`byte_of`, `slice`, `lines_span`, `chars`). All positions in the API are counted in characters, not bytes.

## Limits

- One call may use up to 4·10⁹ fuel units (about 8 s on a modest machine). A plugin that exceeds it is stopped until **Reload**.
- Memory: up to 512 MB per plugin.
- Each plugin runs in its own thread. Edits are applied only if the document did not change while the plugin was working, and as one undo step.
- A panic is written to the log and does not crash TrorPad.

## Read local theme sources

[Theme sources](examples/theme-sources/) finds the first literal `get_header(` in the PHP files at the project root and opens the matching line. It requests only `sources`. Open a local theme folder with no credentials in it. The host does not inspect code for embedded secrets. Existing active-document access still applies.

From the repository root, run `cargo build --locked --release --manifest-path sdk/Cargo.toml --target wasm32-unknown-unknown -p theme-sources`. Choose **Plugins → Open plugins folder**. Create a `theme-sources` directory there and copy in the example manifest and `sdk/target/wasm32-unknown-unknown/release/theme_sources.wasm`. Rename the module to `plugin.wasm`. Choose **Plugins → Reload** after replacing a local build. Reload drops old subscriptions and pending results. Check the log for the plugin version, host API and TrorPad version. A failed initialization reports the startup stage without echoing the module's error payload. Keep credentials out of plugin messages, logs and manifests.

Set `min_trorpad` to `0.65.1` when the plugin requires API 12. For optional support check `host::api() >= 12`. Handle denial by stopping the operation and explaining the missing permission. Never fall back to broader access.

- `host::Sources::current()?` calls `source_context` and remembers an opaque integer for the current project. Pass it as `context` with every raw request below. Acquire a fresh handle for each new scan.
- `sources.list(path)?` calls `source_list`. Use an empty string for the project root and slash-separated relative paths for subfolders. The sorted result has `entries` with `name` and `directory`. If `truncated` is true, the listing is incomplete. Limits are 512 visible entries and 4,096 inspected entries per directory.
- `sources.read(path)?` calls `source_read` for a UTF-8 file on disk of at most 512 KiB. Supported extensions are PHP, CSS, HTML, Twig and JS. Hidden paths, links, common credential and configuration names, dependencies, uploads, caches, backups and logs are excluded. Paths can have up to 32 components and 4,096 bytes.
- `sources.open(path, line)?` calls `source_open`. The editor checks the path again before navigating to the one-based line. With `sources` alone, `open_file` uses the same restrictions.
- Each callback can make up to 256 list, read or open requests with a combined 8 MiB of JSON results. A module's own reply to the host is limited to 1 MiB. Keep scans bounded and stop on the first error.
- Register a command or panel control with ID `cancel_sources`. Activating it invalidates existing handles before the cancellation callback runs. Changing projects also invalidates them. The host rejects further calls from the old job and drops stale results. This is cooperative cancellation. Computation without host calls remains subject to the WASM instruction budget.

## Language server panels

For API 13, set `min_trorpad` to `0.69.0`, declare a panel and request `lsp`. Check `host::api() >= 13` before calling the SDK. Register the provider in `panel_open` and route tab events through `panel_event`.

```rust
host::language("php", json!({
    "server": "intelephense",
    "extensions": ["php", "phtml"],
    "triggers": ["->", "::"],
    "page": "resume"
}))?;
```

The supported preset is Intelephense on a connected SFTP host. Pages are `diagnostics`, `complete`, `define`, `settings`, or `resume` to keep the current page. Tab events use these page IDs. Use `host::show_panel` to focus the panel from a command. TrorPad owns the process and the SSH credentials. Plugins cannot specify a shell command or grant themselves access.

The native panel lets the user approve one project root on a live connection. PHP documents up to 2 MiB are sent over SSH, including unsaved edits. The server may index the project. Only open projects you trust. Closing the language panel, reloading plugins, disconnecting or revoking access ends the grant. Definitions must be file URIs within the selected root. Suggested edits require user interaction and apply to the current editor buffer.

### Local code analysis

For API 14, set `min_trorpad` to `0.70.0`, request `lsp` and use the same panel and page contract with `"server": "local"`. Check `host::api() >= 14`. TrorPad selects the analyzer from the document extension. Supported families include PHP, JavaScript and TypeScript with optional jQuery types, Python, HTML, CSS and JSON. The host chooses the executable, project root, access scope and source folders.

The user needs Node.js 22+ and npm locally. On first approval the host installs pinned tools from the npm registry with lifecycle scripts disabled. The host stages a temporary copy of the active buffer and any selected source folders from disk, FTP, FTPS or SFTP. Do not approve untrusted projects. The provider cannot select paths, grant access, or run arbitrary commands.

## Stability promise

The plugin API has a version number, sent to the plugin in `initialize {api, app}`. TrorPad 0.70.0 exposes **API 14** with language server panels. Existing plugins can continue using earlier calls.

- Subscribe to `cursorLine` for the active document path, one-based line and dirty flag after the cursor settles. Use `Decoration::after_line(line)` for a short annotation on the active saved line. Only the first line of the message is drawn. Hover for the full message.
- With the Git permission, `host::worktrees(params)` calls `scm_worktree`. Use `op=list` to obtain path, branch, head, current, available, locked and remove for each worktree. Use `op=add` with branch and a boolean new, or `op=remove` with path and head. Mutations go through host confirmation.
- An optional `lines` array in `scm_patch` selects changed lines by zero-based offset in the hunk body, including context lines when counting. Send the original part, path, staged flag and diff key. Omit lines to apply the entire hunk.

The `scm` and `remote` panels can set `browser: true` with `root` (stable repository key), `location`, `branch`, `branches`, `repo` (header), `tabs` and `tab`. Tab IDs are `files`, `changes`, `graph`, `branches`, `pulls`, `issues` and `runs`. Supply paths in `files`, queued paths in `queue`, history rows in `graph` and cards in `page`. Remote panels omit local checkout, rebase and merge commands. Events include `tab {id}`, `history_file {path}`, `queued_diff {path}`, `branch {name}`, `compare_branch {branch}`, `card_button {card,id}` and `runs_refresh` every 30 seconds while the runs view is visible. Keep network requests in the plugin worker. Older panels retain their original layout.

- Within API 2, nothing is removed or changed in a breaking way: method names, parameter and result shapes, event names and the binary interface stay as documented. New methods, events, fields and UI elements may be added; plugins should ignore fields they do not know.
- A plugin built for API 1 or API 2 keeps working in every TrorPad release that supports API 2.
- If a breaking change is ever needed, it will come as **API 3**. TrorPad will then support API 2 and API 3 side by side for at least two minor releases, and the change will be announced in the release notes.
- The SDK crate follows Semantic Versioning: `1.x` releases are compatible with each other.

## Binary interface (for other languages)

The SDK hides this, but any language that compiles to WebAssembly can implement it:

- The module exports `memory`, `trorpad_alloc(len) -> ptr`, `trorpad_free(ptr, len)` and `trorpad_handle(ptr, len) -> u64` (0 means success, otherwise `ptr << 32 | len` of a `{"error": ...}` answer).
- It imports `call(ptr, len) -> answer_len` and `take(ptr)` from the module `trorpad`.
- Messages are JSON `{"method", "params"}`; answers are `{"ok": value}` or `{"error": text}`.
- Host → plugin: `initialize {api, app}`, `command {id}`, `event {name, ...}` with `answer {id, value, index?}`, `panel_open {panel}`, `panel {panel, id, value}`, `settings`, `saved`/`opened {path}`, `changed`, `activeChanged`.

## License

Licensed under either of Apache License, Version 2.0 or MIT license, at your option. Plugins you write with the SDK can use any license you like; when you distribute a plugin, keep the SDK license notice with it.
