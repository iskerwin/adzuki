# Rava (M5)

Rava is adzuki's web interface, in place of Fava: `adzuki serve LEDGER...` prints an address on this machine to open in a
browser. It is its own design, not a copy of Fava's pages; the numbers on the pages they share are Fava's.

## Decisions

| | Decision |
|---|---|
| Rendering | HTML made in Rust (`askama`, templates checked at build time, ledger text always escaped); small plain scripts add to it, and reading works without them. No JavaScript build |
| Numbers | Rounded and grouped in Rust from exact decimals. A script never reads a number to show it (JavaScript has only floats); a chart may use floats for where things are drawn. Each number's exact value is in the HTML (`data-n`), which is what the oracle reads |
| Server | Its own small HTTP/1.1 (`src/server.rs`): synchronous, a thread for each connection, no async runtime (`tiny_http`, used until M7, could leave one of several connections opened at once waiting for ever). A visible page asks every three seconds whether the ledger changed. What a page writes, and what the editor asks, are POSTs with a token only this run's pages have and the server's own `Origin` |
| State | One `Db`, read again when a file it was read from changes, when an include would match other files (each request matches the patterns again), or when a documents folder changes; a page is made from an immutable load of it. The editor's language server has a `Db` of its own, so unsaved text never changes a report |
| Writes | Only `TextEdit`s from the edit API, through `adzuki_engine::write`: refused when a file isn't as it was read; a file is replaced whole or not at all; several are written or none. A GET never writes |
| Safety | 127.0.0.1 only; a request naming another host is refused, so another site's name can't be pointed at it; a strict content policy (nothing inline, nothing from elsewhere). Writes will also need a same-origin request with a token. Documents: only those the ledger names |
| Incomplete ledgers | A ledger with an unread file shows which, and no numbers (deviation 21) |
| Interface | Its URLs and HTML are Rava's own and may change; the versioned HTTP API is M8's |
| Words | English and Chinese: the one chosen on the options page, or else from `--lang`, the ledger's `language` option or the browser's language. The choice is kept by the browser (a cookie, for every ledger and port; in the browser version its database) and never in the ledger; in the desktop app the menu follows it. Whether amounts are hidden is kept the same way ([daily.md](daily.md)) |

## Layout

What fits decides, not the device. The breakpoints are in `rem`, so larger text switches earlier, and nothing is taken away in a narrow window, only put behind a button.

| Window | What changes |
|---|---|
| under 74rem | Cards stand under each other; a document opens in its own tab instead of beside the list |
| under 60rem | The sidebar becomes a row with a menu button (a dot says that something in it wants looking at); the filters but for the time open on a button, which is coloured while they are set |
| under 52rem | Claims, advances and recurring transactions have a line for what and how much, and the rest under it |
| under 45rem | The journal, documents, errors, options and statistics do too; their heads stay, to sort by |
| under 20rem (a phone with text at 200%) | A line for each field |

- *Reports* have two columns of sections, each as long as it is: what is owned or spent, and where it comes from. The interval is chosen at the chart it changes.
- *Lists* are at most 76rem wide and *forms* 50rem, so that a name and its amount stay together. *A list and what is chosen in it* (history, sync) has the list first. The *editor* fills the window.
- Directions are logical (`inline-start`), text containers have no fixed height, and what is sticky lets go in a window under 30rem high.

## Looks

Colors, corners, type sizes, weights and the steps of spacing are in `design/tokens.toml`. `uv run --no-project scripts/gen-tokens.py` writes them into the top of `static/rava.css` and into `apple/RavaDesign.swift`, which the release carries beside the bindings; CI's `--check` fails when either is behind, or when a style spells out a size that has a name. A size on no scale (a column's width, a control's height, a figure that grows with the window) stays in the style that needs it. The browser edition's first page (`web/open/open.css`) sets six colors of its own over these.

## Steps

Each has its own Done-when; together they are M5's.

| Step | Scope | Done when |
|---|---|---|
| **M5a** | `adzuki serve`; Fava's time, account and advanced filters and conversions; income statement, balance sheet, trial balance, an account's page (journal, changes, balances), the whole journal | `oracle/rava_diff.py`: every number, sign and account shown on each page equals Fava's for random filters and conversions, on the example ledger, the corpus, the oracle's and the generated ledgers, in CI; a filter Fava refuses is refused |
| **M5b** | Charts; holdings, commodities and prices, events, documents, statistics, options, errors; the query console | The same, for the numbers of each; a chart's points are the report's; query results equal `adzuki query`'s |
| **M5c** | The source editor on the language server, quick entry, an entry's context and edits, documents added and moved | A browser test edits, fixes, adds and moves on a fictional ledger, and the files are what the edit API writes; a file changed meanwhile is never overwritten |
| **M5d** | Import review, on M6's importers | The entries accepted are the ones written, as `adzuki import --write` writes them |
| **M5e**, done | The desktop app | Opens a ledger and shows the same pages |
| **Speed** | Every page | The real ledger's pages under 100 ms, from the request to the last byte, the ledger loaded; the first request also loads it |

