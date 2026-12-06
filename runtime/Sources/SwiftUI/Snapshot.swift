import COpenIOSHost
import Foundation

// State across a restart (`openios live`, plan section 2.4).
//
// Before the app exits to be replaced by a rebuilt one, the runtime writes the
// `Codable` values of its `@State` properties (navigation paths and tab
// selections are such values when the app keeps them in `@State`) to
// `<OPENIOS_SIM_STATE_DIR>/snapshot.json`. A value is keyed by (identity path,
// property label, type name). The new process reads the file at launch and
// gives each value back to the property that matches; it reports how many
// matched, how many did not, and how many could not be stored (a value that is
// not `Codable`, such as an `@Observable` model, is skipped and counted).
//
// Identity paths contain a tag per view type that is the same in every process
// (a hash of the type's name), so a path survives a rebuild as long as the view
// stays at the same place in the tree and keeps its type name. Editing a view
// body does neither.
//
// Every entry has a kind. `state` is the only kind written today; `scroll` is
// reserved for the settled offset of a scroll region (keyed by the region's
// identity path alone, the label and type stay empty), so that scrolling can be
// kept later without a new file format. No entry holds a node id: ids belong to
// one process. A reader skips the kinds it does not know.

enum _OIState {
    /// What an entry holds.
    enum Kind {
        static let state = "state"
        /// Reserved (nothing writes or reads it yet).
        static let scroll = "scroll"
    }

    struct Entry: Codable {
        var kind: String
        var path: String
        var label: String
        var type: String
        var json: String
    }

    struct File: Codable {
        var version: Int
        var entries: [Entry]
    }

    static let version = 2

    /// The folder for state files, from the live loop (nil: nothing is kept).
    nonisolated(unsafe) static var directory: String? = {
        let value = ProcessInfo.processInfo.environment["OPENIOS_SIM_STATE_DIR"] ?? ""
        return value.isEmpty ? nil : value
    }()
    /// Values read from the snapshot that no property has claimed yet.
    nonisolated(unsafe) static var pending: [String: Entry] = [:]
    nonisolated(unsafe) static var loaded = 0
    nonisolated(unsafe) static var kept = 0
    nonisolated(unsafe) static var tags: [ObjectIdentifier: String] = [:]

    // MARK: identity

    /// A tag for a view type that does not change between processes: FNV-1a of
    /// the type's name, in base 36.
    static func typeTag(_ type: Any.Type) -> String {
        let id = ObjectIdentifier(type)
        if let tag = tags[id] { return tag }
        var hash: UInt64 = 0xcbf2_9ce4_8422_2325
        for byte in String(reflecting: type).utf8 {
            hash ^= UInt64(byte)
            hash = hash &* 0x0000_0100_0000_01b3
        }
        let tag = String(hash, radix: 36)
        tags[id] = tag
        return tag
    }

    static func key(_ path: String, _ label: String, _ type: String) -> String {
        path + "\u{1}" + label + "\u{1}" + type
    }

    static var snapshotPath: String? { directory.map { ($0 as NSString).appendingPathComponent("snapshot.json") } }

    // MARK: restore

    /// Reads the snapshot (if any) so properties can claim their values while
    /// the first frames are resolved.
    static func load() {
        pending = [:]
        loaded = 0
        kept = 0
        guard let path = snapshotPath, let data = FileManager.default.contents(atPath: path) else { return }
        guard let file = try? JSONDecoder().decode(File.self, from: data), file.version == version else {
            _OIContext.note("state", "the saved state could not be read; starting fresh")
            return
        }
        for entry in file.entries where entry.kind == Kind.state {
            pending[key(entry.path, entry.label, entry.type)] = entry
            loaded += 1
        }
    }

    /// Called when a property's storage is created: gives it its saved value.
    static func claim(path: String, label: String, box: AnyObject) {
        guard !pending.isEmpty, let box = box as? _OISnapshotBox else { return }
        let k = key(path, label, box._oiTypeName)
        guard let entry = pending[k] else { return }
        pending[k] = nil
        if box._oiRestoreJSON(entry.json) { kept += 1 }
    }

