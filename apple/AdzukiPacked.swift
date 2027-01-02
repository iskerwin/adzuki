// Reads `load_packed`'s bytes into the generated Swift types: the same
// `Ledger` that `load` returns, several times faster for a large ledger.
// The layout is in crates/adzuki-ffi/src/pack.rs; the smoke test checks that
// both give equal ledgers.
import Foundation

/// Load `root` as `bean-check` does, through `source`. Equal to
/// `load(root:source:)`, read faster.
public func loadLedger(root: String, source: FileSource) -> Ledger {
    let data = loadPacked(root: root, source: source)
    return data.withUnsafeBytes { raw in
        var r = PackedReader(raw)
        return r.ledger()
    }
}

extension LedgerDb {
    /// The ledger as it reads now: `load()`, read faster.
    public func loadLedger() -> Ledger {
        loadPacked().withUnsafeBytes { raw in
            var r = PackedReader(raw)
            return r.ledger()
        }
    }

    /// The ledger as it reads now, equal to `load()`, sent as the change from `last` (what the last call gave; nil
    /// for none): the directives equal to one of `last`'s are taken from it, only the others are decoded.
    public func loadLedger(since last: (generation: UInt64, ledger: Ledger)?) -> (generation: UInt64, ledger: Ledger) {
        loadDelta(base: last?.generation ?? 0).withUnsafeBytes { raw in
            var r = PackedReader(raw, magic: "ADZ2")
            return r.delta(last)
        }
    }

    /// `loadLedger(since:)` with the same load as a `LedgerSnapshot`, to ask pages of: it stays as loaded, whatever is set
    /// or loaded here later.
    public func loadSnapshot(since last: (generation: UInt64, ledger: Ledger)?)
        -> (load: (generation: UInt64, ledger: Ledger), snapshot: LedgerSnapshot) {
        let made = loadSnapshot(base: last?.generation ?? 0)
        let load = made.delta.withUnsafeBytes { raw in
            var r = PackedReader(raw, magic: "ADZ2")
            return r.delta(last)
        }
        return (load, made.snapshot)
    }
}

/// Bytes from the engine in this process; a bad one is a bug, so it traps.
struct PackedReader {
    private let raw: UnsafeRawBufferPointer
    private var at = 0
    private var strings: [String] = []

    init(_ raw: UnsafeRawBufferPointer, magic: String = "ADZ1") {
        self.raw = raw
        precondition(raw.count >= 8 && Array(raw[0..<4]) == Array(magic.utf8), "not a packed ledger")
        at = 4
        let n = Int(u32())
        strings.reserveCapacity(n)
        for _ in 0..<n {
            let len = Int(u32())
            strings.append(String(decoding: UnsafeRawBufferPointer(rebasing: raw[at..<at + len]), as: UTF8.self))
            at += len
        }
    }

    private mutating func byte() -> UInt8 {
        let b = raw[at]
        at += 1
        return b
    }

    private mutating func u32() -> UInt32 {
        let v = raw.loadUnaligned(fromByteOffset: at, as: UInt32.self)
        at += 4
        return UInt32(littleEndian: v)
    }

    private mutating func u64() -> UInt64 {
        let v = raw.loadUnaligned(fromByteOffset: at, as: UInt64.self)
        at += 8
        return UInt64(littleEndian: v)
    }

    private mutating func i64() -> Int64 {
        let v = raw.loadUnaligned(fromByteOffset: at, as: Int64.self)
        at += 8
        return Int64(littleEndian: v)
    }

    private mutating func bool() -> Bool { byte() != 0 }
    private mutating func str() -> String { strings[Int(u32())] }
    private mutating func optStr() -> String? { byte() == 0 ? nil : str() }

    private mutating func list<T>(_ item: (inout PackedReader) -> T) -> [T] {
        let n = Int(u32())
        var out: [T] = []
        out.reserveCapacity(n)
        for _ in 0..<n { out.append(item(&self)) }
        return out
    }

    private mutating func opt<T>(_ item: (inout PackedReader) -> T) -> T? {
        byte() == 0 ? nil : item(&self)
    }

    private mutating func strs() -> [String] { list { $0.str() } }

    mutating func ledger() -> Ledger {
        let files = strs()
        let directives = list { $0.directive() }
        let errors = list { $0.error() }
        let options = list { $0.optionEntry() }
        return Ledger(files: files, directives: directives, errors: errors, options: options)
    }

    /// `load_delta`'s form: the directives as runs, each taken from `last` or decoded
    mutating func delta(_ last: (generation: UInt64, ledger: Ledger)?) -> (generation: UInt64, ledger: Ledger) {
        let base = u64(), generation = u64()
        precondition(base == 0 || last?.generation == base, "a change from a load not given")
        let from = base == 0 ? [] : last!.ledger.directives
        let files = strs()
        var directives: [Directive] = []
        directives.reserveCapacity(from.count)
        for _ in 0..<Int(u32()) {
            if byte() == 0 {
                let start = Int(u32()), count = Int(u32())
                directives += from[start..<start + count]
            } else {
                directives += list { $0.directive() }
            }
        }
        let errors = list { $0.error() }
        let options = list { $0.optionEntry() }
        return (generation, Ledger(files: files, directives: directives, errors: errors, options: options))
    }

