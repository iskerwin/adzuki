# The ledger in the terminal

    adzuki tui LEDGER [--lang en|zh] [--today DATE]

shows the ledger's reports, accounts, journal, holdings, queries and errors, and adds, changes and deletes entries. **It writes to the ledger it opens**, once what is to be written was shown and confirmed.

It is Rava's pages without their HTML: `Rava::sheet` gives a page's figures and rows as they were worked out for the browser, so the signs, the order, the joined accounts and the rounding are the same, and the writes are the API's `add`, `change` and `delete` (docs/api.md). Nothing is computed in `adzuki-tui`.

## Keys

| Key | |
|---|---|
| ↑ ↓, Page Up, Page Down, Home, End | Choose a row; past the end of a journal is its next part |
| Enter | To the account, or open the entry |
| → ← | Open and close; ← again goes to the account above |
| Esc | Back |
| 1–7 | The pages |
| Tab | To the keys on the last line: ← → choose one, Enter does it |
| `t` `[` `]` | The time; the period before and after |
| `f` `a` `c` | The filter, the account, and what values are shown at |
| `o` | The journal from the oldest or the newest |
| `s` | Write a query |
| `n` `e` `d` | A new transaction; change and delete the entry chosen |
| `q`, Ctrl+C | Quit |

The last line has the keys that do something now. Tab reaches them all without a letter, so an input method can stay on.

A new transaction begins from the last one of its payee. An account is found by parts of its name, in any order: `icbc bank`. An entry is changed in `VISUAL` or `EDITOR`; an editor that comes back before it has saved is waited for.

## What it keeps to

- A number is shown whole or not at all: names are cut before it, then a column left out, and the last line says so. Opening the row shows what there was no room for, and ↓ reads on through an entry longer than the window.
- What is confirmed is written once. Keys pressed before the answer was seen do nothing.
- An entry that changed on disk meanwhile isn't written over: what was typed stays in its file, which is named. One that would add errors to the ledger says them first, with "Back" chosen.
- The ledger is read again when its files change, with the same row chosen and what is being typed left as it is.
- The terminal's own colors, and none with `NO_COLOR`. It is left as it was found, also after an error, a signal or Ctrl+Z.

Importing, documents, planning, history and charts are in Rava only (`adzuki serve`).

## Checks

`crates/adzuki-tui/tests/screen.rs`: on the oracle's ledgers every row of the reports has the HTML page's amounts, and at five widths no number is cut. `oracle/tui_check.py` drives the program through a pseudo-terminal and compares the bytes it writes and the state it leaves the terminal in.