## Fava's pages

| Fava | Rava | In adzuki today |
|---|---|---|
| Income statement, balance sheet, trial balance | M5a, done | `adzuki-report` |
| Account: journal, changes, balances | M5a, done, with the budgets beside them | `adzuki-report` |
| Journal, with paging | M5a, done; its documents open, each entry of a file has its page | `adzuki-report` |
| Charts on each | M5b | The three reports and the account pages have theirs, with the budgets on them |
| Holdings | M5b, done | `adzuki-query`, over the filtered entries |
| Commodities (prices) | M5b, done | The price map |
| Documents, events, options | M5b, done; a document opens beside the list | The entries and options |
| Statistics | M5b, done | `adzuki-report` |
| Errors | M5b, done; each leads to its line in the editor | `adzuki-diag` |
| Query, with CSV and Excel downloads | M5b, done but for the shell's other commands (deviation 39) | `adzuki-query`, `adzuki-xlsx` |
| Editor | M5c, done | `adzuki-lsp` |
| Add entries, an entry's context, its source, upload and move a document | M5c, done | `adzuki-edit` |
| Import | M5d, done | `adzuki-import` |
| (none in Fava) Planning | M7a, done (docs/planning.md) | `adzuki-plan` |
| (none in Fava) Documents: search, the entry each belongs to | M7c, done (docs/planning.md) | `adzuki-papers` |
| (none in Fava) Sync, claims, people, many entries at once, quick entry | M10, done (docs/daily.md) | `adzuki-history`, `adzuki-dues`, `adzuki-edit` |
| (none in Fava) Accounts: open, change, close, cards' bills, balances to check, prices by hand or fetched | Done (docs/accounts.md) | `adzuki-dues`, `adzuki-edit`, `adzuki-price` |
| (none in Fava) The overview and the payees | Done (docs/insight.md) | `adzuki-report` |
| (none in Fava) The journal's search and calendar | Done (docs/search.md) | `adzuki-report` |
| (none in Fava) History, backup | M7b, done (docs/planning.md) | `adzuki-history` |
| Help | Rava's own, once there is something to explain | |
| Hierarchy charts (treemap, sunburst), stacked bars by account, budgets in the bars, charts of query results and prices | M5b, done | Trees, interval totals, budgets |
| Export of the entries shown | M5b, done (deviation 41) | The printer |
| Several ledgers and switching between them | M5b, done | `serve` takes one or more |
| Up-to-date indicators, `collapse-pattern`, custom sidebar links with `/jump` and `/toggle`, upcoming events, keyboard shortcuts, `default-page`, `language`, `auto-reload` | M5b, done but for `collapse-pattern` (deviation 42) | The entries and options |
| Opening the external editor, `insert-entry`, documents dropped on accounts and transactions | M5c, done | `adzuki-edit` |
| Extensions (Python) | Not planned as they are; WASM plugins in M8 | |

## Progress

- **The first pages** (`crates/adzuki-rava`, `adzuki serve`; `crates/adzuki-report/src/filter.rs`): the income
  statement, balance sheet and trial balance, with all filters and conversions. Their look is the workbench Kerwin chose
  from three mockups (2026-12-23): the pages on the left, the filters in a bar above, then the headline numbers, a
  chart, and the accounts in cards. `adzuki report` takes the filters too (`--filter`, `--account-filter`), except on
  the reports made by queries over the whole ledger, which refuse them.
  - *Headline numbers*: the income statement's compare with the year, quarter or month before when the time is one.
  - *Charts*: income, expenses and net profit; the expenses by category and the income by source; what the expenses went on; the net worth; what
    the assets are in. Picking an interval shows its categories beside the chart, with a link to that interval's page.
    The script draws from the tables under "Figures", so every number is there without it. The interval is Fava's, or
    chosen by how long the period is. The seven categories with the most postings in the ledger have a color, the same
    on every page; the rest are grey.
  - *Accounts*: the largest first, except on the trial balance. All are folded at first; what is opened is remembered
    in the browser. An account with subaccounts and postings of its own has a row for those. At market value a column
    shows each balance's gain over its cost. Deviation 35 says which accounts have rows.
  - *Signs*: income, liabilities, equity and the net profit are turned, so a profit is positive (Kerwin, 2026-12-23),
    unless the ledger sets Fava's `invert-income-liabilities-equity` to `false`.
  - *Currencies*: the operating ones have columns and charts; without any, the one most accounts have. The others are
    in a card of their own, each with its totals and the accounts that have it. From three operating currencies on the
    sections are one table over the whole width, with a column for each.
  - *Accounts* are drawn as a tree, as `tree` does in a terminal. In the wide table every account is open at first; a
    button folds or opens all. A figure above says how the first currency changed; the table has the others.
