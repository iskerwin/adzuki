# The day's bookkeeping on the Mac (M10)

What Ledger X's Mac app does and Rava didn't, so that Rava can take its place. The phone app stays, on the same ledger:
what is written here is what the phone reads.

## Decisions

| | Decision |
|---|---|
| Formats | Ledger X's own, read from its documentation of the ledger: links, tags and metadata of plain Beancount entries |
| Sync | Only the files chosen are committed, as they were shown; pulls are fast-forward only. Nothing is ever merged, forced, stashed or taken back. When the remote is ahead nothing is committed |
| Whose git | The user's: their hooks, signing and credentials. Nothing waits for an answer: without one git fails within two minutes |
| Who can sync | A person on the page. It isn't in the API or MCP, nor in the browser version, where there is no git |
| Writing | As everywhere: checked first, refused when a file isn't as the page read it. Several entries are written together or not at all |

## Accounts

The ledger names the accounts, as it does for reports; the pages are there once it does. With a `ledger-x.json`, Ledger X's
own accounts are known without it ([shared.md](shared.md)):

```beancount
2026-01-01 custom "adzuki-report" "claims" Assets:Receivable:Reimbursement
2026-01-01 custom "adzuki-report" "claims-difference" Income:ReimbExcess
2026-01-01 custom "adzuki-report" "people" Assets:Receivable:Personal
2026-01-01 custom "adzuki-report" "loans" Liabilities:Loan
2026-01-01 custom "adzuki-report" "employer" Assets:Receivable:Employer
```

- **Claims**: money put on the claims account waits until its transaction has a `^reimburse-…` link, or petty cash's
  `^float-…`. Putting it on one adds `#reimbursed` and the link. Money taken off under the link is what came back:
  `#reimbursement`, the difference on its own account or still owed. `category:` and `voucher:` on the posting are what
  it was for and what proves it. `#refund` makes an advance less.
- **People**: each posting on their account says who with `person:`; a loan is on `Liabilities:Loan:NAME`, the `name:`
  of its `open` being who. What someone owes is the sum of both.
- **Employer**: pay that came short or over, by its month's `^salary-…` link. A payment naming several months closes the
  one it equals. *Settle* takes what is open off the account: the money came or was returned, or nobody will pay it any
  more, and it goes to an income or expense account (`Income:Salary:Other` unless another is given, opened if need be).
- **Pay**: with `ledger-x.json` there, an employer's payslip can be set: its items, each with an account, whether it is
  taken off, and a usual amount. *Record pay* enters a month as one transaction with a posting for each account, linked
  `^salary-NAME-YYYYMM`; what didn't come, or came too much, is put on the employer's account. `payslip_days` keeps the
  days due and `payslip_items` what each item was, when several share an account. The form begins with the usual
  amounts, else with the last month's. The same month a second time is asked about. NAME is the payslip's, else the one
  the employer's pay has had; it isn't made up. Below are the years: what was earned by account, deductions
  (`Income:Salary:Deduction`), tax (`Expenses:Government:IncomeTax`) and what was left.
- **Petty cash** (`^float-…`) pays for advances put on its link; *Give back* returns what is left of it. In the sums it
  counts with what was spent of it, as on the phone.

## Steps

| Step | Scope | Done when |
|---|---|---|
| **M10a** | Rava's Sync page | Between fictional repositories: only the chosen files are committed, what else is staged stays so; a file changed since, a remote ahead, both ahead, a merge under way, a hook that refuses and a push that fails each leave everything as it was, or say what was done |
| **M10b** | Ledger X's subscriptions in planning | On random ledgers their days and states equal an independent reading's; what is written isn't due again; none is suggested as a new plan |
| **M10c** | Claims: what waits to be claimed, claims and petty cash, money paid back, a sheet to print | On random ledgers the sums equal an independent reading's; what is written loads without errors and settles the claim |
| **M10d** | People: who owes whom, lending and paying back | The same |
| **M10e** | Many entries at once: account, tag, link | One entry not as it was shown: nothing is written. Untouched bytes stay |
| **M10f** | A quick form: amount, category, account, with the usual ones to choose | What is spent, earned and moved are each written as they are, once; without an amount nothing is |

## One entry again

