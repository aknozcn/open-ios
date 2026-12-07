import Foundation

// Shapes, ZStack, ForEach, Divider and the visual modifiers (frame,
// background, overlay, cornerRadius, opacity, strokes, offsets, safe area).
// A preview approximation: flexible views share leftover space equally,
// Circle is a pill unless its frame is square, cornerRadius clips its content
// to a rounded rect, and shadows, blurs, rotation and scale are ignored.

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
    public static let leadingFirstTextBaseline = Alignment(x: 0, y: -1)
    public static let centerFirstTextBaseline = Alignment(x: 0.5, y: -1)
    public static let trailingFirstTextBaseline = Alignment(x: 1, y: -1)
    public static let leadingLastTextBaseline = Alignment(x: 0, y: -2)
    public static let centerLastTextBaseline = Alignment(x: 0.5, y: -2)
    public static let trailingLastTextBaseline = Alignment(x: 1, y: -2)
    public init(horizontal: HorizontalAlignment, vertical: VerticalAlignment) {
        x = horizontal.factor
        y = vertical.factor
    }
    init(x: Float, y: Float) { self.x = x; self.y = y }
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
        line.isDivider = true
        return [line]
    }
}

// MARK: shapes

public protocol Shape: View {}

public enum RoundedCornerStyle { case circular, continuous }

public struct FillStyle {
    public init(eoFill: Bool = false, antialiased: Bool = true) {}
}

public struct StrokeStyle {
    public var lineWidth: CGFloat
    public var dash: [CGFloat]
    public init(lineWidth: CGFloat = 1, dash: [CGFloat] = []) {
        self.lineWidth = lineWidth
        self.dash = dash
    }
}

extension Shape {
    /// Fills the shape with a color or gradient.
    public func fill<S: ShapeStyle>(_ style: S) -> some View {
        _FilledShape(radius: _oiRadius, paint: (style as? _OIPaintable)?._paint)
    }
    public func fill<S: ShapeStyle>(_ style: S, style fillStyle: FillStyle) -> some View { fill(style) }
    /// Draws a border; approximated as a border inside the shape's rect.
    public func stroke<S: ShapeStyle>(_ style: S, lineWidth: CGFloat = 1) -> some View {
        _StrokedShape(radius: _oiRadius, paint: (style as? _OIPaintable)?._paint, width: Float(lineWidth))
    }
    public func stroke<S: ShapeStyle>(_ style: S, style stroke: StrokeStyle) -> some View {
        _StrokedShape(radius: _oiRadius, paint: (style as? _OIPaintable)?._paint, width: Float(stroke.lineWidth))
    }
    public func strokeBorder<S: ShapeStyle>(_ style: S, lineWidth: CGFloat = 1) -> some View {
        _StrokedShape(radius: _oiRadius, paint: (style as? _OIPaintable)?._paint, width: Float(lineWidth))
    }
    public func strokeBorder<S: ShapeStyle>(_ style: S, style stroke: StrokeStyle) -> some View {
        _StrokedShape(radius: _oiRadius, paint: (style as? _OIPaintable)?._paint, width: Float(stroke.lineWidth))
    }
    var _oiRadius: Float { (self as? _OIRounded)?._radius ?? 0 }
}

protocol _OIRounded { var _radius: Float { get } }

struct _FilledShape: View, _Primitive {
    let radius: Float
    let paint: _Paint?
    typealias Body = Never
    var body: Never { fatalError() }
    func _nodes(_ env: _Env) -> [Node] {
        // A filled shape is a shape in the engine, even a plain Rectangle (only `Color` is a Color).
        let node = _oiPaintNode(paint ?? .solid(Color(_rgba: env.color, dark: nil)), env, radius: radius)
        node.colorView = false
        return [node]
    }
}

struct _StrokedShape: View, _Primitive {
    let radius: Float
    let paint: _Paint?
    let width: Float
    typealias Body = Never
    var body: Never { fatalError() }
    func _nodes(_ env: _Env) -> [Node] {
        let color = paint.flatMap { _oiPaintColor($0, env) } ?? env.color
        _OIContext.note("stroke", "borders are not drawn yet")
        _ = color
        return [Node(.fill(RGBA(r: 0, g: 0, b: 0, a: 0), radius: radius))]
    }
}

