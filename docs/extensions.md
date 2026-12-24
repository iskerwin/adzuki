# Extensions

What a ledger whose main file is `.adzuki` may have beyond Beancount's syntax. Each is written here before it is built.
A `.bean` or `.beancount` file never has any of it: there adzuki does what Python Beancount 3.2.3 does.

| Extension | Since |
|---|---|
| WASM plugins | M8b |

`adzuki export` turns such a ledger into a plain one, which Beancount and Fava read (below).

## WASM plugins

```beancount
plugin "plugins/large.wasm" "500 EUR"
```

- Only in the ledger's main file, as Beancount runs only the main file's plugins, and only when that file is `.adzuki`.
  In an included `.adzuki` file such a line is an error; in a `.bean` file it is the error any unknown plugin is.
- The path is taken from the main file's folder. The second string is given to the plugin as it is.
- It runs where a Python plugin would: after booking, among the other plugins in the order written, before `pad` and
  `balance`; validation follows.
- A build without a plugin host (Ledger X's) reports an error for each: never skipped in silence.

### What a plugin is given and gives back

The interface is `crates/adzuki-plugins/wit/plugin.wit`, a WASM component interface, versioned as `adzuki:plugin@0.1.0`.
One function, `run`, is given every entry after booking, the options and the configuration string. It gives back
changes and errors:

| Change | |
|---|---|
| `add(entry)` | A new entry |
| `replace((n, entry))` | Another entry in place of the `n`th it was given |
| `remove(n)` | The `n`th is left out |

- What isn't named stays as it is.
- Numbers are decimal strings, exact, as `1.50`; dates are `YYYY-MM-DD`.
- An error names an entry, and shows at its line, or none.
- An added entry's file is the plugin's name, `<large.wasm>`, and its line which of those added it is. A replaced entry
  keeps its file and line. What the engine keeps for itself (`__tolerances__`) isn't given.
- If any change isn't valid (no such entry, not a date, one entry changed twice, an account that couldn't be written)
  none is made, and the plugin is reported as failed.

### What it can do

Compute, and nothing else. It has no files, network, clock, random numbers or environment: a plugin that asks for any,
WASI included, isn't run, and the error names what it asked for. So the same ledger always loads the same.

- At most 512 MB of memory.
- At most 5 billion steps (WASM instructions, near enough: a few seconds); an endless loop ends as an error.
- A plugin that fails, for whatever reason, leaves the entries as they were, with an error, as a failing Python plugin
  does.

### Writing one

In any language that compiles to WASM without needing WASI. In Rust, `plugins/large` is a whole one:

```sh
cd plugins/large
cargo build --release --target wasm32-unknown-unknown
```

The `.wasm` it makes can be named in a ledger as it is: adzuki wraps a module that `wit-bindgen` made into a component
itself. A component made by other tools works too.

## Export to plain Beancount

```sh
adzuki export main.adzuki --to FOLDER
```

- `FOLDER` must not exist. It gets the ledger's files, laid out as they are, and the documents it names. The ledger
  isn't touched.
- `.adzuki` files become `.beancount`, and the `include` lines follow. WASM plugins' lines become comments. Entries they
  replaced or removed are changed where they stand; those they added go in `plugins.beancount` beside the main file.
  Everything else is byte for byte as it was. A changed entry is written anew, down to its postings if those are the
  same, so a comment on its first line is lost, and one among its postings too if those changed.
- What the plugins reported is told and not kept: a plain ledger has no plugin to say it.
- The result is loaded before it is put there and must have the same entries and errors, but for files and lines. If it
  hasn't, nothing is written and the first difference is told. That is so when a plugin did what no text says: when it
  runs after another plugin that added what it then changed, for one.

## Checked

`oracle/plugins_diff.py`, in CI: the plugin of `oracle/plugins` against the same in Python, and each export read by
Beancount. On 2026-12-24, 503 ledgers and 3,006 runs: none differ; exports refused on 27, most of them ledgers whose
booking errors a changed entry can't keep.
