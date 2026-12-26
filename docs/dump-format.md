# Dump format

Both engines write one JSON document per ledger: `oracle/dump.py` for Python Beancount, and `adzuki dump`. `oracle/compare.py` diffs two of them.

```json
{
  "format": 2,
  "engine": "beancount",
  "version": "3.2.3",
  "stage": "parse",
  "files": ["accounts/assets.bean", "main.bean"],
  "options": { "booking_method": "STRICT", "operating_currency": ["CNY"] },
  "display": { "CNY": [2, 2] },
  "entries": [ { "type": "Transaction", "meta": {}, "date": "2024-01-31" } ],
  "errors": [ { "type": "BalanceError", "file": "main.bean", "line": 12, "message": "" } ]
}
```

## Rules

| Item | Rule |
|---|---|
| `stage` | `parse`: entries parsed, merged across includes and sorted, before booking (`loader._parse_recursive` then `entry_sortkey`). `book`: `parse` followed by `booking.book`, before plugins and validation. `full` (the default): what `loader.load_file` returns, after booking, plugins and validation (dump.py calls `loader._load`, skipping the pickle cache). Dumps of different stages never match |
| Entries | In loader order. A different order is a difference, except among entries that tie on type, date, file and line (only plugins make these; Python may order them by set iteration), which are compared as a multiset |
| Records | Every Beancount namedtuple (entries, `Posting`, `Amount`, `Cost`, `CostSpec`) is an object whose `type` is the class name and whose other keys are its fields |
| Missing values | Python's `MISSING` (an amount or number not yet booked) is `{"type": "MISSING"}` |
| Custom values | `ValueType` records whose `dtype` is the type's name (`str`, `Decimal`, `date`, `bool`, `Amount`), or `"<AccountDummy>"` for an account, which is what `beancount.core.account.TYPE` holds |
| Numbers | `str(Decimal)`, so scale and exponent are kept: `"4.50"`, `"1E+1"` |
| Dates | ISO `YYYY-MM-DD` |
| Tags, links | Sorted lists |
| Enums | Their name: `"STRICT"` |
| Paths | `files`, `meta.filename` and error files are relative to the root file's directory, `/`-separated. `Document.filename` stays the absolute string Python holds |
| `files` | Every parsed file, sorted (Python's `options["include"]`) |
| `meta` | All keys, sorted, internal ones such as `__tolerances__` and `__automatic__` included |
| Options | All except `filename`, `include`, `input_hash`, `dcontext`, `pythonpath`, `insert_pythonpath`, which describe the run |
| `display` | Each currency's fractional digits in Python's `options["dcontext"]`: `[most common, maximum]` over every amount the parser read in all files (ties to the larger), or the root file's `display_precision` twice |
| Errors | Compared by `(type, file, line)` as a multiset; `message` is informational |

`engine` and `version` are not compared. A change to any rule bumps `format`. Format 2 added `stage`, `MISSING` and custom `dtype` names; format 3 added `display`.

After booking, a transaction's meta has `__tolerances__`, the inferred tolerance per currency as a dict of numbers (the `*` default is not written). A currency still `MISSING` when tolerances were inferred appears under the key `<class 'beancount.core.number.MISSING'>`, as Python prints it. Interpolated postings have `__automatic__: true`. A `Cost` date is `null` only for a lot whose units were interpolated.
