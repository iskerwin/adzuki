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
