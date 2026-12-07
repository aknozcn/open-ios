import Foundation

// MARK: resolved tree (internal)

struct RGBA { var r: UInt8, g: UInt8, b: UInt8, a: UInt8
    static let black = RGBA(r: 0, g: 0, b: 0, a: 255)
    static let white = RGBA(r: 255, g: 255, b: 255, a: 255)
}

struct _Env {
    var size: Float = 17
    var weight: Int = 400
    var _color: RGBA?
    /// The foreground color: primary (black, or white in the dark scheme) unless set.
    var color: RGBA {
        get { _color ?? (values.colorScheme == .dark ? .white : .black) }
        set { _color = newValue }
    }
    var opacity: Float = 1
    /// True once foregroundStyle chose a color (a Button then keeps it).
    var colorSet = false
    var values = EnvironmentValues()
    var buttonStyle: (any ButtonStyle)?
    var tint: RGBA?
    var uppercase = false
    var lineLimit: Int?
    var enabled = true
    var iconOnly = false
    var hideLabels = false
    /// Inside an alert or confirmation dialog: a cancel button is drawn bold.
    var dialogButtons = false
    /// 0 menu, 1 segmented, 2 inline, 3 wheel, 4 navigation link (the last two are drawn as a menu).
    var pickerStyle = 0
    /// `.listStyle`: 0 plain, 1 inset grouped, 2 grouped; 255 until a style is set.
    var listStyle: UInt8 = 255
    /// `.textFieldStyle(.roundedBorder)`.
    var roundedField = false
    /// `.textInputAutocapitalization(.never)` or `.autocorrectionDisabled`: shift is not set by itself.
    var autocapitalize = true
    /// `.onSubmit`: run when a text field below is submitted with the return key.
    var onSubmit: (() -> Void)?
    /// `.focused`: the `@FocusState` the fields below follow.
    var focusLink: _FocusLink?
    var pageStyle = false
    var scrollIndicators = true
    var scrollDisabled = false
    /// `.symbolRenderingMode`: 0 monochrome, 1 hierarchical, 2 palette, 3 multicolor.
    var symbolMode: UInt8 = 0
    func tinted(_ c: RGBA) -> RGBA {
        var c = c
        c.a = UInt8((Float(c.a) * opacity).rounded())
        return c
    }
    var tintColor: RGBA { tint ?? RGBA(r: 0, g: 122, b: 255, a: 255) }
}

