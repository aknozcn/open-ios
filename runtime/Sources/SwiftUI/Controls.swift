import Foundation

// Controls: Image, Label, Toggle, Picker, Slider, TextField, ProgressView,
// Stepper, Link, Menu. Image(systemName:), Toggle, Slider, ProgressView and
// Stepper are drawn by the Rust engine (stand-in icons and the look of the
// controls: see `crates/openios-engine/src/layout/controls.rs`); this file only
// resolves the views, wraps the controls in buttons and updates the bindings.
// Pickers (segmented, inline, menu) and fields are drawn by the engine too
// (`Kind::Segmented`, `Kind::MenuPopup`, `Kind::TextInput`): see Input.swift for
// the text fields and the keyboard, Presentation.swift for the popup layer.
// Approximations: the symbols are look-alikes, never SF Symbols; the wheel and
// navigation link pickers are drawn as a menu; a popup menu is not animated.

/// `.symbolRenderingMode`.
public struct SymbolRenderingMode {
    let raw: UInt8
    public static let monochrome = SymbolRenderingMode(raw: 0)
    public static let hierarchical = SymbolRenderingMode(raw: 1)
    public static let palette = SymbolRenderingMode(raw: 2)
    public static let multicolor = SymbolRenderingMode(raw: 3)
}

public struct Image: View, _Primitive {
    enum Source { case symbol(String), asset(String) }
    let source: Source
    var isResizable = false
    var mode: SymbolRenderingMode?
    public init(systemName: String) { source = .symbol(systemName) }
    public init(_ name: String, bundle: Bundle? = nil) { source = .asset(name) }
    public init(_ name: String, variableValue: Double?, bundle: Bundle? = nil) { source = .asset(name) }
    public init(decorative name: String, bundle: Bundle? = nil) { source = .asset(name) }
    /// For other runtime modules (UIKit's `Image(uiImage:)`): drawn as the placeholder for `name`.
    public init(_oiPlaceholder name: String) { source = .asset(name) }
    public typealias Body = Never
    public var body: Never { fatalError() }
    public func resizable() -> Image {
        var copy = self
        copy.isResizable = true
        return copy
    }
    public func resizable(capInsets: EdgeInsets, resizingMode: Any? = nil) -> Image { resizable() }
    public func symbolRenderingMode(_ mode: SymbolRenderingMode?) -> Image {
        var copy = self
        copy.mode = mode
        return copy
    }
    func _nodes(_ env: _Env) -> [Node] {
        switch source {
        case .symbol(let name):
            // The engine draws a look-alike icon; a name it does not know becomes a
            // placeholder and a diagnostic there.
            let mode = mode?.raw ?? env.symbolMode
            return [Node(.symbol(
                name: name, size: env.size, weight: env.weight, color: env.tinted(env.color), mode: mode,
                resizable: isResizable))]
        case .asset(let name):
            // Bitmaps are not available: a visible placeholder, as in `openios preview`.
            _OIContext.note("unsupported-image", name)
            let node = Node(.fill(RGBA(r: 0, g: 0, b: 0, a: 0), radius: 0))
            node.placeholder = "Image"
            return [node]
        }
    }
}

public struct Label<Title: View, Icon: View>: View, _Primitive {
    let title: Title
    let icon: Icon
    public init(@ViewBuilder title: () -> Title, @ViewBuilder icon: () -> Icon) {
        self.title = title()
        self.icon = icon()
    }
    public typealias Body = Never
    public var body: Never { fatalError() }
    func _nodes(_ env: _Env) -> [Node] {
        let t = _oiResolve(title, env)
        if env.iconOnly { return _oiResolve(icon, env) }
        return [Node(.stack(vertical: false, spacing: 6, cross: 0.5), _oiResolve(icon, env) + t)]
    }
}

extension Label where Title == Text, Icon == Image {
    public init(_ title: LocalizedStringKey, systemImage: String) {
        self.init(title: { Text(title) }, icon: { Image(systemName: systemImage) })
    }
    public init<S: StringProtocol>(_ title: S, systemImage: String) {
        self.init(title: { Text(title) }, icon: { Image(systemName: systemImage) })
    }
}

