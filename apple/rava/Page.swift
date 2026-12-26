import AppKit
import WebKit

/// A window on Rava's pages: a ledger's, or one that a page opened (a document).
@MainActor
class Page: NSObject, NSWindowDelegate, WKNavigationDelegate, WKUIDelegate, WKDownloadDelegate {
    let window: NSWindow
    let web: WKWebView
    /// The server's address: the only one shown here.
    var home: URL?
    var closed: (() -> Void)?

    private var watching: [NSKeyValueObservation] = []
    private var pages: [Page] = []
    /// Whether leaving what is typed was agreed to, for the closing that follows.
    private var agreed = false
    private var downloads: [ObjectIdentifier: (from: URL, to: URL)] = [:]

    init(size: NSSize) {
        let c = WKWebViewConfiguration()
        c.preferences.isElementFullscreenEnabled = false
        // a web view does nothing for a page's own print()
        let printing = Printing()
        c.userContentController.add(printing, name: "print")
        c.userContentController.add(Speaking(), name: "language")
        c.userContentController.addUserScript(
            WKUserScript(
                source: "window.print = () => webkit.messageHandlers.print.postMessage(null)",
                injectionTime: .atDocumentStart, forMainFrameOnly: true))
        web = WKWebView(frame: NSRect(origin: .zero, size: size), configuration: c)
        window = NSWindow(
            contentRect: web.frame, styleMask: [.titled, .closable, .miniaturizable, .resizable], backing: .buffered,
            defer: false)
        super.init()
        printing.page = self
        window.isReleasedWhenClosed = false
        window.contentView = web
        window.minSize = NSSize(width: 360, height: 400)
        window.delegate = self
        web.navigationDelegate = self
        web.uiDelegate = self
        web.allowsBackForwardNavigationGestures = true
        web.pageZoom = zoom
        watching.append(web.observe(\.title) { [weak self] w, _ in
            MainActor.assumeIsolated {
                if let title = w.title, !title.isEmpty { self?.window.title = title }
            }
        })
    }

    func show() {
        window.makeKeyAndOrderFront(nil)
    }

    // ── what is asked of the person; the smoke test answers in their place ──

    func ask(_ message: String, _ detail: String, yes: String, no: String?, done: @escaping (Bool) -> Void) {
        let a = NSAlert()
        a.messageText = message
        a.informativeText = detail
        let agree = a.addButton(withTitle: yes)
        if let no {
            // Return and Escape are the safe answer
            agree.keyEquivalent = ""
            a.addButton(withTitle: no).keyEquivalent = "\r"
            a.window.initialFirstResponder = a.buttons[1]
        }
        a.beginSheetModal(for: window) { done($0 == .alertFirstButtonReturn) }
    }

    func destination(for name: String, done: @escaping (URL?) -> Void) {
        let p = NSSavePanel()
        p.nameFieldStringValue = name
        p.beginSheetModal(for: window) { done($0 == .OK ? p.url : nil) }
    }

    func files(several: Bool, done: @escaping ([URL]?) -> Void) {
        let p = NSOpenPanel()
        p.allowsMultipleSelection = several
        p.beginSheetModal(for: window) { done($0 == .OK ? p.urls : nil) }
    }

    func open(_ outside: URL) {
        NSWorkspace.shared.open(outside)
    }

    func another(size: NSSize) -> Page { Page(size: size) }

    // ── leaving a page ──

    /// Goes on when nothing typed would be lost, or when that is agreed to. A save under way is waited for.
    func leave(then: @escaping (Bool) -> Void) {
        let state = "[typeof unsaved === 'function' && unsaved(), typeof busy === 'number' ? busy : 0]"
        var answered = false
        let decide = { (dirty: Bool) in
            if !dirty { return then(true) }
            self.ask(
                t("Leave without saving?", "不保存就离开？"),
                t("What you typed on this page will be lost.", "这一页上输入的内容会丢失。"),
                yes: t("Leave", "离开"), no: t("Stay", "留下"), done: then)
        }
        web.evaluateJavaScript(state) { value, _ in
            if answered { return }
            answered = true
            let v = value as? [Any]
            if (v?.last as? Int ?? 0) > 0 {
                DispatchQueue.main.asyncAfter(deadline: .now() + 0.1) { self.leave(then: then) }
            } else {
                decide(v?.first as? Bool ?? false)
            }
        }
        // a page that doesn't answer may hold something
        DispatchQueue.main.asyncAfter(deadline: .now() + 3) {
            if answered { return }
            answered = true
            decide(true)
        }
    }

    func windowShouldClose(_ sender: NSWindow) -> Bool {
        if agreed { return true }
        leave { if $0 { self.close() } }
        return false
    }