- **Copy as new** (an entry's page) fills the form with the transaction as it is written, costs and prices with it,
  dated today. Its links, metadata and the tags of claims and refunds stay behind: they say what it belongs with.
- **Refund**, for what was spent or advanced, fills the form with the amounts the other way round, `#refund` and
  `^refund-PAYEE-DATE`. Saving puts the link on what is refunded too, in the same write; an advance's refund stays on
  its claim. When either is deleted the other loses the link, unless more entries have it.
- **Undo** (a button after a change, or ⌘Z) takes back the last change to entries, once, while nothing came after it
  and the files are as it left them. It is kept until the server stops, and in a browser until the service worker does.
  A document put in or moved isn't taken back.
- **Same day** (an entry's page) puts a day's transactions of one file in another order. They change places; comments
  and other directives between them stay.
- **CSV** on a claim's sheet: a row for each advance and refund, for Excel. A text it would run as a formula gets `'`
  before it.
- **Excel** on it: the same as a workbook, with a sum for each currency that follows a changed line, and the names of
  the documents. Texts are cells of text, so nothing is put before them.
- **Print with documents**: the claim, then each of its documents, one page each, with the line it belongs to. A line's
  documents are those it names and those with one of its links, but for links that tie a group together; those with the
  claim's own link come last, once. PDF pages are drawn by poppler (60 at most) and HEIC and TIFF turned by `sips`, at
  `/document/?name=…&page=N`; in a browser version neither is there. What couldn't be included is named, on paper too.

## Money spent, earned and moved

The form (`src/quick.rs`, `static/card.js`, `static/card.css`) sends what was typed, and the server makes the entry from it, so the browser
version writes the same. `crates/adzuki-rava/tests/quick.rs` holds each kind to the letter.

- **The amount** may be a sum (`30+8×2`), rounded once at the end. A phone gets the form's own number keys, with signs:
  held down, `+` is `×`, `−` is `÷` and the delete key clears.
- **The usual ones**: what was entered often, with its amount when that is always the same; categories and accounts by use.
  A payee, or a narration, fills in its last category and account, but nothing that was chosen by hand.
- **Its looks**, the entries pinned and what it begins with are settings shared with Ledger X ([shared.md](shared.md)).
- **Another currency**: an account that holds one alone asks for what was charged, or the rate.
- **Spent**: on a claim (`#reimbursed`, `category:`, `voucher:`, or petty cash's link); split with others (`person:`, the
  odd cents stay with the one who paid); from several accounts; with a discount, to an income account; with a bank's fee.
- **Moved**: `#transfer`; `#fx` with `exchange_rate:` between currencies; a card's repayment has neither. A fee is on
  top, included, taken off what came in, or paid from elsewhere (`fee_mode:`, `fee_account:`).
- **Refused**: a claim that is also split or discounted, a fee together with parts, parts that come to more than the
  whole, two currencies in one bill. Those are entered as postings.
- **An event** that lasts on that day (`custom "event" "tag" "title" until`) tags what is spent, unless taken off.
- **Petty cash received**: from the claims account, under a link of its own, `float-<who>-<day>`.
- **On top of a subscription's charge**: `topup: TRUE`, so that it isn't taken for the next period.
- **Money that is a person's**: `person:` on what is with the people's account.
- What the ledger has no account for isn't offered: claims, others' shares, fees.

The card follows Ledger X's: saving goes back to the page before, or on to the next entry with the day and the account
kept; saving with something missing opens the place for it; a usual one with an amount is written at once when held
down. What isn't saved is kept as a draft in the browser, one for each ledger, but a copy or a refund isn't. A category
keeps its place on a device. An account is called by its `name:`, or a common English word by its Chinese one, and its
picture goes by the same words (`src/icons.rs`; the pictures are Lucide's, `static/icons-LICENSE`).

## Amounts hidden

The eye beside the ledger's name hides amounts, in every ledger, until it is pressed again. The browser keeps that like
the language, never the ledger. It is done on the server: no page has the amounts in its source. A number is dots, a
chart isn't drawn, and a page that is mostly amounts or forms filled with them (an entry, the plans, claims, people,
imports, the editor, queries, history, sync, errors) only offers to show them. Shares in percent, how long a bar is, counts,
market prices and what a narration says stay. A download, the API and MCP give the amounts all the same, and so does the
warning before a change of one's own that would leave a balance below nothing.

`oracle/veil_diff.py` serves a ledger and the same one with every amount three times as large: hidden, their pages have to
be the same byte for byte.

## Left out

- Statements as workbooks (`.xlsx`): saved as CSV they are read ([import.md](import.md)).

- LedgerKit doesn't build here, so nothing of M10 was read back by it. The formats follow its rules, and the independent
  readings in `oracle/` were written from them.

## Progress

- 2026-12-25: M10b. `oracle/plan_diff.py` makes subscriptions too: 1,000 random ledgers, no difference. Not checked
  against LedgerKit itself, which doesn't build here; the independent reading follows its rules.
- 2026-12-25: M10a. `cargo test -p adzuki-history --test sync`, on fictional repositories.
- 2026-12-25: M10c and M10d. `oracle/dues_diff.py`: 500 random ledgers with some 2,000 writes, no difference; Beancount
  loads each without errors, and only what was asked changed.
- 2026-12-25: M10e. The journal's and an account's entries can be chosen, and an account changed or a tag or link added
  or taken off. In `oracle/dues_diff.py` too: 400 ledgers, no difference; with one entry not as shown, nothing is written.
- 2026-12-25: M10f and the employer. `oracle/dues_diff.py` spreads its ledgers over up to three files: 450 ledgers, no
  difference; a stale entry in the last file leaves the others as they were. Clicked through in Chromium and WebKit.
  The Mac app prints a claim's sheet with the page's button and pushes with the Finder's environment
  (`scripts/app-smoke.sh`).
- 2026-12-25: on the real ledger (read only), each of the new pages takes 3–12 ms.
- 2026-12-26: an entry copied, its refund, undo, a day's order and a claim's CSV. Tests in
  `crates/adzuki-rava/tests/pages.rs`; clicked through in Chromium and WebKit at 390 and wide.
- 2026-12-27: the form for money spent, earned and moved. Tested to the letter, refusals too; clicked through in Chromium
  and WebKit at 320, 390 and wide, and at 200% text. Not tried on an iPhone, nor read back by LedgerKit.
- 2026-12-27: the same form as a card like Ledger X's, with its own keys. Clicked through in Chromium and WebKit at 320,
  390 and wide, on short screens and at 200% text. Holding, the keyboard and the sheets were not tried on an iPhone.
- 2026-12-27: documents taken away and back, a statement's columns matched on the page, accounts drawn as cards, amounts
  hidden. `oracle/map_diff.py`: 1,000 random statements, none read wrong; `oracle/veil_diff.py`: ten ledgers' 7,400 pages
  tell nothing. Clicked through in Chromium and WebKit at 390 and wide.
