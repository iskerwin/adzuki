# Query output formats

`adzuki query LEDGER QUERY --format FORMAT` writes a result in one of four formats. Text and CSV are beanquery's and
equal its output byte for byte (plan.md, M4a). JSON and Excel have no beanquery reference: they are adzuki's own,
defined here. All four carry the same values, and the oracle checks that against beanquery's (below).

A PRINT always writes its entries as ledger text, whatever the format, as beanquery's shell does. An error goes to
stderr in every format, and the exit status is 1.

## JSON (`--format json`)

One object, then a newline:

```json
{"columns":[{"name":"account","type":"str"},{"name":"sum(position)","type":"inventory"}],
 "rows":[["Assets:Cash",[{"units":{"number":10.00,"currency":"USD"},"cost":null}]]]}
```

`type` is the column's type as beanquery names it (`str`, `int`, `decimal`, `date`, `amount`, `position`,
`inventory`, `set`, ...), the names `oracle/query_dump.py` writes. A value is written by what it is:

| Value | JSON |
|---|---|
| null | `null` |
| bool | `true` / `false` |
| int | a number |
| Decimal | a number, written as Python's `str(Decimal)` writes it, so no digit or exponent is lost: `1.50`, `1E+2`, `-0`, `0E-8`. Read it with a decimal parser (Python: `json.loads(s, parse_float=Decimal)`) to keep it exact |
| str | a string |
| date | `"YYYY-MM-DD"` |
| Amount | `{"number": …, "currency": "USD"}` |
| Cost | `{"number": …, "currency": "USD", "date": "YYYY-MM-DD" or null, "label": "…" or null}` |
| Position | `{"units": Amount, "cost": Cost or null}` |
| Inventory | an array of positions, in the inventory's order |
| set | an array of strings, sorted |
| list | an array of values |
| dict (metadata) | an object; its values written as above |
| interval | `{"years": n, "months": n, "days": n}` |
| booking method | its name: `"FIFO"` |
| entry | `{"type": "Transaction", "date": "YYYY-MM-DD", "file": "/abs/path.bean", "line": n}` |

Strings are escaped as JSON requires and otherwise written as they are (UTF-8, no `\u` for non-ASCII).

## Excel (`--format xlsx --output FILE`)

An `.xlsx` workbook with one sheet, `Result`: the column names in row 1, then one row per result row. `--output` is
required; adzuki never writes a workbook to stdout. It must name a new file: adzuki writes the workbook to a temporary
file beside it and only then links it there, failing if anything already is, so an existing file (the ledger's own,
given by mistake) is never replaced and the path never holds half a workbook.

| Value | Cell |
|---|---|
| null | empty |
| bool | a boolean |
| int | a number |
| Decimal | a number, formatted with as many decimals as the value has |
| Amount | a number, formatted as `0.00 "USD"` with the currency's most common precision in the ledger (as the text output uses it), or the value's own when the ledger has none |
| date | a date, formatted `yyyy-mm-dd` |
| str | text; an empty string is an empty cell |
| entry | its ledger text, as PRINT writes it |
| anything else (Position, Inventory, Cost, set, list, dict, interval, booking method) | text: the value as Python's `str()` writes it, sets sorted |

A row whose values are all null or empty strings has no cells; at the end of the sheet Excel keeps no row for it, so count rows by
the JSON when that matters. A date before 1900, which Excel has no dates for, is text `YYYY-MM-DD`.

Excel keeps a number as a double: about 15 significant digits. A number is converted from its exact decimal text
(correctly rounded), so it is the double closest to the value. Use JSON when every digit matters.

## How they are checked

- JSON: `oracle/query_diff.py --text` and `oracle/fuzz_query.py` read adzuki's JSON back into Python's objects
  (`Decimal`, `Amount`, `Position`, `Inventory`, ...), write them the way they write beanquery's own values, and
  compare, on every query file and fuzz case, in CI.
- Excel: `oracle/xlsx_diff.py` runs each query with `--format xlsx`, reads the workbook with openpyxl, and checks every
  cell against beanquery's value: its kind (number, date, boolean, text, empty), a number equal to `float()` of
  beanquery's, an amount's format naming its currency, text equal to beanquery's `str()` (an entry: to Beancount's
  printer), in CI.
