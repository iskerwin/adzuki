# hledger and ledger journals

    adzuki convert JOURNAL --from hledger|ledger --to FILE.beancount [--account OLD=NEW]... [--commodity OLD=NEW]...

makes one Beancount file from a journal and the files it includes. Neither hledger nor ledger is needed. The journal isn't touched, and `--to` must not exist yet.

`--from` has to be said, because the same text can mean two things: `1,000 EUR` is one euro to hledger and a thousand to ledger, and `= $5` holds by date in hledger and by place in the file in ledger. The journal is read, and every amount in it worked out, as its own tool would; only then is it written, with nothing left to infer. What was written is loaded again before it is saved, and every transaction must move what it moved. If anything is wrong the command says where, and leaves no file.

Written against hledger 2.0.1 and ledger 3.4.1, from their manuals, what they print, and ledger's source (BSD). hledger's source (GPL) wasn't read.

## What becomes what

| In the journal | In Beancount |
|---|---|
| `!`, `*`, no mark | `!`, `*`, `*` |
| Description | Narration; in hledger `PAYEE \| NOTE` is payee and narration |
| Code, second date | Metadata `code`, `date2` |
| Tags | A `#tag` if it has no value and is a transaction's, or else metadata. A name Beancount can't have stays a comment |
| Comments | Comments |
| Amounts left out, balances set with `=`, arithmetic | The amounts |
| `@`, `@@`, and an exchange with no price | `@`, `@@` |
| `{COST}`, with its date and label | The lot. If a commodity is sold by its cost, what was bought at a price is held at that cost |
| A sale in hledger without its gain | The gain hledger posts, to the account it would take. An account whose name isn't English has to say `type:G` to be one, as in hledger |
| `= AMOUNT` | Checked as the tool does, then a `balance` for the next day if it is still true there, or else a comment |
| `P` | `price` |
| `account`, `commodity` and their notes | `open`, `commodity`, metadata and comments |
| `include`, `alias`, `apply account`, `Y`, `D`, `decimal-mark`, ledger's `bucket`, `apply tag`, and `alias` under a payee | Already applied |
| `= PATTERN` rules | Applied for ledger, which always does; a comment for hledger, which only does with `--auto` |

## Names

- The top accounts are known by their usual names (`assets`, `liabilities` or `debts`, `equity`, `income` or `revenues`, `expenses`; also 资产, 负债, 权益, 收入, 支出 and 费用), or by hledger's `type:`. For any other the command asks: `--account bank=Assets:Bank` gives `bank` and all under it.
- Each part starts with a capital, and what Beancount can't have becomes `-`. After the top account a part that starts with a letter without case, as Chinese, gets an `A` before it.
- Two accounts never become one unless `--account` says so: the second gets a number.
- `$`, `€`, `£` and other signs of one currency become its code. `¥` is asked for, as is the commodity of amounts without any (`--commodity =CNY`), and two commodities that would become one.
- The old name is in the metadata `was` of the `open` or `commodity`.

## What isn't kept

Told at the end, with how often and where first:

- Virtual postings (`(a)` and `[a]`) become comments: Beancount has none. The balances they count in are still checked before.
- A posting's own date becomes metadata, and the transaction's date counts.
- What the tool rounds away goes to `Equity:Rounding`, so that no other account changes.
- Lots are taken first in, first out where the journal doesn't say which, and without matching (`"NONE"`) where they don't match what was bought.
- hledger's periodic and auto posting rules, and assertions other than balances, become comments.
- Fixed prices (`{=…}`, `@ =…`) become plain ones.
- What is sold without a lot, of a commodity held in lots, leaves the lots as they are.

## What is refused

Never guessed at:

- Lots hledger chooses itself (`lots:`, `{}`): `hledger print -x --lots` writes them out, and that can be converted. It leaves out `P` lines and the notes and types of accounts and commodities, which have to be copied over. Whether hledger has a lot that is written isn't checked.
- In hledger, a sale by lot without a price that leaves a posting empty: hledger puts the units there.
- Dates without a year where no `Y` says it.
- A balance set in a transaction whose postings have other dates.
- ledger's value expressions beyond arithmetic, divisions without an end, rules that match by anything but accounts, `C` conversions, `capture`, deferred postings, `s`, `m` and `h` together, and options in the journal.
- Files that aren't journals: CSV, timeclock, timedot.

## How it is checked

`oracle/convert_diff.py` makes random journals in each dialect, with odd numbers, names, dates, prices, lots, rules, virtual postings and balances right and wrong, and compares what hledger or ledger reads with what Beancount reads of the result: for each transaction the date, description, code and tags, the amounts moved by account, and their worth. Some journals are split over included files, and lots hledger chooses go through `print -x --lots`. A journal only one of the two takes is a difference too. It also takes journals by name, and with `--tests` ledger's own test files. Of these a few dozen are refused for what is listed above, ten that need Python or other files are left out, a few are taken though the tool itself refuses them, and the three that differ are listed in the script with the reason.