    private mutating func error() -> LedgerError {
        let kind = str(), file = str(), line = u32(), message = str()
        return LedgerError(kind: kind, file: file, line: line, message: message)
    }

    private mutating func optionEntry() -> OptionEntry {
        let name = str()
        return OptionEntry(name: name, value: optionValue())
    }

    private mutating func optionValue() -> OptionValue {
        switch byte() {
        case 0: return .null
        case 1: return .bool(value: bool())
        case 2: return .int(value: i64())
        case 3: return .str(value: str())
        case 4: return .number(value: str())
        case 5: return .list(items: list { $0.optionValue() })
        case 6: return .pairs(items: list { r in
            let key = r.str()
            return OptionPair(key: key, value: r.optionValue())
        })
        case let c: preconditionFailure("OptionValue case \(c)")
        }
    }

    private mutating func directive() -> Directive {
        let date = str(), file = str(), line = u32()
        let source = opt { $0.sourceRange() }
        let meta = metas()
        return Directive(date: date, file: file, line: line, source: source, meta: meta, kind: kind())
    }

    private mutating func sourceRange() -> SourceRange {
        let file = str(), start = u32(), end = u32(), first = u32(), last = u32()
        return SourceRange(file: file, start: start, end: end, firstLine: first, lastLine: last)
    }

    private mutating func metas() -> [MetaEntry] {
        list { r in
            let key = r.str()
            return MetaEntry(key: key, value: r.metaValue())
        }
    }

    private mutating func metaValue() -> MetaValue {
        switch byte() {
        case 0: return .str(value: str())
        case 1: return .account(value: str())
        case 2: return .number(value: str())
        case 3: return .date(value: str())
        case 4: return .bool(value: bool())
        case 5: return .null
        case 6: return .amount(value: amount())
        case 7:
            let per = list { r in
                let currency = r.str()
                return CurrencyNumber(currency: currency, number: r.str())
            }
            return .tolerances(perCurrency: per, default: str())
        case let c: preconditionFailure("MetaValue case \(c)")
        }
    }

    private mutating func amount() -> Amount {
        let number = optStr()
        return Amount(number: number, currency: optStr())
    }

    private mutating func posting() -> Posting {
        let account = str()
        let units = opt { $0.amount() }
        let cost = opt { $0.cost() }
        let price = opt { $0.amount() }
        let flag = optStr()
        let meta = opt { $0.metas() }
        return Posting(account: account, units: units, cost: cost, price: price, flag: flag, meta: meta, line: u32())
    }

    private mutating func cost() -> PostingCost {
        switch byte() {
        case 0:
            let number = str(), currency = str(), date = optStr()
            return .cost(number: number, currency: currency, date: date, label: optStr())
        case 1:
            let per = optStr(), total = optStr(), hasTotal = bool(), currency = optStr()
            let date = optStr(), label = optStr()
            return .spec(numberPer: per, numberTotal: total, hasTotal: hasTotal, currency: currency,
                         date: date, label: label, merge: bool())
        case let c: preconditionFailure("PostingCost case \(c)")
        }
    }

    private mutating func kind() -> DirectiveKind {
        switch byte() {
        case 0:
            let account = str()
            let currencies = opt { $0.strs() }
            return .open(account: account, currencies: currencies, booking: optStr())
        case 1: return .close(account: str())
        case 2: return .commodity(currency: str())
        case 3:
            let account = str()
            return .pad(account: account, sourceAccount: str())
        case 4:
            let account = str(), amount = amount(), tolerance = optStr()
            return .balance(account: account, amount: amount, tolerance: tolerance, diffAmount: opt { $0.amount() })
        case 5:
            let flag = str(), payee = optStr(), narration = str(), tags = strs(), links = strs()
            return .transaction(flag: flag, payee: payee, narration: narration, tags: tags, links: links,
                                postings: list { $0.posting() })
        case 6:
            let account = str(), comment = str(), tags = strs()
            return .note(account: account, comment: comment, tags: tags, links: strs())
        case 7:
            let kind = str()
            return .event(kind: kind, description: str())
        case 8:
            let name = str()
            return .query(name: name, queryString: str())
        case 9:
            let currency = str()
            return .price(currency: currency, amount: amount())
        case 10:
            let account = str(), filename = str(), tags = strs()
            return .document(account: account, filename: filename, tags: tags, links: strs())
        case 11:
            let kind = str()
            return .custom(kind: kind, values: opt { r in
                r.list { r in
                    let value = r.metaValue()
                    return CustomValue(value: value, typeName: r.str())
                }
            })
        case let c: preconditionFailure("DirectiveKind case \(c)")
        }
    }
}