public struct LabelStyleKind { let iconOnly: Bool }
public protocol LabelStyle {}
public struct IconOnlyLabelStyle: LabelStyle { public init() {} }
public struct TitleAndIconLabelStyle: LabelStyle { public init() {} }
public struct TitleOnlyLabelStyle: LabelStyle { public init() {} }
extension LabelStyle where Self == IconOnlyLabelStyle { public static var iconOnly: IconOnlyLabelStyle { .init() } }
extension LabelStyle where Self == TitleAndIconLabelStyle {
    public static var titleAndIcon: TitleAndIconLabelStyle { .init() }
    public static var automatic: TitleAndIconLabelStyle { .init() }
}
extension LabelStyle where Self == TitleOnlyLabelStyle { public static var titleOnly: TitleOnlyLabelStyle { .init() } }

public struct Toggle<Label: View>: View, _Primitive {
    let label: Label
    let isOn: Binding<Bool>
    public init(isOn: Binding<Bool>, @ViewBuilder label: () -> Label) {
        self.isOn = isOn
        self.label = label()
    }
    public typealias Body = Never
    public var body: Never { fatalError() }
    func _nodes(_ env: _Env) -> [Node] {
        let on = isOn.wrappedValue
        let sw = Node(.toggleSwitch(on: on, tint: env.tint.map { env.tinted($0) }))
        let switchButton = Node(.button, [sw], action: env.enabled ? { isOn.wrappedValue.toggle() } : {})
        var parts = env.iconOnly ? [] : _oiResolve(label, env)
        if env.hideLabels { parts = [] }
        return [Node(.stack(vertical: false, spacing: 8, cross: 0.5), parts + [Node(.spacer), switchButton])]
    }
}

extension Toggle where Label == Text {
    public init(_ title: LocalizedStringKey, isOn: Binding<Bool>) {
        self.init(isOn: isOn) { Text(title) }
    }
    public init<S: StringProtocol>(_ title: S, isOn: Binding<Bool>) {
        self.init(isOn: isOn) { Text(title) }
    }
}

public protocol PickerStyle {}
public struct SegmentedPickerStyle: PickerStyle { public init() {} }
public struct MenuPickerStyle: PickerStyle { public init() {} }
public struct InlinePickerStyle: PickerStyle { public init() {} }
public struct WheelPickerStyle: PickerStyle { public init() {} }
public struct NavigationLinkPickerStyle: PickerStyle { public init() {} }
public struct DefaultPickerStyle: PickerStyle { public init() {} }
extension PickerStyle where Self == SegmentedPickerStyle { public static var segmented: SegmentedPickerStyle { .init() } }
extension PickerStyle where Self == MenuPickerStyle { public static var menu: MenuPickerStyle { .init() } }
extension PickerStyle where Self == InlinePickerStyle { public static var inline: InlinePickerStyle { .init() } }
extension PickerStyle where Self == WheelPickerStyle { public static var wheel: WheelPickerStyle { .init() } }
extension PickerStyle where Self == NavigationLinkPickerStyle {
    public static var navigationLink: NavigationLinkPickerStyle { .init() }
}
extension PickerStyle where Self == DefaultPickerStyle { public static var automatic: DefaultPickerStyle { .init() } }