@MainActor func _oiPaintColor(_ paint: _Paint, _ env: _Env) -> RGBA? {
    switch paint {
    case .solid(let c): return c.resolved(env)
    case .gradient(let stops, _, _, _, _): return stops.first?.1.resolved(env)
    case .material: return _oiPaintNode(paint, env, radius: 0).kindColor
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
    public init(cornerRadius: CGFloat, style: RoundedCornerStyle = .circular) { radius = Float(cornerRadius) }
    public typealias Body = Never
    public var body: Never { fatalError() }
    var _radius: Float { radius }
    func _nodes(_ env: _Env) -> [Node] { [Node(.fill(env.tinted(env.color), radius: radius))] }
}

public struct Capsule: Shape, _Primitive, _OIRounded {
    public init() {}
    public init(style: RoundedCornerStyle) {}
    public typealias Body = Never
    public var body: Never { fatalError() }
    var _radius: Float { -1 }
    func _nodes(_ env: _Env) -> [Node] { [Node(.fill(env.tinted(env.color), radius: -1))] }
}

public struct Circle: Shape, _Primitive, _OIRounded {
    public init() {}
    public typealias Body = Never
    public var body: Never { fatalError() }
    var _radius: Float { -2 }
    func _nodes(_ env: _Env) -> [Node] { [Node(.fill(env.tinted(env.color), radius: -2))] }
}

public struct Ellipse: Shape, _Primitive, _OIRounded {
    public init() {}
    public typealias Body = Never
    public var body: Never { fatalError() }
    var _radius: Float { -3 }
    func _nodes(_ env: _Env) -> [Node] { [Node(.fill(env.tinted(env.color), radius: -3))] }
}

// MARK: ForEach

public struct ForEach<Data: RandomAccessCollection, ID: Hashable, Content: View>: View, _Primitive {
    let items: [any View]
    let ids: [AnyHashable]
    public init(
        _ data: Data, id: KeyPath<Data.Element, ID>,
        @ViewBuilder content: @escaping (Data.Element) -> Content
    ) {
        items = data.map { content($0) }
        ids = data.map { AnyHashable($0[keyPath: id]) }
    }
    public typealias Body = Never
    public var body: Never { fatalError() }
    func _nodes(_ env: _Env) -> [Node] {
        var out: [Node] = []
        _OIContext.keys(at: _OIContext.path, ids.map { "\($0)" })
        for (item, id) in zip(items, ids) {
            // Each item is its own identity, whatever its position.
            let nodes = _OIContext.keyed("#id:\(id);") { _oiResolve(item, env) }
            // The id doubles as the Picker tag unless `.tag` already set one.
            for node in nodes where node.tag == nil { node.tag = id }
            out += nodes
        }
        return out
    }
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

public struct SafeAreaRegions: OptionSet {
    public let rawValue: Int
    public init(rawValue: Int) { self.rawValue = rawValue }
    public static let container = SafeAreaRegions(rawValue: 1)
    public static let keyboard = SafeAreaRegions(rawValue: 2)
    public static let all: SafeAreaRegions = [.container, .keyboard]
}

/// Wraps an overlay or background child so it is aligned inside the rect.
func _oiAligned(_ nodes: [Node], _ alignment: Alignment) -> Node {
    // Several views in a background/overlay closure are layered, as in SwiftUI.
    let inner = nodes.count == 1 ? nodes[0] : Node(.zstack(ax: alignment.x, ay: alignment.y), nodes)
    let node = Node(.frame(w: nil, h: nil, maxW: .infinity, maxH: .infinity, ax: alignment.x, ay: alignment.y), [inner])
    node.decoAlign = (alignment.x, alignment.y)
    return node
}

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
        minWidth: CGFloat? = nil, idealWidth: CGFloat? = nil, maxWidth: CGFloat? = nil,
        minHeight: CGFloat? = nil, idealHeight: CGFloat? = nil, maxHeight: CGFloat? = nil,
        alignment: Alignment = .center
    ) -> some View {
        _Modified(content: self, apply: { $0 }, wrap: { nodes in
            guard minWidth != nil || idealWidth != nil || maxWidth != nil
                || minHeight != nil || idealHeight != nil || maxHeight != nil else { return nodes }
            return [Node(.frame(w: nil, h: nil, maxW: maxWidth.map { Float($0) }, maxH: maxHeight.map { Float($0) },
                                minW: minWidth.map { Float($0) }, idealW: idealWidth.map { Float($0) },
                                minH: minHeight.map { Float($0) }, idealH: idealHeight.map { Float($0) },
                                ax: alignment.x, ay: alignment.y), nodes)]
        })
    }

    public func background<S: ShapeStyle>(_ style: S, ignoresSafeAreaEdges edges: Edge.Set = .all) -> some View {
        let paint = (style as? _OIPaintable)?._paint
        return _EnvModified(content: self, apply: { $0 }, wrap: { nodes, env in
            guard let paint else { return nodes }
            return [Node(.layer(back: true), [_oiGroup(nodes), _oiPaintNode(paint, env, radius: 0)])]
        })
    }

    public func background<S: ShapeStyle, T: Shape>(
        _ style: S, in shape: T, fillStyle: FillStyle = FillStyle()
    ) -> some View {
        let paint = (style as? _OIPaintable)?._paint
        let radius = shape._oiRadius
        return _EnvModified(content: self, apply: { $0 }, wrap: { nodes, env in
            guard let paint else { return nodes }
            return [Node(.layer(back: true), [_oiGroup(nodes), _oiPaintNode(paint, env, radius: radius)])]
        })
    }

    @_disfavoredOverload
    public func background<V: View>(_ view: V, alignment: Alignment = .center) -> some View {
        _EnvModified(content: self, apply: { $0 }, wrap: { nodes, env in
            [Node(.layer(back: true), [_oiGroup(nodes), _oiAligned(_oiResolve(view, env), alignment)])]
        })
    }

    public func background<V: View>(
        alignment: Alignment = .center, @ViewBuilder content: () -> V
    ) -> some View {
        background(content(), alignment: alignment)
    }

    public func overlay<V: View>(_ view: V, alignment: Alignment = .center) -> some View {
        _EnvModified(content: self, apply: { $0 }, wrap: { nodes, env in
            [Node(.layer(back: false), [_oiGroup(nodes), _oiAligned(_oiResolve(view, env), alignment)])]
        })
    }

    public func overlay<V: View>(alignment: Alignment = .center, @ViewBuilder content: () -> V) -> some View {
        overlay(content(), alignment: alignment)
    }

    public func overlay<S: ShapeStyle, T: Shape>(_ style: S, in shape: T, fillStyle: FillStyle = FillStyle()) -> some View {
        let paint = (style as? _OIPaintable)?._paint
        let radius = shape._oiRadius
        return _EnvModified(content: self, apply: { $0 }, wrap: { nodes, env in
            guard let paint else { return nodes }
            return [Node(.layer(back: false), [_oiGroup(nodes), _oiPaintNode(paint, env, radius: radius)])]
        })
    }

    public func cornerRadius(_ radius: CGFloat, antialiased: Bool = true) -> some View {
        _Modified(content: self, apply: { $0 }, wrap: { nodes in
            [Node(.clip(radius: Float(radius)), nodes)]
        })
    }

    public func clipShape<S: Shape>(_ shape: S, style: FillStyle = FillStyle()) -> some View {
        cornerRadius(CGFloat(shape._oiRadius))
    }

    public func clipped(antialiased: Bool = false) -> some View {
        _Modified(content: self, apply: { $0 }, wrap: { nodes in [Node(.clip(radius: 0), nodes)] })
    }

    public func contentShape<S: Shape>(_ shape: S) -> some View { self }

    public func opacity(_ value: Double) -> some View {
        _Modified(content: self, apply: { $0 }, wrap: { nodes in
            [Node(.opacity(Float(max(0, min(1, value)))), nodes)]
        })
    }

    public func hidden() -> some View { opacity(0) }

    public func bold() -> some View { fontWeight(.bold) }

    public func fontWeight(_ weight: Font.Weight?) -> some View {
        _Modified(content: self, apply: { env in
            var env = env
            if let weight { env.weight = weight.value }
            return env
        }, wrap: nil)
    }

    public func offset(x: CGFloat = 0, y: CGFloat = 0) -> some View {
        _Modified(content: self, apply: { $0 }, wrap: { nodes in
            [Node(.offset(x: Float(x), y: Float(y)), nodes)]
        })
    }
    public func offset(_ size: CGSize) -> some View { offset(x: size.width, y: size.height) }

    public func alignmentGuide(
        _ guide: HorizontalAlignment, computeValue: @escaping (ViewDimensions) -> CGFloat
    ) -> some View {
        _Modified(content: self, apply: { $0 }, wrap: { nodes in
            guard let v = _oiProbeGuide(computeValue, ".alignmentGuide") else { return nodes }
            return [Node(.alignmentGuide(vertical: false, key: guide.factor, offset: v.0, width: v.1, height: v.2), nodes)]
        })
    }
    public func alignmentGuide(
        _ guide: VerticalAlignment, computeValue: @escaping (ViewDimensions) -> CGFloat
    ) -> some View {
        _Modified(content: self, apply: { $0 }, wrap: { nodes in
            guard let v = _oiProbeGuide(computeValue, ".alignmentGuide") else { return nodes }
            return [Node(.alignmentGuide(vertical: true, key: guide.factor, offset: v.0, width: v.1, height: v.2), nodes)]
        })
    }

    public func ignoresSafeArea(_ regions: SafeAreaRegions = .all, edges: Edge.Set = .all) -> some View {
        _Modified(content: self, apply: { env in
            if !regions.contains(.container) {
                _OIContext.note("unsupported-safe-area", "only the container region is supported (ignored)")
            }
            return env
        }, wrap: { nodes in
            guard regions.contains(.container) else { return nodes }
            return [Node(.ignoresSafeArea(UInt8(truncatingIfNeeded: edges.rawValue)), nodes)]
        })
    }
    public func edgesIgnoringSafeArea(_ edges: Edge.Set) -> some View { ignoresSafeArea(.all, edges: edges) }

    public func fixedSize() -> some View { fixedSize(horizontal: true, vertical: true) }
    public func fixedSize(horizontal: Bool, vertical: Bool) -> some View {
        _Modified(content: self, apply: { $0 }, wrap: { nodes in
            [Node(.fixedSize(horizontal: horizontal, vertical: vertical), nodes)]
        })
    }

    public func safeAreaInset<V: View>(
        edge: VerticalEdge, alignment: HorizontalAlignment = .center, spacing: CGFloat? = nil,
        @ViewBuilder content: () -> V
    ) -> some View {
        let inset = content()
        return _EnvModified(content: self, apply: { $0 }, wrap: { nodes, env in
            let extra = _oiGroup(_oiResolve(inset, env))
            let stack = edge == .top ? [extra, _oiGroup(nodes)] : [_oiGroup(nodes), extra]
            return [Node(.stack(vertical: true, spacing: Float(spacing ?? 0), cross: 0.5), stack)]
        })
    }
}

public enum VerticalEdge {
    case top, bottom
    public struct Set: OptionSet {
        public let rawValue: Int8
        public init(rawValue: Int8) { self.rawValue = rawValue }
        public static let top = Set(rawValue: 1)
        public static let bottom = Set(rawValue: 2)
        public static let all: Set = [.top, .bottom]
    }
}
public enum HorizontalEdge { case leading, trailing }

/// One node for a list of nodes.
func _oiGroup(_ nodes: [Node]) -> Node {
    nodes.count == 1 ? nodes[0] : Node(.stack(vertical: true, spacing: 0, cross: 0.5), nodes)
}
