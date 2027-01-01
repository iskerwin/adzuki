// The app's own classes, driven: scripts/app-smoke.sh runs this over a ledger made for it, and answers what the app
// would ask a person. `first` goes through the pages, `again` is the next launch, `hold` waits to be killed.
import AppKit
import PDFKit
import WebKit

let phase = CommandLine.arguments[1], dir = URL(fileURLWithPath: CommandLine.arguments[2]).resolvingSymlinksInPath()
let ledger = dir.appendingPathComponent("main.beancount"), other = dir.appendingPathComponent("other.beancount")

@MainActor var answer = true
@MainActor var asked: [String] = []
@MainActor var outside: [URL] = []
@MainActor var chosen = dir.appendingPathComponent("chosen.csv")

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
    override func files(several: Bool, done: @escaping ([URL]?) -> Void) { done([chosen]) }
    override func another(size: NSSize) -> Page { TestPage(size: size) }
    override var printInfo: NSPrintInfo {
        NSPrintInfo(dictionary: [.jobDisposition: NSPrintInfo.JobDisposition.save, .jobSavingURL: dir.appendingPathComponent("sheet.pdf")])
    }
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
        await js("window.left = true; setTimeout(() => location.assign('\(path)'))", line: line)
        await until("leaving for \(path)", line: line) {
            (try? await web.callAsyncJavaScript("return window.left === undefined", contentWorld: .page)) as? Bool == true
        }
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
/// A key as the keyboard sends it.
@MainActor func press(_ p: Page, _ keys: [(String, UInt16)]) async {
    for (c, code) in keys {
        for kind in [NSEvent.EventType.keyDown, .keyUp] {
            let e = NSEvent.keyEvent(
                with: kind, location: .zero, modifierFlags: [], timestamp: ProcessInfo.processInfo.systemUptime,
                windowNumber: p.window.windowNumber, context: nil, characters: c, charactersIgnoringModifiers: c,
                isARepeat: false, keyCode: code)!
            p.window.sendEvent(e)
        }
        try? await Task.sleep(for: .milliseconds(250))
    }
}
let down = ("\u{f701}", UInt16(125)), enter = ("\r", UInt16(36))
func text(_ u: URL) -> String { (try? String(contentsOf: u, encoding: .utf8)) ?? "" }
func alive(_ pid: Int32) -> Bool { kill(pid, 0) == 0 }

