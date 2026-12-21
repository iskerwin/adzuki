//! A camt.053.001.08 statement in a bank's layout (fictional): what `oracle/camt_diff.py` generates in pieces, read
//! whole, printed as `tests/camt/statement.bean` (checked by hand: the pending entry and the opening balance left
//! out, the debit negative, the creditor the payee of a debit, two remittance lines joined, the date-time's date, the
//! value date where no booking date, a batch with no payee, the closing balance the day after).

use std::path::Path;

use adzuki_import::{Config, deduplicate, extract, print};

#[test]
fn a_statement_prints_as_recorded() {
    let dir = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/camt"));
    let c = Config::parse(
        "[[importer]]\nname = \"camt\"\nformat = \"camt053\"\nfiles = \"*.xml\"\naccount = \"Assets:Other\"\n\
         accounts = { \"DE00123456780000000001\" = \"Assets:Fict:Giro\" }\n",
    )
    .unwrap();
    let i = &c.importers[0];
    let bytes = std::fs::read(dir.join("statement.xml")).unwrap();
    let entries = extract(i, "statement.xml", &bytes).unwrap();
    let got = print(&deduplicate(
        vec![("statement.xml".into(), i.account.clone(), entries)],
        &[],
    ));
    assert_eq!(
        got,
        std::fs::read_to_string(dir.join("statement.bean")).unwrap()
    );
}

#[test]
fn what_stops_a_file() {
    let c = Config::parse(
        "[[importer]]\nname = \"camt\"\nformat = \"camt053\"\nfiles = \"*.xml\"\naccount = \"Assets:Other\"\n",
    )
    .unwrap();
    let i = &c.importers[0];
    let stmt = |ntry: &str| {
        format!(
            "<Document xmlns=\"urn:iso:std:iso:20022:tech:xsd:camt.053.001.02\"><BkToCstmrStmt><Stmt>\
             <Acct><Id><IBAN>X1</IBAN></Id></Acct><Ntry>{ntry}</Ntry></Stmt></BkToCstmrStmt></Document>"
        )
    };
    let cases = [
        stmt(
            "<Amt Ccy=\"EUR\">1,5</Amt><CdtDbtInd>CRDT</CdtDbtInd><Sts>BOOK</Sts><BookgDt><Dt>2024-01-01</Dt></BookgDt>",
        ),
        stmt(
            "<Amt>1</Amt><CdtDbtInd>CRDT</CdtDbtInd><Sts>BOOK</Sts><BookgDt><Dt>2024-01-01</Dt></BookgDt>",
        ),
        stmt(
            "<Amt Ccy=\"EUR\">1</Amt><CdtDbtInd>CR</CdtDbtInd><Sts>BOOK</Sts><BookgDt><Dt>2024-01-01</Dt></BookgDt>",
        ),
        stmt("<Amt Ccy=\"EUR\">1</Amt><CdtDbtInd>CRDT</CdtDbtInd><Sts>BOOK</Sts>"),
        stmt(
            "<Amt Ccy=\"EUR\">1</Amt><CdtDbtInd>CRDT</CdtDbtInd><Sts>BOOK</Sts><BookgDt><Dt>01.01.2024</Dt></BookgDt>",
        ),
        stmt("<Amt Ccy=\"EUR\">1</Amt>").replace("<Acct><Id><IBAN>X1</IBAN></Id></Acct>", ""),
        "<Document><Other/></Document>".to_owned(),
        "<Document><BkToCstmrStmt>".to_owned(),
    ];
    for text in cases {
        assert!(
            extract(i, "s.xml", text.as_bytes()).is_err(),
            "read: {text}"
        );
    }
    // a pending entry isn't read, so its breakage doesn't stop the file
    let pending = stmt("<Amt>x</Amt><Sts>PDNG</Sts>");
    assert!(extract(i, "s.xml", pending.as_bytes()).unwrap().is_empty());
}
