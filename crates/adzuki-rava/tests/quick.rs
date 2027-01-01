//! The form for money spent, earned and moved: each kind as it is written, to the letter, and what is refused.

use std::path::PathBuf;

use adzuki_core::Date;
use adzuki_diag::Lang;
use adzuki_rava::Rava;
use serde_json::{Value, json};

const LEDGER: &str = r#"option "operating_currency" "CNY"
2020-01-01 open Assets:Bank:Lotus:Cash CNY
2020-01-01 open Assets:Bank:Harbor:Savings HKD
2020-01-01 open Assets:Wallet
2020-01-01 open Assets:Claims CNY
2020-01-01 open Liabilities:CreditCard:Maple CNY
2020-01-01 open Expenses:Food:Lunch
2020-01-01 open Expenses:Food:Dinner
2020-01-01 open Expenses:Fee:Bank
2020-01-01 open Income:Pay
2020-01-01 open Income:Rewards
2020-01-01 open Equity:Start
2020-01-01 custom "adzuki-report" "claims" Assets:Claims
2020-01-01 custom "adzuki-report" "people" Assets:Friends
2021-06-01 custom "event" "trip" "A trip" 2021-06-10
2020-01-02 * "start"
  Assets:Bank:Lotus:Cash  9000.00 CNY
  Assets:Bank:Harbor:Savings  9000.00 HKD
  Assets:Wallet  500.00 CNY
  Equity:Start
2021-06-02 * "advance" ^float-20210602
  Assets:Bank:Lotus:Cash  300.00 CNY
  Assets:Claims  -300.00 CNY
2021-04-03 * "Noodles" "beef"
  Expenses:Food:Lunch  30.00 CNY
  Liabilities:CreditCard:Maple  -30.00 CNY
2021-05-03 * "Noodles" "beef"
  Expenses:Food:Lunch  30.00 CNY
  Liabilities:CreditCard:Maple  -30.00 CNY
2021-06-03 * "Noodles" "beef"
  Expenses:Food:Lunch  32.00 CNY
  Assets:Wallet  -32.00 CNY
"#;

