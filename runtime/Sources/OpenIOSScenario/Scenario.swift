import Foundation

// OpenIOS simulator runtime: scenarios. One JSON file describes what the fake
// hardware and services answer (permissions, camera, speech, store, photos,
// clock, locale). Every stub framework asks this module instead of keeping its
// own parser. See runtime/README.md for the file format.
//
// A scenario drives a preview approximation. Nothing here is real iOS output.

// MARK: - Model

public enum PermissionKind: String, CaseIterable, Sendable {
    case camera, microphone, speech, photos, notifications
}

public enum PermissionStatus: String, Sendable {
    case notDetermined, denied, restricted, authorized, limited, provisional
}

/// What a permission reports and what happens when the app asks for it.
public struct PermissionSetting: Sendable, Equatable {
    public var status: PermissionStatus
    public var onRequest: PermissionStatus

    public static let denied = PermissionSetting(status: .denied, onRequest: .denied)
}

public struct CameraScenario: Sendable {
    public enum Source: Sendable {
        case testPattern
        /// Absolute path of an uncompressed BMP.
        case image(path: String)
    }

    public var source: Source = .testPattern
    public var width = 320
    public var height = 240
    public var frameRate = 10.0
    public var frameCount = 30
}

public struct SpeechLine: Sendable {
    public var atMs: Int
    public var text: String
    public var isFinal: Bool
}

public struct SpeechScenario: Sendable {
    public var locale = "en-US"
    public var lines: [SpeechLine] = []
}

public enum PurchaseOutcome: String, Sendable {
    case success, cancelled, pending, failed
}

public struct StorePeriod: Sendable, Hashable {
    public enum Unit: String, Sendable { case day, week, month, year }
    public var unit: Unit
    public var value: Int
}

public struct StoreProductScenario: Sendable {
    public var id: String
    public var name: String
    public var description: String
    /// Decimal text such as "4.99".
    public var price: String
    public var displayPrice: String?
    public var period: StorePeriod?
    public var freeTrial: StorePeriod?
}

public struct StoreScenario: Sendable {
    public var currency = "USD"
    public var products: [StoreProductScenario] = []
    public var purchase = PurchaseOutcome.success
    /// Product ids that count as already purchased.
    public var entitled: [String] = []
}

public struct PhotoAssetScenario: Sendable {
    public var id: String
    public var width: Int
    public var height: Int
    public var isVideo: Bool
    public var createdAt: Date?
    public var durationSeconds: Double
}

public struct PhotosScenario: Sendable {
    public var assets: [PhotoAssetScenario] = []
}

public struct ClockScenario: Sendable {
    public var now: Date
    /// When false the clock starts at `now` and then runs.
    public var frozen: Bool
}

public struct Scenario: Sendable {
    public var name: String?
    public var permissions: [PermissionKind: PermissionSetting] = [:]
    public var camera: CameraScenario?
    public var speech: SpeechScenario?
    public var store: StoreScenario?
    public var photos: PhotosScenario?
    public var clock: ClockScenario?
    public var locale: String?

    /// No file: the safe defaults every stub already had (everything denied, no devices).
    public static let empty = Scenario()

    public func permission(_ kind: PermissionKind) -> PermissionSetting {
        permissions[kind] ?? .denied
    }
}

// MARK: - Parsing

enum ScenarioParser {
    static let version = 1

