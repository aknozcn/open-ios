import Foundation

// MARK: resolved tree (internal)

struct RGBA { var r: UInt8, g: UInt8, b: UInt8, a: UInt8
    static let black = RGBA(r: 0, g: 0, b: 0, a: 255)
}

struct _Env {
    var size: Float = 17
    var weight: Int = 400
    var color: RGBA = .black
    var opacity: Float = 1
    /// True once foregroundStyle chose a color (a Button then keeps it).
    var colorSet = false
    func tinted(_ c: RGBA) -> RGBA {
        var c = c
        c.a = UInt8((Float(c.a) * opacity).rounded())
        return c
    }
}

final class Node {
    enum Kind {
        case text(String, size: Float, weight: Int, color: RGBA)
        case button
        case stack(vertical: Bool, spacing: Float?, cross: Float)
        case spacer
        case padding(top: Float, left: Float, bottom: Float, right: Float)
        /// A colored rectangle; radius < 0 means a pill (half the short side).
        case fill(RGBA, radius: Float)
        /// Fixed and/or maximum size around one child; align = (x, y) factors.
        case frame(w: Float?, h: Float?, maxW: Float?, maxH: Float?, ax: Float, ay: Float)
        /// Children share one rect, aligned by (ax, ay).
        case zstack(ax: Float, ay: Float)
        /// children[0] decides the size; the rest fill the same rect, drawn
        /// behind it (back) or on top of it.
        case layer(back: Bool)
        /// Fills that cover the whole rect get rounded corners.
        case clip(radius: Float)
    }
    let kind: Kind
    var children: [Node]
    var action: (() -> Void)?
    var x: Float = 0, y: Float = 0, w: Float = 0, h: Float = 0
    init(_ kind: Kind, _ children: [Node] = [], action: (() -> Void)? = nil) {
        self.kind = kind
        self.children = children
        self.action = action
    }
}

protocol _Primitive { func _nodes(_ env: _Env) -> [Node] }
protocol _SceneContent { func _rootView() -> any View }

func _oiResolve(_ view: any View, _ env: _Env) -> [Node] {
    if let primitive = view as? _Primitive { return primitive._nodes(env) }
    return _oiResolve(view.body, env)
}

// MARK: values

public struct Color: ShapeStyle, View, _Primitive {
    public typealias Body = Never
    public var body: Never { fatalError() }
    func _nodes(_ env: _Env) -> [Node] { [Node(.fill(env.tinted(rgba), radius: 0))] }
    let rgba: RGBA
    public init(red: Double, green: Double, blue: Double, opacity: Double = 1) {
        func byte(_ v: Double) -> UInt8 { UInt8(max(0, min(255, (v * 255).rounded()))) }
        rgba = RGBA(r: byte(red), g: byte(green), b: byte(blue), a: byte(opacity))
    }
    init(_ r: UInt8, _ g: UInt8, _ b: UInt8, _ a: UInt8 = 255) { rgba = RGBA(r: r, g: g, b: b, a: a) }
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
    public static var accentColor: Color { Color(0, 122, 255) }
    public static var primary: Color { Color(0, 0, 0) }
    public static var secondary: Color { Color(60, 60, 67, 153) }
    public static var clear: Color { Color(0, 0, 0, 0) }
}

public struct Font {
    let size: Float
    let weight: Int?
    public struct Weight {
        let value: Int
        public static let regular = Weight(value: 400)
        public static let medium = Weight(value: 500)
        public static let semibold = Weight(value: 600)
        public static let bold = Weight(value: 700)
    }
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
    public static func system(size: CGFloat, weight: Weight = .regular) -> Font {
        Font(size: Float(size), weight: weight.value)
    }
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
}

public struct Edge {
    public struct Set: OptionSet {
        public let rawValue: Int8
        public init(rawValue: Int8) { self.rawValue = rawValue }
        public static let top = Set(rawValue: 1)
        public static let leading = Set(rawValue: 2)
        public static let bottom = Set(rawValue: 4)
        public static let trailing = Set(rawValue: 8)
        public static let horizontal: Set = [.leading, .trailing]
        public static let vertical: Set = [.top, .bottom]
        public static let all: Set = [.top, .leading, .bottom, .trailing]
    }
}

public struct LocalizedStringKey: ExpressibleByStringInterpolation {
    let value: String
    public init(stringLiteral value: String) { self.value = value }
    public init(stringInterpolation: DefaultStringInterpolation) {
        value = String(stringInterpolation: stringInterpolation)
    }
}

// MARK: views

public struct Text: View, _Primitive {
    let content: String
    public init(_ key: LocalizedStringKey) { content = key.value }
    public init<S: StringProtocol>(_ content: S) { self.content = String(content) }
    public init(verbatim content: String) { self.content = content }
    public typealias Body = Never
    public var body: Never { fatalError() }
    func _nodes(_ env: _Env) -> [Node] {
        [Node(.text(content, size: env.size, weight: env.weight, color: env.tinted(env.color)))]
    }
}

public struct Spacer: View, _Primitive {
    public init(minLength: CGFloat? = nil) {}
    public typealias Body = Never
    public var body: Never { fatalError() }
    func _nodes(_ env: _Env) -> [Node] { [Node(.spacer)] }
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

public struct Button<Label: View>: View, _Primitive {
    let action: () -> Void
    let label: Label
    public init(action: @escaping () -> Void, @ViewBuilder label: () -> Label) {
        self.action = action
        self.label = label()
    }
    public typealias Body = Never
    public var body: Never { fatalError() }
    func _nodes(_ env: _Env) -> [Node] {
        var inner = env
        if !env.colorSet { inner.color = Color.blue.rgba }  // default tint
        let parts = _oiResolve(label, inner)
        let child = parts.count == 1 ? parts[0] : Node(.stack(vertical: true, spacing: 0, cross: 0.5), parts)
        return [Node(.button, [child], action: action)]
    }
}

extension Button where Label == Text {
    public init(_ titleKey: LocalizedStringKey, action: @escaping () -> Void) {
        self.init(action: action) { Text(titleKey) }
    }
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
        let color = (style as? Color)?.rgba
        return _Modified(content: self, apply: { env in
            var env = env
            if let color { env.color = color; env.colorSet = true }
            return env
        }, wrap: nil)
    }

    public func foregroundColor(_ color: Color?) -> some View {
        foregroundStyle(color ?? .primary)
    }
}