public struct Picker<Label: View, SelectionValue: Hashable, Content: View>: View, _Primitive {
    let label: Label
    let selection: Binding<SelectionValue>
    let content: Content
    public init(
        selection: Binding<SelectionValue>, @ViewBuilder content: () -> Content, @ViewBuilder label: () -> Label
    ) {
        self.selection = selection
        self.content = content()
        self.label = label()
    }
    public typealias Body = Never
    public var body: Never { fatalError() }
    func _nodes(_ env: _Env) -> [Node] {
        let path = _OIContext.path
        let dark = env.values.colorScheme == .dark
        let current = AnyHashable(selection.wrappedValue)
        let select: (AnyHashable?) -> Void = { tag in
            if let value = tag?.base as? SelectionValue { selection.wrappedValue = value }
        }
        let style = env.pickerStyle
        if style == 1 {
            // Segmented: the engine draws the track and the thumb, each segment is a button.
            var inner = env
            inner.size = 13
            inner.weight = 500
            let options = _oiResolve(content, inner)
            let index = options.firstIndex { $0.tag == current }
            let segments = options.map { option -> Node in
                let tag = option.tag
                return Node(.button, [option], action: env.enabled ? { select(tag) } : {})
            }
            return [Node(.chrome(.segmented(selected: index ?? 1_000_000, dark: dark)), segments)]
        }
        if style == 2 {
            // Inline: one row per option, a check mark on the chosen one.
            let options = _oiResolve(content, env)
            return options.map { option in
                let tag = option.tag
                var parts = [option, Node(.spacer)]
                if tag == current {
                    parts.append(Node(.symbol(
                        name: "checkmark", size: 15, weight: 600, color: env.tinted(env.tintColor), mode: 0,
                        resizable: false)))
                }
                let row = Node(.stack(vertical: false, spacing: 8, cross: 0.5), parts)
                return Node(.button, [row], action: env.enabled ? { select(tag) } : {})
            }
        }
        if style >= 3 {
            _OIContext.note("picker", "this picker style is drawn as a menu")
        }
        // Menu: the title, the chosen option and a chevron; a tap opens the popup.
        var secondary = env
        secondary.color = Color.secondary.resolved(env)
        let chosen = _OIContext.keyed("#value;") {
            _oiResolve(content, secondary).first { $0.tag == current }
        }
        let chevron = Node(.symbol(
            name: "chevron.up.chevron.down", size: 13, weight: 600, color: env.tinted(secondary.color), mode: 0,
            resizable: false))
        let value = Node(.stack(vertical: false, spacing: 6, cross: 0.5), (chosen.map { [$0] } ?? []) + [chevron])
        let row = Node(.stack(vertical: false, spacing: 8, cross: 0.5),
                       (env.hideLabels ? [] : _oiResolve(label, env)) + [Node(.spacer), value])
        let open = _OIMenu.open == path
        let button = Node(.button, [row], action: env.enabled ? { _OIMenu.toggle(path) } : {})
        if open {
            _oiPresentMenu(anchor: button, dismiss: { _OIMenu.close() }) {
                var menuEnv = env
                menuEnv.color = _oiPrimary(env)
                menuEnv.size = 17
                menuEnv.weight = 400
                let options = _OIContext.keyed("#menu;") { _oiResolve(content, menuEnv) }
                let items = options.map { option -> Node in
                    let tag = option.tag
                    var parts = [option, Node(.spacer)]
                    if tag == current {
                        parts.append(Node(.symbol(
                            name: "checkmark", size: 15, weight: 600, color: _oiPrimary(env), mode: 0,
                            resizable: false)))
                    }
                    return _oiMenuItem(parts) { select(tag) }
                }
                return _oiMenuCard(items, dark: dark)
            }
        }
        return [button]
    }
}

/// Which popup menu is open: the identity of the `Picker` or `Menu` that opened it.
enum _OIMenu {
    nonisolated(unsafe) static var open: String?
    static func toggle(_ path: String) {
        open = open == path ? nil : path
        _OIRuntime.invalidate()
    }
    static func close() {
        open = nil
        _OIRuntime.invalidate()
    }
}

/// One row of a popup menu: 44 points tall, the whole row is the button. The action closes the menu.
func _oiMenuItem(_ parts: [Node], _ action: @escaping () -> Void) -> Node {
    let line = Node(.stack(vertical: false, spacing: 12, cross: 0.5), parts)
    let padded = Node(.padding(top: 0, left: 16, bottom: 0, right: 16), [line])
    let row = Node(.frame(w: nil, h: 44, maxW: .infinity, maxH: nil, ax: 0, ay: 0.5), [padded])
    return Node(.button, [row], action: { action(); _OIMenu.close() })
}

/// The items of a popup menu with a hairline between them.
func _oiMenuCard(_ items: [Node], dark: Bool) -> Node {
    var parts: [Node] = []
    for (i, item) in items.enumerated() {
        if i > 0 {
            let line = Node(.fill(RGBA(r: 60, g: 60, b: 67, a: 74), radius: 0))
            line.isDivider = true
            parts.append(line)
        }
        parts.append(item)
    }
    return Node(.stack(vertical: true, spacing: 0, cross: 0), parts)
}

extension Picker where Label == Text {
    public init(_ title: LocalizedStringKey, selection: Binding<SelectionValue>, @ViewBuilder content: () -> Content) {
        self.init(selection: selection, content: content) { Text(title) }
    }
    public init<S: StringProtocol>(_ title: S, selection: Binding<SelectionValue>, @ViewBuilder content: () -> Content) {
        self.init(selection: selection, content: content) { Text(title) }
    }
}