    static func parse(_ data: Data, directory: String, file: String) -> (Scenario, [String]) {
        let sink = Diagnostics(file: file)
        let root: JSONValue
        do {
            root = try JSONParser.parse(data)
        } catch let error as JSONParseError {
            sink.add("$", error.text)
            return (.empty, sink.messages)
        } catch {
            sink.add("$", "\(error)")
            return (.empty, sink.messages)
        }
        guard case .object(let object) = root else {
            sink.add("$", "the top level must be an object, found \(root.kind)")
            return (.empty, sink.messages)
        }
        let top = Reader(object, path: "$", sink: sink)
        var scenario = Scenario()

        if let v = top.int("version"), v != version {
            sink.add("$.version", "unsupported version \(v); this runtime reads version \(version)")
        }
        scenario.name = top.string("name")
        scenario.locale = top.string("locale").flatMap { id in
            Self.validLocale(id) ? id : sink.fail("$.locale", "\"\(id)\" is not a locale identifier such as \"en_US\" or \"tr-TR\"")
        }

        if let permissions = top.object("permissions") {
            for kind in PermissionKind.allCases {
                if let setting = permission(permissions, kind) { scenario.permissions[kind] = setting }
            }
            permissions.finish()
        }
        if let camera = top.object("camera") { scenario.camera = Self.camera(camera, directory: directory) }
        if let speech = top.object("speech") { scenario.speech = Self.speech(speech) }
        if let store = top.object("store") { scenario.store = Self.store(store) }
        if let photos = top.object("photos") { scenario.photos = Self.photos(photos) }
        if let clock = top.object("clock") { scenario.clock = Self.clock(clock) }
        top.finish()
        return (scenario, sink.messages)
    }

    static func validLocale(_ id: String) -> Bool {
        let parts = id.split(whereSeparator: { $0 == "_" || $0 == "-" })
        guard let language = parts.first, (2...3).contains(language.count),
              language.allSatisfy({ $0.isASCII && $0.isLetter && $0.isLowercase }) else { return false }
        return parts.dropFirst().allSatisfy { part in
            (2...8).contains(part.count) && part.allSatisfy { $0.isASCII && ($0.isLetter || $0.isNumber) }
        }
    }

    private static func permission(_ permissions: Reader, _ kind: PermissionKind) -> PermissionSetting? {
        let key = kind.rawValue
        guard let value = permissions.raw(key) else { return nil }
        let path = "\(permissions.path).\(key)"
        var allowed: [PermissionStatus] = [.notDetermined, .denied, .restricted, .authorized]
        if kind == .photos { allowed.append(.limited) }
        if kind == .notifications { allowed.append(.provisional) }
        let granting: [PermissionStatus] = allowed.filter { $0 != .notDetermined && $0 != .restricted }

        func status(_ text: String, _ at: String, _ list: [PermissionStatus]) -> PermissionStatus? {
            if let s = PermissionStatus(rawValue: text), list.contains(s) { return s }
            permissions.sink.add(at, "\"\(text)\" is not valid; use one of \(list.map(\.rawValue).joined(separator: ", "))")
            return nil
        }
        switch value {
        case .string(let text):
            guard let s = status(text, path, allowed) else { return .denied }
            // A plain value answers a request the same way the status reads;
            // "notDetermined" has nothing to grant, so asking is refused.
            return PermissionSetting(status: s, onRequest: s == .notDetermined ? .denied : s)
        case .object(let object):
            let r = Reader(object, path: path, sink: permissions.sink)
            let current = r.string("status").flatMap { status($0, "\(path).status", allowed) } ?? .denied
            let onRequest = r.string("onRequest").flatMap { status($0, "\(path).onRequest", granting + [.denied]) } ?? .denied
            r.finish()
            return PermissionSetting(status: current, onRequest: onRequest)
        default:
            permissions.sink.add(path, "expected a status string or an object with status and onRequest, found \(value.kind)")
            return .denied
        }
    }

