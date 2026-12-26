//! Diagnostics: Beancount's errors with a stable code, the exact place, related places, the message in English and
//! Chinese, and fixes as text edits.
//!
//! They wrap the engine's errors and never replace them: [`Diagnostic::error`] is Beancount's error as it was (kind,
//! file, line, English message), so `dump`, the oracle and `--format beancount` don't change.

pub mod doctor;
pub mod lint;
#[cfg(test)]
mod testing;

use std::collections::HashMap;
use std::ops::Range;
use std::sync::LazyLock;

use adzuki_core::data::{Error, ErrorKind, Kind};
use adzuki_core::path;
use adzuki_core::{Date, FileId};
use adzuki_edit::TextEdit;
use adzuki_edit::intent::insert_dated;
use adzuki_engine::Parsed;
use adzuki_syntax::{TokenKind, lex, unescape};
use regex::{Captures, Regex};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lang {
    En,
    Zh,
}

impl Lang {
    /// From `LANG` / `LC_ALL`: Chinese when it starts with `zh`.
    pub fn from_env() -> Self {
        let v = std::env::var("LC_ALL")
            .ok()
            .filter(|v| !v.is_empty())
            .or_else(|| std::env::var("LANG").ok())
            .unwrap_or_default();
        if v.starts_with("zh") {
            Self::Zh
        } else {
            Self::En
        }
    }
}

#[derive(Clone, Debug)]
pub struct Text {
    pub en: String,
    pub zh: String,
}

impl Text {
    pub fn get(&self, lang: Lang) -> &str {
        match lang {
            Lang::En => &self.en,
            Lang::Zh => &self.zh,
        }
    }
}

/// A place in a file: bytes `range` of `file`.
#[derive(Clone, Debug)]
pub struct Place {
    pub file: String,
    pub range: Range<usize>,
}

#[derive(Clone, Debug)]
pub struct Label {
    pub place: Place,
    pub text: Text,
}

#[derive(Clone, Debug)]
pub struct Fix {
    pub title: Text,
    /// Edits per file.
    pub edits: Vec<(String, TextEdit)>,
    /// Changes nothing the person wrote, only adds what the ledger lacks (an `open`, a `commodity`): `check --fix`
    /// applies these.
    pub safe: bool,
}

#[derive(Clone, Debug)]
pub struct Diagnostic {
    /// `E` and four digits; stable across versions.
    pub code: &'static str,
    pub error: Error,
    pub message: Text,
    /// The exact place (an account, an amount), when the error has one.
    pub place: Option<Place>,
    pub labels: Vec<Label>,
    pub fixes: Vec<Fix>,
}

#[derive(Clone, Copy)]
enum Fixer {
    None,
    OpenAccount,
    DeclareCommodity,
    SetBalance,
    DeletePad,
}

struct Rule {
    code: &'static str,
    re: Regex,
    zh: fn(&Captures) -> String,
    /// The capture whose text the exact place is.
    target: Option<usize>,
    fix: Fixer,
}

fn rule(
    code: &'static str,
    re: &str,
    zh: fn(&Captures) -> String,
    target: Option<usize>,
    fix: Fixer,
) -> Rule {
    Rule {
        code,
        re: Regex::new(&format!("^(?s:{re})$")).expect("a valid rule"),
        zh,
        target,
        fix,
    }
}