@MainActor func first(_ app: TestApp) async {
    let was = text(ledger)
    app.open(ledger)
    app.open(dir.appendingPathComponent("./main.beancount"))
    check(app.ledgers.count == 1, "one window for one ledger")
    let p = app.ledgers[0]
    await p.at("/overview/")
    await p.js("localStorage.setItem('smoke', 'kept')")
    await p.picture("income.png")

    // Enter sends a filter typed; on a suggestion the arrows are on, it takes that
    func type(_ field: String, _ keys: [(String, UInt16)]) async {
        p.window.makeFirstResponder(p.web)
        await p.js("document.querySelector('\(field)').focus()")
        await press(p, keys)
    }
    let food = [("f", UInt16(3)), ("o", UInt16(31)), ("o", UInt16(31)), ("d", UInt16(2))]
    await type(".bar [name=account]", food + [enter])
    await until("filter typed") { p.web.url?.query()?.contains("account=food") == true && !p.web.isLoading }
    await p.go("/income-statement/")
    await type(".bar [name=account]", food)
    await press(p, [down])
    await press(p, [enter])
    await until("suggestion taken") { p.web.url?.query()?.contains("account=Expenses%3AFood") == true && !p.web.isLoading }

    // an entry reaches the file
    await p.go("/add/")
    await p.js("""
        const f = document.querySelector('.entry-form');
        f.querySelector('[name=kind][value=transaction]').click();
        const r = [...f.querySelectorAll('.postings .posting-row')];
        f.elements.payee.value = 'Smoke'; f.elements.narration.value = 'tea';
        r[0].children[0].value = 'Expenses:Food'; r[0].children[1].value = '3 EUR'; r[1].children[0].value = 'Assets:Cash';
        f.requestSubmit();
        """)
    await until("entry in the file") { text(ledger).contains("\"Smoke\" \"tea\"") }
    // saving goes back to the page before, which would undo a move made sooner
    await p.at("/income-statement/")

    // deleting asks in the page's own words: keep, then delete
    await p.go("/journal/")
    let entry = await p.js("return [...document.querySelectorAll('tbody')].find((b) => b.textContent.includes('Smoke')).querySelector('a[href*=\"/entry/\"]').getAttribute('href')") as! String
    await p.go(entry)
    let sure = "document.querySelector('.sure-delete')"
    await p.js("document.querySelector('.delete').click()")
    await until("question") { await p.js("return \(sure)?.open === true") as? Bool == true }
    await p.js("\(sure).querySelector('button[value=keep]').click()")
    try? await Task.sleep(for: .milliseconds(300))
    check(text(ledger).contains("Smoke"), "kept when not agreed to")
    check(await p.js("return \(sure).open") as? Bool == false, "the question closes when kept")
    await p.js("document.querySelector('.delete').click(); setTimeout(() => \(sure).querySelector('button[value=delete]').click())")
    await until("deleting") { text(ledger) == was }
    await until("page after deleting") { p.web.url?.path().contains("/entry/") == false && !p.web.isLoading }
    try? await Task.sleep(for: .milliseconds(300))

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
    let before = (try? FileManager.default.contentsOfDirectory(atPath: dir.path).filter { $0.hasSuffix(".csv") && $0 != "chosen.csv" }) ?? []
    check(before.isEmpty, "nothing downloaded: \(before)")
    answer = true
    for _ in 0..<2 {
        await p.js("document.querySelector('.files a').click()")
        await until("download \(name)") {
            let all = (try? FileManager.default.contentsOfDirectory(atPath: dir.path)) ?? []
            guard let f = all.first(where: { $0.hasSuffix(".csv") && $0 != "chosen.csv" }) else { return false }
            let u = dir.appendingPathComponent(f)
            guard text(u).hasPrefix("account") else { return false }
            try? "old".write(to: u, atomically: true, encoding: .utf8)
            return true
        }
    }
    check(p.web.url?.path() == "/query/", "still on the page")

    // files chosen: a statement, a document
    await p.go("/import/")
    await p.js("document.querySelector('.statements input[type=file]').click()")
    await until("statement") { text(dir.appendingPathComponent("in/chosen.csv")) == text(chosen) }
    await until("list with it") { (try? await p.web.callAsyncJavaScript("return document.body.textContent.includes('chosen.csv')", contentWorld: .page)) as? Bool == true }
    await p.go("/documents/")
    await p.js("[...document.querySelectorAll('.bar button')].at(-1).click()")
    await p.js("document.querySelector('dialog input[type=file]').click()")
    await until("name taken from the file") { await p.js("return document.querySelector('dialog input[type=text]').value") as? String == "chosen.csv" }
    await p.js("document.querySelector('dialog input[data-suggestions], dialog input[list]').value = 'Assets:Cash'; document.querySelector('dialog form').requestSubmit()")
    await until("document") {
        let there = (try? FileManager.default.contentsOfDirectory(atPath: dir.appendingPathComponent("papers/Assets/Cash").path)) ?? []
        return there.contains { $0.hasSuffix("chosen.csv") }
    }
    try? await Task.sleep(for: .milliseconds(500))

    // The preview stays over the list. Its original opens in a separate window.
    await p.go("/documents/")
    await p.js("document.querySelector('a[href$=\".pdf\"]').click()")
    await until("document preview") {
        await p.js("return !!document.querySelector('dialog.preview[open] iframe[src], dialog.preview[open] .preview-pages img')") as? Bool == true
    }
    check(p.web.url?.path() == "/documents/", "the list stays open: \(p.web.url!)")
    await p.picture("documents.png")
    await p.js("document.querySelector('dialog.preview a[target=_blank]').click()")
    await until("window for the document") { p.opened.count == 1 && p.opened[0].web.url != nil && !p.opened[0].web.isLoading }
    try? await Task.sleep(for: .milliseconds(700))
    await p.opened[0].picture("document.png")

    // other sites go to the browser, other schemes nowhere
    for u in ["https://example.com/x", "file:///etc/hosts"] {
        await p.js("const a = document.createElement('a'); a.href = '\(u)'; document.body.append(a); a.click()")
    }
    try? await Task.sleep(for: .milliseconds(300))
    check(p.web.url?.path() == "/documents/", "still here: \(p.web.url!)")

    // a claim's sheet is printed by its button
    await p.go("/claims/?link=reimburse-1")
    await p.js("document.querySelector('[data-print]').click()")
    await until("the sheet as a PDF") { PDFDocument(url: dir.appendingPathComponent("sheet.pdf"))?.string?.contains("Railway") == true }
    let sheet = PDFDocument(url: dir.appendingPathComponent("sheet.pdf"))!
    check(sheet.pageCount == 1 && !sheet.string!.contains("Take off"), "only the sheet: \(sheet.string!)")

    // and with its documents by the other: a picture, and a PDF where poppler is
    try? FileManager.default.removeItem(at: dir.appendingPathComponent("sheet.pdf"))
    await p.js("document.querySelector('[data-with]').click()")
    await until("the documents as a PDF") { PDFDocument(url: dir.appendingPathComponent("sheet.pdf")) != nil }
    let whole = PDFDocument(url: dir.appendingPathComponent("sheet.pdf"))!
    let poppler = FileManager.default.isExecutableFile(atPath: "/opt/homebrew/bin/pdftoppm")
    let statement = PDFDocument(url: dir.appendingPathComponent("papers/Assets/Cash/2026-02-03 bank-2024-01.pdf"))!.pageCount
    check(whole.pageCount == 2 + (poppler ? statement : 0), "a page for each: \(whole.pageCount) \(whole.string!)")
    let second = whole.page(at: 1)!.thumbnail(of: NSSize(width: 60, height: 80), for: .mediaBox)
    let dots = NSBitmapImageRep(data: second.tiffRepresentation!)!
    check((0..<dots.pixelsHigh).contains { y in (0..<dots.pixelsWide).contains { x in y > 8 && (dots.colorAt(x: x, y: y)?.brightnessComponent ?? 1) < 0.8 } }, "the picture is on it")

    // what changed is committed and pushed, by git and the hooks of the person's own
    await p.go("/sync/")
    await p.js("document.querySelector('[name=message]').value = 'From the app'; document.querySelector('form button.main, button.main').click()")
    await until("the commit at the remote") {
        text(dir.appendingPathComponent("there.git/refs/heads/main")) == text(dir.appendingPathComponent(".git/refs/heads/main"))
            && text(dir.appendingPathComponent(".git/logs/HEAD")).contains("From the app")
    }
    await until("word of it") { (try? await p.web.callAsyncJavaScript("return document.readyState === 'complete' && /Pushed|已推送/.test(document.body.textContent)", contentWorld: .page)) as? Bool == true }
    check(text(dir.appendingPathComponent("hooked")).contains("/opt/homebrew/bin"), "the hook's PATH")
    await p.go("/documents/")

    // a server that dies is said, and started again
    asked = []
    let old = p.engine.pid!
    kill(old, SIGKILL)
    await until("word of the server's end") { !asked.isEmpty }
    await until("new server") { p.engine.pid != nil && p.engine.pid != old && p.engine.address != nil }
    await p.at("/documents/")

    // the language: of the pages, the menu, and the next launch
    func speaks(_ press: String, _ page: String, _ file: String) async {
        await p.go("/options/")
        await p.js("document.querySelector('[data-language=\(press)]').click()")
        await until("\(page) after \(press)") {
            (try? await p.web.callAsyncJavaScript("return document.documentElement.lang", contentWorld: .page)) as? String == page
                && NSApp.mainMenu?.items[1].submenu?.title == file
        }
    }
    await speaks("zh", "zh-CN", "文件")
    check(defaults.persistentDomain(forName: Bundle.main.bundleIdentifier!)?["AppleLanguages"] as? [String] == ["zh-Hans"], "kept")
    await speaks("en", "en", "File")
    await p.js("document.querySelector('[data-language=auto]').click()")
    await until("the system's language") {
        defaults.persistentDomain(forName: Bundle.main.bundleIdentifier!)?["AppleLanguages"] == nil
    }

    // a second ledger has its own; closing it ends that
    app.open(other)
    let q = app.ledgers[1]
    await q.at("/overview/")
    let pid = q.engine.pid!
    q.window.performClose(nil)
    await until("end of its server") { !alive(pid) }
    check(app.ledgers.count == 1, "one left: \(app.ledgers.map(\.engine.ledger.path)) \(asked)")
    check(p.opened.count == 1, "its document is there")
    print("outside \(outside.map(\.absoluteString))")
    quit()
}

@MainActor func again(_ app: TestApp) async {
    check(defaults.stringArray(forKey: "open") == [ledger.path], "open last time: \(defaults.stringArray(forKey: "open") ?? [])")
    app.open(ledger)
    let p = app.ledgers[0]
    await p.at("/overview/")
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
