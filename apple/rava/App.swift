import AppKit
import UniformTypeIdentifiers

/// What the app keeps: the ports of the ledgers, those open, the zoom.
@MainActor let defaults = UserDefaults.standard

@MainActor
class App: NSObject, NSApplicationDelegate, NSMenuDelegate {
    private(set) var ledgers: [LedgerPage] = []
    private var ending = false

    func page(for ledger: URL) -> LedgerPage { LedgerPage(ledger: ledger) }

    /// A ledger has one window.
    func open(_ url: URL) {
        let ledger = url.standardizedFileURL.resolvingSymlinksInPath()
        if let there = ledgers.first(where: { $0.engine.ledger == ledger }) { return there.show() }
        let p = page(for: ledger)
        p.closed = { [weak self, weak p] in
            self?.ledgers.removeAll { $0 === p }
            self?.keep()
        }
        ledgers.append(p)
        keep()
        NSDocumentController.shared.noteNewRecentDocumentURL(ledger)
        p.show()
        p.start()
    }

    /// The ledgers open now are opened next time.
    private func keep() {
        if !ending { defaults.set(ledgers.map(\.engine.ledger.path), forKey: "open") }
    }

    func applicationWillFinishLaunching(_ notification: Notification) {
        NSApp.mainMenu = menu()
    }

    func application(_ application: NSApplication, open urls: [URL]) {
        for u in urls where u.isFileURL { open(u) }
    }

    func applicationDidFinishLaunching(_ notification: Notification) {
        guard ledgers.isEmpty else { return }
        let last = defaults.stringArray(forKey: "open") ?? []
        for path in last where FileManager.default.fileExists(atPath: path) { open(URL(fileURLWithPath: path)) }
        if ledgers.isEmpty { choose(nil) }
    }

    func applicationShouldHandleReopen(_ sender: NSApplication, hasVisibleWindows: Bool) -> Bool {
        if ledgers.isEmpty { choose(nil) }
        return true
    }

    func applicationShouldTerminate(_ sender: NSApplication) -> NSApplication.TerminateReply {
        var left = ledgers
        func next() {
            guard let p = left.popLast() else {
                ending = true
                return sender.reply(toApplicationShouldTerminate: true)
            }
            p.leave { $0 ? next() : sender.reply(toApplicationShouldTerminate: false) }
        }
        if left.isEmpty { return .terminateNow }
        // the reply can't come before this returns
        DispatchQueue.main.async { next() }
        return .terminateLater
    }

    @objc func choose(_ sender: Any?) {
        let p = NSOpenPanel()
        p.allowedContentTypes = ["beancount", "bean", "adzuki"].compactMap { UTType(filenameExtension: $0) }
        p.message = t("Choose a ledger's main file", "选择账本的主文件")
        NSApp.activate(ignoringOtherApps: true)
        if p.runModal() == .OK, let u = p.url { open(u) }
    }

    // ── the menu ──

    func speakMenu() { NSApp.mainMenu = menu() }

    private func menu() -> NSMenu {
        let bar = NSMenu()
        func add(_ title: String, _ items: [NSMenuItem]) -> NSMenu {
            let m = NSMenu(title: title), holder = NSMenuItem()
            items.forEach(m.addItem)
            holder.submenu = m
            bar.addItem(holder)
            return m
        }
        func item(_ title: String, _ action: Selector?, _ key: String = "", _ with: NSEvent.ModifierFlags = .command)
            -> NSMenuItem
        {
            let i = NSMenuItem(title: title, action: action, keyEquivalent: key)
            i.keyEquivalentModifierMask = with
            return i
        }
        _ = add("Rava", [
            item(t("About Rava", "关于 Rava"), #selector(NSApplication.orderFrontStandardAboutPanel(_:))),
            .separator(),
            item(t("Hide Rava", "隐藏 Rava"), #selector(NSApplication.hide(_:)), "h"),
            item(t("Hide Others", "隐藏其他"), #selector(NSApplication.hideOtherApplications(_:)), "h", [.command, .option]),
            item(t("Show All", "全部显示"), #selector(NSApplication.unhideAllApplications(_:))),
            .separator(),
            item(t("Quit Rava", "退出 Rava"), #selector(NSApplication.terminate(_:)), "q"),
        ])
        let open = item(t("Open…", "打开…"), #selector(choose(_:)), "o"), recent = item(t("Open Recent", "最近打开"), nil)
        open.target = self
        recent.submenu = NSMenu()
        recent.submenu?.delegate = self
        _ = add(t("File", "文件"), [
            open, recent, .separator(),
            item(t("Close", "关闭"), #selector(NSWindow.performClose(_:)), "w"),
            item(t("Print…", "打印…"), #selector(Page.printPage(_:)), "p"),
        ])
        _ = add(t("Edit", "编辑"), [
            item(t("Undo", "撤销"), Selector(("undo:")), "z"),
            item(t("Redo", "重做"), Selector(("redo:")), "z", [.command, .shift]),
            .separator(),
            item(t("Cut", "剪切"), #selector(NSText.cut(_:)), "x"),
            item(t("Copy", "拷贝"), #selector(NSText.copy(_:)), "c"),
            item(t("Paste", "粘贴"), #selector(NSText.paste(_:)), "v"),
            item(t("Select All", "全选"), #selector(NSText.selectAll(_:)), "a"),
        ])
        _ = add(t("View", "显示"), [
            item(t("Reload", "重新载入"), #selector(Page.reloadPage(_:)), "r"),
            item(t("Back", "后退"), #selector(Page.goBack(_:)), "["),
            item(t("Forward", "前进"), #selector(Page.goForward(_:)), "]"),
            .separator(),
            item(t("Actual Size", "实际大小"), #selector(Page.actualSize(_:)), "0"),
            item(t("Zoom In", "放大"), #selector(Page.zoomIn(_:)), "="),
            item(t("Zoom Out", "缩小"), #selector(Page.zoomOut(_:)), "-"),
            .separator(),
            item(t("Enter Full Screen", "全屏"), #selector(NSWindow.toggleFullScreen(_:)), "f", [.command, .control]),
        ])
        NSApp.windowsMenu = add(t("Window", "窗口"), [
            item(t("Minimize", "最小化"), #selector(NSWindow.performMiniaturize(_:)), "m"),
            item(t("Zoom", "缩放"), #selector(NSWindow.performZoom(_:))),
        ])
        return bar
    }

    func menuNeedsUpdate(_ menu: NSMenu) {
        menu.removeAllItems()
        for u in NSDocumentController.shared.recentDocumentURLs {
            let i = menu.addItem(withTitle: u.lastPathComponent, action: #selector(openRecent(_:)), keyEquivalent: "")
            i.target = self
            i.representedObject = u
            i.toolTip = u.path
        }
    }

    @objc private func openRecent(_ sender: NSMenuItem) {
        if let u = sender.representedObject as? URL { open(u) }
    }
}
