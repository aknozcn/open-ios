import Foundation

// ScrollView, lazy stacks and grids (phase P6c). The scroll offset is state of
// the engine (keyed by scene node id), so a ScrollView here only describes its
// axes and content. Lazy containers lay out every child (v1 is eager, the engine
// caps them and reports it). ScrollViewReader / scrollTo are accepted and have no
// effect (a note says so).

public enum ScrollIndicatorVisibility { case automatic, visible, hidden, never }

public struct ScrollView<Content: View>: View, _Primitive {
    let content: Content
    let horizontal: Bool
    let vertical: Bool
    let showsIndicators: Bool
    public init(_ axes: Axis.Set = .vertical, showsIndicators: Bool = true, @ViewBuilder content: () -> Content) {
        self.content = content()
        horizontal = axes.contains(.horizontal)
        vertical = axes.contains(.vertical)
        self.showsIndicators = showsIndicators
    }
    public typealias Body = Never
    public var body: Never { fatalError() }
    func _nodes(_ env: _Env) -> [Node] {
        let inner = _oiResolve(content, env)
        // Several views are stacked without spacing along the scroll axis.
        let body = inner.count == 1
            ? inner[0]
            : Node(.stack(vertical: !(horizontal && !vertical), spacing: 0, cross: 0.5), inner)
        let node = Node(.scrollView(horizontal: horizontal, vertical: vertical), [body])
        node.scrollIndicators = showsIndicators && env.scrollIndicators
        node.scrollDisabled = env.scrollDisabled
        return [node]
    }
}

public struct LazyVStack<Content: View>: View, _Primitive {
    let alignment: HorizontalAlignment
    let spacing: Float?
    let pinned: Bool
    let content: Content
    public init(
        alignment: HorizontalAlignment = .center, spacing: CGFloat? = nil, pinnedViews: PinnedScrollableViews = [],
        @ViewBuilder content: () -> Content
    ) {
        self.alignment = alignment
        self.spacing = spacing.map { Float($0) }
        pinned = !pinnedViews.isEmpty
        self.content = content()
    }
    public typealias Body = Never
    public var body: Never { fatalError() }
    func _nodes(_ env: _Env) -> [Node] {
        if pinned { _notePinned() }
        return [Node(.lazyStack(vertical: true, spacing: spacing, cross: alignment.factor), _oiResolve(content, env))]
    }
}

public struct LazyHStack<Content: View>: View, _Primitive {
    let alignment: VerticalAlignment
    let spacing: Float?
    let pinned: Bool
    let content: Content
    public init(
        alignment: VerticalAlignment = .center, spacing: CGFloat? = nil, pinnedViews: PinnedScrollableViews = [],
        @ViewBuilder content: () -> Content
    ) {
        self.alignment = alignment
        self.spacing = spacing.map { Float($0) }
        pinned = !pinnedViews.isEmpty
        self.content = content()
    }
    public typealias Body = Never
    public var body: Never { fatalError() }
    func _nodes(_ env: _Env) -> [Node] {
        if pinned { _notePinned() }
        return [Node(.lazyStack(vertical: false, spacing: spacing, cross: alignment.factor), _oiResolve(content, env))]
    }
}

@MainActor private func _notePinned() {
    _OIContext.note("unsupported-scroll", "pinnedViews is not supported (ignored)")
}

/// Pinned section headers are not supported (the option is accepted).
public struct PinnedScrollableViews: OptionSet {
    public let rawValue: Int
    public init(rawValue: Int) { self.rawValue = rawValue }
    public static let sectionHeaders = PinnedScrollableViews(rawValue: 1)
    public static let sectionFooters = PinnedScrollableViews(rawValue: 2)
}

public struct GridItem {
    public enum Size {
        case fixed(CGFloat)
        case flexible(minimum: CGFloat = 10, maximum: CGFloat = .infinity)
        case adaptive(minimum: CGFloat, maximum: CGFloat = .infinity)
    }
    public var size: Size
    public var spacing: CGFloat?
    public var alignment: Alignment?
    public init(_ size: Size = .flexible(), spacing: CGFloat? = nil, alignment: Alignment? = nil) {
        self.size = size
        self.spacing = spacing
        self.alignment = alignment
    }

