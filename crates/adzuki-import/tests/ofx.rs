//! What `oracle/ofx_diff.py` can't compare: files ofxtools reads by its own rules and adzuki refuses (deviation 31),
//! and the configuration.

use adzuki_import::{Config, ofx};

fn importer() -> Config {
    Config::parse(
        "[[importer]]\nname = \"o\"\nformat = \"ofx\"\nfiles = \"*.ofx\"\naccount = \"Assets:Bank\"\n\
         accounts = { \"7\" = \"Assets:Bank:Seven\" }\n",
    )
    .unwrap()
}

const HEAD: &str = "OFXHEADER:100\nDATA:OFXSGML\nVERSION:102\nENCODING:USASCII\nCHARSET:1252\n\n";

fn statement(body: &str) -> String {
    format!(
        "{HEAD}<OFX><BANKMSGSRSV1><STMTTRNRS><STMTRS><CURDEF>EUR<BANKACCTFROM><ACCTID>7</BANKACCTFROM>\
         {body}<LEDGERBAL><BALAMT>5.00<DTASOF>20240131</LEDGERBAL></STMTRS></STMTTRNRS></BANKMSGSRSV1></OFX>"
    )
}

#[test]
fn a_statement_reads() {
    let c = importer();
    let text = statement(
        "<BANKTRANLIST><STMTTRN><TRNTYPE>DEBIT<DTPOSTED>20240102235959[-5:EST]<TRNAMT>-1,50<FITID>1\
         <NAME>Caf&eacute; &amp; Co<MEMO>tea</STMTTRN></BANKTRANLIST>",
    );
    let got = ofx::extract(&c.importers[0], "/s.ofx", text.as_bytes()).unwrap();
    let printed: Vec<String> = got
        .iter()
        .map(|d| adzuki_edit::print::entry(d, false))
        .collect();
    assert_eq!(printed.len(), 2);
    // the date as written, whatever the zone; an entity OFX doesn't define is kept as it is
    assert!(
        printed[0].starts_with("2024-01-02 * \"Caf&eacute; & Co\" \"tea\"\n  Assets:Bank:Seven"),
        "{}",
        printed[0]
    );
    assert!(printed[0].contains("-1.50 EUR"), "{}", printed[0]);
    // the balance the day after DTASOF
    assert!(printed[1].starts_with("2024-02-01 balance Assets:Bank:Seven"));
}

#[test]
fn a_file_whose_structure_is_wrong_is_refused() {
    let c = importer();
    let i = &c.importers[0];
    let bad = [
        // an aggregate never closed
        statement(
            "<BANKTRANLIST><STMTTRN><TRNTYPE>DEBIT<DTPOSTED>20240102<TRNAMT>1</BANKTRANLIST>",
        ),
        // closed out of order
        statement("<BANKTRANLIST><STMTTRN><TRNTYPE>DEBIT</BANKTRANLIST></STMTTRN>"),
        // text outside a value
        statement("stray<BANKTRANLIST></BANKTRANLIST>"),
        // no header, no XML declaration
        "<OFX></OFX>".to_owned(),
        // a charset ofxtools doesn't know
        statement("").replace("CHARSET:1252", "CHARSET:8859-15"),
        // a byte cp1252 leaves undefined
        format!("{}\u{81}", statement("")),
    ];
    for text in bad {
        assert!(
            ofx::extract(i, "/s.ofx", text.as_bytes()).is_err(),
            "read: {text:?}"
        );
    }
}

#[test]
fn the_configuration_says_what_each_format_needs() {
    let base = "[[importer]]\nname = \"x\"\nfiles = \"*\"\naccount = \"Assets:A\"\n";
    let cases = [
        ("currency = \"EUR\"\n", "needs `columns`"),
        (
            "[importer.columns]\ndate = { column = 0 }\namount = { column = 1 }\nnarration = 2\n",
            "needs `currency`",
        ),
        (
            "format = \"ofx\"\n[importer.columns]\ndate = { column = 0 }\namount = { column = 1 }\nnarration = 2\n",
            "only a CSV or XLSX importer",
        ),
        (
            "currency = \"EUR\"\naccounts = { \"1\" = \"Assets:B\" }\n[importer.columns]\ndate = { column = 0 }\namount = { column = 1 }\nnarration = 2\n",
            "is for OFX, QIF and camt.053",
        ),
    ];
    for (rest, want) in cases {
        let got = Config::parse(&format!("{base}{rest}"));
        assert!(
            got.as_ref().is_err_and(|e| e.contains(want)),
            "{rest}: {got:?}"
        );
    }
    assert!(Config::parse(&format!("{base}format = \"ofx\"\n")).is_ok());
}