    /// Tells the window process what came back, once the first frame has
    /// resolved every view that was on screen before. Values still unclaimed
    /// belong to views that no longer exist at that place.
    static func reportRestore() {
        guard loaded > 0 else { return }
        let lost = loaded - kept
        if lost > 0 {
            _OIContext.note("state", "\(kept) saved value(s) restored, \(lost) could not be kept (the view changed or moved)")
        }
        pending = [:]
        loaded = 0
        print("STATE restored=\(kept) lost=\(lost)")
        if _OIRuntime.host != nil {
            _ = oi_host_report_state(_OIRuntime.host, 0, UInt32(kept), UInt32(lost), 0)
        }
    }

    // MARK: save

    /// Writes the snapshot. Returns (values saved, values that cannot be stored).
    @discardableResult
    static func save() -> (saved: Int, skipped: Int) {
        guard let path = snapshotPath else { return (0, 0) }
        var entries: [Entry] = []
        var skipped = 0
        for (viewPath, boxes) in _OIContext.store.sorted(by: { $0.key < $1.key }) {
            let labels = _OIContext.storeLabels[viewPath] ?? []
            for (i, object) in boxes.enumerated() {
                guard let box = object as? _OISnapshotBox, i < labels.count else { continue }
                if let json = box._oiEncodeJSON() {
                    entries.append(Entry(kind: Kind.state, path: viewPath, label: labels[i], type: box._oiTypeName, json: json))
                } else {
                    skipped += 1
                    _OIContext.note("state", "\(labels[i]) of \(box._oiTypeName) is not Codable and is not kept across a restart")
                }
            }
        }
        let file = File(version: version, entries: entries)
        guard let data = try? JSONEncoder().encode(file) else { return (0, skipped) }
        try? FileManager.default.createDirectory(atPath: directory ?? ".", withIntermediateDirectories: true)
        let temp = path + ".tmp"
        if (try? data.write(to: URL(fileURLWithPath: temp))) != nil {
            try? FileManager.default.removeItem(atPath: path)
            try? FileManager.default.moveItem(atPath: temp, toPath: path)
        }
        return (entries.count, skipped)
    }
}

/// What a `@State` storage box offers the snapshot.
protocol _OISnapshotBox: AnyObject {
    var _oiTypeName: String { get }
    func _oiEncodeJSON() -> String?
    func _oiRestoreJSON(_ json: String) -> Bool
}

extension State.Box: _OISnapshotBox {
    var _oiTypeName: String { String(reflecting: Value.self) }

    func _oiEncodeJSON() -> String? { _oiJSON(of: stored) }

    func _oiRestoreJSON(_ json: String) -> Bool {
        guard let any = _oiDecodeJSON(Value.self, json), let value = any as? Value else { return false }
        stored = value
        return true
    }
}

// MARK: JSON helpers (also used by the SwiftData stand-in through `_OIJSON`)

/// The JSON text of `value` if its dynamic type is `Encodable`.
func _oiJSON(of value: Any) -> String? {
    guard let encodable = value as? any Encodable else { return nil }
    return _oiEncodeOpened(encodable)
}

private func _oiEncodeOpened<T: Encodable>(_ value: T) -> String? {
    guard let data = try? JSONEncoder().encode(value) else { return nil }
    return String(data: data, encoding: .utf8)
}

/// A value of `type` read from JSON text, if `type` is `Decodable`.
func _oiDecodeJSON(_ type: Any.Type, _ json: String) -> Any? {
    guard let decodable = type as? any Decodable.Type else { return nil }
    return _oiDecodeOpened(decodable, json)
}

private func _oiDecodeOpened<T: Decodable>(_ type: T.Type, _ json: String) -> Any? {
    try? JSONDecoder().decode(type, from: Data(json.utf8))
}

/// For the SwiftData stand-in, which cannot import this module's internals.
public enum _OIJSON {
    public static func encode(_ value: Any) -> String? { _oiJSON(of: value) }
    public static func decode(_ type: Any.Type, _ json: String) -> Any? { _oiDecodeJSON(type, json) }
    /// The folder the live loop keeps state in, if this app runs under it.
    public static var stateDirectory: String? { _OIState.directory }
}