final class Node {
    enum Kind {
        case text(String, size: Float, weight: Int, color: RGBA)
        case button
        case stack(vertical: Bool, spacing: Float?, cross: Float)
        case spacer
        case padding(top: Float, left: Float, bottom: Float, right: Float)
        /// A colored shape. Radius -1 is a capsule, -2 a circle, -3 an ellipse (the
        /// engine has none: a placeholder).
        case fill(RGBA, radius: Float)
        /// Fixed, minimum, ideal and/or maximum size around one child; align =
        /// (x, y) factors. A fixed size wins over the others on its axis.
        case frame(w: Float?, h: Float?, maxW: Float?, maxH: Float?,
                   minW: Float? = nil, idealW: Float? = nil, minH: Float? = nil, idealH: Float? = nil,
                   ax: Float, ay: Float)
        /// Children share one rect, aligned by (ax, ay).
        case zstack(ax: Float, ay: Float)
        /// children[0] decides the size; the rest fill the same rect, drawn
        /// behind it (back) or on top of it.
        case layer(back: Bool)
        /// Fills that cover the whole rect get rounded corners, and the
        /// children are clipped to the rounded rect.
        case clip(radius: Float)
        /// Everything below is drawn at this opacity (a scene Opacity wrapper).
        case opacity(Float)
        /// Moves the child without changing its layout size.
        case offset(x: Float, y: Float)
        /// `.scaleEffect`: drawn scaled about the anchor (a unit point); layout is unchanged.
        case scale(x: Float, y: Float, ax: Float, ay: Float)
        /// `.rotationEffect`: drawn rotated clockwise about the anchor.
        case rotation(degrees: Float, ax: Float, ay: Float)
        /// `.transition`: what the child does when it is inserted and when it is removed.
        case transition(insertion: WireTransitionEffect, removal: WireTransitionEffect)
        /// `.layoutPriority`: read by the enclosing stack.
        case layoutPriority(Float)
        /// `.fixedSize`: ideal size on the fixed axes.
        case fixedSize(horizontal: Bool, vertical: Bool)
        /// Edge bits as in `Edge.Set`: grows over the safe area where the view touches it.
        case ignoresSafeArea(UInt8)
        /// The first child whose ideal size fits on the checked axes; only it is laid out.
        case viewThatFits(horizontal: Bool, vertical: Bool)
        /// `ScrollView`: one child; the offset is state of the engine.
        case scrollView(horizontal: Bool, vertical: Bool)
        /// `LazyVStack` / `LazyHStack`: a stack the engine caps.
        case lazyStack(vertical: Bool, spacing: Float?, cross: Float)
        /// `LazyVGrid` (vertical) / `LazyHGrid`: children in the tracks.
        case grid(vertical: Bool, tracks: [GridTrackSpec], spacing: Float?, cross: Float)
        /// `.alignmentGuide`: guide `key` on an axis is offset + width * w + height * h.
        case alignmentGuide(vertical: Bool, key: Float, offset: Float, width: Float, height: Float)
        /// Navigation and presentation chrome the engine draws (see Chrome.swift).
        case chrome(_ChromeSpec)
        /// `GeometryReader`: the children were built for the proxy the engine last reported.
        case geometryReader
        /// A custom `Layout`; `epoch` changes when the layout value does (see `_OILayouts`).
        case customLayout(name: String, epoch: UInt64)
        /// `Image(systemName:)`: the engine draws a stand-in icon in `color` at the font `size`.
        case symbol(name: String, size: Float, weight: Int, color: RGBA, mode: UInt8, resizable: Bool)
        /// The switch of a `Toggle`; `tint` only when one was set.
        case toggleSwitch(on: Bool, tint: RGBA?)
        /// A `Slider`: the knob is at `fraction` (0 to 1).
        case slider(fraction: Float, tint: RGBA?)
        /// A `ProgressView`: linear for a fraction, a spinner without.
        case progress(fraction: Float?, tint: RGBA?)
        /// The pill of a `Stepper`.
        case stepper(color: RGBA)
    }
    let kind: Kind
    var children: [Node]
    var action: (() -> Void)?
    /// For a button around a slider: called with the knob position (0 to 1)
    /// while the pointer is down on it.
    var drag: ((Float) -> Void)?
    var tag: AnyHashable?
    /// Tab bar title and icon (SF Symbol name) of a TabView child (set by `.tabItem`).
    var tabTitle: String?
    var tabIcon: String?
    /// For chrome the engine paints in the foreground color (a selected tab, a back
    /// button): the `.tint` of the environment, when one was set.
    var chromeTint: RGBA?
    /// The role of a button, for dialogs that order and style their buttons.
    var buttonRole: ButtonRole?
    var lineLimit: Int?
    /// For a scroll view: the environment it was built in.
    var scrollIndicators = true
    var scrollDisabled = false
    var hitDisabled = false
    /// `.animation(_:value:)`: the animation of the changes of this node and below, when its value changed.
    var animate: WireAnimSpec?
    /// Identity across updates: the path of the view that made the node.
    let key: String
    /// A `Color` view (not a shape): it may extend into the safe area as a background.
    var colorView = false
    /// A hairline `Divider` (a scene Divider, not a fill).
    var isDivider = false
    var spacerMin: Float?
    /// Not expressible in the engine: lowered to a Placeholder with this name.
    var placeholder: String?
    /// Set by `_oiAligned`: the alignment of a background/overlay content, which the engine applies itself.
    var decoAlign: (x: Float, y: Float)?
    /// The scene node that holds this node's frame after layout.
    var frameId: UInt64 = 0
    /// `.layoutValue(key:value:)` values, read by a custom `Layout` through the subview.
    var layoutValues: [ObjectIdentifier: Any] = [:]
    /// For a custom layout: what the engine's callbacks run.
    var layoutBox: _OILayoutBox?
    init(_ kind: Kind, _ children: [Node] = [], action: (() -> Void)? = nil) {
        key = _OIContext.nodeKey()
        self.kind = kind
        self.children = children
        self.action = action
    }
}

