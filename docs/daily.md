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

The ledger names the accounts, as it does for reports; the pages are there once it does:

```beancount
2026-01-01 custom "adzuki-report" "claims" Assets:Receivable:Reimbursement
2026-01-01 custom "adzuki-report" "claims-difference" Income:ReimbExcess
2026-01-01 custom "adzuki-report" "people" Assets:Receivable:Personal
2026-01-01 custom "adzuki-report" "loans" Liabilities:Loan
```

- **Claims**: money put on the claims account waits until its transaction has a `^reimburse-…` link, or petty cash's
  `^float-…`. Putting it on one adds `#reimbursed` and the link. Money taken off under the link is what came back:
  `#reimbursement`, the difference on its own account or still owed. `category:` and `voucher:` on the posting are what
  it was for and what proves it. `#refund` makes an advance less.
- **People**: each posting on their account says who with `person:`; a loan is on `Liabilities:Loan:NAME`, the `name:`
  of its `open` being who. What someone owes is the sum of both.

## Steps

| Step | Scope | Done when |
|---|---|---|
| **M10a** | Rava's Sync page | Between fictional repositories: only the chosen files are committed, what else is staged stays so; a file changed since, a remote ahead, both ahead, a merge under way, a hook that refuses and a push that fails each leave everything as it was, or say what was done |
| **M10b** | Ledger X's subscriptions in planning | On random ledgers their days and states equal an independent reading's; what is written isn't due again; none is suggested as a new plan |
| **M10c** | Claims: what waits to be claimed, claims and petty cash, money paid back, a sheet to print | On random ledgers the sums equal an independent reading's; what is written loads without errors and settles the claim |
| **M10d** | People: who owes whom, lending and paying back | The same |
| **M10e** | Many entries at once: account, tag, link | One entry not as it was shown: nothing is written. Untouched bytes stay |

## Progress

- 2026-12-25: M10b. `oracle/plan_diff.py` makes subscriptions too: 1,000 random ledgers, no difference. Not checked
  against LedgerKit itself, which doesn't build here; the independent reading follows its rules.
- 2026-12-25: M10a. `cargo test -p adzuki-history --test sync`, on fictional repositories.
- 2026-12-25: M10c and M10d. `oracle/dues_diff.py`: 500 random ledgers with some 2,000 writes, no difference; Beancount
  loads each without errors, and only what was asked changed.
- 2026-12-25: M10e. The journal's and an account's entries can be chosen, and an account changed or a tag or link added
  or taken off. In `oracle/dues_diff.py` too: 400 ledgers, no difference; with one entry not as shown, nothing is written.
