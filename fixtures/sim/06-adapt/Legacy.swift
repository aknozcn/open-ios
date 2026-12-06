import SwiftUI

// Objective-C-only constructs that the build's source adaptation rewrites
// (runtime/adapt.ps1). The file compiles unchanged on iOS.

final class Observer: NSObject {
    func start() {
        NotificationCenter.default.addObserver(self, selector: #selector(changed(_:)),
                                               name: Notification.Name("x"), object: nil)
    }

    @objc private func changed(_ note: Notification) {}
}

final class LocalizedBundle: Bundle, @unchecked Sendable {
    override func localizedString(forKey key: String, value: String?, table tableName: String?) -> String {
        super.localizedString(forKey: key, value: value, table: tableName)
    }
}

func legacyReport() -> [String] {
    Observer().start()
    object_setClass(Bundle.main, LocalizedBundle.self)
    let empty = NSAttributedString()
    let formatter = RelativeDateTimeFormatter()
    formatter.unitsStyle = .abbreviated
    let now = Date()
    return [
        "attributed: \(empty.length)",
        "relative: \(formatter.localizedString(for: now.addingTimeInterval(-300), relativeTo: now))",
    ]
}
