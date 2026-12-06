import Foundation

// Controls: Image, Label, Toggle, Picker, Slider, TextField, ProgressView,
// Link, Menu. Everything is lowered to the basic nodes (text, fills, stacks,
// buttons). Approximations: Image(systemName:) is a labelled placeholder (SF
// Symbols are Apple assets, so a note "unsupported-symbol|name" is reported);
// a Picker in menu style cycles to the next option on tap; a Slider shows its
// position but cannot be dragged; a TextField shows its text but cannot be
// edited; a Menu shows only its label.

private func _oiMuted(_ env: _Env, _ alpha: Float = 0.25) -> RGBA {
    var c = env.color
    c.a = UInt8(Float(c.a) * alpha)
    return env.tinted(c)
}

/// A rounded square with `letter` inside, `side` points wide.
private func _oiGlyph(_ letter: String, side: Float, _ env: _Env) -> Node {
    let text = Node(.text(letter, size: side * 0.55, weight: 600, color: env.tinted(env.color)))
    let box = Node(.frame(w: side, h: side, maxW: nil, maxH: nil, ax: 0.5, ay: 0.5), [text])
    return Node(.layer(back: true), [box, Node(.fill(_oiMuted(env), radius: side * 0.25))])
}

public struct Image: View, _Primitive {
    enum Source { case symbol(String), asset(String) }
    let source: Source
    var isResizable = false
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
    func _nodes(_ env: _Env) -> [Node] {
        switch source {
        case .symbol(let name):
            _OIContext.note("unsupported-symbol", name)
            let letter = name.first.map { String($0).uppercased() } ?? "?"
            return [_oiGlyph(letter, side: env.size * 1.2, env)]
        case .asset(let name):
            _OIContext.note("unsupported-image", name)
            let letter = name.first.map { String($0).uppercased() } ?? "?"
            if isResizable {
                let fill = Node(.fill(_oiMuted(env, 0.15), radius: 0))
                return [Node(.frame(w: nil, h: nil, maxW: .infinity, maxH: .infinity, ax: 0.5, ay: 0.5), [fill])]
            }
            return [_oiGlyph(letter, side: 48, env)]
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
        let track = on ? env.tintColor : RGBA(r: 120, g: 120, b: 128, a: 80)
        let knob = Node(.fill(RGBA.white, radius: -1))
        let knobBox = Node(.frame(w: 27, h: 27, maxW: nil, maxH: nil, ax: 0.5, ay: 0.5), [knob])
        let pad = Node(.padding(top: 2, left: 2, bottom: 2, right: 2), [knobBox])
        let aligned = Node(.frame(w: 51, h: 31, maxW: nil, maxH: nil, ax: on ? 1 : 0, ay: 0.5), [pad])
        let sw = Node(.layer(back: true), [aligned, Node(.fill(env.tinted(track), radius: -1))])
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
        let options = _oiResolve(content, env)
        let current = AnyHashable(selection.wrappedValue)
        let index = options.firstIndex { $0.tag == current }
        if env.pickerStyle == 1 {
            var segments: [Node] = []
            for option in options {
                let chosen = option.tag == current
                let inner = Node(.padding(top: 6, left: 10, bottom: 6, right: 10), [option])
                let bg = Node(.fill(chosen ? RGBA(r: 255, g: 255, b: 255, a: 255) : RGBA(r: 0, g: 0, b: 0, a: 0), radius: 7))
                let tag = option.tag
                segments.append(Node(.button, [Node(.layer(back: true), [inner, bg])], action: {
                    if let value = tag?.base as? SelectionValue { selection.wrappedValue = value }
                }))
            }
            let row = Node(.stack(vertical: false, spacing: 2, cross: 0.5), segments)
            let pad = Node(.padding(top: 2, left: 2, bottom: 2, right: 2), [row])
            return [Node(.layer(back: true), [pad, Node(.fill(env.tinted(RGBA(r: 118, g: 118, b: 128, a: 60)), radius: 9))])]
        }
        // Menu and other styles: the title, then the chosen option's text.
        var shown: [Node] = []
        if let index { shown = [options[index]] }
        var secondary = env
        secondary.color = Color.secondary.resolved(env)
        let arrow = Node(.text("\u{203A}", size: env.size, weight: 400, color: env.tinted(secondary.color)))
        let next = options.isEmpty ? nil : options[((index ?? -1) + 1) % options.count].tag
        let tap: () -> Void = {
            if let value = next?.base as? SelectionValue { selection.wrappedValue = value }
        }
        let chosen = Node(.stack(vertical: false, spacing: 4, cross: 0.5), shown + [arrow])
        let row = Node(.stack(vertical: false, spacing: 8, cross: 0.5),
                       (env.hideLabels ? [] : _oiResolve(label, env)) + [Node(.spacer), chosen])
        return [Node(.button, [row], action: tap)]
    }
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
    public typealias Body = Never
    public var body: Never { fatalError() }
    func _nodes(_ env: _Env) -> [Node] {
        let span = max(range.upperBound - range.lowerBound, .leastNonzeroMagnitude)
        let frac = Float(max(0, min(1, (value.wrappedValue - range.lowerBound) / span)))
        let track = Node(.frame(w: nil, h: 4, maxW: .infinity, maxH: nil, ax: 0.5, ay: 0.5),
                         [Node(.fill(env.tinted(RGBA(r: 120, g: 120, b: 128, a: 80)), radius: -1))])
        let done = Node(.frame(w: 220 * frac, h: 4, maxW: nil, maxH: nil, ax: 0.5, ay: 0.5),
                        [Node(.fill(env.tinted(env.tintColor), radius: -1))])
        let line = Node(.frame(w: nil, h: nil, maxW: .infinity, maxH: nil, ax: 0, ay: 0.5), [done])
        let knob = Node(.frame(w: 28, h: 28, maxW: nil, maxH: nil, ax: 0.5, ay: 0.5),
                        [Node(.fill(RGBA.white, radius: -1))])
        _OIContext.note("slider", "shown but not draggable")
        return [Node(.layer(back: true), [Node(.stack(vertical: false, spacing: 0, cross: 0.5), [knob, line]), track])]
    }
}

extension Slider where Label == EmptyView, ValueLabel == EmptyView {
    public init<V: BinaryFloatingPoint>(
        value: Binding<V>, in bounds: ClosedRange<V> = 0...1, onEditingChanged: @escaping (Bool) -> Void = { _ in }
    ) where V.Stride: BinaryFloatingPoint {
        self.value = Binding(get: { Double(value.wrappedValue) }, set: { value.wrappedValue = V($0) })
        range = Double(bounds.lowerBound)...Double(bounds.upperBound)
    }
    public init<V: BinaryFloatingPoint>(
        value: Binding<V>, in bounds: ClosedRange<V>, step: V.Stride, onEditingChanged: @escaping (Bool) -> Void = { _ in }
    ) where V.Stride: BinaryFloatingPoint {
        self.value = Binding(get: { Double(value.wrappedValue) }, set: { value.wrappedValue = V($0) })
        range = Double(bounds.lowerBound)...Double(bounds.upperBound)
    }
}

public struct TextField<Label: View>: View, _Primitive {
    let label: Label
    let placeholder: String
    let text: Binding<String>
    public typealias Body = Never
    public var body: Never { fatalError() }
    func _nodes(_ env: _Env) -> [Node] {
        var e = env
        let empty = text.wrappedValue.isEmpty
        if empty { e.color = Color.secondary.resolved(env) }
        let shown = empty ? placeholder : text.wrappedValue
        return [Node(.text(shown, size: e.size, weight: e.weight, color: e.tinted(e.color)))]
    }
}

extension TextField where Label == Text {
    public init(_ title: LocalizedStringKey, text: Binding<String>, axis: Axis = .horizontal) {
        label = Text(title); placeholder = title.value; self.text = text
    }
    public init<S: StringProtocol>(_ title: S, text: Binding<String>, axis: Axis = .horizontal) {
        label = Text(title); placeholder = String(title); self.text = text
    }
    public init(_ title: LocalizedStringKey, text: Binding<String>, prompt: Text?, axis: Axis = .horizontal) {
        label = Text(title); placeholder = prompt?.content ?? title.value; self.text = text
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
        if let fraction {
            let f = Float(max(0, min(1, fraction)))
            let track = Node(.frame(w: nil, h: 4, maxW: .infinity, maxH: nil, ax: 0.5, ay: 0.5),
                             [Node(.fill(env.tinted(RGBA(r: 120, g: 120, b: 128, a: 60)), radius: -1))])
            let done = Node(.frame(w: 200 * f, h: 4, maxW: nil, maxH: nil, ax: 0.5, ay: 0.5),
                            [Node(.fill(env.tinted(env.tintColor), radius: -1))])
            let line = Node(.frame(w: nil, h: nil, maxW: .infinity, maxH: nil, ax: 0, ay: 0.5), [done])
            return [Node(.layer(back: true), [line, track])]
        }
        _OIContext.note("progress", "spinner drawn as a placeholder dot")
        let dot = Node(.frame(w: 18, h: 18, maxW: nil, maxH: nil, ax: 0.5, ay: 0.5),
                       [Node(.fill(_oiMuted(env, 0.4), radius: -1))])
        return [dot]
    }
}

extension ProgressView where Label == EmptyView {
    public init() { label = nil; fraction = nil }
    public init<V: BinaryFloatingPoint>(value: V?, total: V = 1) {
        label = nil
        fraction = value.map { Double($0) / max(Double(total), .leastNonzeroMagnitude) }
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
        _OIContext.note("menu", "only the label is shown; the menu does not open")
        return [Node(.button, [_oiGroup(_oiResolve(label, inner))], action: {})]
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
    public func pickerStyle<S: PickerStyle>(_ style: S) -> some View {
        _Modified(content: self, apply: { env in
            var env = env
            env.pickerStyle = style is SegmentedPickerStyle ? 1 : (style is MenuPickerStyle ? 0 : 2)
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
