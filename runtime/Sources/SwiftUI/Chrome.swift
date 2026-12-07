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
    // Lists, pickers and text input (see `Kind::ListSection` and its siblings).
    case listSection(style: UInt8, header: Bool, footer: Bool, dark: Bool)
    case segmented(selected: Int, dark: Bool)
    /// `anchorKey` is the key of the node the menu hangs from; its scene id is looked up when lowered.
    case menuPopup(anchorKey: String, dark: Bool)
    /// The look of the text (size, weight, colors) is environment, as for `Text`.
    case textInput(
        text: String, placeholder: String, caret: Int, focused: Bool, secure: Bool, multiline: Bool,
        bordered: Bool, size: Float, weight: Int, color: RGBA, tint: RGBA)
    case keyboard(dark: Bool)
    case keyCap(label: String, special: UInt8, active: Bool, dark: Bool)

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
        case .listSection(let style, let header, let footer, let dark):
            return .listSection(style: style, header: header, footer: footer, dark: dark)
        case .segmented(let selected, let dark): return .segmented(selected: UInt32(max(0, selected)), dark: dark)
        case .menuPopup(let anchorKey, let dark): return .menuPopup(anchor: _OIScene.id(for: anchorKey), dark: dark)
        case .textInput(let text, let placeholder, let caret, let focused, let secure, let multiline, let bordered, _, _, _, _):
            return .textInput(
                text: text, placeholder: placeholder, caret: UInt32(max(0, caret)), focused: focused, secure: secure,
                multiline: multiline, bordered: bordered)
        case .keyboard(let dark): return .keyboard(dark: dark)
        case .keyCap(let label, let special, let active, let dark):
            return .keyCap(label: label, special: special, active: active, dark: dark)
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
        case .listSection: return ("listsection", "")
        case .segmented(let selected, _): return ("segmented", "\(selected)")
        case .menuPopup: return ("menupopup", "")
        case .textInput(let text, _, _, _, let secure, _, _, _, _, _, _):
            return ("textinput", secure ? String(repeating: "\u{2022}", count: text.count) : text)
        case .keyboard: return ("keyboard", "")
        case .keyCap(let label, let special, _, _): return ("keycap", special == 0 ? label : "\(label)/\(special)")
        }
    }
}

/// Bar items and title texts: the text of the primary label color, in the
/// current color scheme.
func _oiPrimary(_ env: _Env) -> RGBA { env.values.colorScheme == .dark ? .white : .black }
