import COpenIOSHost
import Foundation

// GeometryReader and custom `Layout` containers (phase P6d).
//
// GeometryReader: the engine knows the size, the content depends on it. The
// content is built for the proxy the engine last reported (zero before the
// first layout); after every layout the engine says which readers changed and
// `update` rebuilds, at most 8 rounds (see `_OIGeometry.take`).
//
// Layout: the layout value stays in Swift; the engine calls `sizeThatFits` and
// `placeSubviews` back through two C functions (`_OILayouts.install`) while it
// lays out, and the subviews measure and place themselves through
// `oi_layout_measure` / `oi_layout_place`. Only those two calls are allowed
// inside a callback; the scene cannot change during a pass.

// MARK: GeometryReader

public enum CoordinateSpace: Hashable {
    case global
    case local
    case named(AnyHashable)
}

public struct GeometryProxy {
    public let size: CGSize
    public let safeAreaInsets: EdgeInsets
    /// The top leading corner in screen space (scroll offsets are not applied).
    let origin: CGPoint

    public func frame(in space: CoordinateSpace) -> CGRect {
        switch space {
        case .local: return CGRect(origin: .zero, size: size)
        case .global: return CGRect(origin: origin, size: size)
        case .named:
            MainActor.assumeIsolated {
                _OIContext.note(
                    "unsupported-coordinate-space",
                    "named coordinate spaces are not supported: frame(in:) uses the global space")
            }
            return CGRect(origin: origin, size: size)
        }
    }
}

enum _OIGeometry {
    /// What the engine reported for a reader: size, global origin, safe insets.
    struct Values: Equatable {
        var w: Float = 0, h: Float = 0, x: Float = 0, y: Float = 0
        var top: Float = 0, leading: Float = 0, bottom: Float = 0, trailing: Float = 0
    }

    /// The proxy each reader's content was last built for, by node key.
    nonisolated(unsafe) static var values: [String: Values] = [:]

    static func proxy(for key: String) -> GeometryProxy {
        let v = values[key] ?? Values()
        return GeometryProxy(
            size: CGSize(width: CGFloat(v.w), height: CGFloat(v.h)),
            safeAreaInsets: EdgeInsets(
                top: CGFloat(v.top), leading: CGFloat(v.leading), bottom: CGFloat(v.bottom),
                trailing: CGFloat(v.trailing)),
            origin: CGPoint(x: CGFloat(v.x), y: CGFloat(v.y)))
    }

    /// Takes the readers whose proxy changed in the last layout. True if any
    /// content has to be rebuilt, so one more round is needed.
    static func take(_ host: OpaquePointer?) -> Bool {
        var changed = false
        var out = [Float](repeating: 0, count: 8)
        while true {
            let id = oi_scene_geometry_next(host, &out)
            if id == 0 { break }
            guard let key = _OIScene.readers[id] else { continue }
            let next = Values(
                w: out[0], h: out[1], x: out[2], y: out[3], top: out[4], leading: out[5],
                bottom: out[6], trailing: out[7])
            if values[key] != next {
                values[key] = next
                changed = true
            }
        }
        return changed
    }
}

public struct GeometryReader<Content: View>: View, _Primitive {
    let content: (GeometryProxy) -> Content
    public init(@ViewBuilder content: @escaping (GeometryProxy) -> Content) { self.content = content }
    public typealias Body = Never
    public var body: Never { fatalError() }
    func _nodes(_ env: _Env) -> [Node] {
        let node = Node(.geometryReader)
        node.children = _oiResolve(content(_OIGeometry.proxy(for: node.key)), env)
        return [node]
    }
}

// MARK: Layout

public struct ProposedViewSize: Equatable, Hashable {
    public var width: CGFloat?
    public var height: CGFloat?
    public init(width: CGFloat?, height: CGFloat?) {
        self.width = width
        self.height = height
    }
    public init(_ size: CGSize) { self.init(width: size.width, height: size.height) }
    public static let zero = ProposedViewSize(width: 0, height: 0)
    public static let unspecified = ProposedViewSize(width: nil, height: nil)
    public static let infinity = ProposedViewSize(width: .infinity, height: .infinity)
    public func replacingUnspecifiedDimensions(by size: CGSize = CGSize(width: 10, height: 10)) -> CGSize {
        CGSize(width: width ?? size.width, height: height ?? size.height)
    }
}

