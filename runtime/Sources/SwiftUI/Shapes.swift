import Foundation

// Shapes, ZStack, ForEach, Divider and the visual modifiers (frame,
// background, overlay, cornerRadius, opacity). A preview approximation:
// flexible views share leftover space equally, Circle is a pill unless its
// frame is square, and cornerRadius only rounds fills that cover the view.

public struct Alignment {
    let x: Float, y: Float
    public static let center = Alignment(x: 0.5, y: 0.5)
    public static let top = Alignment(x: 0.5, y: 0)
    public static let bottom = Alignment(x: 0.5, y: 1)
    public static let leading = Alignment(x: 0, y: 0.5)
    public static let trailing = Alignment(x: 1, y: 0.5)
    public static let topLeading = Alignment(x: 0, y: 0)
    public static let topTrailing = Alignment(x: 1, y: 0)
    public static let bottomLeading = Alignment(x: 0, y: 1)
    public static let bottomTrailing = Alignment(x: 1, y: 1)
}

public struct ZStack<Content: View>: View, _Primitive {
    let alignment: Alignment
    let content: Content
    public init(alignment: Alignment = .center, @ViewBuilder content: () -> Content) {
        self.alignment = alignment
        self.content = content()
    }
    public typealias Body = Never
    public var body: Never { fatalError() }
    func _nodes(_ env: _Env) -> [Node] {
        [Node(.zstack(ax: alignment.x, ay: alignment.y), _oiResolve(content, env))]
    }
}

public struct Divider: View, _Primitive {
    public init() {}
    public typealias Body = Never
    public var body: Never { fatalError() }
    func _nodes(_ env: _Env) -> [Node] {
        let line = Node(.fill(env.tinted(RGBA(r: 60, g: 60, b: 67, a: 73)), radius: 0))
        return [Node(.frame(w: nil, h: 0.5, maxW: .infinity, maxH: nil, ax: 0.5, ay: 0.5), [line])]
    }
}

// MARK: shapes

public protocol Shape: View {}

extension Shape {
    /// Fills the shape with a color.
    public func fill<S: ShapeStyle>(_ style: S) -> some View {
        _FilledShape(radius: _oiRadius, color: (style as? Color)?.rgba)
    }
    var _oiRadius: Float { (self as? _OIRounded)?._radius ?? 0 }
}

protocol _OIRounded { var _radius: Float { get } }

struct _FilledShape: View, _Primitive {
    let radius: Float
    let color: RGBA?
    typealias Body = Never
    var body: Never { fatalError() }
    func _nodes(_ env: _Env) -> [Node] {
        [Node(.fill(env.tinted(color ?? env.color), radius: radius))]
    }
}

public struct Rectangle: Shape, _Primitive, _OIRounded {
    public init() {}
    public typealias Body = Never
    public var body: Never { fatalError() }
    var _radius: Float { 0 }
    func _nodes(_ env: _Env) -> [Node] { [Node(.fill(env.tinted(env.color), radius: 0))] }
}

public struct RoundedRectangle: Shape, _Primitive, _OIRounded {
    let radius: Float
    public init(cornerRadius: CGFloat) { radius = Float(cornerRadius) }
    public typealias Body = Never
    public var body: Never { fatalError() }
    var _radius: Float { radius }
    func _nodes(_ env: _Env) -> [Node] { [Node(.fill(env.tinted(env.color), radius: radius))] }
}

public struct Capsule: Shape, _Primitive, _OIRounded {
    public init() {}
    public typealias Body = Never
    public var body: Never { fatalError() }
    var _radius: Float { -1 }
    func _nodes(_ env: _Env) -> [Node] { [Node(.fill(env.tinted(env.color), radius: -1))] }
}

public struct Circle: Shape, _Primitive, _OIRounded {
    public init() {}
    public typealias Body = Never
    public var body: Never { fatalError() }
    var _radius: Float { -1 }
    func _nodes(_ env: _Env) -> [Node] { [Node(.fill(env.tinted(env.color), radius: -1))] }
}

