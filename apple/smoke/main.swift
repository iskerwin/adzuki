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
check(version() == "0.1.0", "version is \(version())")
check(result.paths == ["/l/journals/2025.bean", "/l/journals/2026.bean", "/l/main.bean"], "paths \(result.paths)")
check(result.entries == 1, "entries \(result.entries)")
let errors = result.errors.map { "\($0.kind) \($0.file):\($0.line) \($0.message)" }
check(errors == [
    "LoadError <load>:0 File glob \"missing.bean\" does not match any files",
    "LexerError /l/journals/2026.bean:2 Invalid token: 'Hello'",
], "errors \(errors)")
print("swift smoke: ok (\(result.paths.count) files, \(result.entries) entries)")
