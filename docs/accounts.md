# Accounts

Rava's Accounts page (`/accounts/`) and what an account's own page adds to Fava's: accounts opened, changed, closed;
cards' bills; balances checked against the bank's; prices. The metadata and the rules are Ledger X's, read from its
documentation, so both show the same. Check: `oracle/accounts_diff.py`.

The list has each group's accounts by the name after the group's, in as many columns as fit. Those with nothing in them and
the closed ones wait behind a button each; a search finds them too.

## What the ledger says

```beancount
2026-01-01 open Liabilities:Card:Blue CNY
  name: "Blue"
  statement_day: 5
  due_day: 23
  credit_limit: 50000
  min_payment_rate: 0.05

2026-01-01 open Assets:Bank:One CNY
  statement_day: 31
  allow_negative: TRUE

2026-06-05 custom "card-bill" Liabilities:Card:Blue 1234.56 CNY 123.46 CNY
```

| Key | Meaning |
|---|---|
| `name` | What the pages call it; without one the last parts of the account |
| `statement_day` | The day a card's bill closes, or a balance is checked. A day the month lacks is its last |
| `due_day` | The day the bill is due: the first one after the closing day. Without it 20 days after, marked as estimated |
| `credit_limit` | A number, or an amount: another currency's limit isn't compared |
| `min_payment_rate` | The least to pay: `0.05`, `5` and `"5%"` are the same; 10% without it, marked as estimated |
| `allow_negative` | An asset that may go below zero |

## Bills

A card is a liability with a `statement_day`, its subaccounts counted with it. The latest bill is what is owed at the
end of the last closing day, in the card's first currency; without one, in that with the largest balance. What was
paid since is every posting that makes the debt less; the rest is unbilled. Entries after today don't count.

When the bank says otherwise, its figures go in `custom "card-bill"` on the closing day: the amount, and the least to
pay if given. A second one for the same bill takes the first one's place, and an empty amount takes it back. The balance
isn't touched. A payment is a transaction from one of the assets, in the card's currency.

On the accounts page a bill that isn't paid is on the card's own row: how it stands and the day it is due, and what is
left to pay where that isn't the balance beside it. The overview lists the bills to pay together.

## Balances to check

Assets and liabilities with a `statement_day` wait to be checked from the day after it, until they have a `balance`
later than it in that currency. The number asked for is *today's*, as the bank's app shows it; one's debt is negative.
When it agrees within half a cent, what is written is the balance at the end of the closing day, dated the day after:
adding an entry later than that doesn't break it. All those ticked are written together. One that differs, or whose
ledger balance changed since the page was read, and nothing is.

## Opening, changing, closing

Only what was changed in the form is changed in the `open`: other metadata, comments and the order stay. A new date
moves the entry where that day's go. Accounts used and never
opened are listed with the day they were first used.

## Another name

The name in an account's details can be changed, for the accounts under it too. The page first says what that comes to;
then all of it is written at once, and undone at once:

- every entry with the account, and the texts in `custom` entries and metadata that are its name and nothing else;
- the documents in its folder, which move to the new one, with the paths that lead to them;
- what `ledger-x.json` keeps by the name, and the accounts in the importers' `import.toml`.

Texts that only contain the name (a query, an option's pattern, a saved search) stay, and are listed. When the new name is
an account already, the two become one: its `open` stays, from the first day either has, and the other's `open` and
`close` go. A document that would land on another is refused, as is an account with others under it going under itself.

`oracle/rename_diff.py` renames accounts in random ledgers and has Beancount read them before and after.

## Before it is saved

A change by which an account would run short is asked about first, with the day it does: assets below zero, and debts over
`credit_limit`. Only what the change makes worse is said. Assets are looked at only with a `ledger-x.json`, and not
those with `allow_negative`, what others owe, or anything held at cost. The API and MCP don't ask: there is no one to answer.

## Prices

The prices page takes prices for what is held at cost, the foreign currencies held (in the first operating currency)
and up to 40 pairs that already have some. A price of the same day and pair is written over. *Get prices* fills in the
empty fields from each commodity's own source (`price:`, as [import.md](import.md) has it), else from Yahoo; nothing is
written until it is saved. Those are of the day the source gives, as `adzuki price` writes them, which on a Sunday
isn't today; what is typed is of the day in the form. The browser version has no such button, as a page may not ask other sites.