    var track: GridTrackSpec {
        func finite(_ v: CGFloat) -> Float { v.isFinite ? Float(max(v, 0)) : Float.infinity }
        let wire: WireGridSize
        switch size {
        case .fixed(let length): wire = .fixed(Float(max(length, 0)))
        case .flexible(let minimum, let maximum):
            let low = finite(minimum)
            wire = .flexible(min: low, max: max(low, finite(maximum)))
        case .adaptive(let minimum, let maximum):
            let low = finite(minimum)
            wire = .adaptive(min: low, max: max(low, finite(maximum)))
        }
        return GridTrackSpec(
            size: wire, spacing: spacing.map { Float(max($0, 0)) },
            alignment: alignment.map { WireAlignment(x: $0.x, y: $0.y) })
    }
}

/// The tracks of a grid in the form the scene wants.
struct GridTrackSpec {
    var size: WireGridSize
    var spacing: Float?
    var alignment: WireAlignment?
}

public struct LazyVGrid<Content: View>: View, _Primitive {
    let columns: [GridItem]
    let alignment: HorizontalAlignment
    let spacing: Float?
    let pinned: Bool
    let content: Content
    public init(
        columns: [GridItem], alignment: HorizontalAlignment = .center, spacing: CGFloat? = nil,
        pinnedViews: PinnedScrollableViews = [], @ViewBuilder content: () -> Content
    ) {
        self.columns = columns
        self.alignment = alignment
        self.spacing = spacing.map { Float($0) }
        pinned = !pinnedViews.isEmpty
        self.content = content()
    }
    public typealias Body = Never
    public var body: Never { fatalError() }
    func _nodes(_ env: _Env) -> [Node] {
        if pinned { _notePinned() }
        return [Node(.grid(vertical: true, tracks: columns.map(\.track), spacing: spacing, cross: alignment.factor),
               _oiResolve(content, env))]
    }
}

public struct LazyHGrid<Content: View>: View, _Primitive {
    let rows: [GridItem]
    let alignment: VerticalAlignment
    let spacing: Float?
    let pinned: Bool
    let content: Content
    public init(
        rows: [GridItem], alignment: VerticalAlignment = .center, spacing: CGFloat? = nil,
        pinnedViews: PinnedScrollableViews = [], @ViewBuilder content: () -> Content
    ) {
        self.rows = rows
        self.alignment = alignment
        self.spacing = spacing.map { Float($0) }
        pinned = !pinnedViews.isEmpty
        self.content = content()
    }
    public typealias Body = Never
    public var body: Never { fatalError() }
    func _nodes(_ env: _Env) -> [Node] {
        if pinned { _notePinned() }
        return [Node(.grid(vertical: false, tracks: rows.map(\.track), spacing: spacing, cross: alignment.factor),
               _oiResolve(content, env))]
    }
}

/// `ScrollViewReader`: the content is shown as is; `scrollTo` has no effect.
public struct ScrollViewProxy {
    public func scrollTo<ID: Hashable>(_ id: ID, anchor: UnitPoint? = nil) {
        _OIContext.note("unsupported-scroll", "ScrollViewProxy.scrollTo has no effect in the simulator")
    }
}

public struct ScrollViewReader<Content: View>: View, _Primitive {
    let content: (ScrollViewProxy) -> Content
    public init(@ViewBuilder content: @escaping (ScrollViewProxy) -> Content) { self.content = content }
    public typealias Body = Never
    public var body: Never { fatalError() }
    func _nodes(_ env: _Env) -> [Node] { _oiResolve(content(ScrollViewProxy()), env) }
}

extension View {
    /// `.hidden` and `.never` hide the indicator of the scroll views below.
    public func scrollIndicators(
        _ visibility: ScrollIndicatorVisibility, axes: Axis.Set = [.vertical, .horizontal]
    ) -> some View {
        _Modified(content: self, apply: { env in
            var env = env
            env.scrollIndicators = visibility != .hidden && visibility != .never
            return env
        }, wrap: nil)
    }
    public func scrollDisabled(_ disabled: Bool) -> some View {
        _Modified(content: self, apply: { env in
            var env = env
            env.scrollDisabled = disabled
            return env
        }, wrap: nil)
    }
}
