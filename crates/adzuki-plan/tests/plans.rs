//! What a plan directive can say wrongly, and that a suggestion, pasted, is a plan that covers what it was made from.
//! (Days, states, forecasts and goals are checked against an independent reading by `oracle/plan_diff.py`.)

use adzuki_core::Date;
use adzuki_engine::{FsSource, Overlay, Parsed, Stage, load};
use adzuki_plan::{Plans, occurrences, suggest};

fn ledger(text: &str) -> Parsed {
    let mut files = Overlay::new(FsSource);
    files.set("/nowhere/main.beancount", text);
    load("/nowhere/main.beancount", &files, Stage::Full)
}

fn plans(l: &Parsed) -> Plans {
    Plans::new(l.directives.iter().map(|d| &**d), "Expenses")
}

fn on(y: i64, m: i64, d: i64) -> Date {
    Date::new(y, m, d).unwrap()
}

#[test]
fn what_is_wrong_is_told() {
    let cases = [
        (
            r#"custom "recurring" "R" "monthly" Assets:A -1 USD"#,
            "not `custom \"recurring\"",
        ),
        (
            r#"custom "recurring" "R" "monthly" -1 USD Assets:A Assets:B"#,
            "not `custom \"recurring\"",
        ),
        (
            r#"custom "recurring" "R" "fortnightly" Assets:A -1 USD Assets:B"#,
            "\"fortnightly\" is not",
        ),
        (
            r#"custom "recurring" "R" "monthly" Assets:A Assets:B"#,
            "more than one account without",
        ),
        (
            r#"custom "recurring" "R" "monthly" Assets:A -1 USD Assets:B 2 USD"#,
            "sum to zero: 1 USD left",
        ),
        (
            "custom \"recurring\" \"R\" \"monthly\" Assets:A -1 USD Assets:B\n  every: 0",
            "whole number",
        ),
        (
            "custom \"recurring\" \"R\" \"monthly\" Assets:A -1 USD Assets:B\n  every: 1.5",
            "whole number",
        ),
        (
            "custom \"recurring\" \"R\" \"monthly\" Assets:A -1 USD Assets:B\n  until: \"June\"",
            "`until` takes a date",
        ),
        (
            r#"custom "recurring-skip" "Nobody""#,
            "no recurring \"Nobody\"",
        ),
        (
            r#"custom "goal" "G" Assets:A 5 USD"#,
            "not `custom \"goal\"",
        ),
    ];
    for (text, message) in cases {
        let l = ledger(&format!("2026-01-01 {text}\n"));
        assert_eq!(l.errors.len(), 0, "{text}: {:?}", l.errors);
        let p = plans(&l);
        assert_eq!(p.problems.len(), 1, "{text}");
        let told = p.problems[0].kind.to_string();
        assert!(told.contains(message), "{text}: {told}");
        assert!(p.rules.is_empty() && p.goals.is_empty(), "{text}");
    }
}

#[test]
fn a_whole_every_may_have_a_point() {
    let l = ledger(
        "2026-01-01 custom \"recurring\" \"R\" \"weekly\" Assets:A -1 USD Assets:B\n  every: 2.0\n",
    );
    let p = plans(&l);
    assert_eq!((p.problems.len(), p.rules[0].every.n), (0, 2));
}

#[test]
fn the_end_of_the_month_stays_the_end() {
    let l = ledger("2027-01-31 custom \"recurring\" \"R\" \"monthly\" Assets:A -1 USD Assets:B\n");
    let p = plans(&l);
    let days: Vec<Date> = p.rules[0].dates(on(2027, 4, 30)).collect();
    assert_eq!(
        days,
        [
            on(2027, 1, 31),
            on(2027, 2, 28),
            on(2027, 3, 31),
            on(2027, 4, 30)
        ]
    );
}