    private static func camera(_ r: Reader, directory: String) -> CameraScenario {
        var camera = CameraScenario()
        let source = r.string("source") ?? "testPattern"
        switch source {
        case "testPattern":
            camera.source = .testPattern
            if r.has("image") { r.sink.add("\(r.path).image", "only used with source \"image\"") }
            _ = r.string("image")
        case "image":
            if let name = r.string("image") {
                camera.source = .image(path: resolve(name, directory))
            } else {
                r.sink.add("\(r.path).image", "source \"image\" needs an \"image\" path (an uncompressed .bmp)")
            }
        default:
            r.sink.add("\(r.path).source", "\"\(source)\" is not valid; use testPattern or image")
        }
        if let w = r.int("width", in: 64...4096) { camera.width = w }
        if let h = r.int("height", in: 48...4096) { camera.height = h }
        if case .image = camera.source, r.has("width") || r.has("height") {
            r.sink.add(r.path, "width and height are taken from the image file")
        }
        if let rate = r.double("frameRate", in: 1...60) { camera.frameRate = rate }
        if let count = r.int("frames", in: 1...600) { camera.frameCount = count }
        r.finish()
        return camera
    }

    private static func speech(_ r: Reader) -> SpeechScenario {
        var speech = SpeechScenario()
        if let locale = r.string("locale") {
            if validLocale(locale) { speech.locale = locale } else {
                r.sink.add("\(r.path).locale", "\"\(locale)\" is not a locale identifier such as \"en-US\"")
            }
        }
        if let items = r.array("transcript") {
            var last = -1
            for (index, item) in items.enumerated() {
                let path = "\(r.path).transcript[\(index)]"
                guard case .object(let object) = item else {
                    r.sink.add(path, "expected an object with atMs and text, found \(item.kind)")
                    continue
                }
                let line = Reader(object, path: path, sink: r.sink)
                let at = line.int("atMs", in: 0...3_600_000)
                let text = line.string("text")
                let final = line.bool("final")
                line.finish()
                if at == nil && !line.has("atMs") { r.sink.add(path, "missing \"atMs\" (milliseconds after recognition starts)") }
                if text == nil && !line.has("text") { r.sink.add(path, "missing \"text\"") }
                guard let at, let text else { continue }
                if at < last { r.sink.add("\(path).atMs", "times must not go backwards (\(at) after \(last))") }
                last = max(last, at)
                speech.lines.append(SpeechLine(atMs: at, text: text, isFinal: final ?? false))
            }
            // The last line closes the recognition unless the file says otherwise.
            if !speech.lines.isEmpty, !speech.lines.contains(where: \.isFinal) {
                speech.lines[speech.lines.count - 1].isFinal = true
            }
            if speech.lines.isEmpty { r.sink.add("\(r.path).transcript", "needs at least one line") }
        } else if !r.has("transcript") {
            r.sink.add(r.path, "missing \"transcript\"")
        }
        r.finish()
        return speech
    }

    private static func store(_ r: Reader) -> StoreScenario {
        var store = StoreScenario()
        if let code = r.string("currency") {
            if code.count == 3, code.allSatisfy({ $0.isASCII && $0.isUppercase }) { store.currency = code } else {
                r.sink.add("\(r.path).currency", "\"\(code)\" is not a three-letter currency code")
            }
        }
        if let outcome = r.string("purchase") {
            if let value = PurchaseOutcome(rawValue: outcome) { store.purchase = value } else {
                r.sink.add("\(r.path).purchase", "\"\(outcome)\" is not valid; use success, cancelled, pending or failed")
            }
        }
        store.entitled = r.stringArray("entitled") ?? []
        if let items = r.array("products") {
            for (index, item) in items.enumerated() {
                let path = "\(r.path).products[\(index)]"
                guard case .object(let object) = item else {
                    r.sink.add(path, "expected an object, found \(item.kind)")
                    continue
                }
                if let product = Self.product(Reader(object, path: path, sink: r.sink)) {
                    if store.products.contains(where: { $0.id == product.id }) {
                        r.sink.add("\(path).id", "the product id \"\(product.id)\" is listed twice")
                    } else {
                        store.products.append(product)
                    }
                }
            }
        }
        for id in store.entitled where !store.products.contains(where: { $0.id == id }) {
            r.sink.add("\(r.path).entitled", "\"\(id)\" is not one of the products")
        }
        r.finish()
        return store
    }