    func close() {
        agreed = true
        window.close()
    }

    func windowWillClose(_ notification: Notification) {
        for p in pages { p.close() }
        pages = []
        web.stopLoading()
        closed?()
    }

    // ── where a page may go ──

    private func own(_ url: URL) -> Bool {
        guard let home else { return false }
        return url.scheme == home.scheme && url.host == home.host && url.port == home.port
    }

    func webView(
        _ webView: WKWebView, decidePolicyFor action: WKNavigationAction,
        decisionHandler: @escaping @MainActor (WKNavigationActionPolicy) -> Void
    ) {
        guard let url = action.request.url else { return decisionHandler(.cancel) }
        if action.targetFrame?.isMainFrame == false, url.absoluteString.hasPrefix("about:") {
            return decisionHandler(.allow)
        }
        guard own(url) else {
            if ["http", "https", "mailto"].contains(url.scheme), action.navigationType == .linkActivated { open(url) }
            return decisionHandler(.cancel)
        }
        if action.shouldPerformDownload { return decisionHandler(.download) }
        let same = { (u: URL?) in u?.absoluteString.split(separator: "#").first }
        // a new window, a frame, a place on this page: nothing is left
        guard action.targetFrame?.isMainFrame == true, web.url != nil,
            action.navigationType == .reload || url.fragment == nil || same(url) != same(web.url)
        else { return decisionHandler(.allow) }
        leave { decisionHandler($0 ? .allow : .cancel) }
    }

    func webView(
        _ webView: WKWebView, decidePolicyFor response: WKNavigationResponse,
        decisionHandler: @escaping @MainActor (WKNavigationResponsePolicy) -> Void
    ) {
        let said = (response.response as? HTTPURLResponse)?.value(forHTTPHeaderField: "Content-Disposition") ?? ""
        decisionHandler(said.hasPrefix("attachment") || !response.canShowMIMEType ? .download : .allow)
    }

    func webView(
        _ webView: WKWebView, createWebViewWith configuration: WKWebViewConfiguration, for action: WKNavigationAction,
        windowFeatures: WKWindowFeatures
    ) -> WKWebView? {
        guard let url = action.request.url, own(url) else { return nil }
        let p = another(size: NSSize(width: 860, height: 760))
        p.home = home
        p.window.title = url.lastPathComponent
        p.closed = { [weak self, weak p] in self?.pages.removeAll { $0 === p } }
        pages.append(p)
        p.web.load(URLRequest(url: url))
        p.window.center()
        p.show()
        return nil
    }

    var opened: [Page] { pages }

    func webViewWebContentProcessDidTerminate(_ webView: WKWebView) {
        web.reload()
    }

    // ── dialogs of the page ──

    func webView(
        _ webView: WKWebView, runJavaScriptAlertPanelWithMessage message: String, initiatedByFrame frame: WKFrameInfo,
        completionHandler: @escaping @MainActor () -> Void
    ) {
        ask(message, "", yes: t("OK", "好"), no: nil) { _ in completionHandler() }
    }

    func webView(
        _ webView: WKWebView, runJavaScriptConfirmPanelWithMessage message: String,
        initiatedByFrame frame: WKFrameInfo, completionHandler: @escaping @MainActor (Bool) -> Void
    ) {
        ask(message, "", yes: t("OK", "好"), no: t("Cancel", "取消"), done: completionHandler)
    }

    func webView(
        _ webView: WKWebView, runOpenPanelWith parameters: WKOpenPanelParameters, initiatedByFrame frame: WKFrameInfo,
        completionHandler: @escaping @MainActor ([URL]?) -> Void
    ) {
        files(several: parameters.allowsMultipleSelection, done: completionHandler)
    }

    // ── downloads ──

    func webView(_ webView: WKWebView, navigationAction: WKNavigationAction, didBecome download: WKDownload) {
        download.delegate = self
    }

    func webView(_ webView: WKWebView, navigationResponse: WKNavigationResponse, didBecome download: WKDownload) {
        download.delegate = self
    }

    /// It is loaded aside, so that a file it replaces is there until the new one is whole.
    func download(
        _ download: WKDownload, decideDestinationUsing response: URLResponse, suggestedFilename: String,
        completionHandler: @escaping @MainActor (URL?) -> Void
    ) {
        destination(for: suggestedFilename) { to in
            guard let to else {
                completionHandler(nil)
                return self.emptied()
            }
            do {
                let aside = try FileManager.default.url(
                    for: .itemReplacementDirectory, in: .userDomainMask, appropriateFor: to, create: true)
                let from = aside.appendingPathComponent(to.lastPathComponent)
                self.downloads[ObjectIdentifier(download)] = (from, to)
                completionHandler(from)
            } catch {
                completionHandler(nil)
                self.wrong(error)
            }
        }
    }

