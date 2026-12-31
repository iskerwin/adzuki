# Planning, history and documents (M7)

What a ledger can't say in Beancount's own directives: what is still to come, how it came to be, and what its documents say.

## Decisions

| | Decision |
|---|---|
| Where plans live | In the ledger, as `custom` directives: valid Beancount, read by `bean-check` and Fava without an error, with no effect on any balance. No `.adzuki` syntax is added |
| What is planned stays out of the load | Occurrences and forecasts are made beside the loaded entries, never among them: every report, dump and Beancount or Fava comparison is what it was |
| Mistakes in a plan | Told by the plan commands and Rava's page, not by `adzuki check`, whose errors are `bean-check`'s |
| Writing | An occurrence becomes a transaction only when asked (`--write`, or accepted in Rava), through the edit API and `adzuki_engine::write` |
| Today | Always given to the library; the command takes the local date, or `--today` |
| History | Read from the ledger's own git repository with the `git` command, read-only: no lock, index or fetch. Only Rava's Sync page commits and pushes ([daily.md](daily.md)). Only `adzuki-history` starts processes; the apps' core doesn't depend on it |
| A version of the ledger | Loaded whole from the commit's own files, as the disk's are. One that lacks a file it includes (outside the repository, or not kept by git) has no balances compared |

## Steps

| Step | Scope | Done when |
|---|---|---|
| **M7a** | `adzuki plan`: recurring transactions, what is due, subscriptions found in the past, forecasts with budgets, goals; Rava's Planning page | A ledger loads the same with its plans as without, in Beancount and adzuki; due dates equal an independent Python implementation's on random rules; an occurrence written is not due again |
| **M7b** | `adzuki history`: an entry's history, who wrote each entry last, what changed between two commits in entries and balances; `adzuki backup` | The balance changes between two commits equal the difference of Beancount's balances of the two checkouts, on random fictional repositories; a backup unpacked loads to the same dump |
| **M7c** | Text of documents, searched, and used to suggest the entry a document belongs to | Suggestions on fictional receipts name the right entry; text is kept only in the user's cache folder |

## History

```sh
adzuki history log LEDGER                    # the commits that changed its files
adzuki history entry LEDGER [FILE:]LINE      # each change to one entry, back to where it was added
adzuki history blame LEDGER [FILE]           # the commit that last wrote each entry
adzuki history diff LEDGER [BEFORE [AFTER]]  # entries and balances; default the last commit against the files
adzuki backup LEDGER [--output FILE.zip]     # every file it reads, its documents, its import configuration
```