public struct LayoutProperties {
    public var stackOrientation: Axis?
    public init() {}
}

/// Spacing between views; the simulator uses the default of 8 points.
public struct ViewSpacing {
    public init() {}
    public static let zero = ViewSpacing()
    public mutating func formUnion(_ other: ViewSpacing, edges: Edge.Set = .all) {}
    public func union(_ other: ViewSpacing, edges: Edge.Set = .all) -> ViewSpacing { self }
    public func distance(to next: ViewSpacing, along axis: Axis) -> CGFloat { 8 }
}

public protocol LayoutValueKey {
    associatedtype Value
    static var defaultValue: Value { get }
}

@MainActor @preconcurrency
public protocol Layout {
    typealias Subviews = LayoutSubviews
    associatedtype Cache = Void
    static var layoutProperties: LayoutProperties { get }
    func makeCache(subviews: Subviews) -> Cache
    func updateCache(_ cache: inout Cache, subviews: Subviews)
    func spacing(subviews: Subviews, cache: inout Cache) -> ViewSpacing
    func explicitAlignment(
        of guide: HorizontalAlignment, in bounds: CGRect, proposal: ProposedViewSize,
        subviews: Subviews, cache: inout Cache
    ) -> CGFloat?
    func explicitAlignment(
        of guide: VerticalAlignment, in bounds: CGRect, proposal: ProposedViewSize,
        subviews: Subviews, cache: inout Cache
    ) -> CGFloat?
    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout Cache) -> CGSize
    func placeSubviews(
        in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout Cache)
}

extension Layout {
    public static var layoutProperties: LayoutProperties { LayoutProperties() }
    public func updateCache(_ cache: inout Cache, subviews: Subviews) {}
    public func spacing(subviews: Subviews, cache: inout Cache) -> ViewSpacing { ViewSpacing() }
    /// The engine does not ask for explicit alignments: a layout that returns one is ignored.
    public func explicitAlignment(
        of guide: HorizontalAlignment, in bounds: CGRect, proposal: ProposedViewSize,
        subviews: Subviews, cache: inout Cache
    ) -> CGFloat? { nil }
    public func explicitAlignment(
        of guide: VerticalAlignment, in bounds: CGRect, proposal: ProposedViewSize,
        subviews: Subviews, cache: inout Cache
    ) -> CGFloat? { nil }

    public func callAsFunction<V: View>(@ViewBuilder _ content: () -> V) -> some View {
        _CustomLayoutView(layout: self, content: content())
    }
}

extension Layout where Cache == () {
    public func makeCache(subviews: Subviews) -> Cache { () }
}

public struct LayoutSubviews: RandomAccessCollection {
    let nodes: [Node]
    let range: Range<Int>
    init(nodes: [Node], range: Range<Int>? = nil) {
        self.nodes = nodes
        self.range = range ?? 0..<nodes.count
    }
    public typealias Index = Int
    public typealias SubSequence = LayoutSubviews
    public typealias Indices = Range<Int>
    public var startIndex: Int { range.lowerBound }
    public var endIndex: Int { range.upperBound }
    public subscript(index: Int) -> LayoutSubview { LayoutSubview(index: index, node: nodes[index]) }
    public subscript(bounds: Range<Int>) -> LayoutSubviews { LayoutSubviews(nodes: nodes, range: bounds) }
}

public struct LayoutSubview {
    let index: Int
    let node: Node

    /// `sizeThatFits` through the engine's pass; zero outside a layout callback.
    public func sizeThatFits(_ proposal: ProposedViewSize) -> CGSize {
        var out: [Float] = [0, 0]
        let (flags, w, h) = _OILayouts.encode(proposal)
        guard oi_layout_measure(index, flags, w, h, &out) == 0 else { return .zero }
        return CGSize(width: CGFloat(out[0]), height: CGFloat(out[1]))
    }