    private static func product(_ r: Reader) -> StoreProductScenario? {
        let id = r.string("id")
        let name = r.string("name")
        let description = r.string("description")
        let price = r.string("price")
        let display = r.string("displayPrice")
        let period = Self.period(r, "period")
        let trial = Self.period(r, "freeTrial")
        r.finish()
        guard let id, !id.isEmpty else { r.sink.add(r.path, "missing \"id\""); return nil }
        guard let price else { r.sink.add(r.path, "missing \"price\" (decimal text such as \"4.99\")"); return nil }
        guard Decimal(string: price) != nil, !price.hasPrefix("-") else {
            r.sink.add("\(r.path).price", "\"\(price)\" is not a decimal amount such as \"4.99\"")
            return nil
        }
        return StoreProductScenario(id: id, name: name ?? id, description: description ?? "", price: price,
                                    displayPrice: display, period: period, freeTrial: trial)
    }

    private static func period(_ r: Reader, _ key: String) -> StorePeriod? {
        guard let o = r.object(key) else { return nil }
        let unit = o.string("unit")
        let value = o.int("value", in: 1...365)
        o.finish()
        guard let unit, let value else {
            if !o.has("unit") || !o.has("value") { r.sink.add(o.path, "needs \"unit\" and \"value\"") }
            return nil
        }
        guard let u = StorePeriod.Unit(rawValue: unit) else {
            r.sink.add("\(o.path).unit", "\"\(unit)\" is not valid; use day, week, month or year")
            return nil
        }
        return StorePeriod(unit: u, value: value)
    }

    private static func photos(_ r: Reader) -> PhotosScenario {
        var photos = PhotosScenario()
        if let items = r.array("assets") {
            for (index, item) in items.enumerated() {
                let path = "\(r.path).assets[\(index)]"
                guard case .object(let object) = item else {
                    r.sink.add(path, "expected an object, found \(item.kind)")
                    continue
                }
                let a = Reader(object, path: path, sink: r.sink)
                let id = a.string("id") ?? "sim-asset-\(index + 1)"
                let width = a.int("width", in: 1...20_000) ?? 1024
                let height = a.int("height", in: 1...20_000) ?? 768
                var isVideo = false
                if let kind = a.string("kind") {
                    switch kind {
                    case "image": isVideo = false
                    case "video": isVideo = true
                    default: r.sink.add("\(path).kind", "\"\(kind)\" is not valid; use image or video")
                    }
                }
                let created = a.string("createdAt").flatMap { text in
                    Self.date(text) ?? r.sink.fail("\(path).createdAt", "\"\(text)\" is not an ISO 8601 date such as 2026-01-15T09:30:00Z")
                }
                let duration = a.double("durationSeconds", in: 0...86_400) ?? 0
                a.finish()
                photos.assets.append(PhotoAssetScenario(id: id, width: width, height: height, isVideo: isVideo,
                                                        createdAt: created, durationSeconds: duration))
            }
        }
        r.finish()
        return photos
    }

    private static func clock(_ r: Reader) -> ClockScenario? {
        let now = r.string("now")
        let frozen = r.bool("frozen") ?? true
        r.finish()
        guard let now else { r.sink.add(r.path, "missing \"now\" (ISO 8601, e.g. 2026-01-15T09:30:00Z)"); return nil }
        guard let date = Self.date(now) else {
            r.sink.add("\(r.path).now", "\"\(now)\" is not an ISO 8601 date such as 2026-01-15T09:30:00Z")
            return nil
        }
        return ClockScenario(now: date, frozen: frozen)
    }

    static func date(_ text: String) -> Date? {
        let plain = ISO8601DateFormatter()
        plain.formatOptions = [.withInternetDateTime]
        if let d = plain.date(from: text) { return d }
        let fractional = ISO8601DateFormatter()
        fractional.formatOptions = [.withInternetDateTime, .withFractionalSeconds]
        return fractional.date(from: text)
    }