@MainActor protocol _Primitive { func _nodes(_ env: _Env) -> [Node] }
@MainActor protocol _SceneContent { func _rootView() -> any View }

@MainActor func _oiResolve(_ view: any View, _ env: _Env) -> [Node] {
    let saved = _OIContext.enter(env, view)
    defer { _OIContext.leave(saved) }
    if let primitive = view as? _Primitive { return primitive._nodes(env) }
    _OIContext.adoptState(view)
    return _oiResolve(view.body, env)
}

// MARK: values

public struct Color: ShapeStyle, View, _Primitive {
    public typealias Body = Never
    public var body: Never { fatalError() }
    func _nodes(_ env: _Env) -> [Node] {
        let node = Node(.fill(env.tinted(resolved(env)), radius: 0))
        node.colorView = true
        return [node]
    }
    let rgba: RGBA
    /// Used instead of `rgba` when the color scheme is dark.
    let darkRGBA: RGBA?
    func resolved(_ env: _Env) -> RGBA { env.values.colorScheme == .dark ? (darkRGBA ?? rgba) : rgba }
    public init(red: Double, green: Double, blue: Double, opacity: Double = 1) {
        rgba = Color.make(red, green, blue, opacity)
        darkRGBA = nil
    }
    public init(white: Double, opacity: Double = 1) { self.init(red: white, green: white, blue: white, opacity: opacity) }
    public enum RGBColorSpace { case sRGB, sRGBLinear, displayP3 }
    public init(_ space: RGBColorSpace, red: Double, green: Double, blue: Double, opacity: Double = 1) {
        self.init(red: red, green: green, blue: blue, opacity: opacity)
    }
    public init(_ space: RGBColorSpace, white: Double, opacity: Double = 1) {
        self.init(white: white, opacity: opacity)
    }
    /// Hook for the UIKit shim: a color that differs in the dark appearance.
    public init(_oiLight light: Color, dark: Color) {
        rgba = light.rgba
        darkRGBA = dark.rgba
    }
    init(_ r: UInt8, _ g: UInt8, _ b: UInt8, _ a: UInt8 = 255, dark: RGBA? = nil) {
        rgba = RGBA(r: r, g: g, b: b, a: a)
        darkRGBA = dark
    }
    init(_rgba: RGBA, dark: RGBA?) {
        rgba = _rgba
        darkRGBA = dark
    }
    static func make(_ r: Double, _ g: Double, _ b: Double, _ a: Double) -> RGBA {
        func byte(_ v: Double) -> UInt8 { UInt8(max(0, min(255, (v * 255).rounded()))) }
        return RGBA(r: byte(r), g: byte(g), b: byte(b), a: byte(a))
    }
    /// The same color with its alpha scaled (SwiftUI's `Color.opacity`).
    public func opacity(_ opacity: Double) -> Color {
        func scale(_ c: RGBA) -> RGBA {
            var c = c
            c.a = UInt8(max(0, min(255, (Double(c.a) * opacity).rounded())))
            return c
        }
        return Color(_rgba: scale(rgba), dark: darkRGBA.map(scale))
    }
}

public protocol ShapeStyle {}

extension ShapeStyle where Self == Color {
    public static var blue: Color { Color(0, 122, 255) }
    public static var red: Color { Color(255, 59, 48) }
    public static var green: Color { Color(52, 199, 89) }
    public static var orange: Color { Color(255, 149, 0) }
    public static var gray: Color { Color(142, 142, 147) }
    public static var black: Color { Color(0, 0, 0) }
    public static var white: Color { Color(255, 255, 255) }
    public static var yellow: Color { Color(255, 204, 0) }
    public static var purple: Color { Color(175, 82, 222) }
    public static var pink: Color { Color(255, 45, 85) }
    public static var teal: Color { Color(48, 176, 199) }
    public static var cyan: Color { Color(50, 173, 230) }
    public static var mint: Color { Color(0, 199, 190) }
    public static var indigo: Color { Color(88, 86, 214) }
    public static var brown: Color { Color(162, 132, 94) }
    public static var accentColor: Color { Color(0, 122, 255) }
    public static var primary: Color { Color(0, 0, 0, dark: .white) }
    public static var secondary: Color { Color(60, 60, 67, 153, dark: RGBA(r: 235, g: 235, b: 245, a: 153)) }
    public static var tertiary: Color { Color(60, 60, 67, 77, dark: RGBA(r: 235, g: 235, b: 245, a: 77)) }
    public static var quaternary: Color { Color(60, 60, 67, 45, dark: RGBA(r: 235, g: 235, b: 245, a: 40)) }
    public static var clear: Color { Color(0, 0, 0, 0) }
}

