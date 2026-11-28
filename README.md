# adzuki

A Beancount engine in Rust, for the command line and for Ledger X on iOS and macOS. Python Beancount 3.2.3 is the reference: results are diffed against it, and every deliberate difference is listed in [docs/deviations.md](docs/deviations.md).

Status: M0. See [docs/plan.md](docs/plan.md).

## Use

```sh
cargo run -p adzuki-cli -- files path/to/main.bean
cargo run -p adzuki-cli -- lex --roundtrip path/to/main.bean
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