    public func dimensions(in proposal: ProposedViewSize) -> ViewDimensions {
        let size = sizeThatFits(proposal)
        return ViewDimensions(width: size.width, height: size.height)
    }

    public func place(at position: CGPoint, anchor: UnitPoint = .topLeading, proposal: ProposedViewSize) {
        let (flags, w, h) = _OILayouts.encode(proposal)
        _ = oi_layout_place(
            index, Float(position.x), Float(position.y), Float(anchor.x), Float(anchor.y), flags, w, h)
    }

    public var priority: Double {
        var current = node
        while true {
            if case .layoutPriority(let value) = current.kind { return Double(value) }
            guard current.children.count == 1 else { return 0 }
            current = current.children[0]
        }
    }

    public var spacing: ViewSpacing { ViewSpacing() }

    public subscript<K: LayoutValueKey>(key: K.Type) -> K.Value {
        var current = node
        while true {
            if let value = current.layoutValues[ObjectIdentifier(K.self)] as? K.Value { return value }
            guard current.children.count == 1 else { return K.defaultValue }
            current = current.children[0]
        }
    }
}

extension View {
    public func layoutValue<K: LayoutValueKey>(key: K.Type, value: K.Value) -> some View {
        _Modified(content: self, apply: { $0 }, wrap: { nodes in
            for node in nodes { node.layoutValues[ObjectIdentifier(K.self)] = value }
            return nodes
        })
    }
}

/// What the engine's callbacks run for one custom layout node.
@MainActor
public final class _OILayoutBox {
    var measureImpl: (Node, ProposedViewSize) -> CGSize = { _, _ in .zero }
    var placeImpl: (Node, CGRect, ProposedViewSize) -> Void = { _, _, _ in }
}

/// Holds the layout value and its cache across updates (cache made once, then
/// `updateCache` on the first use of each update).
@MainActor
final class _OILayoutStore<L: Layout> {
    var layout: L!
    var cache: L.Cache?
    var cachePass = -1
    let box = _OILayoutBox()

    init() {
        box.measureImpl = { [unowned self] node, proposal in
            let subviews = LayoutSubviews(nodes: node.children)
            return self.withCache(subviews) { layout, cache in
                layout.sizeThatFits(proposal: proposal, subviews: subviews, cache: &cache)
            }
        }
        box.placeImpl = { [unowned self] node, bounds, proposal in
            let subviews = LayoutSubviews(nodes: node.children)
            self.withCache(subviews) { layout, cache in
                layout.placeSubviews(in: bounds, proposal: proposal, subviews: subviews, cache: &cache)
            }
        }
    }

    func withCache<R>(_ subviews: LayoutSubviews, _ body: (L, inout L.Cache) -> R) -> R {
        var current: L.Cache
        if let kept = cache {
            current = kept
            if cachePass != _OILayouts.pass { layout.updateCache(&current, subviews: subviews) }
        } else {
            current = layout.makeCache(subviews: subviews)
        }
        cachePass = _OILayouts.pass
        let result = body(layout, &current)
        cache = current
        return result
    }
}

enum _OILayouts {
    /// Counts update passes (see `_OIScene.diff`).
    nonisolated(unsafe) static var pass = 0
    nonisolated(unsafe) static var stores: [String: AnyObject] = [:]

    static func encode(_ proposal: ProposedViewSize) -> (UInt32, Float, Float) {
        var flags: UInt32 = 0
        if proposal.width == nil { flags |= 1 }
        if proposal.height == nil { flags |= 2 }
        return (flags, Float(proposal.width ?? 0), Float(proposal.height ?? 0))
    }

    static func decode(_ flags: UInt32, _ w: Float, _ h: Float) -> ProposedViewSize {
        ProposedViewSize(
            width: flags & 1 == 0 ? CGFloat(w) : nil, height: flags & 2 == 0 ? CGFloat(h) : nil)
    }

    @MainActor static func box<L: Layout>(for key: String, layout: L) -> _OILayoutBox {
        let store = (stores[key] as? _OILayoutStore<L>) ?? _OILayoutStore<L>()
        store.layout = layout
        stores[key] = store
        return store.box
    }