public struct Font {
    let size: Float
    let weight: Int?
    var mono = false
    var slanted = false
    public struct Weight {
        let value: Int
        public static let ultraLight = Weight(value: 100)
        public static let thin = Weight(value: 200)
        public static let light = Weight(value: 300)
        public static let regular = Weight(value: 400)
        public static let medium = Weight(value: 500)
        public static let semibold = Weight(value: 600)
        public static let bold = Weight(value: 700)
        public static let heavy = Weight(value: 800)
        public static let black = Weight(value: 900)
    }
    public enum Design { case `default`, rounded, monospaced, serif }
    public enum TextStyle { case largeTitle, title, title2, title3, headline, subheadline, body, callout, footnote, caption, caption2 }
    public static let largeTitle = Font(size: 34, weight: 400)
    public static let title = Font(size: 28, weight: 400)
    public static let title2 = Font(size: 22, weight: 400)
    public static let title3 = Font(size: 20, weight: 400)
    public static let headline = Font(size: 17, weight: 600)
    public static let body = Font(size: 17, weight: 400)
    public static let callout = Font(size: 16, weight: 400)
    public static let subheadline = Font(size: 15, weight: 400)
    public static let footnote = Font(size: 13, weight: 400)
    public static let caption = Font(size: 12, weight: 400)
    public static let caption2 = Font(size: 11, weight: 400)
    public static func system(size: CGFloat, weight: Weight = .regular, design: Design = .default) -> Font {
        Font(size: Float(size), weight: weight.value, mono: design == .monospaced)
    }
    public static func system(_ style: TextStyle, design: Design = .default, weight: Weight? = nil) -> Font {
        let base: Font
        switch style {
        case .largeTitle: base = .largeTitle
        case .title: base = .title
        case .title2: base = .title2
        case .title3: base = .title3
        case .headline: base = .headline
        case .subheadline: base = .subheadline
        case .body: base = .body
        case .callout: base = .callout
        case .footnote: base = .footnote
        case .caption: base = .caption
        case .caption2: base = .caption2
        }
        return Font(size: base.size, weight: weight?.value ?? base.weight, mono: design == .monospaced)
    }
    public static func custom(_ name: String, size: CGFloat) -> Font { Font(size: Float(size), weight: 400) }
    /// Hook for the UIKit shim (`Font(UIFont)`): the size in points and a CSS-style weight.
    public static func _oiMake(size: Double, weight: Int, monospaced: Bool = false) -> Font {
        Font(size: Float(size), weight: weight, mono: monospaced)
    }
    public func weight(_ weight: Weight) -> Font { Font(size: size, weight: weight.value, mono: mono, slanted: slanted) }
    public func bold() -> Font { weight(.bold) }
    public func italic() -> Font { Font(size: size, weight: weight, mono: mono, slanted: true) }
    public func monospacedDigit() -> Font { Font(size: size, weight: weight, mono: mono, slanted: slanted) }
    public func monospaced() -> Font { Font(size: size, weight: weight, mono: true, slanted: slanted) }
    public func leading(_ leading: Any) -> Font { self }
    public func smallCaps() -> Font { self }
    public func lowercaseSmallCaps() -> Font { self }
    public func uppercaseSmallCaps() -> Font { self }
}

public struct HorizontalAlignment {
    let factor: Float
    public static let leading = HorizontalAlignment(factor: 0)
    public static let center = HorizontalAlignment(factor: 0.5)
    public static let trailing = HorizontalAlignment(factor: 1)
}

public struct VerticalAlignment {
    let factor: Float
    public static let top = VerticalAlignment(factor: 0)
    public static let center = VerticalAlignment(factor: 0.5)
    public static let bottom = VerticalAlignment(factor: 1)
    /// Negative factors are the engine's baseline keys (see `scene::FIRST_BASELINE`).
    public static let firstTextBaseline = VerticalAlignment(factor: -1)
    public static let lastTextBaseline = VerticalAlignment(factor: -2)
}

