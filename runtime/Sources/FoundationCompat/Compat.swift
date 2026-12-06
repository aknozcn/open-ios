import Foundation

// OpenIOS simulator runtime: Foundation API that Apple's Foundation has and the
// Windows Foundation lacks. Plain Swift reimplementations, not Apple code.
// Every framework stub module re-exports this module.

/// Reports, once per framework, that a simulator stub was used.
///
/// The stub frameworks (AVFoundation, Speech, StoreKit, Photos, ...) compile
/// against the user's app but do not drive any hardware or service. The first
/// time one is touched it says so on stderr, so a stub never passes for the
/// real framework.
public enum OpenIOSStub {
    private static let lock = NSLock()
    nonisolated(unsafe) private static var reported = Set<String>()

    /// Prints one stderr line per `framework` for the lifetime of the process.
    public static func note(_ framework: String, _ detail: String) {
        lock.lock()
        let first = reported.insert(framework).inserted
        lock.unlock()
        guard first else { return }
        let line = "[openios-sim] \(framework) is a simulator stub: \(detail)\n"
        FileHandle.standardError.write(Data(line.utf8))
    }

    /// Frameworks that have reported so far (for tests).
    public static var reportedFrameworks: [String] {
        lock.lock()
        defer { lock.unlock() }
        return reported.sorted()
    }
}

/// A stub framework operation failed because it cannot work in the simulator.
public struct OpenIOSStubError: LocalizedError, Sendable, Equatable {
    public let framework: String
    public let operation: String

    public init(framework: String, operation: String) {
        self.framework = framework
        self.operation = operation
    }

    public var errorDescription: String? {
        "\(operation) is not available: \(framework) is a stub in the OpenIOS simulator."
    }
}

// MARK: - String(localized:)

extension String {
    /// Stand-in for Foundation's `String.LocalizationValue`: keeps the text,
    /// with interpolations already rendered.
    public struct LocalizationValue: ExpressibleByStringInterpolation, Sendable {
        public let rendered: String

        public init(stringLiteral value: String) { rendered = value }
        public init(_ value: String) { rendered = value }
        public init(stringInterpolation: StringInterpolation) { rendered = stringInterpolation.text }

        public struct StringInterpolation: StringInterpolationProtocol {
            var text = ""
            public init(literalCapacity: Int, interpolationCount: Int) {
                text.reserveCapacity(literalCapacity)
            }
            public mutating func appendLiteral(_ literal: String) { text += literal }
            public mutating func appendInterpolation<T>(_ value: T) { text += "\(value)" }
        }
    }

    /// No string catalogs in the simulator: the key is the text.
    public init(localized value: String.LocalizationValue,
                table: String? = nil,
                bundle: Bundle? = nil,
                locale: Locale = .current,
                comment: StaticString? = nil) {
        self = value.rendered
    }
}

// MARK: - ProcessInfo.ThermalState

extension ProcessInfo {
    public enum ThermalState: Int, Sendable {
        case nominal, fair, serious, critical
    }

    /// A desktop simulator has no thermal pressure to report.
    public var thermalState: ThermalState { .nominal }

    /// Never posted: the thermal state never changes.
    public static let thermalStateDidChangeNotification = Notification.Name("NSProcessInfoThermalStateDidChangeNotification")
}

// MARK: - CoreFoundation leftovers

public typealias CFTimeInterval = TimeInterval

/// Placeholder allocator: only ever passed through as `kCFAllocatorDefault`.
public final class CFAllocator: @unchecked Sendable {}
public let kCFAllocatorDefault: CFAllocator? = nil

/// Objective-C selector name. There is no Objective-C runtime on Windows, so a
/// selector is only a name that stub APIs accept and never dispatch.
public struct Selector: Hashable, Sendable, ExpressibleByStringLiteral {
    public let name: String
    public init(_ name: String) { self.name = name }
    public init(stringLiteral value: String) { name = value }
}

// MARK: - Sandbox and app-group API

extension URL {
    /// Windows has no security-scoped bookmarks: access is always granted.
    public func startAccessingSecurityScopedResource() -> Bool { true }
    public func stopAccessingSecurityScopedResource() {}
}

extension FileManager {
    /// App groups do not exist on Windows, so there is never a shared container.
    public func containerURL(forSecurityApplicationGroupIdentifier groupIdentifier: String) -> URL? {
        OpenIOSStub.note("Foundation", "app group containers do not exist; containerURL(forSecurityApplicationGroupIdentifier:) returns nil.")
        return nil
    }
}
