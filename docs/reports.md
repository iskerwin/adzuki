# Reports (M4b)

`adzuki report NAME LEDGER [--period P] [--conversion C] [--today D] [--account A] [--accounts A,B] [--interval I]
[--format text|json]` computes a report over a ledger. Each report's numbers equal its reference's for the same ledger and parameters (plan.md, M4b): Fava
1.31, pinned in `oracle/` and called through its Python API (`FavaLedger` and its filtered ledgers, not the web
endpoints), or beanquery. `--format json` is what the oracle compares; numbers are exact decimals, written as
Python's `str(Decimal)`, and compared as text. Several names, comma-separated, print one JSON object by name, from
one load of the ledger.

A tree report's node is `{"account", "balance", "balance_children", "children", "has_txns"}`, each balance an object
by currency, the children sorted by name; with `--conversion at_value` each node also has `cost` and
`cost_children`, its balances at cost, as Fava's pages show them.

## Parameters

- `--period P`: Fava's time filter syntax (`2014`, `2014-03`, `2014-03-04`, `2014-W05`, `2014-Q2`, `FY2014`,
  `FY2014-Q2`, and `A - B` for a range from the start of A to the end of B), with Fava's `fiscal-year-end` option.
  The period's entries are Beancount's `clamp_opt`: income and expenses before the period moved to
  `Equity:Earnings:Previous`, balances before it summarized against `Equity:Opening-Balances`, entries from its end
  on dropped, and a conversions entry at its end. The relative forms (`year`, `month-1`, `(month)-10`, `fiscal_year`,
  ...) are taken around `--today D` (`YYYY-MM-DD`; today's date in UTC by default). `adzuki report period LEDGER
  --period P` prints the range, which `oracle/report_diff.py` checks against Fava's `parse_date`, with a "today"
  picked in each ledger's span. Fava's `fiscal-year-end` option (`custom "fava-option" "fiscal-year-end" "03-31"`, the
  key also as `fiscal_year_end`, the last valid one) sets the fiscal year; `oracle/ledgers/fiscal*.beancount` cover a
  year ending March 31, one ending June 15 (no fiscal quarters) and one ending in the next calendar year, and two of
  them set `account-journal-include-children`. Non-ASCII digits and
  spaces are not read (deviations.md, 19).
- `--conversion C`: how a balance is shown, as Fava's conversions: `at_cost` (default; a lot by its cost),
  `at_value` (by the price of its cost currency on the period's last day, else at cost), `units`, or a list of
  currencies `USD,EUR` (each position converted in turn by the price on the period's last day, directly or through
  its cost currency, else kept). Prices are Fava's price map: every price in both directions, the last one of a day
  kept, an inverse rate `1 / rate`. Balances are summed and converted in the order Fava's dicts keep (the order
  positions were first added, one that went to zero and came back last): with Python's 28-digit rounding, the order
  shows in the last digit.
- `--interval I`: `year`, `quarter`, `month` (default), `week` or `day` (also `yearly` and so on, any case), and
  `fiscal_year` and `fiscal_quarter` with a `fiscal-year-end` option, as Fava's `get_interval`. The intervals are
  Fava's `interval_ranges`: with a period, its range cut at each interval's start; without one, whole intervals from
  the first transaction to the day after the last transaction or price. Each interval's numbers are converted on its
  last day.

## The reports and their oracles

| Report | `NAME` | What it shows | Oracle |
|---|---|---|---|
| Trial balance | `trial-balance` | Every account's balance and its subtree's, the root first (one node) | Fava's trial balance: `root_tree.get("")` serialised with the conversion, prices and the period's last day |
| Balances | `balances` | Each account's own balance, converted (an object by account) | Fava `root_tree`, each node's `balance` |
| Balance sheet | `balance-sheet` | Assets, Liabilities and Equity, with the period closed into Equity: conversions, unrealized gains and current earnings, each account made even when empty (three nodes) | Fava's balance sheet: `root_tree_closed`, the three roots |
| Income statement | `income-statement` | Income, net profit (an account `Net Profit` of its own: Income plus Expenses), Expenses (three nodes) | Fava's income statement: `root_tree` Income and Expenses, `net_profit(options, "Net Profit")` |
| Journal | `journal` | Every entry of the period that touches `--account A` (its postings, with its subaccounts' unless Fava's `account-journal-include-children` is false; or, without postings, an account it names), as `{index, date, type, change, balance}`: `index` counts the period's entries without prices, `change` and `balance` are converted on the entry's date | Fava `account_journal` |
| Register | `register` | Every posting of `--account` and its subaccounts (all accounts without one), with its running balance: the table `adzuki query --format json` writes for `JOURNAL '^ACCOUNT(:|$)' AT f FROM OPEN ON BEGIN CLOSE ON END`, `f` being `units`, `cost` or `value` for those conversions (no `AT` for a currency), and `FROM` left out without a period | beanquery, for the same statement |
| Net worth over time | `net-worth` | Assets and Liabilities at the end of each interval (transactions flagged `U` left out), as `[{date, balance}]` | Fava `charts.net_worth` |
| Interval totals | `interval-totals` | Each of the last 100 intervals' change of `--accounts A,B` and their subaccounts, in total and by account, and for a single account its subtree's budgets, as `[{date, balance, account_balances, budgets}]`: the actuals beside the budgets | Fava `charts.interval_totals` |
| Budgets | `budgets` | For each interval, each budgeted account's budget and its subtree's, as `[{begin, end, accounts: {account: {budget, budget_children}}}]`. Budgets are Fava's `custom "budget" ACCOUNT "INTERVAL" AMOUNT` (exactly those three values; a missing or zero number is 0): each day takes the budget active on it, divided by the days of its interval around that day | Fava `budgets.calculate` / `calculate_children` |
| Holdings | `holdings` | What Assets and Liabilities hold at the period's end: `{by_account, by_currency, by_cost_currency}`, each a table as `adzuki query --format json` writes it, from the queries below | beanquery, for the same queries |
| Statistics | `statistics` | The period's entries by type, each account's own balance in units, and a `balance` line dated `--today` per currency for each account whose Open has a true `fava-uptodate-indication` and whose last check (or transaction not flagged `U`) isn't a passing balance check, as `{entries_by_type, balances, all_balance_directives}` | Fava's statistics page (`get_statistics`) |
| Capital gains | `capital-gains` | Gains realized when a lot is sold | none in Beancount, beanquery or Fava: a definition and a BQL oracle are needed (below) |
| Cash flow | `cash-flow` | Changes in cash accounts by where the money came from or went | none: as above |
| Returns | `returns` | The return of a portfolio over a period | none: as above |

The holdings queries, with `A` and `L` the Assets and Liabilities root names; with a period, `FROM` is `FROM CLOSE ON
END` and `, DAY` is the period's last day, and without one both are left out:

```sql
SELECT account, units(sum(position)) AS units, cost(sum(position)) AS cost, value(sum(position), DAY) AS market_value
  FROM CLOSE ON END WHERE account ~ '^(A|L)(:|$)' GROUP BY account ORDER BY account
SELECT currency, units(sum(position)) AS units, cost(sum(position)) AS cost, value(sum(position), DAY) AS market_value
  FROM CLOSE ON END WHERE account ~ '^(A|L)(:|$)' GROUP BY currency ORDER BY currency
SELECT cost_currency, cost(sum(position)) AS cost, value(sum(position), DAY) AS market_value
  FROM CLOSE ON END WHERE account ~ '^(A|L)(:|$)' GROUP BY cost_currency ORDER BY cost_currency
```

Each row is done when `oracle/report_diff.py` finds no difference over Beancount's example ledger, the corpus, and the
generated ledgers (every case `oracle/fuzz_full.py` and `oracle/fuzz_plugins.py` write with `--save`), with random
periods, intervals and conversions, in CI.

## Open decisions

Capital gains, cash flow and returns have no reference to compare with. Each needs a definition that names a
beanquery query (and a formula over its result) as its oracle, chosen before it is built:

- Capital gains: per reducing posting with a cost and a price, `(price - cost) × units`, by account and commodity;
  or the balances of the accounts the ledger books gains to (`Income:…:Gains`), which depends on the ledger.
- Cash flow: the changes of the accounts named as cash (an option), grouped by the other postings' accounts; or the
  changes of Assets grouped by Income, Expenses, Liabilities and Equity.
- Returns: simple return, modified Dietz, or internal rate of return (money-weighted), over which accounts.
