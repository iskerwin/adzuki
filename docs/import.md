# Import, reconcile and prices (M6)

M6's row in [plan.md](plan.md): `adzuki import` (CSV, OFX, QIF, then camt.053 and PDF), rules, duplicate detection,
review before writing; reconcile; `adzuki price`. Done when it replaces the importers and price fetching the real
ledger uses today.

What the real ledger uses today (read 2026-12-03 from its import and price code and configuration, by Kerwin's
leave; nothing private is recorded here):
- **Prices**: `bean-price --update --update-rate weekday` on the ledger every weekday, from one source, for
  stocks, funds, stablecoins and exchange rates declared with `price:` metadata. A script merges the output into
  the prices file: no (date, commodity) twice, sorted by date then commodity, numbers aligned and rounded by its
  own rule. A second script backfills weekly exchange-rate history once.
- **Import**: no importer. Statements are kept as documents and entries are written by hand. So for import, "replaces
  what is used today" decides nothing; each format gets its own Done-when below.

## Using it

In the ledger, for Rava's import page (`adzuki import` takes both as arguments):

```beancount
2026-01-01 custom "fava-option" "import-config" "import.toml"
2026-01-01 custom "fava-option" "import-dirs" "statements"
```

`import.toml`, for a bank whose CSV has a header line `Date,Payee,Text,Amount`:

```toml
[[importer]]
name = "bank"
files = "bank*.csv"
account = "Assets:Bank"
currency = "EUR"
[importer.columns]
date = { column = "Date" }
amount = { column = "Amount" }
payee = "Payee"
narration = "Text"

# the other account, by what the statement says
[[rule]]
when = { payee = "(?i)landlord" }
set = { account = "Expenses:Rent" }

# one payment on two statements is one entry
[transfers]
days = 3
```

PDF statements need `pdftotext` (poppler).

A workbook (`format = "xlsx"`) is read as a CSV is: its days as `%Y-%m-%d`, those shown with a time as
`%Y-%m-%d %H:%M:%S`, its numbers without separators. `skip_lines` counts the sheet's rows, columns are numbered from the
first with anything in it, and `sheet = "2026"` names the sheet when it isn't the first one shown with a statement on it.
An old `.xls`, or a workbook with a password, has to be saved as `.xlsx` without one first.

None of it has to be written by hand for a CSV statement or a workbook: put it in on Rava's import page (the first one makes the
folder and the option) and choose *Match columns*. The page guesses the encoding, the delimiter, the line of names, what
each column is, how days and numbers are written and which way each word points (`Debit`, `Credit`), and shows the
entries that makes; saving adds an `[[importer]]` table to `import.toml`, whose other lines stay as they are. Three
settings are for statements beangulp's importer can't read:

```toml
skip_undated = true             # rows with nothing like a day in them (totals, notes) are passed over
[importer.columns]
out = { column = "Paid out" }   # instead of `amount`: two columns without signs
in = { column = "Paid in" }
# or beside an `amount` without a sign; a row with neither word is passed over
direction = { column = "Type", out = ["Debit"], in = ["Credit"] }
```

`oracle/map_diff.py` makes fictional statements in random layouts from entries, half of them workbooks (openpyxl), and
wants the same entries back.

## Steps

