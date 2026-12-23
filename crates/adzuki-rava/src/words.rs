//! What the pages say, in English and Chinese.

use adzuki_diag::Lang;

pub struct Words {
    pub lang: &'static str,
    pub income_statement: &'static str,
    pub balance_sheet: &'static str,
    pub trial_balance: &'static str,
    pub reports: &'static str,
    pub time: &'static str,
    pub account: &'static str,
    pub filter: &'static str,
    pub apply: &'static str,
    pub conversion: &'static str,
    pub at_cost: &'static str,
    pub at_value: &'static str,
    pub units: &'static str,
    pub net_profit: &'static str,
    pub total: &'static str,
    /// The row of an account's own postings, beside its subaccounts'.
    pub own: &'static str,
    pub other: &'static str,
    pub nothing: &'static str,
    pub bad_time: &'static str,
    pub bad_filter: &'static str,
    pub filter_end: &'static str,
    pub bad_pattern: &'static str,
    pub incomplete: &'static str,
    pub errors: &'static str,
}

static EN: Words = Words {
    lang: "en",
    income_statement: "Income statement",
    balance_sheet: "Balance sheet",
    trial_balance: "Trial balance",
    reports: "Reports",
    time: "Time",
    account: "Account",
    filter: "Filter",
    apply: "Apply",
    conversion: "Shown at",
    at_cost: "At cost",
    at_value: "At market value",
    units: "Units",
    net_profit: "Net profit",
    total: "Total",
    own: "Directly",
    other: "Other",
    nothing: "No entries match",
    bad_time: "Can't read this time. Try 2026, 2026-03, 2026-Q1 or month-1",
    bad_filter: "The filter can't have this here:",
    filter_end: "The filter ends too early",
    bad_pattern: "Can't read this as a regular expression:",
    incomplete: "These files couldn't be read, so no numbers are shown. Fix the include or the file, then reload.",
    errors: "errors in the ledger; adzuki check lists them",
};

static ZH: Words = Words {
    lang: "zh-CN",
    income_statement: "利润表",
    balance_sheet: "资产负债表",
    trial_balance: "试算平衡表",
    reports: "报表",
    time: "时间",
    account: "账户",
    filter: "筛选",
    apply: "应用",
    conversion: "显示为",
    at_cost: "按成本",
    at_value: "按市价",
    units: "按数量",
    net_profit: "净利润",
    total: "合计",
    own: "直接记入",
    other: "其他",
    nothing: "没有符合的条目",
    bad_time: "看不懂这个时间，可以写 2026、2026-03、2026-Q1 或 month-1",
    bad_filter: "筛选条件里这里不能写：",
    filter_end: "筛选条件没有写完",
    bad_pattern: "这不是能用的正则表达式：",
    incomplete: "下面的文件没有读到，所以不显示数字。改好 include 或文件后刷新。",
    errors: "个错误，运行 adzuki check 查看",
};

pub fn of(lang: Lang) -> &'static Words {
    match lang {
        Lang::En => &EN,
        Lang::Zh => &ZH,
    }
}

/// Chinese when an `Accept-Language` puts it before English; browsers list languages by preference.
pub fn accepted(header: &str) -> Lang {
    header
        .split(',')
        .map(str::trim)
        .find_map(|l| match l.get(..2)?.to_ascii_lowercase().as_str() {
            "zh" => Some(Lang::Zh),
            "en" => Some(Lang::En),
            _ => None,
        })
        .unwrap_or(Lang::En)
}