- **An account's page and the journal** (`/account/NAME/`, `/journal/`), reached from every account name on a page:
  - *The account*: its balance; what was added and taken off in the period, without what the period opened with (income
    and expenses instead compare their total with the period before); its balance day by day and its change in each
    interval; its subaccounts; then its journal, or its accounts' changes or balances by interval, the last first.
    An account without its own postings has a page too. The balance beside an entry is in the currencies the entry
    changes, moves or checks alone (deviation 47).
  - *An entry*: payee, narration, tags and links, each leading to the journal filtered by it (an awkward payee too);
    under it its postings as the ledger has them, with lots, prices, flags and metadata. What kinds of entries are shown,
    and whether with their postings, is remembered in the browser; opened and closed accounts are hidden at first, as in
    Fava. A failed balance check says by how much.
  - *The journal's amount*, which Fava has not: the sum of the postings that add to an account, each converted on its day.
  - *Pages* of 500 entries, the newest first or the oldest. `account-journal-include-children` is followed; the headline
    numbers and charts always have the subaccounts, as Fava's charts do.
- **The lists** (`src/grid.rs`, `queries.rs`, `lists.rs`): each a table that sorts by any column, the filters above it.
  - *Holdings*: by account, commodity, cost currency or lot: what they are worth, cost and gained, a treemap and the
    gains ranked, the largest first. They are Fava's queries, which the page links to and downloads (deviation 38).
  - *Query*: over the filtered entries, with the ledger's saved queries and the ones run lately in this browser; a
    result of text or dates with sums has a chart; CSV and Excel (deviation 39).
  - *Prices*: every pair, the one picked charted. *Events*: a line of time for each kind. *Documents*: each opens from
    its name, here and in the journal, as does one an entry's `document` metadata names (deviation 40).
  - *Statistics*: entries by type; each asset's and liability's last entry and balance, and for those with
    `fava-uptodate-indication` whether it is checked, with the `balance` directives still to write. *Errors* say what
    `adzuki check` does, also for a ledger too incomplete for numbers. *Options*: Beancount's and Fava's.
- **Budgets** are Fava's, spread by day. The income statement of a period lists each account with one: spent, allowed and
  left, those over it in red. The charts of expenses and of an account's changes have a line across each interval at what
  its budget allows, and the tables by interval have it under each amount.
- **Around the pages** (`src/links.rs`, `static/rava.js`):
  - *Several ledgers*: each under an address of its own (`/@NAME/`), the others in a menu under the title.
  - *The sidebar's own links*, written for Fava's addresses, lead to the pages here; `/jump` and `/toggle` keep the
    other filters. A link to an extension, or with a scheme other than HTTP, is left out.
  - *A dot* beside an account with `fava-uptodate-indication` says whether its last check passed, or that it has had no
    entry for `uptodate-indicator-grey-lookback-days`. The events link counts those within `upcoming-events` days.
  - *Fava's keys* `g` and a letter for the pages, `f` and a letter for the filters, named in the tooltips.
  - *A changed ledger* is announced by a button, or shown at once with `auto-reload`.
  - *What a period's expenses or the assets are made of* is drawn as tiles or as rings, one per level of accounts.
- **Writing** (`src/edit.rs`, `src/forms.rs`, `src/editor.rs`, `static/edit.js`):
  - *An entry's page* (from its date in the journal): its lines, to change or delete, and the balances of its accounts
    before and after it. An entry a plugin or a `pad` made has none.
  - *A new entry* (key `n`): money spent, earned or moved (docs/daily.md), a transaction by its postings, a balance check
    or a note, shown as it will be written and in which file,
    with the errors it would add. A payee fills the form from its last transaction. The text must read back as the one
    entry asked for. It goes before the latest `insert-entry` option that fits, else by date in `default-file`, else in
    the file of the transaction before it; the person can pick another of the ledger's files.
  - *Errors a change would add* are shown, and it is written only when the person says so. A file saved in the editor is
    written with them.
  - *The editor*: the language server in the same process answers completion, errors with their fixes, formatting and
    going to a definition; each request brings the text and leaves nothing behind. The lines that weren't changed keep
    their bytes, line endings included.
  - *Documents*: added, dropped on an account or an entry (which then names it), renamed or moved; never over another
    file, and not when an entry names the one to be moved.
  - *Taken away*: a document can be taken out of the entries that name it, or away with its file. The file is copied to
    a folder of adzuki's own first (`$ADZUKI_DATA`, or `adzuki` in the system's place for programs' data), where git and
    backups don't see it, and stays there for 30 days. Bringing it back never writes over another file; an entry that
    changed meanwhile is left as it is, and the page says so. In a browser documents are only taken out of entries.
  - *What was typed stays* when a change is refused, and a changed ledger doesn't reload a page with unsaved text.
  - Tests: `tests/pages.rs` compares the bytes on disk after each kind of write and each refusal. In a browser, at three
    widths, on a fictional ledger with CRLF line endings: an entry added, changed, deleted; documents added, dropped and
    moved; completion, a fix, formatting, saving; a file changed meanwhile, in the entry's page and in the editor.
