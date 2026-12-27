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

#[test]
fn amounts_in_two_columns_and_by_a_word() {
    let head = "[[importer]]\nname = \"x\"\nfiles = \"*\"\naccount = \"Assets:Bank\"\ncurrency = \"EUR\"\nskip_undated = true\n[importer.columns]\ndate = { column = \"Day\" }\nnarration = \"Text\"\n";
    let read = |columns: &str, text: &str| {
        let c = adzuki_import::Config::parse(&format!("{head}{columns}")).unwrap();
        let all = adzuki_import::extract(&c.importers[0], "x.csv", text.as_bytes()).unwrap();
        let amounts = all.iter().map(|d| match &d.kind {
            adzuki_core::data::Kind::Transaction { postings, .. } => postings[0]
                .units
                .as_ref()
                .unwrap()
                .number
                .as_option()
                .unwrap()
                .to_string(),
            _ => String::new(),
        });
        amounts.collect::<Vec<_>>()
    };
    let two = "out = { column = \"Out\" }\nin = { column = \"In\" }\n";
    let rows = "Day,Text,Out,In\n2026-01-01,a,2.50,\n2026-01-02,b,,3\n2026-01-03,c,0.00,4\n2026-01-04,opening,,\nTotal,,2.50,7\n";
    assert_eq!(read(two, rows), ["-2.50", "3", "4"]);
    let word = "amount = { column = \"Sum\" }\ndirection = { column = \"Type\", out = [\"DR\"], in = [\"CR\"] }\n";
    let rows =
        "Day,Text,Sum,Type\n2026-01-01,a,2.50,DR\n2026-01-02,b,3,CR\n2026-01-03,c,4,failed\n";
    assert_eq!(read(word, rows), ["-2.50", "3"]);
    let both = format!("{head}amount = {{ column = 2 }}\n{two}");
    assert!(adzuki_import::Config::parse(&both).is_err());
    let neither = format!("{head}payee = \"Text\"\n");
    assert!(adzuki_import::Config::parse(&neither).is_err());
}
