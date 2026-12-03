"""adzuki's JSON output (docs/query-formats.md) read back into Python's objects, so `query_dump.canon` writes them as it
writes beanquery's own values: what `query_diff.py` and `fuzz_query.py` compare."""

from __future__ import annotations

import datetime
import json
from decimal import Decimal

from beancount.core import data
from beancount.core.amount import Amount
from beancount.core.inventory import Inventory
from beancount.core.position import Cost, Position
from dateutil.relativedelta import relativedelta

from query_dump import canon

SETS = {'set', 'frozenset', 'set[str]'}
ENTRIES = {'open', 'close', 'transaction'}


class Entry:
    """An entry as the JSON gives it: canon writes it as `Type file:line`, as it writes beanquery's entries."""

    def __init__(self, v: dict) -> None:
        self.text = f"{v['type']} {v['file']}:{v['line']}"

    def __str__(self) -> str:
        return self.text


def amount(v: dict) -> Amount:
    return Amount(v['number'], v['currency'])


def cost(v: dict) -> Cost:
    return Cost(v['number'], v['currency'], v['date'] and datetime.date.fromisoformat(v['date']), v['label'])


def position(v: dict) -> Position:
    return Position(amount(v['units']), v['cost'] and cost(v['cost']))


def value(v, ty: str | None = None):
    """The Python object the JSON value `v` of a column typed `ty` stands for; by its shape when the type doesn't say
    (in a dict, a list, an `object` column)."""
    if v is None:
        return None
    if ty == 'date':
        return datetime.date.fromisoformat(v)
    if ty == 'int':
        return int(v)
    if ty == 'amount':
        return amount(v)
    if ty == 'cost':
        return cost(v)
    if ty == 'position':
        return position(v)
    if ty == 'inventory':
        return Inventory([position(p) for p in v])
    if ty in SETS:
        return frozenset(v)
    if ty == 'booking':
        return data.Booking[v]
    if ty in ENTRIES:
        return Entry(v)
    if isinstance(v, list):
        return [value(x) for x in v]
    if isinstance(v, dict):
        keys = set(v)
        if keys == {'units', 'cost'}:
            return position(v)
        if keys == {'number', 'currency', 'date', 'label'}:
            return cost(v)
        if keys == {'number', 'currency'}:
            return amount(v)
        if keys == {'years', 'months', 'days'}:
            return relativedelta(years=int(v['years']), months=int(v['months']), days=int(v['days']))
        if keys == {'type', 'date', 'file', 'line'}:
            return Entry(v)
        return {k: value(x) for k, x in v.items()}
    return v


def rows(text: str) -> tuple[list, list[list[str]]]:
    """The columns and the canon rows of adzuki's JSON text. Every number is read as a Decimal, so none is rounded."""
    return table_rows(json.loads(text, parse_float=Decimal, parse_int=Decimal))


def table_rows(t: dict) -> tuple[list, list[list[str]]]:
    """The columns and the canon rows of an adzuki JSON table already read, its numbers as Decimals."""
    columns = [[c['name'], c['type']] for c in t['columns']]
    return columns, [[canon(value(v, ty)) for v, (_, ty) in zip(r, columns)] for r in t['rows']]