// MARK: ForEach

public struct ForEach<Data: RandomAccessCollection, ID: Hashable, Content: View>: View, _Primitive {
    let items: [any View]
    public init(
        _ data: Data, id: KeyPath<Data.Element, ID>,
        @ViewBuilder content: @escaping (Data.Element) -> Content
    ) {
        items = data.map { content($0) }
    }
    public typealias Body = Never
    public var body: Never { fatalError() }
    func _nodes(_ env: _Env) -> [Node] { items.flatMap { _oiResolve($0, env) } }
}

extension ForEach where Data.Element: Identifiable, ID == Data.Element.ID {
    public init(_ data: Data, @ViewBuilder content: @escaping (Data.Element) -> Content) {
        self.init(data, id: \.id, content: content)
    }
}

extension ForEach where Data == Range<Int>, ID == Int {
    public init(_ data: Range<Int>, @ViewBuilder content: @escaping (Int) -> Content) {
        self.init(data, id: \.self, content: content)
    }
}

// MARK: modifiers

extension View {
    public func frame(
        width: CGFloat? = nil, height: CGFloat? = nil, alignment: Alignment = .center
    ) -> some View {
        _Modified(content: self, apply: { $0 }, wrap: { nodes in
            [Node(.frame(w: width.map { Float($0) }, h: height.map { Float($0) }, maxW: nil, maxH: nil,
                         ax: alignment.x, ay: alignment.y), nodes)]
        })
    }

    public func frame(
        minWidth: CGFloat? = nil, maxWidth: CGFloat? = nil, minHeight: CGFloat? = nil,
        maxHeight: CGFloat? = nil, alignment: Alignment = .center
    ) -> some View {
        _Modified(content: self, apply: { $0 }, wrap: { nodes in
            [Node(.frame(w: nil, h: nil, maxW: maxWidth.map { Float($0) }, maxH: maxHeight.map { Float($0) },
                         ax: alignment.x, ay: alignment.y), nodes)]
        })
    }

    public func background<S: ShapeStyle>(_ style: S) -> some View {
        let color = (style as? Color)?.rgba
        return _Modified(content: self, apply: { $0 }, wrap: { nodes in
            guard let color else { return nodes }
            return [Node(.layer(back: true), [_oiGroup(nodes), Node(.fill(color, radius: 0))])]
        })
    }

    public func background<V: View>(_ view: V, alignment: Alignment = .center) -> some View {
        _Modified(content: self, apply: { $0 }, wrap: { nodes in
            [Node(.layer(back: true), [_oiGroup(nodes)] + _oiResolve(view, _Env()))]
        })
    }

    public func overlay<V: View>(_ view: V, alignment: Alignment = .center) -> some View {
        _Modified(content: self, apply: { $0 }, wrap: { nodes in
            [Node(.layer(back: false), [_oiGroup(nodes)] + _oiResolve(view, _Env()))]
        })
    }

    public func cornerRadius(_ radius: CGFloat) -> some View {
        _Modified(content: self, apply: { $0 }, wrap: { nodes in
            [Node(.clip(radius: Float(radius)), nodes)]
        })
    }

    public func clipShape<S: Shape>(_ shape: S) -> some View {
        cornerRadius(CGFloat(shape._oiRadius))
    }

    public func opacity(_ value: Double) -> some View {
        _Modified(content: self, apply: { env in
            var env = env
            env.opacity *= Float(max(0, min(1, value)))
            return env
        }, wrap: nil)
    }

    public func bold() -> some View { fontWeight(.bold) }

    public func fontWeight(_ weight: Font.Weight?) -> some View {
        _Modified(content: self, apply: { env in
            var env = env
            if let weight { env.weight = weight.value }
            return env
        }, wrap: nil)
    }
}

/// One node for a list of nodes.
func _oiGroup(_ nodes: [Node]) -> Node {
    nodes.count == 1 ? nodes[0] : Node(.stack(vertical: true, spacing: 0, cross: 0.5), nodes)
}