/// The size of a view as `.alignmentGuide` closures see it. The runtime calls
/// the closure with probe sizes to find out how the value depends on the size.
public struct ViewDimensions {
    public let width: CGFloat
    public let height: CGFloat
    /// Set when a closure asked for a baseline (it depends on the text).
    nonisolated(unsafe) static var sawBaseline = false
    init(width: CGFloat, height: CGFloat) { self.width = width; self.height = height }
    public subscript(guide: HorizontalAlignment) -> CGFloat { CGFloat(guide.factor) * width }
    public subscript(guide: VerticalAlignment) -> CGFloat {
        if guide.factor < 0 {
            ViewDimensions.sawBaseline = true
            return height
        }
        return CGFloat(guide.factor) * height
    }
}

/// `(offset, width, height)` with value = offset + width * w + height * h, or nil.
@MainActor func _oiProbeGuide(_ compute: (ViewDimensions) -> CGFloat, _ what: String) -> (Float, Float, Float)? {
    ViewDimensions.sawBaseline = false
    func at(_ w: CGFloat, _ h: CGFloat) -> CGFloat { compute(ViewDimensions(width: w, height: h)) }
    let base = at(0, 0), dw = at(1, 0) - base, dh = at(0, 1) - base
    let linear = [(2.0, 3.0), (500.0, 300.0), (50.0, 400.0)].allSatisfy { w, h in
        abs(at(CGFloat(w), CGFloat(h)) - (base + dw * CGFloat(w) + dh * CGFloat(h))) < 1e-3
    }
    if ViewDimensions.sawBaseline || !linear || !base.isFinite || !dw.isFinite || !dh.isFinite {
        _OIContext.note(
            "unsupported-alignment-guide",
            "\(what): the closure is not a constant or a linear expression of the view's size; "
                + "callbacks into Swift are not supported yet (using the default guide)")
        return nil
    }
    return (Float(base), Float(dw), Float(dh))
}

public enum Edge: Int8, CaseIterable {
    case top = 1, leading = 2, bottom = 4, trailing = 8
    public struct Set: OptionSet {
        public let rawValue: Int8
        public init(rawValue: Int8) { self.rawValue = rawValue }
        public init(_ e: Edge) { rawValue = e.rawValue }
        public static let top = Set(rawValue: 1)
        public static let leading = Set(rawValue: 2)
        public static let bottom = Set(rawValue: 4)
        public static let trailing = Set(rawValue: 8)
        public static let horizontal: Set = [.leading, .trailing]
        public static let vertical: Set = [.top, .bottom]
        public static let all: Set = [.top, .leading, .bottom, .trailing]
    }
}

public struct EdgeInsets: Equatable {
    public var top: CGFloat, leading: CGFloat, bottom: CGFloat, trailing: CGFloat
    public init(top: CGFloat, leading: CGFloat, bottom: CGFloat, trailing: CGFloat) {
        self.top = top; self.leading = leading; self.bottom = bottom; self.trailing = trailing
    }
    public init() { self.init(top: 0, leading: 0, bottom: 0, trailing: 0) }
}

public struct LocalizedStringKey: ExpressibleByStringInterpolation {
    let value: String
    public init(stringLiteral value: String) { self.value = value }
    public init(_ value: String) { self.value = value }
    public init(stringInterpolation: DefaultStringInterpolation) {
        value = String(stringInterpolation: stringInterpolation)
    }
}

// MARK: views

