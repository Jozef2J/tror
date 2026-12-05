# Text tools

**English** · [Русский](#текстовые-инструменты)

Everyday text helpers for TrorPad. All commands are in **Plugins → Text tools** and in the command palette (**F1**). Commands that change text work on the selection, or on the whole file if nothing is selected; **Ctrl+Z** undoes them.

## Commands

- **Sort lines** — alphabetically; numbers by value (turn this off in the settings to sort them as text).
- **Remove duplicate lines** — keeps the first copy of each line.
- **Reverse line order**.
- **Format JSON** (**Ctrl+Alt+J**) — pretty-prints JSON with an indent of 2, 4 or a tab (settings).
- **Wrap in tag…** (**Ctrl+Alt+W**) — wraps the selection in a tag you type, for example `strong` or `div class="note"`.
- **Change case…** — UPPER CASE, lower case or Each Word Capitalized.
- **Text statistics** — lines, words and characters.

## Panels

- **Frequent words** — the most frequent words of the current file. Click a word to select its first occurrence. How many words are shown is set in the settings.
- **Tasks (TODO)** — every `TODO` and `FIXME` in the file with its line; click to jump there.

With **Highlight TODO and trailing spaces** on (settings), these are also marked right in the editor.

This plugin is also an example for plugin authors: its source code is in this folder, and the [SDK](../../README.md) explains how it works.

---

## Текстовые инструменты

Повседневные помощники для работы с текстом в TrorPad. Все команды — в **Плагины → Текстовые инструменты** и в палитре команд (**F1**). Команды, которые меняют текст, работают с выделением, а если ничего не выделено — со всем файлом; **Ctrl+Z** их отменяет.

## Команды

- **Сортировать строки** — по алфавиту; числа — по значению (в настройках можно сортировать их как текст).
- **Удалить повторяющиеся строки** — остаётся первая копия каждой строки.
- **Обратный порядок строк**.
- **Форматировать JSON** (**Ctrl+Alt+J**) — красиво раскладывает JSON с отступом 2, 4 или табуляцией (в настройках).
- **Обернуть в тег…** (**Ctrl+Alt+W**) — оборачивает выделение в тег, который вы введёте, например `strong` или `div class="note"`.
- **Изменить регистр…** — ВЕРХНИЙ, нижний или Каждое Слово С Заглавной.
- **Статистика текста** — строки, слова и символы.

## Панели

- **Частые слова** — самые частые слова текущего файла. Щёлкните слово, чтобы выделить его первое вхождение. Сколько слов показывать — в настройках.
- **Задачи (TODO)** — все `TODO` и `FIXME` в файле с номером строки; щелчок переносит к строке.

Если включено **Подсвечивать TODO и пробелы в конце строк** (в настройках), они отмечаются и прямо в редакторе.

Этот плагин — ещё и пример для авторов плагинов: его исходный код лежит в этой папке, а [SDK](../../README.md) объясняет, как он устроен.
