// Swift smoke test for the FFI: implement FileSource in Swift, load a ledger
// with an include through it, and check the result. Run by scripts/swift-smoke.sh.
import Foundation

final class MemorySource: FileSource {
    let files: [String: String]
    init(_ files: [String: String]) { self.files = files }

    func read(path: String) throws -> String {
        guard let text = files[path] else { throw SourceError.NotFound }
        return text
    }

    func glob(pattern: String) throws -> [String] {
        let prefix = String(pattern.prefix { $0 != "*" })
        return files.keys.filter { $0.hasPrefix(prefix) && $0.hasSuffix(".bean") }.sorted()
    }

    func exists(path: String) -> Bool { files[path] != nil }

    func walk(top: String) throws -> [WalkDir] { [] }
}

let source = MemorySource([
    "/l/main.bean": "include \"journals/*.bean\"\ninclude \"missing.bean\"\n",
    "/l/journals/2025.bean": "2025-01-01 open Assets:Cash\n",
    "/l/journals/2026.bean": "2026-01-01 open Assets:Bank\nHello\n",
])
let result = ledgerFiles(root: "/l/main.bean", source: source)

func check(_ ok: Bool, _ what: String) {
    if !ok { print("FAIL: \(what)"); exit(1) }
}
check(version() == "0.8.0-view4", "version is \(version())")
check(result.paths == ["/l/journals/2025.bean", "/l/journals/2026.bean", "/l/main.bean"], "paths \(result.paths)")
check(result.entries == 1, "entries \(result.entries)")
let errors = result.errors.map { "\($0.kind) \($0.file):\($0.line) \($0.message)" }
check(errors == [
    "LoadError <load>:0 File glob \"missing.bean\" does not match any files",
    "LexerError /l/journals/2026.bean:2 Invalid token: 'Hello'",
], "errors \(errors)")

// A full load: booking fills in the missing amount, as a decimal string.
let books = MemorySource([
    "/b/main.bean": """
    2025-01-01 open Assets:Cash
    2025-01-01 open Expenses:Food
    2025-01-02 * "Café" "lunch"
      Expenses:Food  12.50 CNY
      Assets:Cash
    2025-01-03 balance Assets:Cash  -12 CNY

    """,
])
let ledger = load(root: "/b/main.bean", source: books)
check(ledger.files == ["/b/main.bean"], "files \(ledger.files)")
check(ledger.directives.count == 4, "directives \(ledger.directives.count)")
guard case let .transaction(_, payee, _, _, _, postings) = ledger.directives[2].kind else {
    check(false, "kind \(ledger.directives[2].kind)"); exit(1)
}
check(payee == "Café", "payee \(String(describing: payee))")
check(postings[1].units?.number == "-12.50", "units \(String(describing: postings[1].units))")
check(ledger.directives[2].source?.firstLine == 3 && ledger.directives[2].source?.lastLine == 5,
      "source \(String(describing: ledger.directives[2].source))")
check(ledger.errors.map(\.kind) == ["BalanceError"], "errors \(ledger.errors)")
check(loadLedger(root: "/b/main.bean", source: books) == ledger, "packed load differs")

// Every kind of directive, value and cost, packed and not.
let every = MemorySource([
    "/c/main.bean": """
    option "title" "All"
    option "inferred_tolerance_default" "CNY:0.01"
    plugin "beancount.plugins.auto_accounts"
    2025-01-01 commodity HOOL
      name: "Hooli"
    2025-01-01 open Assets:Stock "FIFO"
    2025-01-01 open Assets:Cash CNY,USD
    2025-01-02 * "buy" #t ^l
      when: 2025-01-02
      ok: TRUE
      num: 1.5
      acct: Assets:Cash
      amt: 3 CNY
      empty:
      Assets:Stock  2 HOOL {10 CNY, 2025-01-01, "lot"} @ 11 CNY
      Assets:Cash  -20 CNY
    2025-01-03 * "bad"
      Assets:Stock  -5 HOOL {99 CNY}
      Assets:Cash
    2025-01-03 * "a cost left unbooked: interpolation gives up"
      Assets:Stock  HOOL {0 # 100 CNY}
      Assets:Cash  -100 CNY
    2025-01-04 price HOOL 12 CNY
    2025-01-05 note Assets:Cash "hi"
    2025-01-05 event "location" "home"
    2025-01-05 query "q" "SELECT 1"
    2025-01-05 document Assets:Cash "/c/x.pdf"
    2025-01-05 custom "budget" Assets:Cash "monthly" 10 CNY 2025-01-01 TRUE 3
    2025-01-06 pad Assets:Cash Equity:Opening
    2025-01-07 balance Assets:Cash  100 CNY
    2025-01-08 balance Assets:Cash  1 USD
    2025-12-31 close Assets:Stock

    """,
])
let all = load(root: "/c/main.bean", source: every)
check(loadLedger(root: "/c/main.bean", source: every) == all, "packed load differs on every kind")
check(Set(all.directives.map { "\($0.kind)".prefix { $0 != "(" } }).count == 12, "kinds \(all.directives.map(\.kind))")