    /// Registers the engine's callbacks. They run inside `oi_scene_render`, on
    /// the main thread.
    static func install(_ host: OpaquePointer?) {
        let measure: OiLayoutMeasureFn = { _, id, flags, w, h, out in
            MainActor.assumeIsolated {
                guard let node = _OIScene.layouts[id], let box = node.layoutBox, let out else { return 1 }
                let size = box.measureImpl(node, _OILayouts.decode(flags, w, h))
                out[0] = Float(size.width)
                out[1] = Float(size.height)
                return 0
            }
        }
        let place: OiLayoutPlaceFn = { _, id, x, y, w, h, flags, pw, ph in
            MainActor.assumeIsolated {
                guard let node = _OIScene.layouts[id], let box = node.layoutBox else { return 1 }
                let bounds = CGRect(x: CGFloat(x), y: CGFloat(y), width: CGFloat(w), height: CGFloat(h))
                box.placeImpl(node, bounds, _OILayouts.decode(flags, pw, ph))
                return 0
            }
        }
        _ = oi_scene_set_layout_callbacks(host, measure, place, nil)
    }
}

struct _CustomLayoutView<L: Layout, Content: View>: View, _Primitive {
    let layout: L
    let content: Content
    typealias Body = Never
    var body: Never { fatalError() }
    func _nodes(_ env: _Env) -> [Node] {
        // The engine cannot compare layout values: a changed description (its
        // stored properties) is a changed node, so layout runs again.
        let epoch = _OIScene.keyHash(String(describing: layout))
        let node = Node(.customLayout(name: String(describing: L.self), epoch: epoch))
        node.children = _oiResolve(content, env)
        node.layoutBox = _OILayouts.box(for: node.key, layout: layout)
        return [node]
    }
}

// MARK: built-in layouts and AnyLayout

/// The stack layouts are the engine's stacks: used as a container they become
/// scene stacks. Their `Layout` methods (only reached when another layout calls
/// them by hand) use ideal sizes without flexibility.
protocol _OIBuiltinLayout {
    func _lower(_ children: [Node]) -> Node
}

struct _BuiltinLayoutView<B: _OIBuiltinLayout, Content: View>: View, _Primitive {
    let builtin: B
    let content: Content
    typealias Body = Never
    var body: Never { fatalError() }
    func _nodes(_ env: _Env) -> [Node] { [builtin._lower(_oiResolve(content, env))] }
}

@MainActor
private func _oiIdealStack(_ vertical: Bool, _ spacing: CGFloat, _ subviews: LayoutSubviews) -> CGSize {
    var along: CGFloat = 0, across: CGFloat = 0
    for (i, view) in subviews.enumerated() {
        let size = view.sizeThatFits(.unspecified)
        along += (vertical ? size.height : size.width) + (i > 0 ? spacing : 0)
        across = max(across, vertical ? size.width : size.height)
    }
    return vertical ? CGSize(width: across, height: along) : CGSize(width: along, height: across)
}

@MainActor
private func _oiPlaceIdealStack(
    _ vertical: Bool, _ spacing: CGFloat, _ factor: CGFloat, _ bounds: CGRect, _ subviews: LayoutSubviews
) {
    var at: CGFloat = vertical ? bounds.minY : bounds.minX
    for view in subviews {
        let size = view.sizeThatFits(.unspecified)
        let length = vertical ? size.height : size.width
        let room = vertical ? bounds.width - size.width : bounds.height - size.height
        let point = vertical
            ? CGPoint(x: bounds.minX + room * factor, y: at) : CGPoint(x: at, y: bounds.minY + room * factor)
        view.place(at: point, anchor: .topLeading, proposal: .unspecified)
        at += length + spacing
    }
}

