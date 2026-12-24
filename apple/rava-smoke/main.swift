// The app's own classes, driven: scripts/app-smoke.sh runs this over a ledger made for it, and answers what the app
// would ask a person. `first` goes through the pages, `again` is the next launch, `hold` waits to be killed.
import AppKit
import WebKit

let phase = CommandLine.arguments[1], dir = URL(fileURLWithPath: CommandLine.arguments[2]).resolvingSymlinksInPath()
let ledger = dir.appendingPathComponent("main.beancount"), other = dir.appendingPathComponent("other.beancount")

@MainActor var answer = true
@MainActor var asked: [String] = []
@MainActor var outside: [URL] = []

func fail(_ what: String, line: Int = #line) -> Never {
    print("FAILED at line \(line): \(what)")
    exit(1)
}
func check(_ ok: Bool, _ what: String, line: Int = #line) { if !ok { fail(what, line: line) } }

/// What a person sees and answers, answered here; the windows stay behind the others.
class TestLedger: LedgerPage {
    override func show() { window.orderBack(nil) }
    override func ask(_ message: String, _ detail: String, yes: String, no: String?, done: @escaping (Bool) -> Void) {
        asked.append(message + "|" + detail)
        let a = answer
        DispatchQueue.main.async { done(a) }
    }
    override func destination(for name: String, done: @escaping (URL?) -> Void) {
        done(answer ? dir.appendingPathComponent(name) : nil)
    }
    override func open(_ url: URL) { outside.append(url) }
    override func another(size: NSSize) -> Page { TestPage(size: size) }
}
class TestPage: Page {
    override func show() { window.orderBack(nil) }
}
class TestApp: App {
    override func page(for ledger: URL) -> LedgerPage { TestLedger(ledger: ledger) }
    override func applicationDidFinishLaunching(_ notification: Notification) {
        Task {
            switch phase {
            case "first": await first(self)
            case "again": await again(self)
            default:
                open(ledger)
                open(other)
                for p in ledgers { await until("a server") { p.engine.address != nil } }
                print(ledgers.map { String($0.engine.pid!) }.joined(separator: " "))
                fflush(stdout)
            }
        }
    }
    func applicationWillTerminate(_ notification: Notification) { print("ok") }
}

@MainActor func until(_ what: String, line: Int = #line, _ ok: () async -> Bool) async {
    for _ in 0..<100 {
        if await ok() { return }
        try? await Task.sleep(for: .milliseconds(100))
    }
    fail("no \(what)", line: line)
}
@MainActor extension Page {
    @discardableResult func js(_ code: String, line: Int = #line) async -> Any? {
        do { return try await web.callAsyncJavaScript(code, contentWorld: .page) } catch { fail("\(code): \(error)", line: line) }
    }
    func at(_ path: String, line: Int = #line) async {
        await until("page \(path), but \(web.url?.absoluteString ?? "none"); asked \(asked)", line: line) {
            guard web.url?.path().hasPrefix(path) == true, !web.isLoading else { return false }
            return (try? await web.callAsyncJavaScript("return document.readyState", contentWorld: .page)) as? String == "complete"
        }
    }
    func go(_ path: String, line: Int = #line) async {
        await js("setTimeout(() => location.assign('\(path)'))", line: line)
        await at(path.components(separatedBy: "?")[0], line: line)
    }
    func picture(_ name: String) async {
        guard let i = try? await web.takeSnapshot(configuration: nil), let d = i.tiffRepresentation,
            let png = NSBitmapImageRep(data: d)?.representation(using: .png, properties: [:])
        else { fail("no picture") }
        try! png.write(to: dir.appendingPathComponent(name))
    }
}
/// From the run loop, as the menu does: AppKit waits for the answer in a loop of its own, which a task would hold up.
@MainActor func quit() { NSApp.perform(#selector(NSApplication.terminate(_:)), with: nil, afterDelay: 0) }
func text(_ u: URL) -> String { (try? String(contentsOf: u, encoding: .utf8)) ?? "" }
func alive(_ pid: Int32) -> Bool { kill(pid, 0) == 0 }

@MainActor func first(_ app: TestApp) async {
    let was = text(ledger)
    app.open(ledger)
    app.open(dir.appendingPathComponent("./main.beancount"))
    check(app.ledgers.count == 1, "one window for one ledger")
    let p = app.ledgers[0]
    await p.at("/income-statement/")
    await p.js("localStorage.setItem('smoke', 'kept')")
    await p.picture("income.png")

    // an entry reaches the file
    await p.go("/add/")
    await p.js("""
        const f = document.querySelector('.entry-form'), r = [...f.querySelectorAll('.posting-row')];
        f.elements.payee.value = 'Smoke'; f.elements.narration.value = 'tea';
        r[0].children[0].value = 'Expenses:Food'; r[0].children[1].value = '3 EUR'; r[1].children[0].value = 'Assets:Cash';
        f.requestSubmit();
        """)
    await until("entry in the file") { text(ledger).contains("\"Smoke\" \"tea\"") }

    // deleting asks: no, then yes
    await p.go("/journal/")
    let entry = await p.js("return [...document.querySelectorAll('tbody')].find((b) => b.textContent.includes('Smoke')).querySelector('a[href*=\"/entry/\"]').getAttribute('href')") as! String
    await p.go(entry)
    answer = false
    asked = []
    await p.js("document.querySelector('.delete').click()")
    await until("question") { !asked.isEmpty }
    try? await Task.sleep(for: .milliseconds(300))
    check(text(ledger).contains("Smoke"), "kept when not agreed to")
    answer = true
    await p.js("setTimeout(() => document.querySelector('.delete').click())")
    await until("deleting") { text(ledger) == was }
    await until("page after deleting") { p.web.url?.path().contains("/entry/") == false && !p.web.isLoading }

    // what is typed holds the page: a link, going back, reloading, closing, quitting
    await p.go("/editor/")
    await p.js("const a = document.querySelector('textarea'); a.value += '\\n; typed'; a.dispatchEvent(new Event('input', { bubbles: true }))")
    check(await p.js("return unsaved()") as? Bool == true, "typed text counts")
    answer = false
    for (what, leave) in [
        ("a link", { await p.js("setTimeout(() => location.assign('/journal/'))") }),
        ("back", { p.web.goBack(); return nil }), ("reload", { p.web.reload(); return nil }),
        ("closing", { p.window.performClose(nil); return nil }), ("quitting", { quit(); return nil }),
    ] as [(String, () async -> Any?)] {
        asked = []
        _ = await leave()
        await until("question on \(what)") { !asked.isEmpty }
        try? await Task.sleep(for: .milliseconds(200))
        check(asked.count == 1, "asked once on \(what): \(asked)")
        check(await p.js("return document.querySelector('textarea').value.endsWith('; typed')") as? Bool == true, "text kept on \(what)")
    }
    answer = true
    await p.go("/holdings/")
    check(text(ledger) == was, "nothing written by leaving")

    // a download, over a file that is there; not when no place is chosen
    await p.go("/query/?query_string=select+account")
    let name = "query_result.csv"
    answer = false
    await p.js("document.querySelector('.files a').click()")
    try? await Task.sleep(for: .milliseconds(500))
    let before = (try? FileManager.default.contentsOfDirectory(atPath: dir.path).filter { $0.hasSuffix(".csv") }) ?? []
    check(before.isEmpty, "nothing downloaded: \(before)")
    answer = true
    for _ in 0..<2 {
        await p.js("document.querySelector('.files a').click()")
        await until("download \(name)") {
            let all = (try? FileManager.default.contentsOfDirectory(atPath: dir.path)) ?? []
            guard let f = all.first(where: { $0.hasSuffix(".csv") }) else { return false }
            let u = dir.appendingPathComponent(f)
            guard text(u).hasPrefix("account") else { return false }
            try? "old".write(to: u, atomically: true, encoding: .utf8)
            return true
        }
    }
    check(p.web.url?.path() == "/query/", "still on the page")

    // a document: in its frame, and in a window of its own
    await p.go("/documents/")
    let paper = await p.js("const a = document.querySelector('a[href*=\"/document/\"]'); a.click(); return a.getAttribute('href')") as! String
    try? await Task.sleep(for: .milliseconds(1000))
    await p.picture("documents.png")
    await p.js("const a = document.createElement('a'); a.href = '\(paper)'; a.target = '_blank'; a.rel = 'noopener'; document.body.append(a); a.click()")
    await until("window for the document") { p.opened.count == 1 && p.opened[0].web.url != nil && !p.opened[0].web.isLoading }
    try? await Task.sleep(for: .milliseconds(700))
    await p.opened[0].picture("document.png")

    // other sites go to the browser, other schemes nowhere
    for u in ["https://example.com/x", "file:///etc/hosts"] {
        await p.js("const a = document.createElement('a'); a.href = '\(u)'; document.body.append(a); a.click()")
    }
    try? await Task.sleep(for: .milliseconds(300))
    check(p.web.url?.path() == "/documents/", "still here: \(p.web.url!)")

    // a server that dies is said, and started again
    asked = []
    let old = p.engine.pid!
    kill(old, SIGKILL)
    await until("word of the server's end") { !asked.isEmpty }
    await until("new server") { p.engine.pid != nil && p.engine.pid != old && p.engine.address != nil }
    await p.at("/documents/")

    // a second ledger has its own; closing it ends that
    app.open(other)
    let q = app.ledgers[1]
    await q.at("/income-statement/")
    let pid = q.engine.pid!
    q.window.performClose(nil)
    await until("end of its server") { !alive(pid) }
    check(app.ledgers.count == 1, "one left")
    check(p.opened.count == 1, "its document is there")
    print("outside \(outside.map(\.absoluteString))")
    quit()
}

@MainActor func again(_ app: TestApp) async {
    check(defaults.stringArray(forKey: "open") == [ledger.path], "open last time: \(defaults.stringArray(forKey: "open") ?? [])")
    app.open(ledger)
    let p = app.ledgers[0]
    await p.at("/income-statement/")
    check(await p.js("return localStorage.getItem('smoke')") as? String == "kept", "what the pages keep")
    quit()
}

DispatchQueue.global().asyncAfter(deadline: .now() + 90) { fail("not done in 90 s") }
setvbuf(stdout, nil, _IOLBF, 0)
MainActor.assumeIsolated {
    let app = TestApp()
    NSApplication.shared.delegate = app
    NSApplication.shared.setActivationPolicy(.accessory)
    NSApplication.shared.run()
}