    static func resolve(_ path: String, _ directory: String) -> String {
        let isAbsolute = path.hasPrefix("/") || path.hasPrefix("\\") || (path.count > 1 && path.dropFirst().first == ":")
        return isAbsolute ? path : URL(fileURLWithPath: directory).appendingPathComponent(path).path
    }
}

/// Collects diagnostics for one scenario file.
final class Diagnostics {
    private let file: String
    private(set) var messages: [String] = []

    init(file: String) { self.file = file }

    func add(_ path: String, _ message: String) {
        messages.append("scenario \(file): \(path): \(message)")
    }

    /// Records a problem and returns nil, for use inside `flatMap`.
    func fail<T>(_ path: String, _ message: String) -> T? {
        add(path, message)
        return nil
    }
}

/// Reads typed members of one JSON object. Wrong types are diagnostics, and
/// `finish()` reports every member nobody asked for, so a misspelt key never
/// passes silently.
final class Reader {
    let path: String
    let sink: Diagnostics
    private let object: JSONObject
    private var asked = Set<String>()

    init(_ object: JSONObject, path: String, sink: Diagnostics) {
        self.object = object
        self.path = path
        self.sink = sink
    }

    func has(_ key: String) -> Bool { object.value(for: key) != nil }

    func raw(_ key: String) -> JSONValue? {
        asked.insert(key)
        return object.value(for: key)
    }

    private func mismatch(_ key: String, _ expected: String, _ found: JSONValue) {
        sink.add("\(path).\(key)", "expected \(expected), found \(found.kind)")
    }

    func string(_ key: String) -> String? {
        guard let value = raw(key) else { return nil }
        if case .string(let s) = value { return s }
        mismatch(key, "a string", value)
        return nil
    }

    func bool(_ key: String) -> Bool? {
        guard let value = raw(key) else { return nil }
        if case .bool(let b) = value { return b }
        mismatch(key, "true or false", value)
        return nil
    }

    func int(_ key: String, in range: ClosedRange<Int>? = nil) -> Int? {
        guard let value = raw(key) else { return nil }
        guard case .int(let n) = value else { mismatch(key, "a whole number", value); return nil }
        if let range, !range.contains(n) {
            sink.add("\(path).\(key)", "\(n) is outside \(range.lowerBound)...\(range.upperBound)")
            return nil
        }
        return n
    }

    func double(_ key: String, in range: ClosedRange<Double>? = nil) -> Double? {
        guard let value = raw(key) else { return nil }
        let n: Double
        switch value {
        case .int(let i): n = Double(i)
        case .double(let d): n = d
        default: mismatch(key, "a number", value); return nil
        }
        if let range, !range.contains(n) {
            sink.add("\(path).\(key)", "\(n) is outside \(range.lowerBound)...\(range.upperBound)")
            return nil
        }
        return n
    }

    func object(_ key: String) -> Reader? {
        guard let value = raw(key) else { return nil }
        guard case .object(let o) = value else { mismatch(key, "an object", value); return nil }
        return Reader(o, path: "\(path).\(key)", sink: sink)
    }

    func array(_ key: String) -> [JSONValue]? {
        guard let value = raw(key) else { return nil }
        guard case .array(let a) = value else { mismatch(key, "an array", value); return nil }
        return a
    }

    func stringArray(_ key: String) -> [String]? {
        guard let items = array(key) else { return nil }
        var out: [String] = []
        for (i, item) in items.enumerated() {
            if case .string(let s) = item { out.append(s) } else {
                sink.add("\(path).\(key)[\(i)]", "expected a string, found \(item.kind)")
            }
        }
        return out
    }

    func finish() {
        for member in object.members where !asked.contains(member.key) {
            sink.add("\(path).\(member.key)", "unknown key")
        }
    }
}