public struct HStackLayout: Layout, _OIBuiltinLayout {
    public var alignment: VerticalAlignment
    public var spacing: CGFloat?
    public init(alignment: VerticalAlignment = .center, spacing: CGFloat? = nil) {
        self.alignment = alignment
        self.spacing = spacing
    }
    public func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        _oiIdealStack(false, spacing ?? 8, subviews)
    }
    public func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        _oiPlaceIdealStack(false, spacing ?? 8, CGFloat(max(alignment.factor, 0)), bounds, subviews)
    }
    func _lower(_ children: [Node]) -> Node {
        Node(.stack(vertical: false, spacing: spacing.map { Float($0) }, cross: alignment.factor), children)
    }
    public func callAsFunction<V: View>(@ViewBuilder _ content: () -> V) -> some View {
        _BuiltinLayoutView(builtin: self, content: content())
    }
}

public struct VStackLayout: Layout, _OIBuiltinLayout {
    public var alignment: HorizontalAlignment
    public var spacing: CGFloat?
    public init(alignment: HorizontalAlignment = .center, spacing: CGFloat? = nil) {
        self.alignment = alignment
        self.spacing = spacing
    }
    public func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        _oiIdealStack(true, spacing ?? 8, subviews)
    }
    public func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        _oiPlaceIdealStack(true, spacing ?? 8, CGFloat(alignment.factor), bounds, subviews)
    }
    func _lower(_ children: [Node]) -> Node {
        Node(.stack(vertical: true, spacing: spacing.map { Float($0) }, cross: alignment.factor), children)
    }
    public func callAsFunction<V: View>(@ViewBuilder _ content: () -> V) -> some View {
        _BuiltinLayoutView(builtin: self, content: content())
    }
}

public struct ZStackLayout: Layout, _OIBuiltinLayout {
    public var alignment: Alignment
    public init(alignment: Alignment = .center) { self.alignment = alignment }
    public func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        var size = CGSize.zero
        for view in subviews {
            let s = view.sizeThatFits(proposal)
            size = CGSize(width: max(size.width, s.width), height: max(size.height, s.height))
        }
        return size
    }
    public func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        for view in subviews {
            let s = view.sizeThatFits(proposal)
            let point = CGPoint(
                x: bounds.minX + (bounds.width - s.width) * CGFloat(alignment.x),
                y: bounds.minY + (bounds.height - s.height) * CGFloat(max(alignment.y, 0)))
            view.place(at: point, anchor: .topLeading, proposal: proposal)
        }
    }
    func _lower(_ children: [Node]) -> Node {
        Node(.zstack(ax: alignment.x, ay: alignment.y), children)
    }
    public func callAsFunction<V: View>(@ViewBuilder _ content: () -> V) -> some View {
        _BuiltinLayoutView(builtin: self, content: content())
    }
}

/// A type-erased layout. A built-in stack layout inside it stays an engine
/// stack, so switching between `HStackLayout()` and `VStackLayout()` re-lays
/// out the same children.
public struct AnyLayout: Layout, CustomStringConvertible {
    let builtin: (any _OIBuiltinLayout)?
    let measure: @MainActor (ProposedViewSize, LayoutSubviews) -> CGSize
    let place: @MainActor (CGRect, ProposedViewSize, LayoutSubviews) -> Void
    public let description: String

    public init<L: Layout>(_ layout: L) {
        builtin = layout as? any _OIBuiltinLayout
        description = String(describing: layout)
        measure = { proposal, subviews in
            var cache = layout.makeCache(subviews: subviews)
            return layout.sizeThatFits(proposal: proposal, subviews: subviews, cache: &cache)
        }
        place = { bounds, proposal, subviews in
            var cache = layout.makeCache(subviews: subviews)
            layout.placeSubviews(in: bounds, proposal: proposal, subviews: subviews, cache: &cache)
        }
    }

    public func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        measure(proposal, subviews)
    }
    public func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        place(bounds, proposal, subviews)
    }
    public func callAsFunction<V: View>(@ViewBuilder _ content: () -> V) -> some View {
        _AnyLayoutView(layout: self, content: content())
    }
}

struct _AnyLayoutView<Content: View>: View, _Primitive {
    let layout: AnyLayout
    let content: Content
    typealias Body = Never
    var body: Never { fatalError() }
    func _nodes(_ env: _Env) -> [Node] {
        if let builtin = layout.builtin { return [builtin._lower(_oiResolve(content, env))] }
        return _CustomLayoutView(layout: layout, content: content)._nodes(env)
    }
}