#[test]
fn a_suggestion_pasted_is_a_plan() {
    let mut text = String::from(
        "2026-01-01 open Assets:A\n2026-01-01 open Expenses:B\n2026-01-01 open Expenses:C\n",
    );
    // rent on the last of the month, a bill that varies, an entry split in three, and lunches at no interval
    for (d, n) in [("01-31", 1), ("02-28", 2), ("03-31", 3), ("04-30", 4)] {
        text.push_str(&format!(
            "2026-{d} * \"Say \\\"Rent\\\"\" \"Flat\"\n  Assets:A  -900.00 USD\n  Expenses:B\n\
             2026-{d} * \"Power\"\n  Assets:A  -5{n}.10 USD\n  Expenses:B\n\
             2026-{d} * \"Split\"\n  Assets:A  -9.00 USD\n  Expenses:B  4.00 USD\n  Expenses:C  5.00 USD\n"
        ));
    }
    for d in ["02-01", "02-03", "02-20", "04-01", "04-29"] {
        text.push_str(&format!(
            "2026-{d} * \"Lunch\"\n  Assets:A  -9.00 USD\n  Expenses:C\n"
        ));
    }
    let l = ledger(&text);
    assert!(l.errors.is_empty(), "{:?}", l.errors);
    let (p, today) = (plans(&l), on(2026, 5, 2));
    let found = suggest(&p, &l.directives, &[], today);
    let names: Vec<_> = found
        .iter()
        .map(|s| (s.name.as_str(), s.first, s.varies))
        .collect();
    let next = on(2026, 5, 31);
    assert_eq!(
        names,
        [
            ("Flat", next, false),
            ("Power", next, true),
            ("Split", next, false)
        ]
    );

    for s in &found {
        text.push_str(&s.directive());
    }
    // planned from the next one on, they are not suggested again
    let l = ledger(&text);
    assert_eq!(suggest(&plans(&l), &l.directives, &[], today), []);
    // one more of each: it answers for the plan's first, and nothing is suggested again
    text.push_str(
        "2026-05-30 * \"Say \\\"Rent\\\"\" \"June\"\n  Assets:A  -900.00 USD\n  Expenses:B\n\
         2026-05-30 * \"Power\"\n  Assets:A  -61.00 USD\n  Expenses:B\n\
         2026-05-30 * \"Split\"\n  Assets:A  -9.00 USD\n  Expenses:B  4.00 USD\n  Expenses:C  5.00 USD\n",
    );
    let l = ledger(&text);
    let (p, today) = (plans(&l), on(2026, 6, 1));
    assert!(
        l.errors.is_empty() && p.problems.is_empty(),
        "{:?} {:?}",
        l.errors,
        p.problems
    );
    let seen = occurrences(&p, &l.directives, today, today);
    assert_eq!(seen.len(), 3);
    assert!(seen.iter().all(|o| !o.open()), "{seen:?}");
    assert_eq!(suggest(&p, &l.directives, &seen, today), []);
}

#[test]
fn what_was_bought_before_is_not_of_it() {
    let mut text = String::from("2020-01-01 open Assets:A\n2020-01-01 open Expenses:B\n");
    // the same shop two years before, and once at another price
    for (d, n) in [
        ("2024-03-05", "20.00"),
        ("2025-12-05", "90.00"),
        ("2026-01-05", "18.00"),
        ("2026-02-05", "20.00"),
        ("2026-03-05", "20.00"),
        ("2026-04-05", "20.00"),
        ("2026-05-05", "20.00"),
        ("2026-06-05", "20.00"),
        ("2026-07-05", "20.00"),
        ("2026-08-05", "20.00"),
    ] {
        text.push_str(&format!(
            "{d} * \"Shop\" \"x\"\n  Assets:A  -{n} USD\n  Expenses:B\n"
        ));
    }
    let l = ledger(&text);
    let found = suggest(&plans(&l), &l.directives, &[], on(2026, 8, 20));
    assert_eq!(found.len(), 1);
    let first = l.directives[found[0].at[0]].date;
    assert_eq!((found[0].at.len(), first), (8, on(2026, 1, 5)));
}

#[test]
fn every_missed_day_of_a_subscription_is_due() {
    let l = ledger(
        "2020-01-01 open Assets:Bank\n2020-01-01 open Expenses:Sub\n\
         2026-01-10 custom \"subscription\" \"Tunes\" \"monthly\" 30.00 USD\n  account: \"Expenses:Sub\"\n  funding: \"Assets:Bank\"\n  link: \"sub-tunes\"\n\
         2026-01-10 * \"Shop\" \"Tunes\" ^sub-tunes\n  Expenses:Sub  30.00 USD\n  Assets:Bank\n",
    );
    let p = plans(&l);
    let today = on(2026, 5, 15);
    let due: Vec<Date> = occurrences(&p, &l.directives, today, today)
        .iter()
        .filter(|o| o.state == adzuki_plan::State::Due)
        .map(|o| o.date)
        .collect();
    assert_eq!(
        due,
        [
            on(2026, 2, 10),
            on(2026, 3, 10),
            on(2026, 4, 10),
            on(2026, 5, 10)
        ]
    );
}
