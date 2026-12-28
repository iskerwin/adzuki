# The overview, the payees and candles

## Overview

Rava opens on it unless the ledger has a `default-page`. It shows this month; *Year* shows this year, and the time field any
other period. Its figures are the income statement's for the same time, filters and conversion.

- **Against before**: a month against the whole month before it. The current year against the same days of the last one, up to
  today (29 February against the 28th); the page says so. The figure itself is always of the whole period. A past period of
  another length is compared as the arrows step.
- **Net worth** is at the period's last day, without the accounts in `ledger-x.json`'s `networth_exclude`.
- **Bars**: the twelve months to the period's last, or the year's. Each leads to its own overview.
  Each month uses its own closing prices, so the bars may add up to a different amount than the year at year-end prices.
  On small screens a month's overview starts with six months of bars. Select twelve for the full chart with the net profit line. The data table always includes all twelve months.
- **By category**: the accounts right under expenses, with their change. Each leads to its account's page for the same time.
- **Several currencies** are ranked together, by category, by payee and among the largest expenses: at their worth in the first
  operating currency at the period's last prices, including amounts in currencies outside the operating list.
  The original amounts appear under the name. One without a price stands
  after them by itself. The figures at the top are one amount too, and so are their changes (both sides at the period's last prices), with
  what they are made of under them.
- **A year** also has what was spent a month (up to this month in the current year), its dearest and cheapest months, net worth
  at both ends, pay, subscriptions, what was advanced and paid back, investment income (accounts named interest, dividends,
  gains or investments), and the five largest expenses.

Ledger X values each posting at its own day's price; Rava values a period at its last day's, as its reports do. In one currency
they are the same. The events Ledger X puts in its year aren't here.

## To do, and worth a look

Shown while the period has today in it, for the whole ledger whatever the filters: cards that are due, balances to check, plans to
enter, and of the last 30 days:

| | When |
|---|---|
| Entered twice? | Two transactions alike in everything, without `#transfer` or `#fx` |
| Large | An expense of `large_expense` or more (2,000 unless set; 0 for none) |
| More than usual | A category this month over 1.5 times the mean of the six months before, 300 or more above it, with spending in three of them |
| New price | The last charge of an active subscription is off its price by more than 1%, or 5% when paid in another currency. Without a rate on or before the charge date, the comparison is skipped |
| Charged after it was stopped | A charge after the day it was paused or cancelled |

Large and more than usual are only for a ledger with a `ledger-x.json`, and are valued in its first operating currency. *Fine*
keeps one from being shown again, in the settings Ledger X reads too; *Show again* takes that back.

## Payees

What was spent on and received from each, how often, and when last; one leads to the journal of its entries. The names are as
written, but for spaces around them: a payee under two names is two.

## Candles

*Candles* on the prices page asks Yahoo for the last year of the pair shown, each day's open, high, low and close, by the source
its commodity names or its own symbol. They are drawn by day or by week, as many of the last as there is room for: hollow when
the price rose, full when it fell. Nothing is asked for before the button is pressed, and nothing of it is written to the
ledger. The browser version can't ask, so it has no button.

`oracle/insight_diff.py` checks the overview and the payees against an independent reading.
