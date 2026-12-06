import Foundation

/// A simulated service that the app has used, for the on-screen label and the
/// list the window can show outside the device screen.
public struct ActiveFake: Sendable, Equatable {
    public let id: String
    public let label: String
}

/// Entry point for the stub frameworks. Loads `openios.scenario.json` once, on
/// first use, and keeps the live state (permissions, purchases, the list of
/// fakes that were used).
public enum OpenIOSScenario {
    public static let fileName = "openios.scenario.json"

    private struct State {
        var scenario = Scenario.empty
        var path: String?
        var diagnostics: [String] = []
        var permissions: [PermissionKind: PermissionStatus] = [:]
        var fakes: [ActiveFake] = []
        var clockStart = Date()
    }

    private static let lock = NSLock()
    nonisolated(unsafe) private static var state: State?

    private static func withState<T>(_ body: (inout State) -> T) -> T {
        lock.lock()
        defer { lock.unlock() }
        if state == nil { state = load() }
        return body(&state!)
    }

    // MARK: loading

    private static func load() -> State {
        var s = State()
        let environment = ProcessInfo.processInfo.environment
        let explicit = environment["OPENIOS_SCENARIO"].flatMap { $0.isEmpty ? nil : $0 }
        let path = explicit ?? URL(fileURLWithPath: FileManager.default.currentDirectoryPath)
            .appendingPathComponent(fileName).path
        guard let data = FileManager.default.contents(atPath: path) else {
            // No file next to the app is the normal case: safe defaults, nothing to report.
            if explicit != nil {
                s.diagnostics.append("scenario \(path): the file named by OPENIOS_SCENARIO cannot be read; using safe defaults")
            }
            report(s)
            return s
        }
        let directory = URL(fileURLWithPath: path).deletingLastPathComponent().path
        let (scenario, problems) = ScenarioParser.parse(data, directory: directory, file: URL(fileURLWithPath: path).lastPathComponent)
        s.scenario = scenario
        s.path = path
        s.diagnostics = problems
        for kind in PermissionKind.allCases { s.permissions[kind] = scenario.permission(kind).status }
        report(s)
        return s
    }

    /// Diagnostics go to stderr as they are found; the window shows them too.
    private static func report(_ s: State) {
        for line in s.diagnostics { writeError("[openios-sim] \(line)") }
    }

    private static func writeError(_ text: String) {
        FileHandle.standardError.write(Data((text + "\n").utf8))
    }

    /// Adds a problem found while the app runs (not while reading the file).
    static func addDiagnostic(_ message: String) {
        let snapshot: State? = withState { s in
            if s.diagnostics.contains(message) { return nil }
            s.diagnostics.append(message)
            return s
        }
        guard let snapshot else { return }
        writeError("[openios-sim] \(message)")
        writeFakesFile(snapshot)
        invalidateHook?()
    }

    // MARK: reading the scenario

    /// True when a scenario file was found (even one with errors).
    public static var isLoaded: Bool { withState { $0.path != nil } }
    public static var name: String? { withState { $0.scenario.name } }
    public static var scenario: Scenario { withState { $0.scenario } }
    /// Problems found in the file: unknown keys, wrong types, bad values.
    public static var diagnostics: [String] { withState { $0.diagnostics } }

    /// True when the host runs without a window and a script (OPENIOS_SIM_HEADLESS).
    /// Scripted timings are not waited for there: results arrive at once, in order.
    public static var isHeadless: Bool { ProcessInfo.processInfo.environment["OPENIOS_SIM_HEADLESS"] != nil }

    // MARK: permissions

    public static func status(of kind: PermissionKind) -> PermissionStatus {
        withState { $0.permissions[kind] ?? .denied }
    }

    /// The user's answer to an authorization prompt. A permission that was
    /// already decided keeps its status, as on a device.
    @discardableResult
    public static func request(_ kind: PermissionKind) -> PermissionStatus {
        withState { s in
            let current = s.permissions[kind] ?? .denied
            guard current == .notDetermined else { return current }
            let answer = s.scenario.permission(kind).onRequest
            s.permissions[kind] = answer
            return answer
        }
    }

