# The journal's search

The box over the journal takes words, each of which a transaction has to match. They are the ones Ledger X reads on the
phone, and a search kept there finds the same here, but for the Chinese names of accounts: each app looks at its own. Any text can be read, and only transactions are found. The bar's
*Filter* is another language: Fava's (docs/rava.md). With both, an entry has to match both.

| Word | Finds |
|---|---|
| `lunch` | The text in the payee and narration, an account, or a person. Case doesn't count, in any word that is a text |
| `"two words"` | A phrase; `“…”` and `「…」` too, also after a field: `payee:"Corner Shop"` |
| `account:` `acct:` `科目:` `账户:` | An account by its name, its `name:`, or a Chinese one: Rava's for each of its parts, and the one its category was given |
| `payee:` `收付款方:` `商户:` | The payee |
| `note:` `narration:` `摘要:` `备注:` | The narration |
| `person:` `对方:` | A posting's `person:` |
| `#trip` `tag:trip`, `^claim` | A tag, a link with this in it |
| `!` | A flagged transaction |
| `35` | A posting of 35, either way and in any currency, or a date with these digits |
| `>100` `<50` `100~200` | Some posting over 100; every posting under 50; some posting from 100 to 200 |
| `2026-07` `2026-07-15` `2026-Q3` `2026~2026` | A month, a day, a quarter, a year (`2026` alone is a number as well) |
| `2026-07~2026-08`, with `..`, with ` - ` between, or one after the other | From the first to the last |
| `today` `yesterday` `this-week` `last-week` `this-month` `last-month` `this-year` `last-year` | `今天` `昨天` `本周` `上周` `本月` `上月` `今年` `去年` |
| `近30天` `近3月` | The last 30 days with today; this month and the two before, up to today |
| `-lunch` | Whatever doesn't match. A dash before a digit is part of the text |
| `#work\|#trip` `account:Food\|Bus` | Either. The first word's field or sign goes for the others unless they have their own |

`：` and `｜` are read as `:` and `|`. An amount is met to within half a cent. Weeks begin on Monday, as elsewhere in
Rava; the phone's begin as its system's do, so *this week* can differ by a day there.

## Beside the box

- Words that are often wanted, on and off: this month; large amounts (over `large_expense`, 2000 where a
  `ledger-x.json` doesn't say, not at all with 0); flagged ones; the claims account; and Ledger X's tags. Only those the
  ledger has something for are there.
- Searches kept by name, shared with Ledger X in `searches` (docs/shared.md): press one to search, again to stop. *⋯*
  renames, changes, moves and removes them. What is kept is the box's text alone.
- The export, the order and the bar's filters go with the search. The balances before the time chosen, which an export
  needs to add up, are left out of a list that was searched.

## The calendar

A month of what is found, whatever time the bar has: a red dot for a day with spending, a green one for income, larger
for more beside the month's most, and a grey one for other entries. A day shows its entries, and pressed again all of them.
Every month has six weeks, filled with the days around it, so that turning the months moves nothing.
A transaction with a posting to an expense is spending, a refund less than nothing; else one with income is income.
Amounts are in the first operating currency at the day's price; one without a price is counted in its own.

`oracle/search_diff.py` checks what is found, and the calendar's sums, against an independent reading.