// Every case the packed reader decodes appears above, so equality covers them all.
func name(_ v: Any) -> String { String("\(v)".prefix { $0 != "(" }) }
var cases = Set<String>()
func note(_ meta: [MetaEntry]?) { for m in meta ?? [] { cases.insert("meta." + name(m.value)) } }
for d in all.directives {
    note(d.meta)
    if case let .transaction(_, _, _, _, _, postings) = d.kind {
        for p in postings { note(p.meta); if let c = p.cost { cases.insert("cost." + name(c)) } }
    }
    if case let .custom(_, values) = d.kind { for v in values ?? [] { cases.insert("meta." + name(v.value)) } }
}
func noteOption(_ v: OptionValue) {
    cases.insert("option." + name(v))
    if case let .list(items) = v { items.forEach(noteOption) }
    if case let .pairs(items) = v { items.forEach { noteOption($0.value) } }
}
all.options.forEach { noteOption($0.value) }
let wanted: Set<String> = ["cost.cost", "cost.spec",
    "meta.str", "meta.account", "meta.number", "meta.date", "meta.bool", "meta.null", "meta.amount", "meta.tolerances",
    "option.null", "option.bool", "option.int", "option.str", "option.number", "option.list", "option.pairs"]
check(wanted.isSubset(of: cases), "cases never produced: \(wanted.subtracting(cases).sorted())")