    public static func isGranted(_ kind: PermissionKind) -> Bool {
        let s = status(of: kind)
        return s == .authorized || s == .limited || s == .provisional
    }

    // MARK: clock and locale

    /// The scenario's time, or the real time without a clock section. Apps that
    /// call `Date()` themselves still read the real clock: Foundation cannot be
    /// replaced from here. Stub frameworks use this value for dates they create.
    public static var now: Date {
        withState { s in
            guard let clock = s.scenario.clock else { return Date() }
            return clock.frozen ? clock.now : clock.now.addingTimeInterval(Date().timeIntervalSince(s.clockStart))
        }
    }

    /// The scenario's locale identifier, if it sets one.
    public static var localeIdentifier: String? { withState { $0.scenario.locale } }

    // MARK: files

    /// A scenario file path made absolute against the scenario's folder.
    public static func resolve(_ path: String) -> String {
        withState { s in
            let directory = s.path.map { URL(fileURLWithPath: $0).deletingLastPathComponent().path }
                ?? FileManager.default.currentDirectoryPath
            return ScenarioParser.resolve(path, directory)
        }
    }

    // MARK: fakes

    /// Records that the app used a simulated service. Calling again with the
    /// same id replaces its label (the state changed).
    public static func markActive(_ id: String, _ label: String) {
        let (changed, snapshot): (Bool, State) = withState { s in
            let fake = ActiveFake(id: id, label: label)
            if let index = s.fakes.firstIndex(where: { $0.id == id }) {
                if s.fakes[index] == fake { return (false, s) }
                s.fakes[index] = fake
            } else {
                s.fakes.append(fake)
            }
            return (true, s)
        }
        guard changed else { return }
        writeFakesFile(snapshot)
        invalidateHook?()
    }

    /// Every fake the app has used so far, in order of first use.
    public static var activeFakes: [ActiveFake] { withState { $0.fakes } }

    /// Set by the SwiftUI module: asks for a new frame after the list changed.
    nonisolated(unsafe) public static var invalidateHook: (() -> Void)?

    /// Lines for the on-screen label: what is simulated, then any file problems.
    public static var bannerLines: [String] {
        withState { s in
            guard s.path != nil else { return [] }
            var lines = ["SIMULATED (preview approximation, not iOS)" + (s.scenario.name.map { ": scenario \($0)" } ?? "")]
            lines += s.fakes.map { "- \($0.label)" }
            lines += s.diagnostics.map { "! \($0)" }
            return lines
        }
    }

    /// With OPENIOS_SIM_FAKES_FILE set, the active fakes are written there as
    /// JSON after every change, so a window outside the app can list them.
    private static func writeFakesFile(_ s: State) {
        guard let path = ProcessInfo.processInfo.environment["OPENIOS_SIM_FAKES_FILE"], !path.isEmpty else { return }
        func quoted(_ text: String) -> String {
            var out = "\""
            for scalar in text.unicodeScalars {
                switch scalar {
                case "\"": out += "\\\""
                case "\\": out += "\\\\"
                case "\n": out += "\\n"
                case "\r": out += "\\r"
                case "\t": out += "\\t"
                default:
                    if scalar.value < 0x20 { out += String(format: "\\u%04x", scalar.value) } else { out.unicodeScalars.append(scalar) }
                }
            }
            return out + "\""
        }
        let fakes = s.fakes.map { "{\"id\":\(quoted($0.id)),\"label\":\(quoted($0.label))}" }.joined(separator: ",")
        let problems = s.diagnostics.map(quoted).joined(separator: ",")
        let name = s.scenario.name.map(quoted) ?? "null"
        let json = "{\"preview_approximation\":true,\"scenario\":\(name),\"fakes\":[\(fakes)],\"diagnostics\":[\(problems)]}\n"
        try? Data(json.utf8).write(to: URL(fileURLWithPath: path))
    }
}