public struct Slider<Label: View, ValueLabel: View>: View, _Primitive {
    let value: Binding<Double>
    let range: ClosedRange<Double>
    let step: Double?
    public typealias Body = Never
    public var body: Never { fatalError() }
    func _nodes(_ env: _Env) -> [Node] {
        let low = range.lowerBound
        let span = max(range.upperBound - low, .leastNonzeroMagnitude)
        let fraction = Float(max(0, min(1, (value.wrappedValue - low) / span)))
        let slider = Node(.slider(fraction: fraction, tint: env.tint.map { env.tinted($0) }))
        let button = Node(.button, [slider])
        if env.enabled {
            let (step, binding) = (step, value)
            let upper = range.upperBound
            // The pointer's position along the track, 0 to 1.
            button.drag = { f in
                var v = low + Double(f) * span
                if let step, step > 0 { v = low + ((v - low) / step).rounded() * step }
                binding.wrappedValue = max(low, min(upper, v))
            }
        }
        return [button]
    }
}

extension Slider where Label == EmptyView, ValueLabel == EmptyView {
    public init<V: BinaryFloatingPoint>(
        value: Binding<V>, in bounds: ClosedRange<V> = 0...1, onEditingChanged: @escaping (Bool) -> Void = { _ in }
    ) where V.Stride: BinaryFloatingPoint {
        self.value = Binding(get: { Double(value.wrappedValue) }, set: { value.wrappedValue = V($0) })
        range = Double(bounds.lowerBound)...Double(bounds.upperBound)
        step = nil
    }
    public init<V: BinaryFloatingPoint>(
        value: Binding<V>, in bounds: ClosedRange<V>, step: V.Stride, onEditingChanged: @escaping (Bool) -> Void = { _ in }
    ) where V.Stride: BinaryFloatingPoint {
        self.value = Binding(get: { Double(value.wrappedValue) }, set: { value.wrappedValue = V($0) })
        range = Double(bounds.lowerBound)...Double(bounds.upperBound)
        self.step = Double(step)
    }
}

public struct TextField<Label: View>: View, _Primitive {
    let label: Label
    let placeholder: String
    let text: Binding<String>
    let multiline: Bool
    public typealias Body = Never
    public var body: Never { fatalError() }
    func _nodes(_ env: _Env) -> [Node] {
        _oiTextInput(text: text, placeholder: placeholder, secure: false, multiline: multiline, env)
    }
}

extension TextField where Label == Text {
    public init(_ title: LocalizedStringKey, text: Binding<String>, axis: Axis = .horizontal) {
        label = Text(title); placeholder = title.value; self.text = text; multiline = axis == .vertical
    }
    public init<S: StringProtocol>(_ title: S, text: Binding<String>, axis: Axis = .horizontal) {
        label = Text(title); placeholder = String(title); self.text = text; multiline = axis == .vertical
    }
    public init(_ title: LocalizedStringKey, text: Binding<String>, prompt: Text?, axis: Axis = .horizontal) {
        label = Text(title); placeholder = prompt?.content ?? title.value; self.text = text
        multiline = axis == .vertical
    }
}

public enum Axis: Int8 {
    case horizontal = 1, vertical = 2
    public struct Set: OptionSet {
        public let rawValue: Int8
        public init(rawValue: Int8) { self.rawValue = rawValue }
        public static let horizontal = Set(rawValue: 1)
        public static let vertical = Set(rawValue: 2)
    }
}

public struct ProgressView<Label: View>: View, _Primitive {
    let label: Label?
    let fraction: Double?
    public typealias Body = Never
    public var body: Never { fatalError() }
    func _nodes(_ env: _Env) -> [Node] {
        let shown = fraction.map { Float(max(0, min(1, $0))) }
        let bar = Node(.progress(fraction: shown, tint: env.tint.map { env.tinted($0) }))
        guard let label else { return [bar] }
        let title = _oiResolve(label, env)
        // A bar has its title above it at the leading edge; a spinner has it below.
        if shown != nil { return [Node(.stack(vertical: true, spacing: nil, cross: 0), title + [bar])] }
        return [Node(.stack(vertical: true, spacing: nil, cross: 0.5), [bar] + title)]
    }
}

extension ProgressView where Label == EmptyView {
    public init() { label = nil; fraction = nil }
    public init<V: BinaryFloatingPoint>(value: V?, total: V = 1) {
        label = nil
        fraction = value.map { Double($0) / max(Double(total), .leastNonzeroMagnitude) }
    }
}