static RULES: LazyLock<Vec<Rule>> = LazyLock::new(|| {
    vec![
        rule(
            "E0101",
            r"Invalid reference to unknown account '(.+)'",
            |c| format!("账户 {} 还没有开户", &c[1]),
            Some(1),
            Fixer::OpenAccount,
        ),
        rule(
            "E0102",
            r"Invalid reference to inactive account '(.+)'",
            |c| format!("账户 {} 在这一天不可用（未开户或已关闭）", &c[1]),
            Some(1),
            Fixer::None,
        ),
        rule(
            "E0103",
            r"Invalid currency (\S+) for account '(.+)'",
            |c| format!("账户 {} 不允许币种 {}", &c[2], &c[1]),
            Some(1),
            Fixer::None,
        ),
        rule(
            "E0104",
            r"Duplicate open directive for (.+)",
            |c| format!("账户 {} 重复开户", &c[1]),
            Some(1),
            Fixer::None,
        ),
        rule(
            "E0105",
            r"Duplicate close directive for (.+)",
            |c| format!("账户 {} 重复关闭", &c[1]),
            Some(1),
            Fixer::None,
        ),
        rule(
            "E0106",
            r"Unopened account (.+) is being closed",
            |c| format!("关闭了一个没有开户的账户 {}", &c[1]),
            Some(1),
            Fixer::None,
        ),
        rule(
            "E0107",
            r"Non-leaf account '(.+)' has postings on it",
            |c| format!("{} 有子账户，不能直接记账", &c[1]),
            Some(1),
            Fixer::None,
        ),
        rule(
            "E0108",
            r"Unused account '(.+)'",
            |c| format!("账户 {} 开户后没有用过", &c[1]),
            Some(1),
            Fixer::None,
        ),
        rule(
            "E0201",
            r"Transaction does not balance: \((.+)\)",
            |c| format!("交易不平衡：差 {}", &c[1]),
            None,
            Fixer::None,
        ),
        rule(
            "E0202",
            r"Too many missing numbers for currency group '(.+)'",
            |c| format!("币种 {} 缺的金额太多，无法补全", &c[1]),
            None,
            Fixer::None,
        ),
        rule(
            "E0203",
            r"Transaction has incomplete elements",
            |_| "交易有补不全的部分".into(),
            None,
            Fixer::None,
        ),
        rule(
            "E0301",
            r"No position matches .*",
            |_| "找不到可以减少的持仓批次".into(),
            None,
            Fixer::None,
        ),
        rule(
            "E0302",
            r"Ambiguous matches for .*",
            |_| "能匹配的持仓批次不止一个，请写明成本".into(),
            None,
            Fixer::None,
        ),
        rule(
            "E0303",
            r"Not enough lots to reduce .*",
            |_| "持仓不够减少".into(),
            None,
            Fixer::None,
        ),
        rule(
            "E0401",
            r"Balance failed for '(.+)': expected (\S+) (\S+) != accumulated (\S+) \S+ \((\S+) too (much|little)\)",
            |c| {
                format!(
                    "余额断言失败：{} 应为 {} {}，实际 {} {}（差 {}）",
                    &c[1], &c[2], &c[3], &c[4], &c[3], &c[5]
                )
            },
            Some(2),
            Fixer::SetBalance,
        ),
        rule(
            "E0402",
            r"Unused Pad entry",
            |_| "这条 pad 没有用上".into(),
            None,
            Fixer::DeletePad,
        ),
        rule(
            "E0501",
            r"Missing Commodity directive for '(.+?)' in '.*'",
            |c| format!("币种 {} 还没有声明（commodity）", &c[1]),
            Some(1),
            Fixer::DeclareCommodity,
        ),
        rule(
            "E0502",
            r"Duplicate commodity directives for '(.+)'",
            |c| format!("币种 {} 重复声明", &c[1]),
            Some(1),
            Fixer::None,
        ),
        rule(
            "E0601",
            r"File does not exist: .*",
            |_| "附件文件不存在".into(),
            None,
            Fixer::None,
        ),
        rule(
            "E0602",
            r"Document root '(.+)' does not exist",
            |c| format!("附件目录 {} 不存在", &c[1]),
            None,
            Fixer::None,
        ),
        rule(
            "E0603",
            r"Invalid date on document file '(.+)'",
            |c| format!("附件 {} 文件名里的日期无效", &c[1]),
            None,
            Fixer::None,
        ),
        rule(
            "E0701",
            r#"File glob "(.+)" does not match any files"#,
            |c| format!("include \"{}\" 没有匹配到任何文件", &c[1]),
            None,
            Fixer::None,
        ),
        rule(
            "E0702",
            r#"File "(.+)" does not exist"#,
            |c| format!("文件 {} 不存在", &c[1]),
            None,
            Fixer::None,
        ),
        rule(
            "E0703",
            r#"Duplicate filename parsed: "(.+)""#,
            |c| format!("文件 {} 被重复引入", &c[1]),
            None,
            Fixer::None,
        ),
        rule(
            "E0704",
            r#"Error importing "(.+)": .*"#,
            |c| format!("插件 {} 无法载入", &c[1]),
            None,
            Fixer::None,
        ),
        rule(
            "E0705",
            r#"Error applying plugin "(.+?)": (?s)(.*)"#,
            |c| format!("插件 {} 运行失败，条目没有变：{}", &c[1], &c[2]),
            None,
            Fixer::None,
        ),
        rule(
            "E0706",
            r#"Plugin "(.+?)" in ".+" isn't run: only the main file's are"#,
            |c| format!("插件 {} 没有运行：只运行主文件里的插件", &c[1]),
            None,
            Fixer::None,
        ),
        rule(
            "E0002",
            r"Invalid token: '(.*)'",
            |c| format!("无法识别的内容：{}", &c[1]),
            Some(1),
            Fixer::None,
        ),
        rule(
            "E0003",
            r"syntax error, unexpected (\S+)(?:, expecting (.+))?",
            |c| match c.get(2) {
                Some(x) => format!("语法错误：这里应为 {}，却是 {}", x.as_str(), &c[1]),
                None => format!("语法错误：不应出现 {}", &c[1]),
            },
            None,
            Fixer::None,
        ),
        rule(
            "E0004",
            r"Invalid account name: (.+)",
            |c| format!("账户名 {} 不合法", &c[1]),
            Some(1),
            Fixer::None,
        ),
        rule(
            "E0005",
            r"Duplicate metadata field on entry: (.+)",
            |c| format!("条目的元数据 {} 重复", &c[1]),
            None,
            Fixer::None,
        ),
        rule(
            "E0006",
            r"Duplicate posting metadata field: (.+)",
            |c| format!("分录的元数据 {} 重复", &c[1]),
            None,
            Fixer::None,
        ),
        rule(
            "E0007",
            r"Too many strings on transaction description: .*",
            |_| "交易标题的字符串太多（最多付款方和说明两个）".into(),
            None,
            Fixer::None,
        ),
        rule(
            "E0008",
            r"Unbalanced pushed tag: '(.+)'",
            |c| format!("pushtag #{} 没有对应的 poptag", &c[1]),
            None,
            Fixer::None,
        ),
        rule(
            "E0009",
            r"Attempting to pop absent tag: '(.+)'",
            |c| format!("poptag #{} 之前没有 pushtag", &c[1]),
            None,
            Fixer::None,
        ),
        rule(
            "E0010",
            r"Option '(.+)' may not be set",
            |c| format!("选项 {} 不能设置", &c[1]),
            None,
            Fixer::None,
        ),
        rule(
            "E0011",
            r"Error for option '(.+)': .*",
            |c| format!("选项 {} 的值无效", &c[1]),
            None,
            Fixer::None,
        ),
        rule(
            "E0012",
            r"Negative prices are not allowed: .*",
            |_| "价格不能为负数".into(),
            None,
            Fixer::None,
        ),
        rule(
            "E0013",
            r"Cost merging is not supported yet",
            |_| "不支持合并成本（{*}）".into(),
            None,
            Fixer::None,
        ),
        rule(
            "E0014",
            r"Duplicate cost: .*",
            |_| "成本写了两次".into(),
            None,
            Fixer::None,
        ),
        rule(
            "E0015",
            r"Allowing pipe separator temporarily.*",
            |_| "| 分隔符已弃用".into(),
            None,
            Fixer::None,
        ),
        rule(
            "E0016",
            r"Total price on a posting without units: .*",
            |_| "没有金额的分录不能写总价（@@）".into(),
            None,
            Fixer::None,
        ),
        rule(
            "E0017",
            r"Cost and price currencies must match: (\S+) != (\S+)",
            |c| format!("成本币种 {} 与价格币种 {} 不一致", &c[1], &c[2]),
            None,
            Fixer::None,
        ),
        rule(
            "E0018",
            r"Tags or links not allowed after first Posting",
            |_| "标签和链接要写在第一条分录之前".into(),
            None,
            Fixer::None,
        ),
        rule(
            "E0019",
            r"Invalid option: '(.+)'",
            |c| format!("没有 {} 这个选项", &c[1]),
            None,
            Fixer::None,
        ),
        rule(
            "E0020",
            r"Unbalanced metadata key '(.+)'.*",
            |c| format!("pushmeta {} 没有对应的 popmeta", &c[1]),
            None,
            Fixer::None,
        ),
        rule(
            "E0021",
            r"Attempting to pop absent metadata key: '(.+)'",
            |c| format!("popmeta {} 之前没有 pushmeta", &c[1]),
            None,
            Fixer::None,
        ),
        rule(
            "E0209",
            r"Cannot infer price for postings with units held at cost",
            |_| "按成本持有的分录无法推断价格".into(),
            None,
            Fixer::None,
        ),
        rule(
            "E0210",
            r"Cannot infer per-unit cost only from total",
            |_| "只有总成本时无法推断单位成本".into(),
            None,
            Fixer::None,
        ),
        rule(
            "E0404",
            r"Invalid currency '(.+)' for Balance directive: .*",
            |c| format!("余额断言的币种 {} 不被该账户允许", &c[1]),
            Some(1),
            Fixer::None,
        ),
        rule(
            "E0405",
            r"Attempt to pad an entry with cost for balance",
            |_| "不能对按成本持有的余额做 pad".into(),
            None,
            Fixer::None,
        ),
        rule(
            "E0204",
            r"Cost is negative",
            |_| "成本为负数".into(),
            None,
            Fixer::None,
        ),
        rule(
            "E0205",
            r"Amount is zero",
            |_| "金额为零".into(),
            None,
            Fixer::None,
        ),
        rule(
            "E0206",
            r"Failed to categorize posting .*",
            |_| "无法确定这条分录的币种".into(),
            None,
            Fixer::None,
        ),
        rule(
            "E0207",
            r"Could not resolve (\S+) currency",
            |c| {
                format!(
                    "无法确定{}币种",
                    if &c[1] == "units" {
                        "金额的"
                    } else {
                        "成本的"
                    }
                )
            },
            None,
            Fixer::None,
        ),
        rule(
            "E0208",
            r"You may not have more than one auto-posting per currency",
            |_| "每个币种只能有一条不写金额的分录".into(),
            None,
            Fixer::None,
        ),
        rule(
            "E0403",
            r"Duplicate balance assertion with different amounts",
            |_| "同一天同一账户有两条金额不同的余额断言".into(),
            None,
            Fixer::None,
        ),
        rule(
            "E0503",
            r"Missing attribute '(.+)' for Commodity directive (.+)",
            |c| format!("币种 {} 缺少属性 {}", &c[2], &c[1]),
            None,
            Fixer::None,
        ),
        rule(
            "E0801",
            r"More than one currency in account '(.+)': (.+)",
            |c| format!("账户 {} 有多种币种：{}", &c[1], &c[2]),
            None,
            Fixer::None,
        ),
        rule(
            "E0802",
            r"Invalid price vs\. proceeds/gains.*",
            |_| "价格与卖出所得、收益对不上".into(),
            None,
            Fixer::None,
        ),
    ]
});