- **Import** (`src/import.rs`, `adzuki_import::run`, shared with `adzuki import`): the statements in the folders of
  `import-dirs`, each with the importer that takes it; new ones are added or dropped there, and an imported one is
  moved to the documents. One no importer takes has its columns settled on a page of its own (`src/map.rs`,
  docs/import.md). Reviewing one, several or all of them shows each entry with its amount, the account a rule
  gave it or a field for one (the same account goes to the others of the same description), and its source to edit.
  Duplicates are left unchosen, with a link to the entry the ledger has. What is chosen goes into the file picked, as
  `--write` puts it there, or each entry where a new one goes. Importers are adzuki's TOML file (docs/import.md): the
  one `import-config` names, or beside the Python file it names for Fava, `import.toml` for `import.py`. With a
  statement that can't be read nothing is proposed.
  - `oracle/import_diff.py` sends what the page proposes for its random statements and compares the ledger with the one
    `adzuki import --write` leaves, byte for byte; an entry left out is noticed. In a browser, at three widths: adding,
    reviewing, naming accounts, editing, leaving out, writing, moving.
- **Desktop app** (`apple/rava/`, `scripts/build-app.sh` → `build/Rava.app`, macOS 13 or later, this Mac's
  architecture, signed for this Mac only): AppKit windows on the system's WebKit, and `adzuki serve` inside the bundle,
  one for each ledger. Swift, since a web view library has no answer to the page's `confirm()`, and nothing new to
  depend on.
  - The server ends with the app however that ends: it reads a pipe the app holds (`--with-parent`). A ledger keeps its
    port, so that what the pages remember is there next time; if the port is taken, another is used.
  - A page with something typed asks before it is left, by a link, going back, reloading, closing or quitting. A server
    that dies is said, with what it wrote, and can be started again.
  - Only the server's own pages are shown; other sites open in the browser. Documents open in a window, downloads ask
    where to go. A ledger is opened from the menu, by dropping it on
    the icon or with `open -a`. No file type is declared: no other app declares `.beancount`, so a double click would
    then open a ledger in an app that writes to it.
  - `scripts/app-smoke.sh` drives the same classes over a ledger made there: all of the above except the panels a
    person answers. The pages themselves are tested in WebKit too.
- `oracle/rava_diff.py` starts the server, asks for the three pages with random filters, conversions and intervals and
  reads the HTML: the accounts shown and their order, each number exactly and as rounded, the gains, the other
  currencies, the headline numbers and their changes, every point of the charts. The example
  ledgers, the corpus and the oracle's ledgers: 504 ledgers, 2,634 cases, equal, 682 of them filters Fava refuses too;
  the generated ones: 413 ledgers, 1,648 cases, equal. 3 are undefined (Beancount or Fava fails on them). Planted bugs
  caught: accounts not sorted, a change since the wrong quarter or with its sign not turned, transactions flagged `U` in
  the net worth, the categories without a color added to the last with one, an account's own amounts missing from the
  other currencies. For the account and journal pages: an opening balance counted as added, the option for subaccounts
  ignored, the wrong order, balances without the opening, a lot's label or a posting's metadata lost, a check's sign not
  turned, a currency that went to nothing without its zero.
- `oracle/rava_lists.py` compares the lists in the same cases: every holding, cell of a query's result, pair and price,
  event, document, count and account state, the lines errors are on, and the options. 918 ledgers, 2,556 cases, equal, 635
  refused by both; altering any one kind of number it expects is noticed in every case that has one.
- The real ledger (timing only): the lists 2 to 30 ms, the others 4 to 27 ms a page, 67 to 78 ms for the first, which loads the ledger.
- In a browser (by hand with Playwright, not in CI): from a report to an account and on to its entries, the balance line
  by pointer and by keys, the lists' buttons and pages, the keys, a ledger changed on disk, switching ledgers, tiles and rings, a text document beside the list (not a PDF), folding, picking an interval with the mouse and the keyboard, its
  link, the period before, the conversion's menu, and no sideways scrolling at 1440, 1000 and 390 pixels.
