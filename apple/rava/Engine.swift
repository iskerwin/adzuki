import Foundation

/// `adzuki serve` for one ledger, from the app's own bundle. It ends with the app, however that ends: it reads the
/// pipe this process holds.
@MainActor
final class Engine {
    let ledger: URL
    private(set) var address: URL?
    /// Called when it ends by itself, with what it said.
    var died: ((String) -> Void)?

    private var process: Process?
    private var hold: Pipe?

    init(ledger: URL) {
        self.ledger = ledger
    }

    var pid: Int32? { process?.processIdentifier }

    /// Starts it on the port the ledger had before, since what the pages keep (accounts unfolded, recent queries)
    /// belongs to the address, or on a free one.
    func start(port: Int, done: @escaping (Result<URL, Failure>) -> Void) {
        launch(port: port) { [weak self] result in
            guard case .failure = result, port != 0, let self else { return done(result) }
            self.launch(port: 0, done: done)
        }
    }

    func stop() {
        died = nil
        process?.terminationHandler = nil
        try? hold?.fileHandleForWriting.close()
        process = nil
        address = nil
    }

    struct Failure: Error { let said: String }

    private func launch(port: Int, done: @escaping (Result<URL, Failure>) -> Void) {
        let p = Process(), out = Pipe(), err = Pipe(), hold = Pipe()
        p.executableURL = Bundle.main.bundleURL.appendingPathComponent("Contents/Helpers/adzuki")
        p.arguments = ["serve", ledger.path, "--port", String(port), "--with-parent"]
        // the Finder starts apps without the shell's PATH, and pdftotext is found through it
        var env = ProcessInfo.processInfo.environment
        env["PATH"] = "/opt/homebrew/bin:/usr/local/bin:" + (env["PATH"] ?? "/usr/bin:/bin")
        p.environment = env
        (p.standardInput, p.standardOutput, p.standardError) = (hold, out, err)

        let said = Lines(), printed = Lines()
        var waiting: ((Result<URL, Failure>) -> Void)? = done
        err.fileHandleForReading.readabilityHandler = { h in
            let d = h.availableData
            if d.isEmpty { h.readabilityHandler = nil } else { said.add(d) }
        }
        out.fileHandleForReading.readabilityHandler = { h in
            let d = h.availableData
            if d.isEmpty { h.readabilityHandler = nil; return }
            printed.add(d)
            guard let line = printed.first, let url = URL(string: line) else { return }
            DispatchQueue.main.async {
                self.address = url
                waiting?(.success(url))
                waiting = nil
            }
        }
        p.terminationHandler = { _ in
            // what it said last may still be on its way
            DispatchQueue.main.asyncAfter(deadline: .now() + 0.1) {
                guard self.process === p else { return }
                self.process = nil
                self.address = nil
                if let w = waiting {
                    waiting = nil
                    w(.failure(Failure(said: said.text)))
                } else {
                    self.died?(said.text)
                }
            }
        }
        do {
            try p.run()
            process = p
            self.hold = hold
        } catch {
            waiting = nil
            done(.failure(Failure(said: error.localizedDescription)))
        }
    }
}

/// Output as it comes, from whichever thread.
private final class Lines: @unchecked Sendable {
    private let lock = NSLock()
    private var data = Data()

    func add(_ d: Data) { lock.withLock { data.append(d) } }
    var text: String { lock.withLock { String(decoding: data, as: UTF8.self) }.trimmingCharacters(in: .whitespacesAndNewlines) }
    /// The first line, once it is whole.
    var first: String? {
        lock.withLock {
            data.firstIndex(of: 10).map { String(decoding: data[..<$0], as: UTF8.self) }
        }
    }
}

/// The menu's and the panels' language: the system's, or the one chosen on the options page.
@MainActor private(set) var chinese = Locale.preferredLanguages.first?.hasPrefix("zh") ?? false

/// Takes `zh`, `en`, or `auto` for the system's, now and the next time the app starts.
@MainActor func speak(_ language: String) {
    let own = UserDefaults.standard, key = "AppleLanguages"
    switch language {
    case "zh":
        own.set(["zh-Hans"], forKey: key)
        chinese = true
    case "en":
        own.set(["en"], forKey: key)
        chinese = false
    default:
        own.removeObject(forKey: key)
        chinese = own.stringArray(forKey: key)?.first?.hasPrefix("zh") ?? false
    }
}
@MainActor func t(_ en: String, _ zh: String) -> String { chinese ? zh : en }