/// The code for an error no rule covers, by its kind.
/// The codes of an error of each kind that no rule knows: its message is shown as it comes.
const FALLBACKS: [&str; 10] = [
    "E0001", "E0100", "E0200", "E0300", "E0400", "E0500", "E0600", "E0700", "E0800", "E0900",
];

/// Every code a diagnostic can have: the rules', then the kinds' fallbacks.
pub fn codes() -> Vec<&'static str> {
    RULES.iter().map(|r| r.code).chain(FALLBACKS).collect()
}

/// The codes whose diagnostics come with a fix (when the entry has a date to fix it at).
pub fn fixable() -> Vec<&'static str> {
    RULES
        .iter()
        .filter(|r| !matches!(r.fix, Fixer::None))
        .map(|r| r.code)
        .collect()
}

fn code_of(kind: ErrorKind) -> &'static str {
    use ErrorKind as K;
    match kind {
        K::LexerError | K::ParserError | K::ParserSyntaxError | K::DeprecatedError => "E0001",
        K::LoadError => "E0700",
        K::BookingError | K::InterpolationError | K::CategorizationError => "E0200",
        K::ReductionError | K::AmbiguousMatchError | K::MatchBasisError => "E0300",
        K::BalanceError | K::PadError => "E0400",
        K::CheckCommodityError | K::CommodityError => "E0500",
        K::DocumentError => "E0600",
        K::ValidationError | K::LeafOnlyError | K::UnusedAccountError | K::OneCommodityError => {
            "E0100"
        }
        K::ConfigError
        | K::CompareError
        | K::SellGainsError
        | K::UniquePricesError
        | K::CoherentCostError => "E0800",
        K::PluginError => "E0900",
    }
}

