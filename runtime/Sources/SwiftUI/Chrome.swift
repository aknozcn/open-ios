import Foundation

// The nodes the engine draws as navigation and presentation chrome (bars,
// cards, dividers): the Swift side only owns their state (which page, which
// tab, what is presented) and sends the result. See `Kind::NavPage` and its
// siblings in crates/openios-engine/src/scene/mod.rs.

enum _ChromeSpec {
    case navPage(title: String?, large: Bool, leading: Bool, trailing: Bool)
    case navBack(label: String?)
    case tabView(selected: Int)
    case tabItem(title: String, icon: String?, selected: Bool)
    case modal(style: WireModalStyle, detent: Float, dismiss: Bool)
    case dialog(actionSheet: Bool, title: Bool, message: Bool, cancelLast: Bool)

    var wire: WireKind {
        switch self {
        case .navPage(let title, let large, let leading, let trailing):
            return .navPage(title: title, large: large, leading: leading, trailing: trailing)
        case .navBack(let label): return .navBack(label: label)
        case .tabView(let selected): return .tabView(selected: UInt32(max(0, selected)))
        case .tabItem(let title, let icon, let selected):
            return .tabItem(title: title, icon: icon, selected: selected)
        case .modal(let style, let detent, let dismiss):
            return .modal(style: style, detent: detent, dismiss: dismiss)
        case .dialog(let actionSheet, let title, let message, let cancelLast):
            return .dialog(actionSheet: actionSheet, title: title, message: message, cancelLast: cancelLast)
        }
    }

    /// The kind name and text shown in the headless frame dump.
    var dump: (kind: String, text: String) {
        switch self {
        case .navPage(let title, _, _, _): return ("navpage", title ?? "")
        case .navBack(let label): return ("navback", label ?? "")
        case .tabView(let selected): return ("tabview", "\(selected)")
        case .tabItem(let title, _, _): return ("tabitem", title)
        case .modal(let style, _, _):
            switch style {
            case .sheet: return ("modal", "sheet")
            case .cover: return ("modal", "cover")
            case .alert: return ("modal", "alert")
            case .actionSheet: return ("modal", "actionsheet")
            }
        case .dialog: return ("dialog", "")
        }
    }
}

/// Bar items and title texts: the text of the primary label color, in the
/// current color scheme.
func _oiPrimary(_ env: _Env) -> RGBA { env.values.colorScheme == .dark ? .white : .black }
