//! QIF has no established reader to diff against, so fictional fixtures cover each field the format defines
//! (`src/qif.rs` says how each is read): `tests/qif/*.qif` must print as `tests/qif/*.bean`, checked by hand and with
//! Beancount (every entry balances but those left one posting on purpose: an unmapped category, no category).

use std::path::Path;

use adzuki_import::{Config, deduplicate, extract, print};

fn dir() -> &'static Path {
    Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/qif"))
}

fn config() -> Config {
    Config::parse(&std::fs::read_to_string(dir().join("import.toml")).unwrap()).unwrap()
}

fn run(name: &str, bytes: &[u8]) -> Result<String, String> {
    let c = config();
    let path = format!("{name}.qif");
    let i = c.identify(&path)?.expect("an importer");
    let entries = extract(i, &path, bytes)?;
    Ok(print(&deduplicate(
        vec![(path, i.account.clone(), entries)],
        &[],
    )))
}

#[test]
fn every_fixture_prints_as_recorded() {
    for name in ["bank", "multi", "dmy"] {
        let got = run(
            name,
            &std::fs::read(dir().join(format!("{name}.qif"))).unwrap(),
        )
        .unwrap();
        let want = std::fs::read_to_string(dir().join(format!("{name}.bean"))).unwrap();
        assert_eq!(got, want, "{name}");
    }
}

#[test]
fn what_stops_a_file() {
    let cases = [
        ("!Type:Invst\nD01/02/2024\nT1\n^\n", "investment"),
        ("!Type:Bank\nD01/02/2024\nT1\n", "not ended by ^"),
        (
            "!Type:Bank\nD01/02/2024\nT1\n!Type:Bank\n",
            "not ended by ^",
        ),
        ("!Type:Bank\nD01/02/2024\nT1\nZoops\n^\n", "not a QIF field"),
        ("!Type:Bank\nT1\n^\n", "no date"),
        ("!Type:Bank\nD01/02/2024\nPx\n^\n", "no amount"),
        ("!Type:Bank\nD01/02/24\nT1\n^\n", "not a date"),
        ("!Type:Bank\nD13/02/2024\nT1\n^\n", "not a date"),
        ("!Type:Bank\nD01/02/2024\nTone\n^\n", "not a number"),
        (
            "!Type:Bank\nD01/02/2024\nT-5\nSNowhere\n$-5\n^\n",
            "split's category has no account",
        ),
        (
            "!Type:Bank\nD01/02/2024\nT-5\nSHousing\n^\n",
            "split with no amount",
        ),
        ("!Type:Bank\nD01/02/2024\nT-5\n$-5\n^\n", "before any S"),
        ("D01/02/2024\nT1\n^\n", "before any ! header"),
        ("!Type:Stocks\n", "not a QIF section"),
        ("!Something\n", "not a QIF header"),
    ];
    for (text, want) in cases {
        let got = run("bank", text.as_bytes());
        assert!(
            got.as_ref().is_err_and(|e| e.contains(want)),
            "{text:?}: {got:?}"
        );
    }
}

#[test]
fn lists_and_autoswitch_name_no_account() {
    // a category list and an AutoSwitch account list are read past; the records after them stay the importer's
    let text = "!Option:AutoSwitch\n!Account\nNVisa\nTCCard\n^\n!Clear:AutoSwitch\n!Type:Class\nNHome\n^\n\
                !Type:Bank\nD01/02/2024\nT1\n^\n";
    let got = run("multi", text.as_bytes()).unwrap();
    assert!(got.contains("Assets:Fict:Unnamed  1 USD"), "{got}");
}

#[test]
fn the_configuration_keeps_qif_settings_to_qif() {
    let base = "[[importer]]\nname = \"x\"\nfiles = \"*\"\naccount = \"Assets:A\"\n";
    assert!(
        Config::parse(&format!("{base}format = \"qif\"\n"))
            .is_err_and(|e| e.contains("needs `currency`"))
    );
    assert!(
        Config::parse(&format!(
            "{base}format = \"qif\"\ncurrency = \"EUR\"\ndecimal = \";\"\n"
        ))
        .is_err()
    );
    assert!(
        Config::parse(&format!("{base}format = \"ofx\"\ndate_format = \"%d\"\n"))
            .is_err_and(|e| e.contains("are for QIF"))
    );
    assert!(
        Config::parse(&format!(
            "{base}format = \"qif\"\ncurrency = \"EUR\"\ndecimal = \",\"\n"
        ))
        .is_ok()
    );
}