/// What the diagnostics need from a loaded ledger.
struct View<'a> {
    texts: HashMap<&'a str, &'a str>,
    paths: HashMap<FileId, &'a str>,
    ledger: &'a Parsed,
}

impl<'a> View<'a> {
    fn new(ledger: &'a Parsed) -> Self {
        Self {
            texts: ledger
                .files
                .iter()
                .map(|f| (f.path.as_str(), &*f.text))
                .collect(),
            paths: ledger
                .files
                .iter()
                .map(|f| (f.id, f.path.as_str()))
                .collect(),
            ledger,
        }
    }

    /// The bytes of line `line` (1-based) of `file`, without its newline.
    fn line(&self, file: &str, line: u32) -> Option<Range<usize>> {
        let text = self.texts.get(file)?;
        let start = if line <= 1 {
            0
        } else {
            text.match_indices('\n').nth(line as usize - 2)?.0 + 1
        };
        let end = text[start..].find('\n').map_or(text.len(), |i| start + i);
        Some(start..end.min(text.len()))
    }

    /// The string after each `include` or `plugin` keyword in the loaded files, in the load's order: its file and
    /// bytes, the keyword, the name as written, and (for an include) the path it names.
    fn named(&self) -> Vec<(&'a str, Range<usize>, TokenKind, String, String)> {
        let mut out = Vec::new();
        for f in &self.ledger.files {
            let text = &*f.text;
            let tokens: Vec<_> = lex(FileId(0), text)
                .into_iter()
                .filter(|t| !t.kind.is_trivia())
                .collect();
            for w in tokens.windows(2) {
                if matches!(w[0].kind, TokenKind::Include | TokenKind::Plugin)
                    && w[1].kind == TokenKind::String
                {
                    let name = unescape(w[1].text(text));
                    let target = path::normalize(&path::join(path::dirname(&f.path), &name));
                    out.push((f.path.as_str(), w[1].span.range(), w[0].kind, name, target));
                }
            }
        }
        out
    }

    /// Where the load met what it couldn't use, the `n`-th time: the include whose pattern matched nothing (E0701),
    /// that names a missing file (E0702) or a file again (E0703: after its first include), or the plugin it couldn't
    /// import (E0704).
    fn load_place(&self, code: &str, named: &str, n: usize) -> Option<Place> {
        use TokenKind::{Include, Plugin};
        let all = self.named();
        let mut found = all
            .iter()
            .filter(|(_, _, kind, name, target)| match (code, kind) {
                ("E0701", Include) => name == named && self.ledger.unread.contains(target),
                ("E0702" | "E0703", Include) => target == named,
                ("E0704" | "E0705" | "E0706", Plugin) => name == named,
                _ => false,
            });
        let (file, range, ..) = found.nth(n + usize::from(code == "E0703"))?;
        Some(Place {
            file: (*file).to_owned(),
            range: range.clone(),
        })
    }

    /// Where the plugin in the file `wasm` is named.
    fn plugin_line(&self, wasm: &str) -> Option<Place> {
        let all = self.named();
        let (file, range, ..) = all
            .iter()
            .find(|(_, _, kind, _, target)| *kind == TokenKind::Plugin && target == wasm)?;
        Some(Place {
            file: (*file).to_owned(),
            range: range.clone(),
        })
    }

