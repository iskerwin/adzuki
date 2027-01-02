# adzuki

Beancount rewritten in Rust: checking, queries, formatting, the other tools and a web interface of its own, with no Python; also the engine of Ledger X on iOS. Python Beancount 3.2.3 is the reference: results are diffed against it, and every deliberate difference is listed in [docs/deviations.md](docs/deviations.md).

Status: everything planned (M1 to M10) is built and on `main`; the newest release is the pre-release v0.8.0-view2. What is left needs real use or real statements: "What is left" in [docs/plan.md](docs/plan.md).

## Use

```sh
cargo build --release -p adzuki-cli          # target/release/adzuki
adzuki check main.beancount                  # errors, with fixes
adzuki serve main.beancount                  # Rava, the web interface; it writes to the ledger it opens
adzuki query main.beancount "SELECT account, sum(position) GROUP BY account"
adzuki --help                                # the rest
```

## Plugins

In any language that compiles to WASM, in a sandbox, for ledgers whose main file is `.adzuki`; `adzuki export` makes them plain Beancount again: [docs/extensions.md](docs/extensions.md).

## In the terminal

`adzuki tui LEDGER` shows the ledger and adds and changes entries, with the keyboard alone: [docs/terminal.md](docs/terminal.md).

## In a browser, with no server

`scripts/build-web.sh` makes files that open a ledger inside the browser, from this device or a GitHub repository: [docs/browser.md](docs/browser.md).

## From hledger and ledger

`adzuki convert` makes a Beancount ledger from a journal, or says where it can't: [docs/convert.md](docs/convert.md).

## Desktop app

```sh
scripts/build-app.sh   # build/Rava.app, on a Mac with the Command Line Tools
```

## Compare with Python Beancount

```sh
cd oracle
uv run dump.py path/to/main.bean -o expected.json
uv run compare.py expected.json actual.json
```

## Apple

```sh
scripts/build-xcframework.sh   # needs rustup with the iOS and macOS targets
```

## License

Apache-2.0