public struct Text: View, _Primitive {
    let content: String
    /// Style changes made with the Text-returning modifiers (font, bold, ...).
    var tweaks: [(inout _Env) -> Void] = []
    public init(_ key: LocalizedStringKey) { content = key.value }
    public init<S: StringProtocol>(_ content: S) { self.content = String(content) }
    public init(verbatim content: String) { self.content = content }
    public init(_ date: Date, style: DateStyle) {
        let f = DateFormatter()
        f.dateStyle = style == .date ? .medium : .none
        f.timeStyle = style == .time ? .short : .none
        content = f.string(from: date)
    }
    public enum DateStyle { case date, time, relative, offset, timer }
    public typealias Body = Never
    public var body: Never { fatalError() }
    /// Concatenation keeps the style of the left part (runs are not styled apart).
    public static func + (lhs: Text, rhs: Text) -> Text {
        var out = Text(verbatim: lhs.content + rhs.content)
        out.tweaks = lhs.tweaks
        return out
    }
    func _nodes(_ env: _Env) -> [Node] {
        var env = env
        for tweak in tweaks { tweak(&env) }
        let shown = env.uppercase ? content.uppercased() : content
        let node = Node(.text(shown, size: env.size, weight: env.weight, color: env.tinted(env.color)))
        node.lineLimit = env.lineLimit
        return [node]
    }
}

public struct Spacer: View, _Primitive {
    let minLength: Float?
    public init(minLength: CGFloat? = nil) { self.minLength = minLength.map { Float($0) } }
    public typealias Body = Never
    public var body: Never { fatalError() }
    func _nodes(_ env: _Env) -> [Node] {
        let node = Node(.spacer)
        node.spacerMin = minLength
        return [node]
    }
}

public struct VStack<Content: View>: View, _Primitive {
    let alignment: HorizontalAlignment
    let spacing: Float?
    let content: Content
    public init(
        alignment: HorizontalAlignment = .center, spacing: CGFloat? = nil,
        @ViewBuilder content: () -> Content
    ) {
        self.alignment = alignment
        self.spacing = spacing.map { Float($0) }
        self.content = content()
    }
    public typealias Body = Never
    public var body: Never { fatalError() }
    func _nodes(_ env: _Env) -> [Node] {
        [Node(.stack(vertical: true, spacing: spacing, cross: alignment.factor), _oiResolve(content, env))]
    }
}

public struct HStack<Content: View>: View, _Primitive {
    let alignment: VerticalAlignment
    let spacing: Float?
    let content: Content
    public init(
        alignment: VerticalAlignment = .center, spacing: CGFloat? = nil,
        @ViewBuilder content: () -> Content
    ) {
        self.alignment = alignment
        self.spacing = spacing.map { Float($0) }
        self.content = content()
    }
    public typealias Body = Never
    public var body: Never { fatalError() }
    func _nodes(_ env: _Env) -> [Node] {
        [Node(.stack(vertical: false, spacing: spacing, cross: alignment.factor), _oiResolve(content, env))]
    }
}

public enum ButtonRole { case destructive, cancel, close, confirm }

public struct Button<Label: View>: View, _Primitive {
    let action: () -> Void
    let label: Label
    let role: ButtonRole?
    public init(action: @escaping () -> Void, @ViewBuilder label: () -> Label) {
        self.action = action
        self.label = label()
        role = nil
    }
    public init(role: ButtonRole?, action: @escaping () -> Void, @ViewBuilder label: () -> Label) {
        self.action = action
        self.label = label()
        self.role = role
    }
    public typealias Body = Never
    public var body: Never { fatalError() }
    func _nodes(_ env: _Env) -> [Node] {
        var inner = env
        let kind = (env.buttonStyle as? _OIBuiltinButtonStyle)?.kind ?? (env.buttonStyle == nil ? 1 : 0)
        let tap: () -> Void = env.enabled ? action : {}
        if role == .destructive, !env.colorSet { inner.color = Color.red.rgba }
        if env.dialogButtons, role == .cancel { inner.weight = 600 }
        switch kind {
        case 1, 3, 4:  // automatic / bordered / prominent: the label takes the tint
            if !env.colorSet, role != .destructive { inner.color = env.tintColor }
        default: break
        }
        if let style = env.buttonStyle, kind == 0 {
            let config = ButtonStyleConfiguration(label: .init(content: label), isPressed: false, role: role)
            let styled = _oiStyledBody(style, config)
            let node = Node(.button, [_oiGroup(_oiResolve(styled, inner))], action: tap)
            node.buttonRole = role
            return [node]
        }
        var parts = _oiResolve(label, inner)
        if kind == 3 || kind == 4 {
            let tint = env.tintColor
            var bg = tint
            if kind == 3 { bg.a = UInt8(Float(tint.a) * 0.15) } else { inner.color = .white; parts = _oiResolve(label, inner) }
            let padded = Node(.padding(top: 8, left: 16, bottom: 8, right: 16), parts)
            parts = [Node(.layer(back: true), [padded, Node(.fill(env.tinted(bg), radius: -1))])]
        }
        if !env.enabled { parts = parts.map { n in Node(.layer(back: false), [n]) } }
        let node = Node(.button, [_oiGroup(parts)], action: tap)
        node.buttonRole = role
        return [node]
    }
}