| Step | What | Done when |
|---|---|---|
| **M6a** | `adzuki price`: `price:` metadata as bean-price reads it (quote currency, source, ticker, `^` to invert, `,` between fallback sources, several quotes); `--update` from each commodity's latest price to a date, daily, weekday or weekly, active commodities only unless `--inactive`; `--write FILE` merges into a prices file; an on-disk cache with expiry; history in one request per ticker (the backfill) | On fictional ledgers, the jobs and the prices equal bean-price 2.1.0's against the same local mock of each source (no test reaches a real one), for every update rate, inactive or not, inverted, with fallbacks, holidays and timezones. `--write` keeps the file's other bytes, and its rounding and alignment are configurable so the real ledger's rule is one setting. A second run inside the expiry asks only for what failed in the first (bean-price keeps no failures in its cache either). A parallel run beside bean-price on the real ledger is proposed to Kerwin (switching its workflow is his) |
| **M6b** | `adzuki import`: CSV (columns by configuration), OFX, QIF, camt.053, PDF (text by layout, a profile per statement); rules that set payee and accounts; duplicate detection against the ledger; transfer matching between imported accounts; review before writing (nothing is written until accepted) | Each format against an oracle where one exists (beangulp's CSV importer and duplicate finder, an established OFX parser), on fictional statements; where none exists (expected: QIF, camt.053, PDF), fictional fixtures cover every field the format defines, recorded here as the fallbacks are in editor.md. Accepted entries are written with M2's edit API: untouched bytes stay, the ledger reloads equal |
| **M6c** | `adzuki reconcile`: a statement balance against the ledger at a date, the balance assertion it suggests, the entries left unmatched. A statement date is the last day the statement covers, that day included (an account's `statement_day`, as Ledger X reads it for card bills and its check); the balance compared is the one that day ended with, and the assertion suggested is dated the day after, since Beancount checks one at the start of its date | The ledger side equals `report balances` at that date on the oracle ledgers and corpus (as the hover balances are checked); suggested assertions pass `adzuki check`; an entry on the statement day is in the balance compared and in the assertion, and one the day after is in neither |

Sources in M6a: the one the real ledger uses first, then the others bean-price ships whose services still answer (deviation 27), each against its mock.

## Open

- Bank-specific PDF profiles need real statements as samples; none are granted. M6b ships the profile format and
  fictional profiles; the real banks' profiles wait for Kerwin.
- The real ledger's price workflow runs `adzuki price` since 2026-12-28. Before the switch both ways were run on that
  ledger and wrote the same bytes.

## Progress

- **M6a, Yahoo** (`crates/adzuki-price`, `adzuki price --update`): the `price` metadata, the jobs (bean-price's
  commodity lifetimes, `--inactive`, `--update-compress`, the latest price either way round, daily, weekday and
  weekly), the Yahoo source, inversion, `--swap-inverted`, `--clobber`, `--dry-run`, the cache, and output at the
  ledger's largest precision. `oracle/price_diff.py` runs bean-price 2.1.0 and adzuki against one local mock on the
  fictional ledgers in `oracle/ledgers/prices`: 84 runs (3 ledgers × 4 timezones × 3 rates × inactive or not, plus
  compress, clobber, swap-inverted and a weekend last day), jobs and 9,611 printed prices equal, at most one request
  per ticker, and a second run inside the expiry asks only for what failed. Deviations 22–25. Live, once
  (2026-12-03, a public ticker on a scratch ledger, by hand, never in CI): bean-price and adzuki printed the same 10
  prices under UTC, Asia/Shanghai and America/New_York.
- **`--write FILE`**: merges into a prices file, no day and commodity twice, sorted by day then commodity, every
  other byte kept. `--places N`, `--places-below LIMIT=N` and `--column N` give the number's decimals (rounded half
  up) and where it ends; unset, they follow the file. The rule applies to the number as bean-price prints it (at the
  ledger's precision), as today's two steps do. The real ledger's rule is `--places 2 --places-below 10=4 --column
  59`; `price_diff.py` checks it on each fictional ledger against bean-price's output put through that rule, written
  in the oracle from its description, and merged into a seeded file.
- **All sources and modes**: the other services bean-price ships that still answer (`coinbase`, `ratesapi`,
  `ecbrates`, `tsp`, `alphavantage` and `coinmarketcap`, the last two with the latest price only), prices at one day
  and the latest (bean-price without `--update`), `-e` price expressions, `--undeclared` and `--all`.
  `price_diff.py` now mocks every service; on 4 fictional ledgers and the expressions it runs 324 cases, and the jobs
  and 19,855 printed prices are equal, as are the second runs on each one's cache; that second run asks no service again for a ticker that answered (checked per ticker for every service; a mutation that skips the cache for all but Yahoo is caught in all 90 runs on the sources ledger). One run is undefined (deviation
  26). bean-price leaves Python's decimal context at the ECB rate's precision, and later inversions use it; adzuki
  does the same. A mutation that inverts at 28 digits makes 74 of the 90 runs on the sources ledger differ.
  Deviations 26 and 27; 27 lists the five sources not ported, with what their services answered.
- **Next in M6a**: the parallel run on the real ledger, proposed to Kerwin (switching its workflow is his).
- **M6b, CSV** (`crates/adzuki-import`, `adzuki import -c CONFIG [-e LEDGER] FILES`): importers configured in a
  TOML file, each setting one of beangulp 0.2.0's `CSVImporter` (columns by header or number, joined and defaulted
  text columns, the date's format, number substitutions, balance, currency, account, flag, tag and link columns,
  encoding, skipped lines, header, delimiter, quote, comments, order). Entries the ledger already has are marked as
  beangulp marks them (two days either side, amounts within 5%), and the proposal is printed as `bean-extract`
  prints it, a duplicate commented out. Nothing is written unless `--write FILE` is given; then the entries that
  aren't duplicates go into that file of the ledger in date order, checked as `add` checks (refused when they add
  errors, `--force` to write anyway), the main file including a new file; nothing is written when a statement
  couldn't be read, when the ledger has a file that couldn't be read, or when every entry is a duplicate. A path
  that isn't there is a usage error (exit 2) before anything is read, as with click. `oracle/import_diff.py` turns
  the same TOML into beangulp importers and runs both on seeded fictional statements (delimiters, quoting, line
  endings, date and number formats, BOM, GB18030, GBK, Latin-1, blank, comment and preamble lines, rows in either
  order, account, currency, flag, tag and link columns, bad rows), named one by one or as a folder, some through a
  symbolic link, some missing, and a ledger with copies of rows at the window's and the tolerance's edges (exactly
  5% among them): 1,000 cases equal, 2,107 duplicates marked. With `--write`, the ledger then loads as before plus
  exactly the entries beangulp didn't comment out (6,939), the written file's old lines are all kept in order, and
  a statement the ledger already holds leaves every file as it was. Every two-byte code and the Basic Multilingual
  Plane's four-byte codes (with a sample above it) decode as Python's `gbk` and `gb18030` decode them, or fail where
  Python's fail. Mutations caught: the window at three days (95 of 200 cases), 6% tolerance (33), the tolerance
  taken as ≤ 5% (85 of 300), the first match instead of the last (35), filled-in postings counted (72), earlier
  statements not compared (24), one entry not written (71 of 100), blank lines dropped (46 of 100), the path not
  resolved through a link (86 of 300), a missing path read on (31 of 300), the account column ignored (121 of 300),
  writing when every entry is a duplicate (the check above), one GB18030-2005 code mapped as 2022 maps it, the euro
  or a private-use code accepted by `gbk` (each by the codec check); the account-subset rule, which a one-posting
  CSV entry always meets, is pinned by a unit test against beangulp's answers. Deviations 28–30.
- **M6b, rules** (`crates/adzuki-import/src/rules.rs`): `[[rule]]` in the import configuration, each a `when` and
  a `set`; an entry takes the first rule whose `when` holds (narration and payee by regular expression, the
  statement's account and currency, a minimum and maximum amount, both included; a rule may name one importer) and
  no other, so a rule with an empty `when` placed last is the fallback. `set` replaces the payee, narration or flag,
  adds tags and links, and with `account` adds the other posting, its amount left to Beancount, so the entry
  balances and `--write` no longer needs `--force` once every entry has a rule. A rule that is wrong (no such
  importer, a bad expression or bound, a `set` that sets nothing or writes what Beancount can't read) stops the run
  before any statement is read. beangulp has no rules, so `import_diff.py` writes them as a beangulp hook from this
  description and runs it where beangulp runs hooks: after duplicates are marked, which keeps the marking
  beangulp's (an added account would otherwise change which ledger entries an entry is like). Half its cases add
  one to five rules: 1,000 cases equal, 2,661 postings added by rules. Mutations caught: the last matching rule
  instead of the first (19 of 100), `max` exclusive (5), `min` exclusive (2), a missing payee never matched (2), a
  rule's importer ignored (9), its account ignored (10), tags replaced instead of added (7); rules applied before
  the marking, by a unit test.
- **M6b, OFX** (`crates/adzuki-import/src/ofx.rs`, `format = "ofx"` on an importer): OFX 1 (SGML, the header's
  `CHARSET` 1252, ISO-8859-1 or NONE) and OFX 2 (XML), bank and card statements. Each transaction becomes a
  one-posting entry dated as `DTPOSTED` was written (its first eight digits, whatever time and zone follow), with the
  payee `NAME` (or the `PAYEE` aggregate's), the narration `MEMO`, the amount in the transaction's `CURRENCY` or the
  statement's `CURDEF`, posted to the account `accounts` gives the statement's account number (else `account`); the
  ledger balance becomes an assertion the day after `DTASOF`, as M6c dates one. Duplicates and rules work as for
  CSV. `oracle/ofx_diff.py` (new; ofxtools 0.9.5 added to the oracle) builds those entries from what ofxtools reads
  in fictional files (both versions and charsets, end tags kept or left out, one line or indented, comments, CDATA,
  entities, cp1252-only characters, Chinese in UTF-8, date-times with time, milliseconds and zones, decimal commas,
  `CURRENCY` and `ORIGCURRENCY`, one to three statements): 1,000 cases equal; broken dates, amounts and OFX 2 files
  without the XML declaration refused by both. Mutations caught (of 300): the `PAYEE` aggregate ignored (177),
  `CURRENCY` ignored (88), `ORIGCURRENCY` taken as the currency (104), the balance on `DTASOF`'s day (282), no decimal
  comma (168), `&amp;` kept (94), `accounts` ignored (219), cp1252 read as latin-1 (59), the date not the one
  written (273). Deviation 31. Investment statements are not read yet.
- **M6b, QIF** (`crates/adzuki-import/src/qif.rs`, `format = "qif"`): bank, cash, card and other asset and
  liability sections; `!Account` records name the account the following records belong to (through `accounts`),
  `!Option:AutoSwitch` lists and category, class and memorized lists are read past, investment sections refused.
  Each record becomes an entry: `D` by the importer's `date_format` (with Quicken's `'` year), `T` (or `U`) with
  the importer's `decimal` mark, `P`, `M`, `N` as `number` metadata, `L` through `categories` or, as `[Name]`,
  through `accounts`, giving the other posting; splits (`S`, `$`, `E`) become postings of their negated amounts
  with `memo` metadata. `C`, `A`, `F` and `%` are read past, each for a reason given in the module. No established
  reader exists to diff against (the case the plan foresaw), so fictional fixtures (`tests/qif`) cover every field
  and section above, among them a split, a transfer, an unmapped category, an AutoSwitch list, every section type, a
  GB18030 file with day-first dates and a decimal comma, and fifteen ways a file is refused; their expected output
  was read by hand and loaded with Beancount 3.2.3, where only the entries left one posting on purpose don't balance.
- **M6b, camt.053** (`crates/adzuki-import/src/camt.rs`, `format = "camt053"`): ISO 20022 bank-to-customer
  statements of every version (elements matched by local name), read with `roxmltree`. Booked entries only (pending
  and information-only ones aren't on the account yet), dated by booking date (or the date a booking date-time was
  written with), else the value date; the amount signed by `CdtDbtInd`; with one transaction detail, the other party
  as payee (the creditor of a debit, the debtor of a credit, in either version's layout) and the remittance lines as
  narration, else the entry's or the transaction's additional information; a batch has no payee. The closing booked
  balance becomes an assertion the day after its date; other balances are left out. The account comes from
  `accounts` by IBAN or other id. No established camt.053 reader is in the oracle's dependencies, so
  `oracle/camt_diff.py` is a second implementation of these rules on Python's own XML parser: it catches a misread
  element, namespace, entity or sign, not a misreading of the standard both share; a fixture in a bank's layout
  (`tests/camt`) was checked by hand. 1,000 generated cases equal (versions 001.02 and 001.08, default and prefixed
  namespaces, CDATA, entities, Chinese text, every status and balance type, batches); broken amounts, currencies,
  indicators and XML refused by both. Mutations caught (of 300): pending entries kept (195), version 08's status
  missed (130), debits not negated (212), the wrong party as payee (194), version 08's party missed (107), only the
  first remittance line (165), the value date before the booking date (180), date-times ignored (189), the balance on
  its own day (214), the opening balance too (218), a batch given a payee (162). Numbers are compared as written, so a
  zero debit stays `0`, never `-0`.
- **M6c, reconcile** (`crates/adzuki-import/src/reconcile.rs`, `adzuki reconcile`): a balance given by hand
  (`ACCOUNT --date LAST-DAY --balance "NUMBER CURRENCY"`) or every closing balance of statements read as `import`
  reads them (`-c CONFIG --statement FILE…`), set against the ledger's balance at the end of the statement's last
  day: the account and the accounts under it, in units, which is what Beancount weighs an assertion against. It
  prints both, the difference, and the assertion that records the statement's balance, dated the day after; with
  statements, also their entries the ledger lacks and the ledger's entries for the account in the statement's days
  that the statement lacks (matched one to one by beangulp's duplicate test). Exit 1 when anything disagrees, 2 on a
  usage error; nothing is written. `oracle/reconcile_diff.py` picks accounts and days on the example ledger and the
  oracle's ledgers (each day an account is posted to, the day before and the day after) and checks with Beancount
  3.2.3 that the suggested assertion with the ledger's number passes and one unit off fails: 175 balances, none
  differ. Mutations caught (of 175): the statement's last day left out (93), the day after it counted (89), the
  subaccounts left out (9). Where Done-when says "equals `report balances`": `report balances` gives an account's
  own balance, while an assertion weighs its subaccounts too, so Beancount's check is the oracle instead; for an
  account with no subaccounts the two are one number.
- **M6b, PDF** (`crates/adzuki-import/src/pdf.rs`, `format = "pdf"` with a `[importer.pdf]` profile): the
  statement's text as poppler's `pdftotext -layout` lays it out (so poppler is needed where PDFs are imported:
  `brew install poppler` on a Mac), each line matched against the profile's regular expressions: `row` (groups
  `date`, `amount`, optional `narration` and `payee`), `more` for a description wrapped onto the next lines,
  `closing` for the closing balance and `statement_date` for the day it is on, with the profile's `date_format`,
  the importer's `decimal` mark and `negate` for a card statement that shows charges as positive. The closing
  balance becomes an assertion the day after its date, as M6c dates one. This is the profile format the plan asks
  for; the real banks' profiles wait for real statements (Open, above). Two fictional statements, made by
  `scripts/make-pdf-fixtures.py` with the standard library alone, are in `tests/pdf` with their profiles: rows over
  two pages, descriptions wrapped onto one and two lines, an opening-balance line that isn't a row, thousands
  separators, a card statement's signs, both kinds of closing date; their expected output was checked by hand,
  each closing balance equal to the sum of the rows. A profile is checked when the configuration is read (each
  expression compiles and has the groups it needs), and a statement the profile matches nothing in is refused.
- **M6b, transfers and review** (`crates/adzuki-import/src/transfers.rs`, `[transfers]` in the configuration;
  `adzuki import --write --review`): with `[transfers]` (`days`, 3 unless given), one payment seen on two statements
  of the run (opposite amounts in one currency, different accounts, both still one posting, at most `days` apart,
  the nearest taken) is made one entry: the earlier side gains the other's account, and the other side is printed
  commented out as its duplicate and never written. A side whose transfer the ledger already has (a posting to its
  account of exactly its amount, filled in by Beancount or not, and another to an account the run's statements post
  to, within `days`) is marked a duplicate of it: beangulp's test leaves filled-in postings out and would propose it
  again. Rules then no longer give a joined entry, or a QIF entry with a category, a second other account. `--review`
  asks about each entry before writing (yes, no, all from here, quit writing nothing; the input's end is quit), so
  nothing is written until accepted. No oracle has either (beangulp has no transfers and no review), so unit tests
  pin each condition: the window's edge, the nearer of two candidates, the same sign, the ledger's side found with
  its amount filled in, an expense with the same amount not taken for a transfer; and the review's every answer.
  With this, every part of M6b's row is in place; what is left before M6's Done-when is the real ledger: the parallel
  price run and, for import, real statements' profiles and Kerwin's choice of importers.
- **The parallel price run** (2026-12-27, live, on fictional ledgers with public tickers): the script the real ledger's
  workflow runs around bean-price, and `adzuki price --update --write` with its rounding and column, made the same
  file byte for byte over three weeks of three stocks. With exchange rates held at cost, 40 lines were equal and
  bean-price had 5 more, wrong ones (deviation 46). The run found that `adzuki price` didn't read the files a ledger
  includes when the ledger was named by a relative path; fixed, with a test. Neither prices a currency that is held
  without a cost: `--update` never does.