    /// The entry that starts on `line` of `file`: its lines' bytes.
    fn entry(&self, file: &str, line: u32) -> Option<Range<usize>> {
        let first = self.line(file, line)?;
        let text = self.texts.get(file)?;
        let mut end = first.end;
        while end < text.len() {
            let next = end + 1;
            let stop = text[next..].find('\n').map_or(text.len(), |i| next + i);
            let l = &text[next..stop];
            if l.is_empty() || !(l.starts_with(' ') || l.starts_with('\t')) {
                break;
            }
            end = stop;
        }
        Some(first.start..end)
    }

    /// The first token with text `want` in the entry at `line`.
    fn find(&self, file: &str, line: u32, want: &str) -> Option<Range<usize>> {
        let r = self.entry(file, line)?;
        let text = &self.texts.get(file)?[r.clone()];
        lex(FileId(0), text)
            .into_iter()
            .find(|t| !t.kind.is_trivia() && t.text(text) == want)
            .map(|t| r.start + t.span.start as usize..r.start + t.span.end as usize)
    }

    /// The date at the start of `line`.
    fn date_at(&self, file: &str, line: u32) -> Option<Date> {
        let r = self.line(file, line)?;
        let text = &self.texts.get(file)?[r];
        let (y, m, d) = adzuki_syntax::leading_date(text)?;
        Some(Date {
            year: u16::try_from(y).ok()?,
            month: u8::try_from(m).ok()?,
            day: u8::try_from(d).ok()?,
        })
    }

    /// The file holding most of the entries `pick` selects, else the root.
    fn home(&self, pick: impl Fn(&Kind) -> bool) -> &'a str {
        let mut count: HashMap<&str, usize> = HashMap::new();
        for d in self.ledger.directives.iter().filter(|d| pick(&d.kind)) {
            if let Some(p) = self.paths.get(&d.span.file) {
                *count.entry(p).or_default() += 1;
            }
        }
        count
            .into_iter()
            .max_by_key(|(p, n)| (*n, std::cmp::Reverse(*p)))
            .map_or_else(
                || self.ledger.files.first().map_or("", |f| f.path.as_str()),
                |(p, _)| p,
            )
    }

    /// The span of the directive `pick` finds.
    fn place_of(&self, pick: impl Fn(&Kind) -> bool) -> Option<Place> {
        let d = self.ledger.directives.iter().find(|d| pick(&d.kind))?;
        Some(Place {
            file: (*self.paths.get(&d.span.file)?).to_owned(),
            range: d.span.range(),
        })
    }

    /// Where `currency` is first used (by date): the entry's file, line and date.
    fn first_use(&self, currency: &str) -> Option<(String, u32, Date)> {
        let is = |c: &adzuki_core::data::Maybe<String>| matches!(c, adzuki_core::data::Maybe::Some(x) if x == currency);
        let d = self.ledger.directives.iter().find(|d| match &d.kind {
            Kind::Transaction { postings, .. } => postings
                .iter()
                .any(|p| p.units.as_ref().is_some_and(|u| is(&u.currency))),
            Kind::Open { currencies, .. } => currencies
                .as_ref()
                .is_some_and(|c| c.iter().any(|c| c == currency)),
            Kind::Balance { amount, .. } => is(&amount.currency),
            Kind::Price {
                currency: c,
                amount,
            } => c == currency || is(&amount.currency),
            _ => false,
        })?;
        Some((d.meta.file.to_string(), d.meta.line, d.date))
    }

    fn insert(&self, file: &str, date: Date, text: String) -> (String, TextEdit) {
        let src = self.texts.get(file).copied().unwrap_or("");
        (file.to_owned(), insert_dated(src, date, &text))
    }
}

/// The diagnostics of a loaded ledger, one per error, in the errors' order.
pub fn diagnose(ledger: &Parsed) -> Vec<Diagnostic> {
    let view = View::new(ledger);
    let mut loads = HashMap::new();
    ledger
        .errors
        .iter()
        .map(|e| diagnostic(&view, e, &mut loads))
        .collect()
}

