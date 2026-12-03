# Lint

`adzuki lint LEDGER [--today DATE] [--format text|json]` checks a ledger against rules beyond Beancount's validation.
Beancount has no such command, so there is no oracle: this page is the definition, and each rule's tests are its
fixtures. Lint never changes what `adzuki check` reports, which stays equal to `bean-check`.

Lint reads only a ledger that was read in full: with a file or include it couldn't read, it names each and fails, as
`query` and `report` do (deviation 21), since a partial ledger makes accounts look unused and assertions missing.

## Output

One line per finding, in the ledger's order (file, then line):

```
FILE:LINE: CODE RULE: message
```

`--format json` writes `[{"file", "line", "code", "rule", "message"}]`. The exit status is 1 when there is any
finding, else 0.

## Configuration

In the ledger, like Fava's options, so it travels with the ledger to every device:

```beancount
2024-01-01 custom "adzuki-lint" "RULE" "VALUE"
```

`VALUE` is `"off"`, `"on"` (the rule's default parameter), or the rule's parameter, which also turns it on. When a rule
is configured more than once, the last entry in the ledger's order wins. An unknown rule or a value the rule can't
read is itself a finding (`L000 lint-option`) at that entry, and leaves the rule as it was.

| Code | Rule | Default | Parameter |
|---|---|---|---|
| L001 | `account-names` | off | a regular expression (Rust's `regex`) every account name must match in full |
| L002 | `balance-assertions` | on | a number of days; none by default |
| L003 | `stale-prices` | on | a number of days, `30` by default |
| L004 | `unused-accounts` | on | none (`"on"` or `"off"`) |

## Rules

**L001 `account-names`.** Each account opened (an `Open` entry) whose name doesn't match the pattern, anchored at both
ends. Reported at the `Open`. Off by default, since Beancount's own account syntax is the only rule every ledger shares.

**L002 `balance-assertions`.** Each account under the Assets or Liabilities root (the ledger's root names) with at
least one posting, where no `balance` entry names that account, or, with N days configured, the newest one is dated more
than N days before the account's newest posting. By default (`"on"`) an account need only be asserted once; N asks
that the assertions keep up with the postings (`"0"`: one dated on or after the newest posting's day). Reported at the
account's `Open` (a posting to an account without one is already a validation error, so lint leaves it).

**L003 `stale-prices`.** Each commodity held on `--today` (the units of the postings in Assets and Liabilities dated on
or before it add up to something other than zero), other than the ledger's `operating_currency`s, whose newest `price`
entry dated on or before `--today` is more than N days old, or which has no price at all. Reported at that newest
price, else the commodity's `commodity` entry, else the first posting of it. `--today` defaults to the current date
(UTC).

**L004 `unused-accounts`.** Each account opened and not closed that no other entry names: no posting, `balance`,
`pad` (either account), `note` or `document`. Reported at the `Open`.

Lint reads the ledger after booking and plugins, as `adzuki check` does: entries a plugin adds (a `pad`'s padding
transaction, say) count.
