# The API

One table of operations (`crates/adzuki-rava/src/api.rs`), answered with JSON in two ways: over HTTP for programs, and
over MCP for agents. Both say what the commands say; neither has rules of its own.

| Operation | What | Arguments |
|---|---|---|
| `ledger` | Title, main file, files, operating currencies, how many entries and errors, the API's version | |
| `check` | The errors, as `adzuki check --format json` | |
| `accounts` | Each account's open and close day and currencies | |
| `entries` | Entries as ledger text, the latest first, with their `id` and `was` | `period`, `account_filter`, `filter`, `from`, `limit` (100, at most 1000) |
| `query` | A BQL result, as `adzuki query --format json` (docs/query-formats.md); a PRINT is `{"text": …}` | `query` |
| `report` | As `adzuki report` (docs/reports.md) | `name`, `period`, `conversion`, `interval`, `account`, `accounts`, `filter`, `account_filter` |
| `add` | A transaction, a balance check or a note, put where its date belongs | `date`, `kind`, `flag`, `payee`, `narration`, `marks`, `postings`, `account`, `amount`, `comment`, `file`, `look`, `force` |
| `change` | An entry's text replaced | `id`, `was`, `text`, `force` |
| `delete` | An entry deleted | `id`, `was`, `force` |

- Numbers in queries and reports are exact decimals written as JSON numbers: read them with a decimal parser.
- Income, liabilities and equity have the ledger's signs. Rava's pages turn them; the API doesn't.
- An argument the operation doesn't know is refused, never passed over.
- Relative periods (`month-1`) are taken around today, local time. (`adzuki report` takes the day in UTC unless given
  `--today`.)
- `entries` has what is written in the ledger's files: not the entries that plugins and `pad` make, nor
  what a WASM plugin made of one (a tag it added), which `query` has.

## Writing

- The change is checked with the engine first. If it adds errors to the ledger it is refused with them, and nothing is
  written, unless `force` is true. `add` with `look` writes nothing and says what would be written, where, and its errors.
- `change` and `delete` name an entry by `id`, and bring its `was`. An `id` is good for one run of the server; `was`
  stands for the entry's text, so an entry that changed meanwhile, or another that has the id after a restart, is
  refused. Read `entries` again after each change.
- `change` takes the text of one entry and nothing else: an option, an include or a plugin is refused.
- Every other byte of the file stays.

## HTTP

`adzuki serve LEDGER` answers `GET /api/v1/OPERATION?argument=…` for those that read and `POST /api/v1/OPERATION` with
a JSON body for those that write. `/api/v1/report/NAME` is `report` with its name. With several ledgers the address
begins as their pages do: `/@NAME/api/v1/…`.

```sh
export ADZUKI_API_TOKEN=…            # at least 16 characters, of your own making
adzuki serve main.beancount &
curl 'http://127.0.0.1:5080/api/v1/report/income-statement?period=2026'
curl http://127.0.0.1:5080/api/v1/add -H "Authorization: Bearer $ADZUKI_API_TOKEN" -d '{"date": "2026-12-24",
  "narration": "Lunch", "postings": [{"account": "Expenses:Food", "amount": "12 EUR"}, {"account": "Assets:Cash"}]}'
```

| Status | |
|---|---|
| 200 | The answer |
| 400 | The arguments are wrong, and why |
| 403 | No token, a wrong one, or none set: without `ADZUKI_API_TOKEN` nothing is written through the API |
| 404 | No such operation, entry or file |
| 405 | GET for an operation that writes, or the other way round |
| 409 | The entry or the file has changed since it was read |
| 422 | It would add errors: `{"error": …, "errors": […]}` |

An answer that isn't 200 is `{"error": …}`, except when the request never reached the API. It is reached on this
machine only, by the addresses 127.0.0.1 and localhost; reading needs no token, as Rava's pages don't. A page of
another site can neither read it nor write.

## MCP

```sh
adzuki mcp main.beancount            # the operations that read
adzuki mcp main.beancount --write    # all of them
```

- The operations are tools. The protocol is the revision of 2026-07-28, and 2025-11-25 and 2025-06-18 for clients that
  begin with `initialize`.
- An answer over 200 KB is refused with a request to ask for less.
- What an agent reads of the ledger goes to whoever runs its model. adzuki itself sends nothing anywhere.

## Versions

`ledger` gives the version. The second number goes up when something is added, the first, and `v1` in the address with
it, when something a program may rely on changes. The operations and their arguments are
recorded in `docs/api-operations.json`, which a test compares, and the library's side in `docs/interfaces.toml`.

Checked by `oracle/api_diff.py`, in CI: every report and some queries on each ledger, by the command, over HTTP and
through the official MCP client, are the same; random adds, changes and deletes by both write what was asked for and
nothing else; what must be refused is, and writes nothing.
