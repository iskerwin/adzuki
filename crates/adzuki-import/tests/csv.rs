//! What `oracle/import_diff.py` can't compare: where adzuki parts from beangulp.

use adzuki_import::{Config, csv};

fn importer(flag_column: bool) -> Config {
    let flag = if flag_column { "flag = \"F\"\n" } else { "" };
    Config::parse(&format!(
        "[[importer]]\nname = \"n\"\nfiles = \"*.csv\"\naccount = \"Assets:A\"\ncurrency = \"EUR\"\n\
         [importer.columns]\ndate = {{ column = \"D\" }}\namount = {{ column = \"A\" }}\nnarration = \"N\"\n{flag}"
    ))
    .unwrap()
}

#[test]
fn a_flag_beancount_cannot_read_stops_the_file() {
    // deviation 29: beangulp would print `2024-01-01 x "n"`, which doesn't parse
    let c = importer(true);
    for (cell, ok) in [
        ("*", true),
        ("!", true),
        ("P", true),
        ("x", false),
        ("", false),
        ("**", false),
    ] {
        let text = format!("D,A,N,F\n2024-01-01,1.00,n,{cell}\n");
        let got = csv::extract(&c.importers[0], "/s.csv", text.as_bytes());
        assert_eq!(got.is_ok(), ok, "{cell:?}: {got:?}");
    }
}

#[test]
fn order_is_inferred_per_file() {
    // deviation 28: beangulp keeps the first file's inferred order on the importer
    let c = importer(false);
    let i = &c.importers[0];
    let up = csv::extract(i, "/a.csv", b"D,A,N\n2024-01-01,1,a\n2024-01-02,2,b\n").unwrap();
    let down = csv::extract(i, "/b.csv", b"D,A,N\n2024-01-02,2,b\n2024-01-01,1,a\n").unwrap();
    let lines =
        |e: &[adzuki_core::data::Directive]| e.iter().map(|d| d.meta.line).collect::<Vec<_>>();
    assert_eq!(lines(&up), [2, 3]);
    assert_eq!(lines(&down), [3, 2]);
}
