import Foundation

// Text input: focus, the caret, typing from the host keyboard and from the
// on-screen keyboard stand-in, `@FocusState` and `.onSubmit`.
//
// The engine draws the field, the caret and the keyboard (`Kind::TextInput`,
// `Kind::Keyboard`); this file owns the state. A field registers itself every
// time the tree is resolved (`_OIFocus.fields`), so the focused field is found
// by the identity of its view. The keyboard is a labelled approximation of the
// iOS one: letters, a few symbols, shift, delete, space and return.

/// A text field of the frame being resolved.
final class _Field {
    let get: () -> String
    let set: (String) -> Void
    let multiline: Bool
    let secure: Bool
    let autocapitalize: Bool
    let submit: (() -> Void)?
    /// Tells a `@FocusState` binding that the field gained or lost focus.
    let focusChanged: ((Bool) -> Void)?
    init(
        get: @escaping () -> String, set: @escaping (String) -> Void, multiline: Bool, secure: Bool,
        autocapitalize: Bool, submit: (() -> Void)?, focusChanged: ((Bool) -> Void)?
    ) {
        self.get = get
        self.set = set
        self.multiline = multiline
        self.secure = secure
        self.autocapitalize = autocapitalize
        self.submit = submit
        self.focusChanged = focusChanged
    }
}

enum _OIFocus {
    /// The identity of the focused field.
    nonisolated(unsafe) static var key: String?
    /// The caret, in characters from the start of the text.
    nonisolated(unsafe) static var caret = 0
    /// The shift key of the keyboard is on (for the next letter).
    nonisolated(unsafe) static var shift = false
    /// The keyboard shows digits and symbols.
    nonisolated(unsafe) static var numbers = false
    /// The fields of the frame being resolved, by identity.
    nonisolated(unsafe) static var fields: [String: _Field] = [:]

    static var current: _Field? { key.flatMap { fields[$0] } }

    // MARK: focus

    @MainActor static func focus(_ key: String) {
        guard let field = fields[key] else { return }
        if self.key != key {
            let previous = current
            self.key = key
            numbers = false
            caret = field.get().count
            previous?.focusChanged?(false)
            field.focusChanged?(true)
            autoShift()
        }
        _OIRuntime.invalidate()
    }

    @MainActor static func blur() {
        guard key != nil else { return }
        let previous = current
        key = nil
        shift = false
        numbers = false
        previous?.focusChanged?(false)
        _OIRuntime.invalidate()
    }

    /// Shift is on at the start of a sentence unless the field is secure or asked for none.
    static func autoShift() {
        guard let field = current, field.autocapitalize, !field.secure else {
            shift = false
            return
        }
        let before = Array(field.get().prefix(caret))
        guard let last = before.last else {
            shift = true
            return
        }
        if last == "\n" {
            shift = true
        } else if last == " " {
            let trimmed = before.dropLast().last
            shift = trimmed == "." || trimmed == "!" || trimmed == "?"
        } else {
            shift = false
        }
    }

    // MARK: editing

    @MainActor static func insert(_ text: String) {
        guard let field = current else { return }
        var chars = Array(field.get())
        let at = min(max(caret, 0), chars.count)
        let added = Array(text)
        chars.insert(contentsOf: added, at: at)
        caret = at + added.count
        field.set(String(chars))
        autoShift()
        _OIRuntime.invalidate()
    }

    @MainActor static func deleteBackward() {
        guard let field = current else { return }
        var chars = Array(field.get())
        let at = min(max(caret, 0), chars.count)
        guard at > 0 else { return }
        chars.remove(at: at - 1)
        caret = at - 1
        field.set(String(chars))
        autoShift()
        _OIRuntime.invalidate()
    }

    @MainActor static func deleteForward() {
        guard let field = current else { return }
        var chars = Array(field.get())
        let at = min(max(caret, 0), chars.count)
        guard at < chars.count else { return }
        chars.remove(at: at)
        field.set(String(chars))
        _OIRuntime.invalidate()
    }

    @MainActor static func moveCaret(_ delta: Int) {
        guard let field = current else { return }
        caret = min(max(caret + delta, 0), field.get().count)
        autoShift()
        _OIRuntime.invalidate()
    }

    /// The return key: a new line in a text editor, otherwise the field is submitted and the keyboard goes.
    @MainActor static func pressReturn() {
        guard let field = current else { return }
        if field.multiline {
            insert("\n")
            return
        }
        field.submit?()
        blur()
    }

    // MARK: keys from the host

    /// One key from the window: a character, or a control character the window sends for
    /// a named key (backspace 8, tab 9, return 10 or 13, delete 127, arrows U+F702 and U+F703).
    @MainActor static func typed(scalar: UInt32) -> Bool {
        guard current != nil else { return false }
        switch scalar {
        case 8: deleteBackward()
        case 127: deleteForward()
        case 10, 13: pressReturn()
        case 0xF702: moveCaret(-1)
        case 0xF703: moveCaret(1)
        case 9, 0..<32, 0xF700...0xF8FF: break
        default:
            if let scalar = Unicode.Scalar(scalar) { insert(String(Character(scalar))) }
        }
        return true
    }

