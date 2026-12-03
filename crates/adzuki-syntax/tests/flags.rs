//! `is_flag` agrees with the parser: a transaction parses with exactly the flags it accepts.

use adzuki_core::FileId;

#[test]
fn is_flag_is_what_parses() {
    for c in (0x21u8..0x7f).map(char::from) {
        if c == '"' || c == ';' {
            continue;
        }
        let src = format!("2024-01-01 {c} \"N\"\n  Assets:A  1 EUR\n");
        let p = adzuki_syntax::parse(FileId(0), "x", &src);
        let parses = p.errors.is_empty() && p.directives.len() == 1;
        assert_eq!(adzuki_syntax::is_flag(c), parses, "{c:?}");
    }
}
