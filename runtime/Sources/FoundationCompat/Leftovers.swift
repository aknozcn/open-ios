import Foundation

// Objective-C runtime and Foundation leftovers that Windows Foundation lacks.
// Plain Swift reimplementations, not Apple code. Inert where the Objective-C
// runtime would be needed, and they say so on stderr (OpenIOSStub.note).

extension NotificationCenter {
    /// Selector-based observation needs the Objective-C runtime to dispatch, so
    /// the observer is registered nowhere and is never called.
    public func addObserver(_ observer: Any, selector: Selector, name: Notification.Name?, object: Any?) {
        OpenIOSStub.note("Foundation selectors", "selector-based observers (addObserver(_:selector:...)) are never called; use the closure API.")
    }
}

/// Re-classing an object needs the Objective-C runtime: nothing changes.
@discardableResult
public func object_setClass(_ object: AnyObject?, _ cls: AnyClass) -> AnyClass? {
    OpenIOSStub.note("Foundation object_setClass", "object_setClass is not available; the object keeps its class.")
    return nil
}

/// Windows Foundation cannot subclass `Bundle`. The build's source adaptation
/// (runtime/adapt.ps1) rewrites `class X: Bundle` to inherit from this class
/// instead, so the overrides compile; nothing ever redirects `Bundle.main` to it.
open class OpenIOSBundleShim {
    public init() {}
    open func localizedString(forKey key: String, value: String?, table tableName: String?) -> String {
        Bundle.main.localizedString(forKey: key, value: value, table: tableName)
    }
}

// MARK: - RelativeDateTimeFormatter

/// English-only reimplementation of `RelativeDateTimeFormatter`'s numeric style
/// ("5 min. ago", "in 2 hr."). Other locales are not translated.
open class RelativeDateTimeFormatter {
    public enum UnitsStyle: Int, Sendable { case full, spellOut, short, abbreviated }
    public enum DateTimeStyle: Int, Sendable { case numeric, named }
    public enum Context: Int, Sendable { case unknown, dynamic, standalone, listItem, beginningOfSentence, middleOfSentence }

    open var unitsStyle: UnitsStyle = .full
    open var dateTimeStyle: DateTimeStyle = .numeric
    open var formattingContext: Context = .unknown
    open var calendar: Calendar = .current
    open var locale: Locale = .current

    public init() {}

    open func localizedString(for date: Date, relativeTo reference: Date) -> String {
        localizedString(fromTimeInterval: date.timeIntervalSince(reference))
    }

    open func localizedString(from components: DateComponents) -> String {
        let seconds = (components.day ?? 0) * 86400 + (components.hour ?? 0) * 3600
            + (components.minute ?? 0) * 60 + (components.second ?? 0)
        return localizedString(fromTimeInterval: TimeInterval(seconds))
    }

    open func localizedString(fromTimeInterval interval: TimeInterval) -> String {
        let magnitude = abs(interval)
        // (upper limit in seconds, unit size in seconds, full name, short name)
        let table: [(Double, Double, String, String)] = [
            (60, 1, "second", "sec."), (3600, 60, "minute", "min."), (86400, 3600, "hour", "hr."),
            (604_800, 86400, "day", "day"), (2_629_800, 604_800, "week", "wk."),
            (31_557_600, 2_629_800, "month", "mo."), (.infinity, 31_557_600, "year", "yr."),
        ]
        let row = table.first { magnitude < $0.0 } ?? table[table.count - 1]
        let value = Int(magnitude / row.1)
        if dateTimeStyle == .named && row.2 == "day" && value <= 1 {
            return interval < 0 ? "yesterday" : "tomorrow"
        }
        if value == 0 && row.2 == "second" { return "now" }
        let short = unitsStyle == .abbreviated || unitsStyle == .short
        let unit: String
        if short {
            unit = row.3 == "day" ? (value == 1 ? "day" : "days") : row.3
        } else {
            unit = value == 1 ? row.2 : row.2 + "s"
        }
        return interval < 0 ? "\(value) \(unit) ago" : "in \(value) \(unit)"
    }
}