extension ProgressView where Label == Text {
    public init(_ title: LocalizedStringKey) { label = Text(title); fraction = nil }
    public init<S: StringProtocol>(_ title: S) { label = Text(title); fraction = nil }
    public init<V: BinaryFloatingPoint>(_ title: LocalizedStringKey, value: V?, total: V = 1) {
        label = Text(title)
        fraction = value.map { Double($0) / max(Double(total), .leastNonzeroMagnitude) }
    }
    public init<S: StringProtocol, V: BinaryFloatingPoint>(_ title: S, value: V?, total: V = 1) {
        label = Text(title)
        fraction = value.map { Double($0) / max(Double(total), .leastNonzeroMagnitude) }
    }
}

/// A title, then the pill with a minus and a plus; the engine draws the pill and
/// each half is a button.
public struct Stepper<Label: View>: View, _Primitive {
    let label: Label
    let increment: () -> Void
    let decrement: () -> Void
    public typealias Body = Never
    public var body: Never { fatalError() }
    public init<V: Strideable>(
        value: Binding<V>, in bounds: ClosedRange<V>, step: V.Stride = 1,
        onEditingChanged: @escaping (Bool) -> Void = { _ in }, @ViewBuilder label: () -> Label
    ) where V.Stride: SignedNumeric {
        self.label = label()
        increment = { value.wrappedValue = min(bounds.upperBound, value.wrappedValue.advanced(by: step)) }
        decrement = { value.wrappedValue = max(bounds.lowerBound, value.wrappedValue.advanced(by: -step)) }
    }
    public init<V: Strideable>(
        value: Binding<V>, step: V.Stride = 1, onEditingChanged: @escaping (Bool) -> Void = { _ in },
        @ViewBuilder label: () -> Label
    ) where V.Stride: SignedNumeric {
        self.label = label()
        increment = { value.wrappedValue = value.wrappedValue.advanced(by: step) }
        decrement = { value.wrappedValue = value.wrappedValue.advanced(by: -step) }
    }
    func _nodes(_ env: _Env) -> [Node] {
        func area(_ action: @escaping () -> Void) -> Node {
            Node(.button, [Node(.fill(RGBA(r: 0, g: 0, b: 0, a: 0), radius: 0))], action: env.enabled ? action : {})
        }
        let halves = Node(.stack(vertical: false, spacing: 0, cross: 0.5), [area(decrement), area(increment)])
        let pill = Node(.layer(back: false), [Node(.stepper(color: env.tinted(env.color))), halves])
        let parts = env.iconOnly || env.hideLabels ? [] : _oiResolve(label, env)
        return [Node(.stack(vertical: false, spacing: 8, cross: 0.5), parts + [Node(.spacer), pill])]
    }
}

extension Stepper where Label == Text {
    public init<V: Strideable>(
        _ title: LocalizedStringKey, value: Binding<V>, in bounds: ClosedRange<V>, step: V.Stride = 1,
        onEditingChanged: @escaping (Bool) -> Void = { _ in }
    ) where V.Stride: SignedNumeric {
        self.init(value: value, in: bounds, step: step, onEditingChanged: onEditingChanged) { Text(title) }
    }
    public init<S: StringProtocol, V: Strideable>(
        _ title: S, value: Binding<V>, in bounds: ClosedRange<V>, step: V.Stride = 1,
        onEditingChanged: @escaping (Bool) -> Void = { _ in }
    ) where V.Stride: SignedNumeric {
        self.init(value: value, in: bounds, step: step, onEditingChanged: onEditingChanged) { Text(title) }
    }
    public init<V: Strideable>(
        _ title: LocalizedStringKey, value: Binding<V>, step: V.Stride = 1,
        onEditingChanged: @escaping (Bool) -> Void = { _ in }
    ) where V.Stride: SignedNumeric {
        self.init(value: value, step: step, onEditingChanged: onEditingChanged) { Text(title) }
    }
    public init<S: StringProtocol, V: Strideable>(
        _ title: S, value: Binding<V>, step: V.Stride = 1, onEditingChanged: @escaping (Bool) -> Void = { _ in }
    ) where V.Stride: SignedNumeric {
        self.init(value: value, step: step, onEditingChanged: onEditingChanged) { Text(title) }
    }
}