    func downloadDidFinish(_ download: WKDownload) {
        guard let (from, to) = downloads.removeValue(forKey: ObjectIdentifier(download)) else { return }
        do {
            _ = try FileManager.default.replaceItemAt(to, withItemAt: from)
            try? FileManager.default.removeItem(at: from.deletingLastPathComponent())
            emptied()
        } catch { wrong(error) }
    }

    func download(_ download: WKDownload, didFailWithError error: Error, resumeData: Data?) {
        guard let (from, _) = downloads.removeValue(forKey: ObjectIdentifier(download)) else { return }
        try? FileManager.default.removeItem(at: from.deletingLastPathComponent())
        wrong(error)
    }

    private func wrong(_ error: Error) {
        ask(t("The file was not saved", "文件没有保存"), error.localizedDescription, yes: t("OK", "好"), no: nil) { _ in }
    }

    /// A window opened for what turned out to be a download has nothing to show.
    private func emptied() {
        if web.backForwardList.currentItem == nil { close() }
    }

    // ── the menu ──

    @objc func reloadPage(_ sender: Any?) { web.reload() }
    @objc func goBack(_ sender: Any?) { web.goBack() }
    @objc func goForward(_ sender: Any?) { web.goForward() }
    @objc func zoomIn(_ sender: Any?) { zoom = min(zoom * 1.1, 3) }
    @objc func zoomOut(_ sender: Any?) { zoom = max(zoom / 1.1, 0.5) }
    @objc func actualSize(_ sender: Any?) { zoom = 1 }
    @objc func printPage(_ sender: Any?) {
        let job = web.printOperation(with: printInfo)
        job.view?.frame = web.bounds
        job.showsPrintPanel = printInfo.jobDisposition != .save
        job.runModal(for: window, delegate: nil, didRun: nil, contextInfo: nil)
    }

    /// The smoke test prints to a file.
    var printInfo: NSPrintInfo { .shared }

    private var zoom: CGFloat {
        get { max(defaults.double(forKey: "zoom"), 0) == 0 ? 1 : defaults.double(forKey: "zoom") }
        set {
            defaults.set(newValue, forKey: "zoom")
            web.pageZoom = newValue
        }
    }
}

/// A ledger's window, and the server it shows.
@MainActor
class LedgerPage: Page {
    let engine: Engine

    init(ledger: URL) {
        engine = Engine(ledger: ledger)
        super.init(size: NSSize(width: 1280, height: 860))
        window.title = ledger.lastPathComponent
        window.representedURL = ledger
        window.center()
        window.setFrameAutosaveName(ledger.path)
        engine.died = { [weak self] said in self?.failed(said) }
    }

    func start() {
        let ports = { defaults.dictionary(forKey: "ports") as? [String: Int] ?? [:] }
        let ledger = engine.ledger.path
        engine.start(port: ports()[ledger] ?? 0) { [weak self] result in
            guard let self else { return }
            switch result {
            case .success(let url):
                defaults.set(ports().merging([ledger: url.port ?? 0]) { $1 }, forKey: "ports")
                self.home = url
                // after a restart, the page that was shown
                var at = self.web.url.flatMap { URLComponents(url: $0, resolvingAgainstBaseURL: false) }
                at?.port = url.port
                self.web.load(URLRequest(url: at?.url ?? url))
            case .failure(let f): self.failed(f.said)
            }
        }
    }

    private func failed(_ said: String) {
        ask(
            t("The ledger can't be shown", "无法显示账本"), said, yes: t("Try Again", "重试"), no: t("Close", "关闭")
        ) { again in
            if again { self.start() } else { self.close() }
        }
    }

    override func windowWillClose(_ notification: Notification) {
        super.windowWillClose(notification)
        engine.stop()
    }
}

/// The page's `print()`. The web view keeps what it tells, so this doesn't keep the page.
@MainActor
private class Printing: NSObject, WKScriptMessageHandler {
    weak var page: Page?
    func userContentController(_ c: WKUserContentController, didReceive message: WKScriptMessage) {
        page?.printPage(nil)
    }
}

/// The language chosen on the options page.
@MainActor
private class Speaking: NSObject, WKScriptMessageHandler {
    func userContentController(_ c: WKUserContentController, didReceive message: WKScriptMessage) {
        guard let language = message.body as? String else { return }
        speak(language)
        (NSApp.delegate as? App)?.speakMenu()
    }
}