@MainActor func _oiStyledBody<S: ButtonStyle>(_ style: S, _ config: ButtonStyleConfiguration) -> any View {
    style.makeBody(configuration: config)
}

extension Button where Label == Text {
    public init(_ titleKey: LocalizedStringKey, action: @escaping () -> Void) {
        self.init(action: action) { Text(titleKey) }
    }
    public init<S: StringProtocol>(_ title: S, action: @escaping () -> Void) {
        self.init(action: action) { Text(title) }
    }
    public init(_ titleKey: LocalizedStringKey, role: ButtonRole?, action: @escaping () -> Void) {
        self.init(role: role, action: action) { Text(titleKey) }
    }
    public init<S: StringProtocol>(_ title: S, role: ButtonRole?, action: @escaping () -> Void) {
        self.init(role: role, action: action) { Text(title) }
    }
}

extension Button where Label == SwiftUI.Label<Text, Image> {
    public init(_ titleKey: LocalizedStringKey, systemImage: String, role: ButtonRole? = nil,
                action: @escaping () -> Void) {
        self.init(role: role, action: action) { SwiftUI.Label(titleKey, systemImage: systemImage) }
    }
    public init<S: StringProtocol>(_ title: S, systemImage: String, role: ButtonRole? = nil,
                                   action: @escaping () -> Void) {
        self.init(role: role, action: action) { SwiftUI.Label(title, systemImage: systemImage) }
    }
}

// MARK: button styles

public struct ButtonStyleConfiguration {
    public struct Label: View, _Primitive {
        let content: any View
        public typealias Body = Never
        public var body: Never { fatalError() }
        func _nodes(_ env: _Env) -> [Node] { _oiResolve(content, env) }
    }
    public let label: Label
    public let isPressed: Bool
    public let role: ButtonRole?
}

@MainActor @preconcurrency
public protocol ButtonStyle {
    associatedtype Body: View
    @ViewBuilder func makeBody(configuration: ButtonStyleConfiguration) -> Body
    typealias Configuration = ButtonStyleConfiguration
}

protocol _OIBuiltinButtonStyle { var kind: Int { get } }

public struct AutomaticButtonStyle: ButtonStyle, _OIBuiltinButtonStyle {
    var kind: Int { 1 }
    public init() {}
    public func makeBody(configuration: Configuration) -> some View { configuration.label }
}
public struct BorderlessButtonStyle: ButtonStyle, _OIBuiltinButtonStyle {
    var kind: Int { 1 }
    public init() {}
    public func makeBody(configuration: Configuration) -> some View { configuration.label }
}
public struct PlainButtonStyle: ButtonStyle, _OIBuiltinButtonStyle {
    var kind: Int { 2 }
    public init() {}
    public func makeBody(configuration: Configuration) -> some View { configuration.label }
}
public struct BorderedButtonStyle: ButtonStyle, _OIBuiltinButtonStyle {
    var kind: Int { 3 }
    public init() {}
    public func makeBody(configuration: Configuration) -> some View { configuration.label }
}
public struct BorderedProminentButtonStyle: ButtonStyle, _OIBuiltinButtonStyle {
    var kind: Int { 4 }
    public init() {}
    public func makeBody(configuration: Configuration) -> some View { configuration.label }
}

extension ButtonStyle where Self == AutomaticButtonStyle {
    public static var automatic: AutomaticButtonStyle { AutomaticButtonStyle() }
}
extension ButtonStyle where Self == BorderlessButtonStyle {
    public static var borderless: BorderlessButtonStyle { BorderlessButtonStyle() }
}
extension ButtonStyle where Self == PlainButtonStyle {
    public static var plain: PlainButtonStyle { PlainButtonStyle() }
}
extension ButtonStyle where Self == BorderedButtonStyle {
    public static var bordered: BorderedButtonStyle { BorderedButtonStyle() }
}
extension ButtonStyle where Self == BorderedProminentButtonStyle {
    public static var borderedProminent: BorderedProminentButtonStyle { BorderedProminentButtonStyle() }
}