public struct Link<Label: View>: View, _Primitive {
    let destination: URL
    let label: Label
    public init(destination: URL, @ViewBuilder label: () -> Label) {
        self.destination = destination
        self.label = label()
    }
    public typealias Body = Never
    public var body: Never { fatalError() }
    func _nodes(_ env: _Env) -> [Node] {
        var inner = env
        if !env.colorSet { inner.color = env.tintColor }
        let url = destination
        return [Node(.button, [_oiGroup(_oiResolve(label, inner))], action: {
            _OIContext.note("link", "open \(url.absoluteString) is not performed in the simulator")
        })]
    }
}

extension Link where Label == Text {
    public init(_ title: LocalizedStringKey, destination: URL) {
        self.init(destination: destination) { Text(title) }
    }
    public init<S: StringProtocol>(_ title: S, destination: URL) {
        self.init(destination: destination) { Text(title) }
    }
}

public struct Menu<Label: View, Content: View>: View, _Primitive {
    let label: Label
    let content: Content
    public init(@ViewBuilder content: () -> Content, @ViewBuilder label: () -> Label) {
        self.content = content()
        self.label = label()
    }
    public typealias Body = Never
    public var body: Never { fatalError() }
    func _nodes(_ env: _Env) -> [Node] {
        var inner = env
        if !env.colorSet { inner.color = env.tintColor }
        let path = _OIContext.path
        let dark = env.values.colorScheme == .dark
        let button = Node(.button, [_oiGroup(_oiResolve(label, inner))], action: env.enabled ? { _OIMenu.toggle(path) } : {})
        if _OIMenu.open == path {
            _oiPresentMenu(anchor: button, dismiss: { _OIMenu.close() }) {
                var menuEnv = env
                menuEnv.color = _oiPrimary(env)
                menuEnv.size = 17
                menuEnv.weight = 400
                let entries = _OIContext.keyed("#menu;") { _oiResolve(content, menuEnv) }
                var items: [Node] = []
                for entry in entries {
                    if entry.isButton {
                        let own = entry.action
                        let parts = [_oiGroup(entry.children), Node(.spacer)]
                        items.append(_oiMenuItem(parts) { own?() })
                    } else if entry.isDivider {
                        items.append(entry)
                    } else {
                        // Not an action: shown as it is, as a heading of the menu.
                        items.append(Node(.frame(w: nil, h: 44, maxW: .infinity, maxH: nil, ax: 0, ay: 0.5),
                                          [Node(.padding(top: 0, left: 16, bottom: 0, right: 16), [entry])]))
                    }
                }
                return _oiMenuCard(items, dark: dark)
            }
        }
        return [button]
    }
}

extension Menu {
    public init(
        @ViewBuilder content: () -> Content, @ViewBuilder label: () -> Label, primaryAction: @escaping () -> Void
    ) {
        self.init(content: content, label: label)
    }
}

extension Menu where Label == Text {
    public init(_ title: LocalizedStringKey, @ViewBuilder content: () -> Content) {
        self.init(content: content) { Text(title) }
    }
}

extension View {
    public func symbolRenderingMode(_ mode: SymbolRenderingMode?) -> some View {
        _Modified(content: self, apply: { env in
            var env = env
            env.symbolMode = mode?.raw ?? 0
            return env
        }, wrap: nil)
    }
    public func pickerStyle<S: PickerStyle>(_ style: S) -> some View {
        _Modified(content: self, apply: { env in
            var env = env
            env.pickerStyle = style is SegmentedPickerStyle ? 1 : (style is InlinePickerStyle ? 2 : (
                style is WheelPickerStyle ? 3 : (style is NavigationLinkPickerStyle ? 4 : 0)))
            return env
        }, wrap: nil)
    }
    public func labelsHidden() -> some View {
        _Modified(content: self, apply: { env in
            var env = env
            env.hideLabels = true
            return env
        }, wrap: nil)
    }
    public func labelStyle<S: LabelStyle>(_ style: S) -> some View {
        _Modified(content: self, apply: { env in
            var env = env
            env.iconOnly = style is IconOnlyLabelStyle
            return env
        }, wrap: nil)
    }
    public func tag<V: Hashable>(_ tag: V) -> some View {
        _Modified(content: self, apply: { $0 }, wrap: { nodes in
            for node in nodes { node.tag = AnyHashable(tag) }
            return nodes
        })
    }
}