/// `loads` counts the load errors seen per code and file named: errors and includes come in the load's order, so
/// the n-th is the n-th include that fits.
fn diagnostic(
    v: &View,
    e: &Error,
    loads: &mut HashMap<(&'static str, String), usize>,
) -> Diagnostic {
    let mut d = Diagnostic {
        code: code_of(e.kind),
        error: e.clone(),
        message: Text {
            en: e.message.clone(),
            zh: e.message.clone(),
        },
        place: v.line(&e.file, e.line).map(|range| Place {
            file: e.file.clone(),
            range,
        }),
        labels: Vec::new(),
        fixes: Vec::new(),
    };
    // a WASM plugin's words are its own, whatever they look like; those about no entry are shown at its line
    if e.kind == ErrorKind::PluginError {
        if e.line == 0 {
            d.place = v.plugin_line(&e.file);
        }
        return d;
    }
    let Some((rule, caps)) = RULES
        .iter()
        .find_map(|r| r.re.captures(&e.message).map(|c| (r, c)))
    else {
        return d;
    };
    d.code = rule.code;
    d.message.zh = (rule.zh)(&caps);
    if e.file == "<load>" {
        let n = loads.entry((rule.code, caps[1].to_owned())).or_default();
        d.place = v.load_place(rule.code, &caps[1], *n);
        *n += 1;
    }
    // an error reported nowhere (a plugin's) is shown at the currency's first use
    let (file, line) = match (rule.fix, v.texts.contains_key(e.file.as_str())) {
        (Fixer::DeclareCommodity, false) => v
            .first_use(&caps[1])
            .map_or((e.file.clone(), e.line), |(f, l, _)| (f, l)),
        _ => (e.file.clone(), e.line),
    };
    if let Some(range) = rule.target.and_then(|i| v.find(&file, line, &caps[i])) {
        d.place = Some(Place {
            file: file.clone(),
            range,
        });
    }
    let date = v.date_at(&file, line);
    match (rule.fix, date) {
        (Fixer::OpenAccount, Some(date)) => {
            let account = caps[1].to_owned();
            let home = v.home(|k| matches!(k, Kind::Open { .. }));
            d.fixes.push(Fix {
                title: Text {
                    en: format!("Open {account} on {date}"),
                    zh: format!("在 {date} 为 {account} 开户"),
                },
                edits: vec![v.insert(home, date, format!("{date} open {account}\n"))],
                safe: true,
            });
        }
        (Fixer::DeclareCommodity, Some(date)) => {
            let currency = caps[1].to_owned();
            let home = v.home(|k| matches!(k, Kind::Commodity { .. }));
            d.fixes.push(Fix {
                title: Text {
                    en: format!("Declare {currency} on {date}"),
                    zh: format!("在 {date} 声明币种 {currency}"),
                },
                edits: vec![v.insert(home, date, format!("{date} commodity {currency}\n"))],
                safe: true,
            });
        }
        (Fixer::SetBalance, _) => {
            if let Some(p) = &d.place {
                d.fixes.push(Fix {
                    title: Text {
                        en: format!("Assert the balance it has, {} {}", &caps[4], &caps[3]),
                        zh: format!("把断言改为实际余额 {} {}", &caps[4], &caps[3]),
                    },
                    edits: vec![(p.file.clone(), TextEdit::replace(p.range.clone(), &caps[4]))],
                    safe: false,
                });
            }
        }
        (Fixer::DeletePad, _) => {
            if let (Some(r), Some(src)) = (v.entry(&e.file, e.line), v.texts.get(e.file.as_str())) {
                d.fixes.push(Fix {
                    title: Text {
                        en: "Delete the pad".into(),
                        zh: "删除这条 pad".into(),
                    },
                    edits: vec![(e.file.clone(), adzuki_edit::intent::delete(src, r))],
                    safe: false,
                });
            }
        }
        _ => {}
    }
    // where the account was opened or closed, for errors about using it
    if matches!(rule.code, "E0102" | "E0103" | "E0105") {
        let account = caps[if rule.code == "E0103" { 2 } else { 1 }].to_owned();
        if let Some(place) =
            v.place_of(|k| matches!(k, Kind::Open { account: a, .. } if *a == account))
        {
            d.labels.push(Label {
                place,
                text: Text {
                    en: "opened here".into(),
                    zh: "在这里开户".into(),
                },
            });
        }
        if let Some(place) =
            v.place_of(|k| matches!(k, Kind::Close { account: a } if *a == account))
        {
            d.labels.push(Label {
                place,
                text: Text {
                    en: "closed here".into(),
                    zh: "在这里关闭".into(),
                },
            });
        }
    }
    d
}

/// `d` as a compiler prints it: the code and message, the place with its line and a caret, labels, then fixes.
/// Paths are shown relative to `base`.
pub fn render(d: &Diagnostic, ledger: &Parsed, base: &str, lang: Lang) -> String {
    let texts: HashMap<&str, &str> = ledger
        .files
        .iter()
        .map(|f| (f.path.as_str(), &*f.text))
        .collect();
    let rel = |p: &str| {
        p.strip_prefix(base)
            .map_or_else(|| p.to_owned(), |r| r.trim_start_matches('/').to_owned())
    };
    let mut out = format!("error[{}]: {}\n", d.code, d.message.get(lang));
    let show = |place: &Place, note: Option<&str>, out: &mut String| {
        let Some(text) = texts.get(place.file.as_str()) else {
            out.push_str(&format!("  --> {}:{}\n", rel(&place.file), d.error.line));
            return;
        };
        let start = place.range.start.min(text.len());
        let line_start = text[..start].rfind('\n').map_or(0, |i| i + 1);
        let line_end = text[start..].find('\n').map_or(text.len(), |i| start + i);
        let line_no = text[..start].matches('\n').count() + 1;
        let col = text[line_start..start].chars().count() + 1;
        let gutter = " ".repeat(line_no.to_string().len());
        out.push_str(&format!(
            "{gutter}--> {}:{line_no}:{col}\n",
            rel(&place.file)
        ));
        out.push_str(&format!(
            "{gutter} |\n{line_no} | {}\n",
            &text[line_start..line_end]
        ));
        let end = place.range.end.min(line_end).max(start + 1);
        let width: usize = text[start..end.min(text.len())]
            .chars()
            .map(|c| if c.is_ascii() { 1 } else { 2 })
            .sum::<usize>()
            .max(1);
        let pad: usize = text[line_start..start]
            .chars()
            .map(|c| if c.is_ascii() { 1 } else { 2 })
            .sum();
        out.push_str(&format!(
            "{gutter} | {}{}{}\n",
            " ".repeat(pad),
            "^".repeat(width),
            note.map(|n| format!(" {n}")).unwrap_or_default()
        ));
    };
    match &d.place {
        Some(p) => show(p, None, &mut out),
        None if d.error.file != "<load>" => {
            out.push_str(&format!("  --> {}:{}\n", rel(&d.error.file), d.error.line))
        }
        None => {}
    }
    for l in &d.labels {
        show(&l.place, Some(l.text.get(lang)), &mut out);
    }
    for f in &d.fixes {
        let word = match lang {
            Lang::En => "fix",
            Lang::Zh => "修复",
        };
        out.push_str(&format!("  = {word}: {}\n", f.title.get(lang)));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use adzuki_engine::{Overlay, Stage, load};

    struct None_;
    impl adzuki_engine::FileSource for None_ {
        fn read(&self, _: &str) -> Result<String, adzuki_engine::SourceError> {
            Err(adzuki_engine::SourceError::NotFound)
        }
        fn glob(&self, _: &str) -> Result<Vec<String>, adzuki_engine::SourceError> {
            Ok(Vec::new())
        }
        fn exists(&self, _: &str) -> bool {
            false
        }
        fn walk(&self, _: &str) -> Result<Vec<adzuki_engine::WalkDir>, adzuki_engine::SourceError> {
            Ok(Vec::new())
        }
    }

    fn check(files: &[(&str, &str)]) -> (Parsed, Vec<Diagnostic>) {
        let mut o = Overlay::new(None_);
        for (p, t) in files {
            o.set(*p, *t);
        }
        let l = load(files[0].0, &o, Stage::Full);
        let d = diagnose(&l);
        (l, d)
    }

    /// The ledger with every safe fix applied.
    fn fixed(files: &[(&str, &str)], ds: &[Diagnostic]) -> Vec<(String, String)> {
        files
            .iter()
            .map(|(p, t)| {
                let edits: Vec<TextEdit> = ds
                    .iter()
                    .flat_map(|d| &d.fixes)
                    .filter(|f| f.safe)
                    .flat_map(|f| &f.edits)
                    .filter(|(f, _)| f == p)
                    .map(|(_, e)| e.clone())
                    .collect();
                ((*p).to_owned(), adzuki_edit::apply(t, &edits))
            })
            .collect()
    }

    #[test]
    fn unknown_account_points_at_it_and_opens_it() {
        let files = [
            (
                "/l/main.bean",
                "include \"accounts.bean\"\n\n2024-01-02 * \"x\"\n  Assets:Nope    1 CNY\n  Assets:Cash\n",
            ),
            (
                "/l/accounts.bean",
                "2024-01-01 open Assets:Cash\n2024-01-01 open Equity:Opening\n",
            ),
        ];
        let (l, ds) = check(&files);
        assert_eq!(ds.len(), 1);
        let d = &ds[0];
        assert_eq!(d.code, "E0101");
        assert_eq!(
            d.error.message,
            "Invalid reference to unknown account 'Assets:Nope'"
        );
        assert_eq!(d.message.zh, "账户 Assets:Nope 还没有开户");
        let p = d.place.as_ref().unwrap();
        assert_eq!(&files[0].1[p.range.clone()], "Assets:Nope");
        let shown = render(d, &l, "/l", Lang::En);
        assert!(shown.contains("--> main.bean:4:3\n"), "{shown}");
        assert!(
            shown.contains("4 |   Assets:Nope    1 CNY\n  |   ^^^^^^^^^^^\n"),
            "{shown}"
        );
        assert!(
            shown.contains("= fix: Open Assets:Nope on 2024-01-02"),
            "{shown}"
        );
        // the fix goes where the opens are, and the ledger is then clean
        let after = fixed(&files, &ds);
        assert_eq!(
            after[1].1,
            "2024-01-01 open Assets:Cash\n2024-01-01 open Equity:Opening\n\n2024-01-02 open Assets:Nope\n"
        );
        let refs: Vec<(&str, &str)> = after
            .iter()
            .map(|(p, t)| (p.as_str(), t.as_str()))
            .collect();
        assert!(check(&refs).1.is_empty());
    }

    const KINDS: [ErrorKind; 26] = {
        use ErrorKind::*;
        [
            LexerError,
            ParserError,
            ParserSyntaxError,
            DeprecatedError,
            LoadError,
            BookingError,
            CategorizationError,
            ReductionError,
            AmbiguousMatchError,
            InterpolationError,
            DocumentError,
            PadError,
            BalanceError,
            ValidationError,
            CheckCommodityError,
            ConfigError,
            CompareError,
            UnusedAccountError,
            OneCommodityError,
            SellGainsError,
            UniquePricesError,
            LeafOnlyError,
            CoherentCostError,
            CommodityError,
            MatchBasisError,
            PluginError,
        ]
    };

    /// Each code once, and each kind's fallback one of them.
    #[test]
    fn codes_are_listed_once() {
        let all = codes();
        let mut seen = std::collections::HashSet::new();
        assert!(all.iter().all(|c| seen.insert(*c)), "{all:?}");
        for k in KINDS {
            assert!(FALLBACKS.contains(&code_of(k)), "{k:?}");
        }
    }

    /// A message no rule knows takes its kind's code: the way the fallbacks no adzuki message reaches today are
    /// reached (E0200, E0400, E0600; docs/editor.md).
    #[test]
    fn an_unknown_message_takes_its_kinds_code() {
        let mut l = crate::testing::ledger("2024-01-01 open Assets:Cash\n");
        for kind in [
            ErrorKind::BookingError,
            ErrorKind::PadError,
            ErrorKind::DocumentError,
        ] {
            l.errors.push(Error {
                kind,
                file: "/l/main.bean".into(),
                line: 1,
                message: "A message no rule knows".into(),
            });
        }
        let got: Vec<_> = diagnose(&l).iter().map(|d| d.code).collect();
        assert_eq!(got, ["E0200", "E0400", "E0600"]);
    }

    /// What the load couldn't use shows where it is named: a file at the include that names it, in the file that has
    /// it; a plugin at its directive.
    #[test]
    fn load_errors_point_at_their_include() {
        let main = "include \"sub/a.bean\" ; a comment\ninclude \"gone.bean\"\nplugin \"fictional.plugin\"\n";
        let a = "2024-01-01 open Assets:Cash\ninclude \"gone.bean\"\ninclude \"../sub/a.bean\"\n";
        let (_, ds) = check(&[("/l/main.bean", main), ("/l/sub/a.bean", a)]);
        let at = |code: &str| {
            let p = ds
                .iter()
                .filter(|d| d.code == code)
                .map(|d| d.place.clone())
                .collect::<Vec<_>>();
            p.into_iter()
                .map(|p| {
                    p.map(|p| {
                        (
                            p.file.clone(),
                            [main, a][(p.file == "/l/sub/a.bean") as usize][p.range].to_owned(),
                        )
                    })
                })
                .collect::<Vec<_>>()
        };
        // each missing "gone.bean" at its own include
        assert_eq!(
            at("E0701"),
            [
                Some(("/l/main.bean".to_owned(), "\"gone.bean\"".to_owned())),
                Some(("/l/sub/a.bean".to_owned(), "\"gone.bean\"".to_owned())),
            ]
        );
        assert_eq!(
            at("E0703"),
            [Some((
                "/l/sub/a.bean".to_owned(),
                "\"../sub/a.bean\"".to_owned()
            ))]
        );
        assert_eq!(
            at("E0704"),
            [Some((
                "/l/main.bean".to_owned(),
                "\"fictional.plugin\"".to_owned()
            ))]
        );
    }

    #[test]
    fn missing_commodity_is_declared() {
        let files = [(
            "/l/main.bean",
            "plugin \"beancount.plugins.check_commodity\"\n2024-01-01 open Assets:Cash\n2024-01-01 open Equity:O\n2024-01-02 * \"x\"\n  Assets:Cash 1 CNY\n  Equity:O\n",
        )];
        let (_, ds) = check(&files);
        assert!(ds.iter().all(|d| d.code == "E0501"), "{ds:?}");
        let after = fixed(&files, &ds);
        let refs: Vec<(&str, &str)> = after
            .iter()
            .map(|(p, t)| (p.as_str(), t.as_str()))
            .collect();
        assert!(check(&refs).1.is_empty(), "{}", after[0].1);
    }

    #[test]
    fn a_failed_balance_offers_the_amount_it_has() {
        let files = [(
            "/l/main.bean",
            "2024-01-01 open Assets:Cash\n2024-01-01 open Equity:O\n2024-01-02 * \"x\"\n  Assets:Cash 3.00 CNY\n  Equity:O\n2024-01-03 balance Assets:Cash 5.00 CNY\n",
        )];
        let (l, ds) = check(&files);
        let d = &ds[0];
        assert_eq!(d.code, "E0401");
        assert_eq!(
            d.message.zh,
            "余额断言失败：Assets:Cash 应为 5.00 CNY，实际 3.00 CNY（差 2.00）"
        );
        let fix = &d.fixes[0];
        assert!(!fix.safe);
        let out = adzuki_edit::apply(files[0].1, &[fix.edits[0].1.clone()]);
        assert!(out.ends_with("balance Assets:Cash 3.00 CNY\n"));
        assert!(render(d, &l, "/l", Lang::Zh).contains("= 修复: 把断言改为实际余额 3.00 CNY"));
    }

    #[test]
    fn a_closed_account_shows_where_it_closed() {
        let files = [(
            "/l/main.bean",
            "2024-01-01 open Assets:Cash\n2024-01-01 open Equity:O\n2024-01-02 close Assets:Cash\n2024-01-03 * \"x\"\n  Assets:Cash 1 CNY\n  Equity:O\n",
        )];
        let (l, ds) = check(&files);
        let d = ds.iter().find(|d| d.code == "E0102").unwrap();
        assert_eq!(d.labels.len(), 2);
        let shown = render(d, &l, "/l", Lang::En);
        assert!(shown.contains("closed here"), "{shown}");
    }
}
