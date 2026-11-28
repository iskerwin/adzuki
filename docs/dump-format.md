# Dump format

Both engines write one JSON document per ledger: `oracle/dump.py` for Python Beancount, and `adzuki dump` from M1. `oracle/compare.py` diffs two of them.

```json
{
  "format": 1,
  "engine": "beancount",
  "version": "3.2.3",
  "files": ["accounts/assets.bean", "main.bean"],
  "options": { "booking_method": "STRICT", "operating_currency": ["CNY"] },
  "entries": [ { "type": "Transaction", "meta": {}, "date": "2024-01-31" } ],
  "errors": [ { "type": "BalanceError", "file": "main.bean", "line": 12, "message": "" } ]
}
```

## Rules

| Item | Rule |
|---|---|
| Entries | In loader order, after booking and plugins. A different order is a difference |
| Records | Every Beancount namedtuple (entries, `Posting`, `Amount`, `Cost`, `CostSpec`) is an object whose `type` is the class name and whose other keys are its fields |
| Numbers | `str(Decimal)`, so scale and exponent are kept: `"4.50"`, `"1E+1"` |
| Dates | ISO `YYYY-MM-DD` |
| Tags, links | Sorted lists |
| Enums | Their name: `"STRICT"` |
| Paths | Relative to the root file's directory, `/`-separated |
| `files` | Every parsed file, sorted (Python's `options["include"]`) |
| `meta` | All keys, sorted, internal ones such as `__tolerances__` and `__automatic__` included |
| Options | All except `filename`, `include`, `input_hash`, `dcontext`, `pythonpath`, `insert_pythonpath`, which describe the run |
| Errors | Compared by `(type, file, line)` as a multiset; `message` is informational |

`engine` and `version` are not compared. A change to any rule bumps `format`.