    /// Text typed on the host keyboard or by a script.
    @MainActor static func typed(_ text: String) -> Bool {
        guard current != nil else { return false }
        for scalar in text.unicodeScalars { _ = typed(scalar: scalar.value) }
        return true
    }
}

// MARK: the keyboard

/// The root of the app while a field has focus: the content above the keyboard stand-in.
struct _OIKeyboardHost: View, _Primitive {
    let content: any View
    typealias Body = Never
    var body: Never { fatalError() }

    func _nodes(_ env: _Env) -> [Node] {
        _OIFocus.fields = [:]
        let top = _oiGroup(_oiResolve(content, env))
        if let key = _OIFocus.key, _OIFocus.fields[key] == nil {
            // The focused view is gone.
            _OIFocus.key = nil
            _OIFocus.shift = false
        }
        guard let field = _OIFocus.current else { return [top] }
        let dark = env.values.colorScheme == .dark
        var keys: [Node] = []
        func key(_ label: String, special: UInt8 = 0, active: Bool = false, _ action: @escaping () -> Void) {
            let cap = Node(.chrome(.keyCap(label: label, special: special, active: active, dark: dark)))
            keys.append(Node(.button, [cap], action: action))
        }
        let shifted = _OIFocus.shift
        let rows: [[String]]
        if _OIFocus.numbers {
            rows = [
                Array("1234567890").map(String.init), Array("-/:;()$&@").map(String.init),
                [".", ",", "?", "!", "'", "\"", "#"],
            ]
        } else {
            rows = [
                Array("qwertyuiop").map(String.init), Array("asdfghjkl").map(String.init),
                Array("zxcvbnm").map(String.init),
            ]
        }
        for row in rows {
            for ch in row {
                let shown = shifted && !_OIFocus.numbers ? ch.uppercased() : ch
                key(shown) { MainActor.assumeIsolated { _OIFocus.insert(shown) } }
            }
        }
        if _OIFocus.numbers {
            // The symbol page of iOS has more keys; this key only marks where it would be.
            key("#+=", special: 3) {}
        } else {
            key("", special: 1, active: shifted) {
                MainActor.assumeIsolated {
                    _OIFocus.shift.toggle()
                    _OIRuntime.invalidate()
                }
            }
        }
        key("", special: 2) { MainActor.assumeIsolated { _OIFocus.deleteBackward() } }
        key(_OIFocus.numbers ? "ABC" : "123", special: 3) {
            MainActor.assumeIsolated {
                _OIFocus.numbers.toggle()
                _OIRuntime.invalidate()
            }
        }
        key("space", special: 4) { MainActor.assumeIsolated { _OIFocus.insert(" ") } }
        key(field.multiline ? "return" : "done", special: 5) { MainActor.assumeIsolated { _OIFocus.pressReturn() } }
        _OIContext.note("keyboard", "the on-screen keyboard is a simplified stand-in, not the iOS keyboard")
        return [Node(.chrome(.keyboard(dark: dark)), [top] + keys)]
    }
}

// MARK: focus state

/// The focus link `.focused(_:)` hands to the fields below it.
struct _FocusLink {
    let isFocused: () -> Bool
    let setFocused: (Bool) -> Void
}

@propertyWrapper
public struct FocusState<Value: Hashable>: DynamicProperty, _OIStateful {
    final class Box {
        var stored: Value
        var target: Box?
        var value: Value {
            get { target?.value ?? stored }
            set {
                if let target { target.value = newValue } else { stored = newValue }
            }
        }
        init(_ value: Value) { stored = value }
    }
    let box: Box
    public init(wrappedValue: Value) { box = Box(wrappedValue) }
    public init() where Value == Bool { box = Box(false) }
    public init<T: Hashable>() where Value == T? { box = Box(nil) }
    public var wrappedValue: Value {
        get { box.value }
        nonmutating set {
            box.value = newValue
            _OIRuntime.invalidate()
        }
    }
    public var projectedValue: Binding { Binding(box: box) }

    public struct Binding {
        let box: Box
        public var wrappedValue: Value {
            get { box.value }
            nonmutating set {
                box.value = newValue
                _OIRuntime.invalidate()
            }
        }
        public var projectedValue: Binding { self }
    }

    func _oiAdopt(_ existing: AnyObject?) -> AnyObject {
        if let existing = existing as? Box, existing !== box {
            box.target = existing
            return existing
        }
        return box
    }
}

extension View {
    /// Links the fields below to a `@FocusState` flag.
    public func focused(_ condition: FocusState<Bool>.Binding) -> some View {
        _Modified(content: self, apply: { env in
            var env = env
            env.focusLink = _FocusLink(
                isFocused: { condition.wrappedValue }, setFocused: { condition.wrappedValue = $0 })
            return env
        }, wrap: nil)
    }

