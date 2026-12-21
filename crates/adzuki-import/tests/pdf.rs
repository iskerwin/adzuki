//! PDF statements read through profiles. The fictional statements in `tests/pdf` (made by
//! `scripts/make-pdf-fixtures.py`) print as their `.bean` files, checked by hand: rows on two pages, descriptions
//! wrapped onto one and two more lines, an opening-balance line that isn't a row, thousands separators, a card
//! statement's charges negated, and each closing balance, whose assertion falls the day after the date its own line
//! or the statement-date line gives, and equals the sum of the rows. Needs `pdftotext` (poppler) on the path.

use std::path::Path;

use adzuki_import::{Config, deduplicate, extract, pdf, print};

fn dir() -> &'static Path {
    Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/pdf"))
}

fn config() -> Config {
    Config::parse(&std::fs::read_to_string(dir().join("import.toml")).unwrap()).unwrap()
}

#[test]
fn every_statement_prints_as_recorded() {
    let c = config();
    for name in ["bank-2024-01", "card-2024-02"] {
        let path = format!("{name}.pdf");
        let i = c.identify(&path).unwrap().unwrap();
        let entries = extract(i, &path, &std::fs::read(dir().join(&path)).unwrap()).unwrap();
        let got = print(&deduplicate(vec![(path, i.account.clone(), entries)], &[]));
        let want = std::fs::read_to_string(dir().join(format!("{name}.bean"))).unwrap();
        assert_eq!(got, want, "{name}");
    }
}

#[test]
fn what_stops_a_statement() {
    let c = config();
    let bank = c.identify("bank-x.pdf").unwrap().unwrap();
    let cases = [
        // a layout the profile doesn't fit
        ("Some other bank\nNothing here\n", "matched no row"),
        // a row whose date or amount isn't read by the profile's rules
        (
            "31.02.2024      Fee          -5.00     1.00\n",
            "not a date",
        ),
    ];
    for (text, want) in cases {
        let got = pdf::extract_text(bank, "s.pdf", text);
        assert!(
            got.as_ref().is_err_and(|e| e.contains(want)),
            "{text:?}: {got:?}"
        );
    }
    // a line that would continue a row, after a line that isn't one, continues nothing
    let text =
        "01.02.2024      Fee          -5.00     1.00\nHeader\n                Not a continuation\n";
    let got = pdf::extract_text(bank, "s.pdf", text).unwrap();
    let printed = adzuki_edit::print::entry(&got[0], false);
    assert!(printed.starts_with("2024-02-01 * \"Fee\"\n"), "{printed}");
    // an amount the profile's expression takes but no number reads
    let loose = Config::parse(
        "[[importer]]\nname = \"p\"\nformat = \"pdf\"\nfiles = \"*\"\naccount = \"Assets:A\"\ncurrency = \"EUR\"\n\
         [importer.pdf]\nrow = '^(?P<date>\\S+) (?P<amount>\\S+)$'\n",
    )
    .unwrap();
    let got = pdf::extract_text(&loose.importers[0], "s.pdf", "2024-02-01 5.0.0");
    assert!(
        got.as_ref().is_err_and(|e| e.contains("not an amount")),
        "{got:?}"
    );
    // not a PDF
    assert!(extract(bank, "s.pdf", b"plain text").is_err());
}

#[test]
fn a_profile_is_checked_when_the_configuration_is_read() {
    let base = "[[importer]]\nname = \"p\"\nformat = \"pdf\"\nfiles = \"*\"\naccount = \"Assets:A\"\ncurrency = \"EUR\"\n";
    let cases = [
        ("", "has a `pdf` profile"),
        (
            "[importer.pdf]\nrow = '(?P<date>x)'\n",
            "needs a group named amount",
        ),
        (
            "[importer.pdf]\nrow = '(?P<date>x)(?P<amount>y)'\nmore = 'z'\n",
            "needs a group named narration",
        ),
        ("[importer.pdf]\nrow = '('\n", "`row`"),
        (
            "[importer.pdf]\nrow = '(?P<date>x)(?P<amount>y)'\nclosing = '(?P<date>x)'\n",
            "needs a group named amount",
        ),
    ];
    for (rest, want) in cases {
        let got = Config::parse(&format!("{base}{rest}"));
        assert!(
            got.as_ref().is_err_and(|e| e.contains(want)),
            "{rest}: {got:?}"
        );
    }
}