// MARK: modifiers

struct _Modified<Content: View>: View, _Primitive {
    let content: Content
    let apply: (_Env) -> _Env
    let wrap: (([Node]) -> [Node])?
    typealias Body = Never
    var body: Never { fatalError() }
    func _nodes(_ env: _Env) -> [Node] {
        let nodes = _oiResolve(content, apply(env))
        return wrap?(nodes) ?? nodes
    }
}

/// Like `_Modified`, but the wrapper also sees the environment (for colors
/// that depend on the color scheme and for presentation).
struct _EnvModified<Content: View>: View, _Primitive {
    let content: Content
    let apply: (_Env) -> _Env
    let wrap: ([Node], _Env) -> [Node]
    typealias Body = Never
    var body: Never { fatalError() }
    func _nodes(_ env: _Env) -> [Node] {
        let inner = apply(env)
        return wrap(_oiResolve(content, inner), inner)
    }
}

extension View {
    public func padding(_ edges: Edge.Set = .all, _ length: CGFloat? = nil) -> some View {
        let l = Float(length ?? 16)
        return _Modified(content: self, apply: { $0 }, wrap: { nodes in
            [Node(.padding(
                top: edges.contains(.top) ? l : 0, left: edges.contains(.leading) ? l : 0,
                bottom: edges.contains(.bottom) ? l : 0, right: edges.contains(.trailing) ? l : 0), nodes)]
        })
    }
    public func padding(_ length: CGFloat) -> some View { padding(.all, length) }
    public func padding(_ insets: EdgeInsets) -> some View {
        _Modified(content: self, apply: { $0 }, wrap: { nodes in
            [Node(.padding(top: Float(insets.top), left: Float(insets.leading),
                           bottom: Float(insets.bottom), right: Float(insets.trailing)), nodes)]
        })
    }

    public func font(_ font: Font?) -> some View {
        _Modified(content: self, apply: { env in
            var env = env
            if let font {
                env.size = font.size
                if let weight = font.weight { env.weight = weight }
            }
            return env
        }, wrap: nil)
    }

    public func foregroundStyle<S: ShapeStyle>(_ style: S) -> some View {
        _Modified(content: self, apply: { env in
            var env = env
            if let color = _oiSolid(style, env) { env.color = color; env.colorSet = true }
            return env
        }, wrap: nil)
    }

    public func foregroundColor(_ color: Color?) -> some View {
        foregroundStyle(color ?? .primary)
    }
}

extension Text {
    private func tweaked(_ tweak: @escaping (inout _Env) -> Void) -> Text {
        var copy = self
        copy.tweaks.append(tweak)
        return copy
    }
    public func font(_ font: Font?) -> Text {
        tweaked { env in
            if let font {
                env.size = font.size
                if let weight = font.weight { env.weight = weight }
            }
        }
    }
    public func fontWeight(_ weight: Font.Weight?) -> Text { tweaked { if let weight { $0.weight = weight.value } } }
    public func bold() -> Text { tweaked { $0.weight = 700 } }
    public func foregroundStyle<S: ShapeStyle>(_ style: S) -> Text {
        tweaked { env in
            if let color = _oiSolidNoActor(style, env) { env.color = color; env.colorSet = true }
        }
    }
    public func foregroundColor(_ color: Color?) -> Text { foregroundStyle(color ?? .primary) }
    public func italic(_ isActive: Bool = true) -> Text { self }
    public func underline(_ isActive: Bool = true) -> Text { self }
    public func strikethrough(_ isActive: Bool = true) -> Text { self }
    public func kerning(_ kerning: CGFloat) -> Text { self }
    public func tracking(_ tracking: CGFloat) -> Text { self }
    public func baselineOffset(_ offset: CGFloat) -> Text { self }
    public func monospacedDigit() -> Text { self }
}

func _oiSolidNoActor<S: ShapeStyle>(_ style: S, _ env: _Env) -> RGBA? {
    MainActor.assumeIsolated { _oiSolid(style, env) }
}