struct Dir(PathBuf);

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn site(name: &str) -> (Dir, Rava) {
    let dir = std::env::temp_dir().join(format!("adzuki-quick-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let main = dir.join("main.beancount");
    std::fs::write(&main, LEDGER).unwrap();
    let today = Date::new(2021, 6, 15).unwrap();
    let main = main.to_str().unwrap().to_owned();
    (Dir(dir), Rava::new(&[main], Some(Lang::En), move || today))
}

fn add(r: &Rava, mut v: Value, more: Value) -> (u16, Value) {
    v["date"] = "2021-06-15".into();
    for (k, x) in more.as_object().unwrap() {
        v[k] = x.clone();
    }
    let said = r.post("/edit/add", r.token(), v.to_string().as_bytes(), "");
    let read = serde_json::from_slice(&said.body).unwrap();
    (said.status, read)
}

/// What would be written, its columns closed up. The ledger must take it without errors.
fn text(r: &Rava, v: Value, more: Value) -> String {
    let (status, said) = add(r, v, more);
    assert_eq!(status, 200, "{said}");
    assert_eq!(said["errors"], json!([]), "{said}");
    let text = said["text"].as_str().unwrap();
    let closed = |l: &str| {
        let lead = l.len() - l.trim_start().len();
        let words: Vec<&str> = l.split_whitespace().collect();
        format!("{}{}\n", &l[..lead], words.join(" "))
    };
    text.lines().map(closed).collect()
}

fn lunch() -> Value {
    json!({"kind": "expense", "look": true, "sum": "30", "currency": "CNY", "category": "Expenses:Food:Lunch",
        "from": "Assets:Bank:Lotus:Cash", "payee": "Noodles", "narration": "beef"})
}

fn moved(to: &str) -> Value {
    json!({"kind": "transfer", "look": true, "sum": "1000", "currency": "CNY", "from": "Assets:Bank:Lotus:Cash", "to": to})
}

const HEAD: &str = "2021-06-15 * \"Noodles\" \"beef\"";

#[test]
fn spent_and_earned() {
    let (_d, r) = site("spent");
    assert_eq!(
        text(&r, lunch(), json!({})),
        format!("{HEAD}\n  Expenses:Food:Lunch 30.00 CNY\n  Assets:Bank:Lotus:Cash -30.00 CNY\n")
    );
    // a sum is rounded once, at the end
    let sum = json!({"sum": "10÷3×2+1,000", "marks": "#a ^b #a", "flag": "!"});
    assert_eq!(
        text(&r, lunch(), sum),
        "2021-06-15 ! \"Noodles\" \"beef\" #a ^b\n  Expenses:Food:Lunch 1006.67 CNY\n  Assets:Bank:Lotus:Cash -1006.67 CNY\n"
    );
    // a number alone is written as it was typed
    for n in ["12.345", "0.0015"] {
        assert!(text(&r, lunch(), json!({"sum": n})).contains(&format!("Lunch {n} CNY\n")));
    }
    let pay = json!({"kind": "income", "category": "Income:Pay", "payee": "", "narration": "June"});
    assert_eq!(
        text(&r, lunch(), pay.clone()),
        "2021-06-15 * \"June\"\n  Income:Pay -30.00 CNY\n  Assets:Bank:Lotus:Cash 30.00 CNY\n"
    );
    // what income would leave out is refused, not dropped unseen
    for more in [
        json!({"discount": "5"}),
        json!({"fee": "1"}),
        json!({"claim": "own"}),
        json!({"shares": [{"name": "Ann"}]}),
        json!({"funds": [{"account": "Assets:Wallet", "amount": "5"}]}),
    ] {
        let mut v = pay.clone();
        for (k, x) in more.as_object().unwrap() {
            v[k] = x.clone();
        }
        assert_eq!(add(&r, lunch(), v).0, 400, "{more}");
    }
    // in one currency, what arrives is what was sent, and what was paid is the bill
    let moved_less = json!({"kind": "transfer", "sum": "100", "currency": "CNY", "from": "Assets:Bank:Lotus:Cash", "to": "Assets:Wallet", "received": "99"});
    assert_eq!(add(&r, lunch(), moved_less).0, 400);
    assert_eq!(add(&r, lunch(), json!({"received": "29"})).0, 400);
    assert_eq!(add(&r, lunch(), json!({"rate": "7.1"})).0, 400);
}

#[test]
fn paid_in_another_currency() {
    let (_d, r) = site("crossed");
    let on = |more: Value| {
        let mut v = lunch();
        v["from"] = "Assets:Bank:Harbor:Savings".into();
        text(&r, v, more)
    };
    let want = |rest: &str, paid: &str| {
        format!("{HEAD}\n  Expenses:Food:Lunch {rest}\n  Assets:Bank:Harbor:Savings {paid} HKD\n")
    };
    // the price of one, as long as it comes to what was paid
    assert_eq!(
        on(json!({"received": "33"})),
        want("30.00 CNY @ 1.10000 HKD", "-33.00")
    );
    assert_eq!(
        on(json!({"sum": "99999.99", "received": "14000.03"})),
        want("99999.99 CNY @@ 14000.03 HKD", "-14000.03")
    );
    assert_eq!(
        on(json!({"rate": "1.17912"})),
        want("30.00 CNY @ 1.17912 HKD", "-35.37")
    );
    let mut v = lunch();
    v["from"] = "Assets:Bank:Harbor:Savings".into();
    let (status, said) = add(&r, v, json!({}));
    assert_eq!(status, 400);
    assert!(said["error"].as_str().unwrap().ends_with("HKD"), "{said}");
}

#[test]
fn in_parts() {
    let (_d, r) = site("parts");
    let parts = json!({"sum": "100", "funds": [{"account": "Assets:Wallet", "amount": "40"}, {"account": "", "amount": ""}],
        "discount": "5", "discount_account": "Income:Rewards"});
    assert_eq!(
        text(&r, lunch(), parts),
        format!(
            "{HEAD}\n  Expenses:Food:Lunch 100.00 CNY\n  Income:Rewards -5.00 CNY\n  Assets:Bank:Lotus:Cash -55.00 CNY\n  Assets:Wallet -40.00 CNY\n"
        )
    );
    // the one who paid takes the odd cents, and the account for others is opened with the first
    let shares = json!({"sum": "100", "shares": [{"name": "Ann"}, {"name": "Bo \"B\""}]});
    assert_eq!(
        text(&r, lunch(), shares),
        format!(
            "2021-06-15 open Assets:Friends\n\n{HEAD}\n  Expenses:Food:Lunch 33.34 CNY\n  Assets:Friends 33.33 CNY\n    person: \"Ann\"\n  Assets:Friends 33.33 CNY\n    person: \"Bo \\\"B\\\"\"\n  Assets:Bank:Lotus:Cash -100.00 CNY\n"
        )
    );
    // one share said, the rest even; none of it one's own
    let all = json!({"sum": "100", "shares": [{"name": "Ann", "amount": "40"}, {"name": "Bo", "amount": "60"}]});
    assert!(!text(&r, lunch(), all).contains("Lunch"));
    let some = json!({"sum": "100", "shares": [{"name": "Ann", "amount": "40"}, {"name": "Bo"}]});
    assert!(text(&r, lunch(), some).contains("Lunch 30.00 CNY"));
    // a comma that groups no thousands isn't dropped: 1,2 isn't twelve
    assert_eq!(add(&r, lunch(), json!({"sum": "1,2"})).0, 400);
    assert!(text(&r, lunch(), json!({"sum": "1,200"})).contains("Lunch 1200.00 CNY"));
    // the odd cents go round, so no one pays more than a cent over another
    let odd = json!({"sum": "2.99", "shares": [{"name": "Ann"}, {"name": "Bo"}, {"name": "Cy"}]});
    let t = text(&r, lunch(), odd);
    assert!(t.contains("Lunch 0.75 CNY"), "{t}");
    assert_eq!(t.matches("Assets:Friends 0.75 CNY").count(), 2, "{t}");
    assert_eq!(t.matches("Assets:Friends 0.74 CNY").count(), 1, "{t}");
    // one name, one person
    let twice = json!({"sum": "100", "shares": [{"name": "Ann"}, {"name": "Ann"}]});
    assert_eq!(add(&r, lunch(), twice).0, 400);
}

#[test]
fn claimed() {
    let (_d, r) = site("claimed");
    let own = json!({"claim": "own", "voucher": "发票"});
    let rows = "  Assets:Claims 30.00 CNY\n    category: \"Expenses:Food:Lunch\"\n";
    assert_eq!(
        text(&r, lunch(), own),
        format!(
            "{HEAD} #reimbursed\n{rows}    voucher: \"发票\"\n  Assets:Bank:Lotus:Cash -30.00 CNY\n"
        )
    );
    let float =
        json!({"claim": "float-20210602", "marks": "^float-20210602 #reimbursed", "category": ""});
    assert_eq!(
        text(&r, lunch(), float),
        format!(
            "{HEAD} #reimbursed ^float-20210602\n  Assets:Claims 30.00 CNY\n  Assets:Bank:Lotus:Cash -30.00 CNY\n"
        )
    );
}

#[test]
fn moved_between_accounts() {
    let (_d, r) = site("moved");
    let go = |to: &str, more: Value| text(&r, moved(to), more);
    let bank = "Assets:Bank:Lotus:Cash";
    assert_eq!(
        go("Assets:Wallet", json!({})),
        format!(
            "2021-06-15 * \"Transfer\" \"Lotus -> Wallet\" #transfer\n  Assets:Wallet 1000.00 CNY\n  {bank} -1000.00 CNY\n"
        )
    );
    assert_eq!(
        go("Liabilities:CreditCard:Maple", json!({})),
        format!(
            "2021-06-15 * \"Maple Credit Card\" \"Repayment\"\n  Liabilities:CreditCard:Maple 1000.00 CNY\n  {bank} -1000.00 CNY\n"
        )
    );
    let harbor = "Assets:Bank:Harbor:Savings";
    let fx = "2021-06-15 * \"Harbor\" \"Lotus -> Savings\" #fx #x\n  exchange_rate: \"1 CNY = 1.10000 HKD\"\n";
    assert_eq!(
        go(harbor, json!({"received": "1100", "marks": "#transfer #x"})),
        format!("{fx}  {harbor} 1100.00 HKD @@ 1000.00 CNY\n  {bank} -1000.00 CNY\n")
    );
    // the ways to pay a fee
    let head = "2021-06-15 * \"Transfer\" \"Lotus -> Wallet\" #transfer\n";
    let fee = "  Expenses:Fee:Bank 5.00 CNY\n";
    for (more, want) in [
        (
            json!({"fee": "5"}),
            format!("{head}{fee}  Assets:Wallet 1000.00 CNY\n  {bank} -1005.00 CNY\n"),
        ),
        (
            json!({"fee": "5", "fee_mode": "included"}),
            format!(
                "{head}  fee_mode: \"included\"\n{fee}  Assets:Wallet 995.00 CNY\n  {bank} -1000.00 CNY\n"
            ),
        ),
        (
            json!({"fee": "5", "fee_mode": "deducted"}),
            format!(
                "{head}  fee_mode: \"deducted\"\n{fee}  Assets:Wallet 1000.00 CNY\n  {bank} -1000.00 CNY\n  Assets:Wallet -5.00 CNY\n"
            ),
        ),
        (
            json!({"fee": "5", "fee_mode": "separate", "fee_account": harbor}),
            format!(
                "{head}  fee_mode: \"separate\"\n  fee_account: \"{harbor}\"\n  Expenses:Fee:Bank 5.00 HKD\n  Assets:Wallet 1000.00 CNY\n  {bank} -1000.00 CNY\n  {harbor} -5.00 HKD\n"
            ),
        ),
    ] {
        assert_eq!(go("Assets:Wallet", more), want);
    }
    let spent = text(&r, lunch(), json!({"fee": "2"}));
    assert_eq!(
        spent,
        format!(
            "{HEAD}\n  Expenses:Food:Lunch 30.00 CNY\n  Expenses:Fee:Bank 2.00 CNY\n  {bank} -32.00 CNY\n"
        )
    );
}

#[test]
fn what_doesnt_add_up_is_refused() {
    let (_d, r) = site("refused");
    let share = json!([{"name": "Ann"}]);
    for more in [
        json!({"sum": ""}),
        json!({"sum": "0"}),
        json!({"sum": "5-9"}),
        json!({"sum": "1÷0"}),
        json!({"sum": "30 CNY\n2021-01-01 open Assets:X"}),
        json!({"category": ""}),
        json!({"category": "Expenses:Nothing"}),
        json!({"from": ""}),
        json!({"claim": "own", "shares": share}),
        json!({"claim": "own", "discount": "1", "discount_account": "Income:Rewards"}),
        json!({"claim": "own", "fee": "1"}),
        json!({"claim": "reimburse-x"}),
        json!({"claim": "float-x #y"}),
        json!({"shares": share, "fee": "1"}),
        json!({"shares": share, "discount": "1", "discount_account": "Income:Rewards"}),
        json!({"shares": [{"name": "Ann", "amount": "31"}]}),
        json!({"shares": [{"name": "Ann", "amount": "30"}, {"name": "Bo"}]}),
        json!({"shares": [{"amount": "3"}]}),
        json!({"discount": "30", "discount_account": "Income:Rewards"}),
        json!({"discount": "3", "discount_account": "Assets:Wallet"}),
        json!({"funds": [{"account": "Assets:Wallet", "amount": "31"}]}),
        json!({"funds": [{"account": "Assets:Wallet"}]}),
        json!({"funds": [{"account": "Assets:Bank:Lotus:Cash", "amount": "1"}]}),
        json!({"funds": [{"account": "Assets:Bank:Harbor:Savings", "amount": "1"}]}),
        json!({"fee": "1", "fee_mode": "separate"}),
    ] {
        let (status, said) = add(&r, lunch(), more.clone());
        assert_eq!(status, 400, "{more}: {said}");
        assert!(said["error"].as_str().is_some_and(|e| !e.is_empty()));
    }
    let bank = "Assets:Bank:Lotus:Cash";
    for (to, more) in [
        (bank, json!({})),
        ("Assets:Bank:Harbor:Savings", json!({})),
        (
            "Assets:Wallet",
            json!({"fee": "1000", "fee_mode": "included"}),
        ),
        (
            "Assets:Wallet",
            json!({"fee": "1 HKD", "fee_mode": "deducted"}),
        ),
    ] {
        assert_eq!(add(&r, moved(to), more.clone()).0, 400, "{to} {more}");
    }
}

#[test]
fn it_is_written_and_known_the_next_time() {
    let (d, r) = site("written");
    let mut v = lunch();
    v["look"] = false.into();
    let shares = json!({"sum": "100", "shares": [{"name": "Ann"}]});
    assert_eq!(add(&r, v, shares).0, 200);
    let now = std::fs::read_to_string(d.0.join("main.beancount")).unwrap();
    assert_eq!(now.matches("open Assets:Friends").count(), 1);
    assert_eq!(now.matches("person: \"Ann\"").count(), 1);
    let get = |p: &str| {
        let body = r.respond(p, "").body;
        String::from_utf8(body).unwrap()
    };
    assert!(get("/people/").contains("Ann"));
    let read = |p: &str| serde_json::from_str::<Value>(&get(p)).unwrap();
    // the last plain one: the split isn't
    let last = read("/last?kind=expense&payee=Noodles");
    assert_eq!(
        last,
        json!({"of": "Expenses:Food:Lunch", "own": "Assets:Wallet", "said": ["beef"]})
    );
    let last = read("/last?kind=income&payee=Noodles");
    assert_eq!(last, json!({"said": ["beef"]}));
    assert_eq!(read("/sum?of=10%2F3&in=CNY"), json!({"is": "3.33"}));
    for (path, ancestor) in [
        ("/add/", "'none'"),
        ("/add/?panel=1", "'self'"),
        ("/accounts/?panel=1", "'none'"),
    ] {
        let response = r.respond(path, "");
        assert!(response.headers().iter().any(|(name, policy)| {
            *name == "Content-Security-Policy"
                && policy.contains(&format!("frame-ancestors {ancestor}"))
                && policy.contains("script-src 'self'")
        }));
    }
    let page = get("/add/");
    for x in [
        "&#34;label&#34;:&#34;Noodles&#34;",
        "&#34;tag&#34;:&#34;trip&#34;",
        "float-20210602",
    ] {
        assert!(page.contains(x), "{x}");
    }
}

#[test]
fn petty_cash_a_top_up_and_a_person() {
    let (dir, r) = site("more");
    let float = json!({"look": true, "kind": "float", "from": "Assets:Bank:Lotus:Cash", "sum": "2000", "payee": "Acme Ltd. 公司"});
    let wrote = "2021-06-15 * \"Acme Ltd. 公司\" \"Petty cash received\" ^float-acme-ltd-20210615\n  Assets:Bank:Lotus:Cash 2000.00 CNY\n  Assets:Claims -2000.00 CNY\n";
    assert_eq!(text(&r, float.clone(), json!({})), wrote);
    let (status, said) = add(&r, float.clone(), json!({"payee": ""}));
    assert_eq!(
        (status, said["error"].as_str()),
        (400, Some("Say who handed it over"))
    );
    // a second one that day is another
    assert_eq!(add(&r, float.clone(), json!({"look": false})).0, 200);
    assert!(text(&r, float.clone(), json!({})).contains("^float-acme-ltd-20210615-2\n"));
    // without a name in letters, the day alone
    let day = text(&r, float, json!({"payee": "公司", "narration": "差旅"}));
    assert!(
        day.starts_with("2021-06-15 * \"公司\" \"差旅\" ^float-20210615\n"),
        "{day}"
    );

    // on top of a subscription only
    let main = dir.0.join("main.beancount");
    let more = "2021-01-01 custom \"subscription\" \"Cloud\" \"monthly\" 12.00 CNY\n";
    std::fs::write(
        &main,
        format!("{}{more}", std::fs::read_to_string(&main).unwrap()),
    )
    .unwrap();
    let up = text(&r, lunch(), json!({"marks": "^sub-cloud", "topup": true}));
    assert!(up.contains("^sub-cloud\n  topup: TRUE\n"), "{up}");
    assert!(!text(&r, lunch(), json!({"marks": "^other", "topup": true})).contains("topup"));

    // whose it is goes on what is with a person, nowhere else
    assert!(!text(&r, lunch(), json!({"person": "Wang"})).contains("person"));
    let open = "2020-01-01 open Assets:Friends CNY\n";
    std::fs::write(
        &main,
        format!("{}{open}", std::fs::read_to_string(&main).unwrap()),
    )
    .unwrap();
    let theirs = text(
        &r,
        lunch(),
        json!({"person": "Wang", "from": "Assets:Friends"}),
    );
    assert!(theirs.ends_with(" CNY\n    person: \"Wang\"\n"), "{theirs}");
    assert_eq!(theirs.matches("person").count(), 1);
}

#[test]
fn what_the_card_offers() {
    let (dir, r) = site("offers");
    let main = dir.0.join("main.beancount");
    let named = LEDGER.replace(
        "open Assets:Wallet\n",
        "open Assets:Wallet\n  name: \"Purse\"\n",
    );
    std::fs::write(&main, named).unwrap();
    let page = String::from_utf8(r.respond("/main/add/", "").body).unwrap();
    let page = if page.contains("data-offers") {
        page
    } else {
        String::from_utf8(r.respond("/add/", "").body).unwrap()
    };
    let at = page
        .split("data-offers=\"")
        .nth(1)
        .expect("offers")
        .split('"')
        .next()
        .unwrap();
    let at = at
        .replace("&#34;", "\"")
        .replace("&quot;", "\"")
        .replace("&#38;", "&");
    let offers: Value = serde_json::from_str(&at).unwrap();
    let own = offers["own"].as_array().unwrap();
    let of = |a: &str| {
        own.iter()
            .find(|o| o[0] == a)
            .unwrap_or_else(|| panic!("{a}"))
    };
    assert_eq!(of("Assets:Wallet")[1], "Purse");
    assert_eq!(of("Assets:Bank:Harbor:Savings")[1], "Harbor Savings");
    assert_eq!(of("Assets:Wallet")[2]["left"]["CNY"], "468.00");
    assert_eq!(
        of("Liabilities:CreditCard:Maple")[2]["left"]["CNY"],
        "−60.00"
    );
    assert_eq!(of("Liabilities:CreditCard:Maple")[2]["debt"], true);
    let food = &offers["expense"][0];
    assert_eq!(
        (&food["last"], &food["icon"]),
        (&json!("Expenses:Food:Lunch"), &json!("utensils"))
    );
}

#[test]
fn a_sum_is_saved_as_what_it_comes_to() {
    // Save takes the sum as it is typed on the keys: no "=" first
    let (_d, r) = site("summed");
    let t = text(&r, lunch(), json!({"sum": "12+3.5"}));
    assert!(t.contains("Expenses:Food:Lunch 15.50 CNY"), "{t}");
    let t = text(&r, lunch(), json!({"sum": "2×3−1"}));
    assert!(t.contains("Expenses:Food:Lunch 5.00 CNY"), "{t}");
}
