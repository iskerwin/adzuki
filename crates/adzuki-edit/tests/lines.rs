//! The edits are applied to whatever a file has become, at every start of the app: none may panic, and one that
//! changes nothing leaves the text as it was.

use adzuki_edit::lines::{LineEdit, count_account, count_payee, edit_lines};
use proptest::prelude::*;

const PIECES: &[&str] = &[
    "\n",
    "\r\n",
    "\r",
    "\u{2028}",
    "\u{85}",
    " ",
    "\t",
    "\u{feff}",
    "\u{3000}",
    "\u{200b}",
    "\"",
    "\\",
    "\\\"",
    ";",
    ":",
    "/",
    "-",
    "^a",
    "#b",
    "2026-02-03",
    "2026-02-03 ",
    "2026-02-03\u{3000}",
    "2026-02-03银",
    "2026-02-0é",
    "２０２６-02-03 ",
    " * ",
    " txn ",
    " ! ",
    "\"caf\u{e9}\"",
    "\"cafe\u{301}\"",
    "\u{301}",
    " balance ",
    " balance  ",
    "Assets:Bank",
    "Assets",
    "CNY",
    " 1 CNY",
    "  payee: ",
    "\tpayee:",
    "include \"a/b.bean\"",
    "include",
    "银行",
    "😀",
];

fn text() -> impl Strategy<Value = String> {
    let piece = prop_oneof![
        8 => prop::sample::select(PIECES).prop_map(str::to_owned),
        1 => any::<String>(),
    ];
    prop::collection::vec(piece, 0..24).prop_map(|v| v.concat())
}

fn edit() -> impl Strategy<Value = LineEdit> {
    let at = || prop::option::of(prop_oneof![0..6u32, Just(u32::MAX)]);
    let some = prop::option::of(text());
    prop_oneof![
        (text(), text()).prop_map(|(entry, date)| LineEdit::Insert { entry, date }),
        (text(), at()).prop_map(|(old, at)| LineEdit::Remove { old, at }),
        (text(), text(), at()).prop_map(|(old, new, at)| LineEdit::Replace { old, new, at }),
        text().prop_map(|line| LineEdit::RemoveLine { line }),
        (text(), at(), text()).prop_map(|(header, at, add)| LineEdit::Mark { header, at, add }),
        text().prop_map(|line| LineEdit::Include { line }),
        (text(), text(), text(), some).prop_map(|(line, date, account, replacing)| {
            LineEdit::Balance {
                line,
                date,
                account,
                replacing,
            }
        }),
        (text(), text()).prop_map(|(from, to)| LineEdit::RenameAccount { from, to }),
        (text(), text()).prop_map(|(from, to)| LineEdit::RenamePayee { from, to }),
    ]
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(20_000))]

    #[test]
    fn no_edit_panics(t in text(), e in edit()) {
        let _ = edit_lines(&t, &e);
    }

    /// edits made of the text itself, so that they find something
    #[test]
    fn no_edit_of_what_is_there_panics(t in text(), a in 0..40usize, b in 0..40usize, at in prop::option::of(0..6u32), new in text()) {
        let cs: Vec<char> = t.chars().collect();
        let (a, b) = (a.min(b).min(cs.len()), a.max(b).min(cs.len()));
        let part: String = cs[a..b].iter().collect();
        for e in [
            LineEdit::Remove { old: part.clone(), at },
            LineEdit::Replace { old: part.clone(), new: new.clone(), at },
            LineEdit::RemoveLine { line: part.clone() },
            LineEdit::Mark { header: part.clone(), at, add: new.clone() },
            LineEdit::Balance { line: new.clone(), date: "2026-02-03".into(), account: part.clone(), replacing: Some("CNY".into()) },
        ] {
            let _ = edit_lines(&t, &e);
        }
        let account = LineEdit::RenameAccount { from: part.clone(), to: new.clone() };
        let payee = LineEdit::RenamePayee { from: part.clone(), to: new };
        let (n, m) = (count_account(&t, &part), count_payee(&t, &part));
        if n == 0 {
            prop_assert_eq!(edit_lines(&t, &account), Some(t.clone()));
        }
        if m == 0 {
            prop_assert_eq!(edit_lines(&t, &payee), Some(t.clone()));
        }
    }
}
