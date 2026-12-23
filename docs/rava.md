# Rava (M5)

Rava is adzuki's web interface, in place of Fava: `adzuki serve LEDGER` prints an address on this machine to open in a
browser. It is its own design, not a copy of Fava's pages; the numbers on the pages they share are Fava's.

## Decisions

| | Decision |
|---|---|
| Rendering | HTML made in Rust (`askama`, templates checked at build time, ledger text always escaped); small plain scripts add to it, and reading works without them. No JavaScript build |
| Numbers | Rounded and grouped in Rust from exact decimals. A script never reads a number to show it (JavaScript has only floats); a chart may use floats for where things are drawn. Each number's exact value is in the HTML (`data-n`), which is what the oracle reads |
| Server | `tiny_http`: synchronous, a few threads, like the language server; no async runtime. What the server must push (diagnostics while editing, the ledger changed) goes by server-sent events, what the browser sends by requests |
| State | One `Db`, read again when a file it was read from changes, when an include would match other files (each request matches the patterns again), or when a documents folder changes; a page is made from an immutable load of it. The editor (M5c) gets a `Db` of its own, so unsaved text never changes a report |
| Writes | None yet. From M5c: only `TextEdit`s from the edit API, refused when the file isn't as it was read |
| Safety | 127.0.0.1 only; a request naming another host is refused, so another site's name can't be pointed at it; a strict content policy (nothing inline, nothing from elsewhere). Writes will also need a same-origin request with a token. Documents: only those the ledger names |
| Incomplete ledgers | A ledger with an unread file shows which, and no numbers (deviation 21) |
| Interface | Its URLs and HTML are Rava's own and may change; the versioned HTTP API is M8's |
| Words | English and Chinese, from the browser's language or `--lang` |

## Steps

Each has its own Done-when; together they are M5's.

| Step | Scope | Done when |
|---|---|---|
| **M5a** | `adzuki serve`; Fava's time, account and advanced filters and conversions; income statement, balance sheet, trial balance, an account's page (journal, changes, balances), the whole journal | `oracle/rava_diff.py`: every number, sign and account shown on each page equals Fava's for random filters and conversions, on the example ledger, the corpus, the oracle's and the generated ledgers, in CI; a filter Fava refuses is refused |
| **M5b** | Charts; holdings, commodities and prices, events, documents, statistics, options, errors; the query console | The same, for the numbers of each; a chart's points are the report's; query results equal `adzuki query`'s |
| **M5c** | The source editor on the language server, quick entry, an entry's context and edits, documents added and moved | A browser test edits, fixes, adds and moves on a fictional ledger, and the files are what the edit API writes; a file changed meanwhile is never overwritten |
| **M5d** | Import review, on M6's importers | The entries accepted are the ones written, as `adzuki import --write` writes them |
| **M5e** | The desktop app | Opens a ledger and shows the same pages |
| **Speed** | Every page | The real ledger's pages under 100 ms, from the request to the last byte, the ledger loaded; the first request also loads it |

## Fava's pages

| Fava | Rava | In adzuki today |
|---|---|---|
| Income statement, balance sheet, trial balance | M5a, done | `adzuki-report` |
| Account: journal, changes, balances | M5a | The journal's numbers; the balances by interval are to do |
| Journal, with paging | M5a | To do |
| Charts on each | M5b | Net worth, interval totals; an account's balance over time is to do |
| Holdings | M5b | The numbers, but the queries read the whole ledger: the filters are to do |
| Commodities (prices) | M5b | The price map |
| Documents, events, options | M5b | The entries and options |
| Statistics | M5b | `adzuki-report` |
| Errors | M5b | `adzuki-diag` |
| Query, with CSV and Excel downloads | M5b | `adzuki-query`, `adzuki query` |
| Editor | M5c | `adzuki-lsp` |
| Add entries, an entry's context, its source, upload and move a document | M5c | `adzuki-edit` |
| Import | M5d | `adzuki-import` |
| Help | Rava's own, once there is something to explain | |
| Extensions (Python) | Not planned as they are; WASM plugins in M8 | |

## Progress

- **The first pages** (`crates/adzuki-rava`, `adzuki serve`; `crates/adzuki-report/src/filter.rs`): the income
  statement, balance sheet and trial balance, with all filters and conversions. Accounts fold (remembered in the
  browser). An account with subaccounts and postings of its own shows those on a row of their own, so what is under an
  account adds up to it. At market value each number has its gain over the cost. Income, liabilities, equity and
  the net profit are shown with their signs turned, so a profit is positive (Kerwin, 2026-12-23), unless the ledger
  sets Fava's `invert-income-liabilities-equity` to `false`. Fava's options for hiding closed or empty accounts apply. `adzuki report` takes the filters too (`--filter`, `--account-filter`),
  except on the reports made by queries over the whole ledger, which refuse them.
- `oracle/rava_diff.py` starts the server, asks for the three pages with random filters and reads the HTML: which
  accounts are shown, each number exactly and as rounded, its currency, the gain. The example ledgers, the
  corpus and the oracle's ledgers: 502 ledgers, 4,370 cases, equal, 1,162 of them filters Fava refuses too; the
  generated ones: 413 ledgers, 2,060 cases, equal. 3 are undefined (Beancount or Fava fails on them). Mutations
  caught: the account filter minding case, a comma read as "and", an amount's sign kept, `all` read as `any`, the
  period cut before the filters, closed or empty accounts shown, an account's own row showing its subtree, the net
  profit's sign not turned, the cost of a worthless lot left out, a commodity's `precision` ignored; the day an
  account closes, by a unit test.
- The real ledger (timing only): 5 to 7 ms a page, 69 ms for the first, which loads the ledger.
- Not tested by a browser yet: folding and the conversion's menu (the pages' only script).