    /// Links the fields below to one value of a `@FocusState` that holds the focused field's tag.
    public func focused<V: Hashable>(_ binding: FocusState<V?>.Binding, equals value: V) -> some View {
        _Modified(content: self, apply: { env in
            var env = env
            env.focusLink = _FocusLink(
                isFocused: { binding.wrappedValue == value },
                setFocused: { focused in
                    if focused {
                        binding.wrappedValue = value
                    } else if binding.wrappedValue == value {
                        binding.wrappedValue = nil
                    }
                })
            return env
        }, wrap: nil)
    }
}

// MARK: text field styles

public protocol TextFieldStyle {}
public struct DefaultTextFieldStyle: TextFieldStyle { public init() {} }
public struct PlainTextFieldStyle: TextFieldStyle { public init() {} }
public struct RoundedBorderTextFieldStyle: TextFieldStyle { public init() {} }
extension TextFieldStyle where Self == DefaultTextFieldStyle {
    public static var automatic: DefaultTextFieldStyle { .init() }
}
extension TextFieldStyle where Self == PlainTextFieldStyle {
    public static var plain: PlainTextFieldStyle { .init() }
}
extension TextFieldStyle where Self == RoundedBorderTextFieldStyle {
    public static var roundedBorder: RoundedBorderTextFieldStyle { .init() }
}

extension View {
    public func textFieldStyle<S: TextFieldStyle>(_ style: S) -> some View {
        _Modified(content: self, apply: { env in
            var env = env
            env.roundedField = style is RoundedBorderTextFieldStyle
            return env
        }, wrap: nil)
    }

    /// Runs `action` when a text field below is submitted with the return key.
    public func onSubmit(of triggers: SubmitTriggers = .text, _ action: @escaping () -> Void) -> some View {
        _Modified(content: self, apply: { env in
            var env = env
            let outer = env.onSubmit
            env.onSubmit = { action(); outer?() }
            return env
        }, wrap: nil)
    }
}

// MARK: the views

/// The nodes of a text field, secure field or text editor.
@MainActor func _oiTextInput(
    text: Binding<String>, placeholder: String, secure: Bool, multiline: Bool, _ env: _Env
) -> [Node] {
    let key = _OIContext.path
    let link = env.focusLink
    let field = _Field(
        get: { text.wrappedValue }, set: { text.wrappedValue = $0 }, multiline: multiline, secure: secure,
        autocapitalize: env.autocapitalize,
        submit: env.onSubmit,
        focusChanged: link.map { link in
            { focused in
                _OIContext.memory["focus:" + key] = focused
                if link.isFocused() != focused { link.setFocused(focused) }
            }
        })
    _OIFocus.fields[key] = field
    // The app changed its `@FocusState`: follow it after the frame.
    if let link {
        let wanted = link.isFocused()
        let last = _OIContext.memory["focus:" + key] as? Bool ?? false
        if wanted != last {
            _OIContext.memory["focus:" + key] = wanted
            _OIContext.after.append {
                MainActor.assumeIsolated {
                    if wanted {
                        _OIFocus.focus(key)
                    } else if _OIFocus.key == key {
                        _OIFocus.blur()
                    }
                }
            }
        }
    }
    let focused = _OIFocus.key == key
    let value = text.wrappedValue
    let caret = focused ? min(_OIFocus.caret, value.count) : value.count
    var look = env
    if !env.enabled { look.color = Color.secondary.resolved(env) }
    let input = Node(.chrome(.textInput(
        text: value, placeholder: placeholder, caret: caret, focused: focused, secure: secure,
        multiline: multiline, bordered: env.roundedField, size: look.size, weight: look.weight,
        color: look.tinted(look.color), tint: env.tintColor)))
    let tap: () -> Void = env.enabled ? { MainActor.assumeIsolated { _OIFocus.focus(key) } } : {}
    return [Node(.button, [input], action: tap)]
}

public struct SecureField<Label: View>: View, _Primitive {
    let placeholder: String
    let text: Binding<String>
    public typealias Body = Never
    public var body: Never { fatalError() }
    func _nodes(_ env: _Env) -> [Node] {
        _oiTextInput(text: text, placeholder: placeholder, secure: true, multiline: false, env)
    }
}

extension SecureField where Label == Text {
    public init(_ title: LocalizedStringKey, text: Binding<String>) {
        placeholder = title.value
        self.text = text
    }
    public init<S: StringProtocol>(_ title: S, text: Binding<String>) {
        placeholder = String(title)
        self.text = text
    }
    public init(_ title: LocalizedStringKey, text: Binding<String>, prompt: Text?) {
        placeholder = prompt?.content ?? title.value
        self.text = text
    }
}

public struct TextEditor: View, _Primitive {
    let text: Binding<String>
    public init(text: Binding<String>) { self.text = text }
    public typealias Body = Never
    public var body: Never { fatalError() }
    func _nodes(_ env: _Env) -> [Node] {
        _oiTextInput(text: text, placeholder: "", secure: false, multiline: true, env)
    }
}
