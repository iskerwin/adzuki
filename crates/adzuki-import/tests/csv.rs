//! What `oracle/import_diff.py` can't compare: where adzuki parts from beangulp.

use adzuki_import::{Config, csv};

fn importer() -> Config {
    Config::parse(
        "[[importer]]\nname = \"n\"\nfiles = \"*.csv\"\naccount = \"Assets:A\"\ncurrency = \"EUR\"\n\
         [importer.columns]\ndate = { column = \"D\" }\namount = { column = \"A\" }\nnarration = \"N\"\n",
    )
    .unwrap()
}

#[test]
fn a_cell_beancount_cannot_read_stops_the_file() {
    // deviation 29: beangulp would print `2024-01-01 x "n"` or `#my tag`, which don't parse
    let c = Config::parse(
        "[[importer]]\nname = \"n\"\nfiles = \"*.csv\"\naccount = \"Assets:A\"\ncurrency = \"EUR\"\n\
         [importer.columns]\ndate = { column = \"D\" }\namount = { column = \"A\" }\nnarration = \"N\"\n\
         flag = \"F\"\ntag = \"T\"\naccount = \"C\"\ncurrency = \"U\"\n",
    )
    .unwrap();
    let cases = [
        ("*,trip,Assets:B,EUR", true),
        ("P,,Assets:B,GBP", true),
        ("x,,Assets:B,EUR", false),
        (",,Assets:B,EUR", false),
        ("**,,Assets:B,EUR", false),
        ("*,my tag,Assets:B,EUR", false),
        ("*,,assets:b,EUR", false),
        ("*,,,EUR", false),
        ("*,,Assets:B,eur", false),
    ];
    for (cells, ok) in cases {
        let text = format!("D,A,N,F,T,C,U\n2024-01-01,1.00,n,{cells}\n");
        let got = csv::extract(&c.importers[0], "/s.csv", text.as_bytes());
        assert_eq!(got.is_ok(), ok, "{cells:?}: {got:?}");
    }
}

#[test]
fn order_is_inferred_per_file() {
    // deviation 28: beangulp keeps the first file's inferred order on the importer
    let c = importer();
    let i = &c.importers[0];
    let up = csv::extract(i, "/a.csv", b"D,A,N\n2024-01-01,1,a\n2024-01-02,2,b\n").unwrap();
    let down = csv::extract(i, "/b.csv", b"D,A,N\n2024-01-02,2,b\n2024-01-01,1,a\n").unwrap();
    let lines =
        |e: &[adzuki_core::data::Directive]| e.iter().map(|d| d.meta.line).collect::<Vec<_>>();
    assert_eq!(lines(&up), [2, 3]);
    assert_eq!(lines(&down), [3, 2]);
}