- An entry that only moved, to another file too, or was only formatted anew, isn't changed.
- One entry gone and one new are one entry changed when two of these agree: the day; the title (payee, narration, tags;
  or what another directive is about: its account, its currency, a `custom`'s type and first value); the rest.
- Two entries written exactly alike can't be told apart: the second one's commit shows in the first one's history too.
- Merges are followed along the first parent: what a branch brought is the merge's change.
- `backup` reads the zip back and compares every byte before it says it is done. It holds the files as they are, not the
  git history, and isn't encrypted. Status 1: something the ledger names is missing, and named.

## Documents

```sh
adzuki documents text FILE              # a PDF's own text, or what is recognized in a scan or a picture
adzuki documents search LEDGER WORDS    # the documents that have all the words
adzuki documents match LEDGER [FILE]    # the entry each is linked to, or those its text fits best
adzuki documents clear                  # forget every text read
```

- Read on this machine, by poppler (`pdftotext`, `pdftoppm`) and `tesseract` with the languages it has of Chinese and
  English; HEIC pictures through macOS's `sips`. The first 10 pages of a scan. Nothing is sent anywhere.
- The texts are kept in the user's cache folder (`~/Library/Caches/adzuki/text`, `$XDG_CACHE_HOME`, or `$ADZUKI_CACHE`),
  readable by the user only; one whose file is gone is taken out when Rava next reads. The ledger's folder gets nothing.
- An entry fits when it has an amount of the text and either a day near one there (3 days before to 10 after) or its
  whole payee. A line that says it is the total counts more than an item's. Several that fit equally are all offered.
- Nothing is linked unasked: Rava's button adds `document: "NAME"` to the entry, as attaching a file does.

## Plans in the ledger

```beancount
2026-01-31 custom "recurring" "Rent" "monthly" Assets:Checking -1200.00 USD Expenses:Rent
  payee: "Landlord"
  until: 2027-12-31
2026-06-30 custom "recurring-skip" "Rent"
2026-01-01 custom "goal" "Holiday" Assets:Savings 5000.00 USD 2027-06-01
```

**`recurring` NAME INTERVAL ACCOUNT [AMOUNT] ACCOUNT [AMOUNT] …** Its date is the first occurrence. INTERVAL is `daily`,
`weekly`, `monthly`, `quarterly` or `yearly`, as a budget's. At most one account goes without an amount and takes the
rest; without one, the amounts sum to zero. Metadata, all optional:

| Key | |
|---|---|
| `payee` | The transaction's payee; NAME is its narration |
| `every` | Every so many intervals: `every: 2` with `"weekly"` is fortnightly |
| `until` | The last day it can fall on |
| `varies` | `TRUE` when the amount is only an estimate, as for electricity: what is written has the flag `!` |

- The n-th occurrence is counted from the first, not from the one before: monthly from January 31 is February 28, March 31.
- A later directive with the same NAME replaces the earlier from its own date on: a rent that goes up.
- `recurring-skip` NAME: the occurrence of its date doesn't happen.

**`goal` NAME ACCOUNT AMOUNT DATE** The account and its subaccounts should hold AMOUNT by DATE; for a debt, a liability
account and `0.00 USD`. A root alone goes as a string,
`"Assets"`, as it isn't an account in Beancount's syntax. Progress is measured from the balance at the directive's date.

Budgets stay Fava's `custom "budget"` (docs/reports.md).

**`subscription` NAME INTERVAL AMOUNT**, as Ledger X writes it, is read too, and stands beside the `recurring` ones:

```beancount
2026-01-15 custom "subscription" "Cloud" "monthly" 21.00 USD
  account: "Expenses:Software"
  funding: "Liabilities:Card"
  link: "sub-cloud"
2026-03-15 custom "subscription" "Cloud" "skip"
2026-06-01 custom "subscription" "Cloud" "paused"
```

- INTERVAL may also be `biweekly`, `half-yearly` or `N days|weeks|months|years`. Later lines change the plan, pause or
  cancel it, or skip a day; other metadata: `payee`, `next`, `trial_end`, `renew: "manual"`, `variable: TRUE`.
- Its charges are the transactions with its link, or with `subscription: NAME`. The days are counted on from the last
  one, and each of them up to today with no charge is due, the twelve latest at most. One not marked is taken for a
  day when it is from 5 days early to the next day, on the same account, within a fifth of the amount.
- What `due --write` writes carries the link, which is how the phone knows it.

Rava's Planning page writes these lines and the budgets, by the phone's rules. Check: `oracle/subs_diff.py`.

- A change is a new line from its day on with only what differs; a second one on the same day takes the first one's
  place, its comments and other metadata kept. No line goes before the subscription's last one. A line of a day that has
  one goes right after it, as lines of one day are read by where they are.
- What a later line takes back is said: `renew: "auto"`, `variable: FALSE`, `""` for a text.
- A new one gets a link no other has, and the transactions it was found by get it too. Those are the ones that go on at
  the interval back from the last: what was bought there before isn't of it.
- An expense recorded on the page gets the link of the one subscription it can be: the same account and currency, its
  payee, the amount within three tenths, or six when it varies. Others are joined on the entry's page.
- `topup: TRUE` on a charge: paid on top of the one before, no period of its own.
- A payee ignored as a subscription is in `ledger-x.json`'s `subs_ignored`, as `PAYEE|ACCOUNT` (docs/shared.md).
- A budget is a line from its day on, in place of the one of that day; stopped, it is `0`. A day before a line already in
  force is refused: the change would never count.

## What is due

An occurrence is one of:

- **recorded**: a transaction carries `recurring: NAME` and `recurring-date: DATE`, which `--write` gives it. Its own date
  may be moved freely;
- **matched**: a transaction not marked, near its date (7 days; 3 for weekly; the same day for daily), with a posting for
  each of the plan's, of the same account, currency and amount. When the amount varies, the payee must be the same instead
  (without one, the narration). One transaction answers for one occurrence, the nearest first;
- **due**: neither, its date today or before;
- **coming**: neither, after today.

## Forecast

Asset and liability balances in units, from today's to the end of each month asked for: today's balance, the due
occurrences as if they happened today, the ledger's own later transactions, and the coming occurrences. Prices don't move.

Budgets are spending no account is named for, so they lower the total only, not an account: for each month, what the
topmost budgeted expense account and its subaccounts allow, less what the ledger and the plans already spend there, never
below zero. A rent both planned and budgeted is counted once.

## Subscriptions

`adzuki plan suggest` looks for transactions with the same payee (or narration), accounts and currencies at a regular
distance, at least three times, still going on and not covered by a plan, and prints the directive to paste.

## Progress

- 2026-12-27: subscriptions and budgets written on the Planning page.
- 2026-12-24: `adzuki plan list|due|forecast|goals|suggest` (`crates/adzuki-plan`). `oracle/plan_diff.py`: on 1000 random
  fictional ledgers, in CI, Beancount loads each without an error and its other entries the same with the plans as
  without; the days, their states, the forecasts (balances from Beancount, budgets from Fava) and the goals equal an
  independent Python reading; what `due --write` writes is without errors, and nothing is due after it.
- 2026-12-24: Rava's Planning page (`crates/adzuki-rava/src/plan.rs`): what is due and what looks recurring, each
  accepted, edited or marked as not happening, then written as the import page writes; the balances a year ahead, with
  and without the budgets; goals; the recurring transactions. The sidebar counts what is due.
- 2026-12-24: `adzuki history log|entry|blame|diff` and `adzuki backup` (`crates/adzuki-history`).
  `oracle/history_diff.py`: on random fictional repositories, 200 in CI, the balances that differ equal the difference of
  Beancount's balances of the two checkouts; entries, their histories through moves and renamed files, and blame are what
  the generator did; nothing in `.git` changes; a backup unpacked loads to the same dump.
- 2026-12-24: Rava's History page (`crates/adzuki-rava/src/history.rs`): what isn't committed yet, each commit's entries
  and balances, a commit against now, one entry's changes (from its own page), and the backup as a download.
- 2026-12-24: `adzuki documents text|search|match|clear` (`crates/adzuki-papers`) and Rava's Documents page: search, and
  the entry each belongs to, linked with a click. `oracle/documents_match.py`: on ledgers with fictional receipts, PDF
  files and pictures of them, 40 in CI, the entry found is the receipt's own, and none for a receipt of nothing there.