// LedgerDb: kept loaded; a file set again is read as set, and the load equals a fresh one of the same files.
final class Files: FileSource, @unchecked Sendable {
    private let lock = NSLock()
    private var held: [String: String]
    init(_ files: [String: String]) { held = files }
    var files: [String: String] {
        get { lock.withLock { held } }
        set { lock.withLock { held = newValue } }
    }
    func read(path: String) throws -> String {
        guard let text = files[path] else { throw SourceError.NotFound }
        return text
    }
    func glob(pattern: String) throws -> [String] { [] }
    func exists(path: String) -> Bool { files[path] != nil }
    func walk(top: String) throws -> [WalkDir] { [] }
}
let start = "2025-01-01 open Assets:Cash\n2025-01-01 open Expenses:Food\n"
let kept = Files(["/k/main.bean": start])
let db = LedgerDb(root: "/k/main.bean", source: kept)
check(db.load().directives.count == 2, "LedgerDb first load")
let more = start + "2025-01-02 * \"lunch\"\n  Expenses:Food  12.50 CNY\n  Assets:Cash\n"
kept.files["/k/main.bean"] = more
db.setFile(path: "/k/main.bean", text: more)
check(db.loadPacked() == loadPacked(root: "/k/main.bean", source: Files(kept.files)), "LedgerDb equals a fresh load")
let reread = db.loadLedger()
check("\(reread)" == "\(db.load())", "LedgerDb.loadLedger equals load")
check(reread.directives.count == 3, "LedgerDb reload \(reread.directives.count)")
// loadLedger(since:): each load sent as the change from the one before equals load(), whatever changed
var held = db.loadLedger(since: nil)
check("\(held.ledger)" == "\(db.load())", "loadLedger(since: nil) equals load")
let lunch = "2025-01-02 * \"lunch\"\n  Expenses:Food  12.50 CNY\n  Assets:Cash\n"
for (what, text) in [
    ("nothing changed", more),
    ("an amount, the same length", more.replacingOccurrences(of: "12.50", with: "13.50")),
    ("an entry in front", start + lunch.replacingOccurrences(of: "lunch", with: "tea") + lunch),
    ("a line in front", "\n" + start + lunch),
    ("an entry at the end dated first", "\n" + start + lunch + "2024-12-31 open Assets:Bank\n"),
    ("that entry gone, the rest kept from after it", "\n" + start + lunch),
    ("the same number written another way", start + lunch.replacingOccurrences(of: "12.50", with: "012.5")),
    ("an entry gone", start),
] {
    kept.files["/k/main.bean"] = text
    db.setFile(path: "/k/main.bean", text: text)
    let next = db.loadLedger(since: held)
    check(next.generation == held.generation + 1, "loadLedger(since:) numbers its loads (\(what))")
    check("\(next.ledger)" == "\(load(root: "/k/main.bean", source: Files(kept.files)))", "loadLedger(since:) equals a fresh load: \(what)")
    held = next
}
// against a load it does not hold any more: everything sent
let again = db.loadLedger(since: nil)
check("\(again.ledger)" == "\(held.ledger)", "loadLedger(since: nil) after others")
// a snapshot: the load and the pages of the same moment, which a later check leaves alone
func spent(_ s: LedgerSnapshot) throws -> String {
    let query = StatementQuery(time: "2025-01", account: "", filter: "", conversion: "CNY", interval: "")
    let page = try s.statement(report: .incomeStatement, query: query, language: .chinese, today: "2025-01-31")
    check(page.sections.first?.rows.first?.name == "餐饮", "statement names \(page.sections)")
    return page.figures.first { $0.kind == .expenses }!.amounts[0].text
}
do {
    db.setFile(path: "/k/main.bean", text: more)
    let shown = db.loadSnapshot(since: held)
    check("\(shown.load.ledger)" == "\(load(root: "/k/main.bean", source: Files(["/k/main.bean": more])))", "loadSnapshot(since:) equals a fresh load")
    check(shown.snapshot.generation() == shown.load.generation, "a snapshot's number")
    check(try spent(shown.snapshot) == "12.50", "a snapshot's statement")
    db.setFile(path: "/k/main.bean", text: more.replacingOccurrences(of: "12.50", with: "99"))
    let tried = db.loadSnapshot(since: shown.load)
    check(try spent(tried.snapshot) == "99" && spent(shown.snapshot) == "12.50", "a snapshot stays as loaded")
    let over = try shown.snapshot.overview(query: OverviewQuery(time: "2025-01", account: "", filter: "", conversion: "", settings: nil), language: .chinese, today: "2025-01-31")
    check(over?.figures.first?.amounts.first?.text == "12.50" && over?.categories.first?.top.first?.name == "餐饮", "overview \(String(describing: over))")
    check(try shown.snapshot.waiting(settings: nil, language: .chinese, today: "2025-01-31").notices.isEmpty, "nothing to look at")
    let asked = JournalQuery(time: "2025-01", account: "", filter: "", conversion: "", interval: "", search: "", first: 0, most: 20, oldest: false, settings: nil)
    let found = try shown.snapshot.journal(query: asked, language: .chinese, today: "2025-01-31")
    check(found.items.contains { $0.category == .spent && $0.change.first?.text == "12.50" }, "journal \(found)")
    let held = try shown.snapshot.accounts(settings: nil, language: .chinese, today: "2025-01-31").groups.flatMap(\.accounts)
    check(!held.isEmpty, "no accounts")
    let one = try shown.snapshot.account(name: held[0].account, look: .journal, query: asked, language: .chinese, today: "2025-01-31")
    check(one?.journal.items.isEmpty == false, "account \(String(describing: one))")
    check(try shown.snapshot.calendar(query: asked, month: "2025-01", language: .chinese, today: "2025-01-31").days.count == 42, "a month is six weeks")
    let whole = StatementQuery(time: "", account: "", filter: "", conversion: "", interval: "")
    let apart = try shown.snapshot.statementByCurrency(report: .trialBalance, query: whole, language: .chinese, today: "2025-01-31")
    check(!apart.trees.isEmpty && apart.trees.map(\.currency) == apart.page.main && apart.trees[0].sections.allSatisfy { $0.rows.allSatisfy { $0.cells.count == 1 } }, "one currency at a time \(apart.trees)")
    check(try !shown.snapshot.holdings(query: whole, by: .account, language: .chinese, today: "2025-01-31").rows.isEmpty, "no holdings")
    check(try shown.snapshot.statistics(query: whole, language: .chinese, today: "2025-01-31").days.isEmpty == false, "no statistics")
    check(try shown.snapshot.payees(query: whole, settings: nil, language: .chinese, today: "2025-01-31").isEmpty, "its entry names no payee")
    _ = try shown.snapshot.claims(settings: nil, language: .chinese, today: "2025-01-31")
    _ = try shown.snapshot.plan(settings: nil, language: .chinese, today: "2025-01-31")
    _ = try shown.snapshot.statement(report: .balanceSheet, query: StatementQuery(time: "nonsense", account: "", filter: "", conversion: "", interval: ""), language: .english, today: "2025-01-31")
    check(false, "a bad time gives no report")
} catch StatementProblem.Time {
} catch {
    check(false, "snapshot: \(error)")
}
// an edit named by its text
let twice = lunch + "\n" + lunch
check(editLines(text: twice, edit: .replace(old: String(lunch.dropLast()), new: "x", at: 5)) == lunch + "\nx\n", "the copy on its line")
check(editLines(text: "\n" + twice, edit: .remove(old: String(lunch.dropLast()), at: 1)) == nil, "neither of two that moved")
check(editLines(text: "银行\n", edit: .renameAccount(from: "A", to: "B")) == "银行\n" && countAccount(text: twice, name: "Assets") == 2, "accounts")
print("swift smoke: ok (\(result.paths.count) files, \(result.entries) entries; \(ledger.directives.count) loaded)")
