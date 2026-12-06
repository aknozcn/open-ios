@_exported import FoundationCompat
import Foundation
import OpenIOSScenario

// Local notifications. The simulator never shows a notification. Permission is
// denied unless a scenario grants it; requests the app schedules are kept in
// memory so `pendingNotificationRequests()` answers, and are never delivered.

public enum UNAuthorizationStatus: Int, Sendable {
    case notDetermined, denied, authorized, provisional, ephemeral
}

public struct UNAuthorizationOptions: OptionSet, Sendable {
    public let rawValue: UInt
    public init(rawValue: UInt) { self.rawValue = rawValue }
    public static let badge = UNAuthorizationOptions(rawValue: 1)
    public static let sound = UNAuthorizationOptions(rawValue: 2)
    public static let alert = UNAuthorizationOptions(rawValue: 4)
    public static let provisional = UNAuthorizationOptions(rawValue: 64)
}

extension UNAuthorizationStatus {
    init(_ status: PermissionStatus) {
        switch status {
        case .notDetermined: self = .notDetermined
        case .denied, .restricted: self = .denied
        case .authorized, .limited: self = .authorized
        case .provisional: self = .provisional
        }
    }
}

public final class UNNotificationSettings: @unchecked Sendable {
    public let authorizationStatus: UNAuthorizationStatus
    init(_ status: UNAuthorizationStatus) { authorizationStatus = status }
}

/// Plain text only; sounds, badges and attachments are ignored. The fields are
/// settable here even on the immutable class, which real UserNotifications forbids.
open class UNNotificationContent: @unchecked Sendable {
    public var title = ""
    public var subtitle = ""
    public var body = ""
    public var userInfo: [AnyHashable: Any] = [:]
    public init() {}
}

open class UNMutableNotificationContent: UNNotificationContent, @unchecked Sendable {
    public override init() { super.init() }
}

public class UNNotificationTrigger: @unchecked Sendable {
    public let repeats: Bool
    init(repeats: Bool) { self.repeats = repeats }
}

public final class UNTimeIntervalNotificationTrigger: UNNotificationTrigger, @unchecked Sendable {
    public let timeInterval: TimeInterval
    public init(timeInterval: TimeInterval, repeats: Bool) {
        self.timeInterval = timeInterval
        super.init(repeats: repeats)
    }
}

public final class UNNotificationRequest: @unchecked Sendable {
    public let identifier: String
    public let content: UNNotificationContent
    public let trigger: UNNotificationTrigger?

    public init(identifier: String, content: UNNotificationContent, trigger: UNNotificationTrigger?) {
        self.identifier = identifier
        self.content = content
        self.trigger = trigger
    }
}

public final class UNUserNotificationCenter: @unchecked Sendable {
    public static let isOpenIOSSimulatorStub = true

    nonisolated(unsafe) private static let shared = UNUserNotificationCenter()
    private let lock = NSLock()
    private var pending: [UNNotificationRequest] = []

    public static func current() -> UNUserNotificationCenter { shared }

    private func note() {
        guard OpenIOSScenario.isLoaded else {
            OpenIOSStub.note("UserNotifications", "notifications are never shown; permission is always denied.")
            return
        }
        let status = OpenIOSScenario.status(of: .notifications).rawValue
        lock.lock()
        let count = pending.count
        lock.unlock()
        OpenIOSScenario.markActive("notifications", "Notifications: permission \(status), \(count) scheduled (never shown)")
    }

    public func notificationSettings() async -> UNNotificationSettings {
        note()
        return UNNotificationSettings(UNAuthorizationStatus(OpenIOSScenario.status(of: .notifications)))
    }

    public func requestAuthorization(options: UNAuthorizationOptions = []) async throws -> Bool {
        if OpenIOSScenario.isLoaded { OpenIOSScenario.request(.notifications) }
        note()
        return OpenIOSScenario.isGranted(.notifications)
    }

    /// Kept in memory when permission is granted, refused otherwise. Never delivered.
    public func add(_ request: UNNotificationRequest) async throws {
        guard OpenIOSScenario.isGranted(.notifications) else {
            throw OpenIOSStubError(framework: "UserNotifications", operation: "UNUserNotificationCenter.add (notification permission is \(OpenIOSScenario.status(of: .notifications).rawValue))")
        }
        lock.lock()
        pending.removeAll { $0.identifier == request.identifier }
        pending.append(request)
        lock.unlock()
        note()
    }

    public func pendingNotificationRequests() async -> [UNNotificationRequest] {
        lock.lock()
        defer { lock.unlock() }
        return pending
    }

    public func removePendingNotificationRequests(withIdentifiers identifiers: [String]) {
        lock.lock()
        pending.removeAll { identifiers.contains($0.identifier) }
        lock.unlock()
    }

    public func removeAllPendingNotificationRequests() {
        lock.lock()
        pending.removeAll()
        lock.unlock()
    }
}
