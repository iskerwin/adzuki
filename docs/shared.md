# Settings shared with Ledger X

Ledger X keeps some settings beside the ledger, in `ledger-x.json`, so that every device that opens it shows the same.
adzuki's Rava reads the file and changes it. Without one, everything is as it was; it is made when the first setting is.

## The file

- It is beside the main file, or in a folder above when its `main` names this ledger. Paths in it start from its folder.
- It is read anew for each page. One that can't be read is named on the options page, and nothing is written over it.
- Only what was asked for is changed. Keys and values unknown here stay, and so does the file's spacing; keys are
  sorted, and what is empty is left out, as Ledger X writes it.
- Several changes are written together or not at all, and refused when the file isn't as it was read. Undo is for
  entries, not for settings.
- It is in a backup and among the ledger's own files on the Sync page. The browser version commits it with them.

## What is used

| Key | Here |
|---|---|
| `categories` | *Arrange categories* on the card (⋯): order, own names, pictures, colours, and which are left off the card (they stay under *All*). Pictures are Lucide's, chosen for each of Apple's symbols; a symbol without one shows the usual picture and is kept |
| `subs_ignored` | *Ignore* on a recurring transaction found on the Planning page |
| `templates_pinned`, `templates_hidden` | *Usual entries* on the card (⋯): those pinned come first |
| `default_funding`, `default_currency` | The options page: what a new entry begins with. The payee's last account, a draft and what is chosen by hand go before it; money moved is in its account's currency |
| `files`, `rules` | The options page: which file a new entry goes to |
| `receivable` | The claims account, when the ledger names none (`custom "adzuki-report" "claims"`). With the file there, Ledger X's other accounts are known too: `Income:ReimbExcess`, `Assets:Receivable:Personal`, `Assets:Receivable:Employer`, `Liabilities:Loan` |
| `payslips` | *Pay* on the People page (docs/daily.md): an employer's items. Each is written with every key Ledger X needs, as it reads all of them or none |
| `searches`, `large_expense` | The journal's search (docs/search.md); `large_expense` is also what the overview finds large |
| `alerts_confirmed` | What the overview found worth a look and was looked at (docs/insight.md), by the names Ledger X gives them |
| `networth_exclude` | Accounts left out of the overview's net worth |
| The others | Not used yet; kept |

## Which file

The file chosen on the form; else the first rule for one of a transaction's accounts or one above it; else the one set for
its kind. Patterns take `{year}`, `{month}`, `{root}` and `{root_lower}`. A file that isn't there is made, with an
`include` in the main file unless one covers it. One that is there but isn't the ledger's is refused, as is a path that
leaves the folder.

With nothing set, Fava's `insert-entry` and `default-file` count. Then, if there is a `ledger-x.json`, it is the file Ledger X
would take: for transactions the one with most of the latest year's, and when that year is in its name each year has its
own. Other entries go with most of their kind (`open` and `close` by root, notes else beside the balances, a budget else in
the main file, a subscription in `subscriptions.bean`), else where transactions go. Entries a rule placed count too: with
rules, set a file for transactions, or the first entry of a new year may lead the others to its own file.

An undo takes back entries, not settings, but for an account's other name ([accounts.md](accounts.md)): the settings
changed with it go back too.

`oracle/shared_diff.py` checks the changes byte for byte, the files chosen and their undoing against an independent writing
of both.
