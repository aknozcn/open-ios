import Foundation

// Containers: Group, ScrollView, Lazy stacks, List, Form, Section,
// GeometryReader, ViewThatFits, TabView. Approximations (no layout engine
// changes): a ScrollView shows its content from the top without scrolling or
// clipping; List and Form draw rows in white cards on a grouped gray page;
// GeometryReader proposes the full device size; ViewThatFits is a scene node (the
// engine shows the first child that fits); TabView shows the selected tab above a simple bar.

public struct Group<Content: View>: View, _Primitive {
    let content: Content
    public init(@ViewBuilder content: () -> Content) { self.content = content() }
    public typealias Body = Never
    public var body: Never { fatalError() }
    func _nodes(_ env: _Env) -> [Node] { _oiResolve(content, env) }
}

public struct ScrollView<Content: View>: View, _Primitive {
    let content: Content
    let horizontal: Bool
    public init(_ axes: Axis.Set = .vertical, showsIndicators: Bool = true, @ViewBuilder content: () -> Content) {
        self.content = content()
        horizontal = axes == .horizontal
    }
    public typealias Body = Never
    public var body: Never { fatalError() }
    func _nodes(_ env: _Env) -> [Node] {
        let inner = Node(.stack(vertical: !horizontal, spacing: 0, cross: 0.5), _oiResolve(content, env))
        return [Node(.frame(w: nil, h: nil, maxW: .infinity, maxH: .infinity, ax: 0.5, ay: 0), [inner])]
    }
}

public struct LazyVStack<Content: View>: View, _Primitive {
    let inner: VStack<Content>
    public init(
        alignment: HorizontalAlignment = .center, spacing: CGFloat? = nil, pinnedViews: Any? = nil,
        @ViewBuilder content: () -> Content
    ) {
        inner = VStack(alignment: alignment, spacing: spacing, content: content)
    }
    public typealias Body = Never
    public var body: Never { fatalError() }
    func _nodes(_ env: _Env) -> [Node] { inner._nodes(env) }
}

public struct LazyHStack<Content: View>: View, _Primitive {
    let inner: HStack<Content>
    public init(
        alignment: VerticalAlignment = .center, spacing: CGFloat? = nil, pinnedViews: Any? = nil,
        @ViewBuilder content: () -> Content
    ) {
        inner = HStack(alignment: alignment, spacing: spacing, content: content)
    }
    public typealias Body = Never
    public var body: Never { fatalError() }
    func _nodes(_ env: _Env) -> [Node] { inner._nodes(env) }
}

private let pageGray = RGBA(r: 242, g: 242, b: 247, a: 255)

/// Rows in one white rounded card with hairlines between them.
@MainActor private func card(_ rows: [Node], _ env: _Env) -> Node {
    var parts: [Node] = []
    for (i, row) in rows.enumerated() {
        if i > 0 {
            parts.append(Node(.frame(w: nil, h: 0.5, maxW: .infinity, maxH: nil, ax: 0.5, ay: 0.5),
                              [Node(.fill(env.tinted(RGBA(r: 60, g: 60, b: 67, a: 60)), radius: 0))]))
        }
        let padded = Node(.padding(top: 11, left: 16, bottom: 11, right: 16), [row])
        parts.append(Node(.frame(w: nil, h: nil, maxW: .infinity, maxH: nil, ax: 0, ay: 0.5), [padded]))
    }
    let column = Node(.stack(vertical: true, spacing: 0, cross: 0), parts)
    let white = env.values.colorScheme == .dark ? RGBA(r: 28, g: 28, b: 30, a: 255) : RGBA.white
    return Node(.clip(radius: 10), [Node(.layer(back: true), [column, Node(.fill(white, radius: 10))])])
}

public struct Section<Parent: View, Content: View, Footer: View>: View, _Primitive {
    let header: Parent?
    let content: Content
    let footer: Footer?
    public typealias Body = Never
    public var body: Never { fatalError() }
    func _nodes(_ env: _Env) -> [Node] {
        var small = env
        small.size = 13
        small.color = Color.secondary.resolved(env)
        var parts: [Node] = []
        if let header {
            small.uppercase = true
            parts.append(Node(.padding(top: 0, left: 16, bottom: 0, right: 0), _oiResolve(header, small)))
        }
        parts.append(card(_oiResolve(content, env), env))
        if let footer {
            small.uppercase = false
            parts.append(Node(.padding(top: 0, left: 16, bottom: 0, right: 0), _oiResolve(footer, small)))
        }
        return [Node(.stack(vertical: true, spacing: 6, cross: 0), parts)]
    }
}

extension Section where Parent == EmptyView, Footer == EmptyView {
    public init(@ViewBuilder content: () -> Content) {
        header = nil; footer = nil; self.content = content()
    }
}
extension Section where Parent == Text, Footer == EmptyView {
    public init(_ title: LocalizedStringKey, @ViewBuilder content: () -> Content) {
        header = Text(title); footer = nil; self.content = content()
    }
    public init<S: StringProtocol>(_ title: S, @ViewBuilder content: () -> Content) {
        header = Text(title); footer = nil; self.content = content()
    }
}
extension Section where Footer == EmptyView {
    public init(@ViewBuilder content: () -> Content, @ViewBuilder header: () -> Parent) {
        self.header = header(); footer = nil; self.content = content()
    }
}
extension Section {
    public init(@ViewBuilder content: () -> Content, @ViewBuilder header: () -> Parent, @ViewBuilder footer: () -> Footer) {
        self.header = header(); self.footer = footer(); self.content = content()
    }
}
extension Section where Parent == EmptyView {
    public init(@ViewBuilder content: () -> Content, @ViewBuilder footer: () -> Footer) {
        header = nil; self.footer = footer(); self.content = content()
    }
}

public struct Form<Content: View>: View, _Primitive {
    let content: Content
    public init(@ViewBuilder content: () -> Content) { self.content = content() }
    public typealias Body = Never
    public var body: Never { fatalError() }
    func _nodes(_ env: _Env) -> [Node] {
        let column = Node(.stack(vertical: true, spacing: 20, cross: 0.5), _oiResolve(content, env))
        let padded = Node(.padding(top: 16, left: 16, bottom: 16, right: 16), [column])
        let page = env.values.colorScheme == .dark ? RGBA.black : pageGray
        let top = Node(.frame(w: nil, h: nil, maxW: .infinity, maxH: .infinity, ax: 0.5, ay: 0), [padded])
        let backdrop = Node(.fill(page, radius: 0))
        backdrop.colorView = true
        return [Node(.layer(back: true), [top, backdrop])]
    }
}

public struct List<Content: View>: View, _Primitive {
    let inner: Form<Content>
    public init(@ViewBuilder content: () -> Content) { inner = Form(content: content) }
    public typealias Body = Never
    public var body: Never { fatalError() }
    func _nodes(_ env: _Env) -> [Node] { inner._nodes(env) }
}

public struct GeometryProxy {
    public let size: CGSize
    public let safeAreaInsets: EdgeInsets
    public func frame(in space: CoordinateSpace) -> CGRect { CGRect(origin: .zero, size: size) }
}

public struct CoordinateSpace: Hashable {
    let name: AnyHashable?
    public static let global = CoordinateSpace(name: nil)
    public static let local = CoordinateSpace(name: nil)
    public static func named(_ name: some Hashable) -> CoordinateSpace { CoordinateSpace(name: AnyHashable(name)) }
}

public struct GeometryReader<Content: View>: View, _Primitive {
    let content: (GeometryProxy) -> Content
    public init(@ViewBuilder content: @escaping (GeometryProxy) -> Content) { self.content = content }
    public typealias Body = Never
    public var body: Never { fatalError() }
    func _nodes(_ env: _Env) -> [Node] {
        let d = _OIRuntime.device
        let proxy = GeometryProxy(
            size: CGSize(width: CGFloat(d.width_pt), height: CGFloat(d.height_pt - d.safe_top - d.safe_bottom)),
            safeAreaInsets: EdgeInsets(top: CGFloat(d.safe_top), leading: 0, bottom: CGFloat(d.safe_bottom), trailing: 0))
        let inner = Node(.stack(vertical: true, spacing: 0, cross: 0), _oiResolve(content(proxy), env))
        return [Node(.frame(w: nil, h: nil, maxW: .infinity, maxH: .infinity, ax: 0, ay: 0), [inner])]
    }
}

public struct ViewThatFits<Content: View>: View, _Primitive {
    let content: Content
    let axes: Axis.Set
    public init(in axes: Axis.Set = [.horizontal, .vertical], @ViewBuilder content: () -> Content) {
        self.axes = axes
        self.content = content()
    }
    public typealias Body = Never
    public var body: Never { fatalError() }
    func _nodes(_ env: _Env) -> [Node] {
        let all = _oiResolve(content, env)
        if all.isEmpty { return [] }
        return [Node(.viewThatFits(horizontal: axes.contains(.horizontal), vertical: axes.contains(.vertical)), all)]
    }
}

// MARK: TabView

public enum PageIndexViewStyle { case never, always, automatic }
public protocol TabViewStyle {}
public struct PageTabViewStyle: TabViewStyle {
    public init(indexDisplayMode: PageIndexViewStyleMode = .automatic) {}
}
public enum PageIndexViewStyleMode { case never, always, automatic }
public struct DefaultTabViewStyle: TabViewStyle { public init() {} }
extension TabViewStyle where Self == PageTabViewStyle {
    public static var page: PageTabViewStyle { PageTabViewStyle() }
    public static func page(indexDisplayMode: PageIndexViewStyleMode) -> PageTabViewStyle { PageTabViewStyle() }
}
extension TabViewStyle where Self == DefaultTabViewStyle { public static var automatic: DefaultTabViewStyle { .init() } }

public struct TabView<SelectionValue: Hashable, Content: View>: View, _Primitive {
    let selection: Binding<SelectionValue>?
    let content: Content
    public init(selection: Binding<SelectionValue>?, @ViewBuilder content: () -> Content) {
        self.selection = selection
        self.content = content()
    }
    public typealias Body = Never
    public var body: Never { fatalError() }
    func _nodes(_ env: _Env) -> [Node] {
        let tabs = _oiResolve(content, env)
        guard !tabs.isEmpty else { return [] }
        let current = selection.map { AnyHashable($0.wrappedValue) }
        let chosen = tabs.firstIndex { $0.tag != nil && $0.tag == current } ?? 0
        let page = tabs[chosen]
        if env.pageStyle { return [page] }
        var items: [Node] = []
        for (i, tab) in tabs.enumerated() {
            var label = tab.tabItem ?? []
            if label.isEmpty { label = [Node(.text("Tab \(i + 1)", size: 10, weight: 500, color: env.tinted(env.color)))] }
            let column = Node(.stack(vertical: true, spacing: 2, cross: 0.5), label)
            let tag = tab.tag
            let cell = Node(.button, [Node(.padding(top: 6, left: 0, bottom: 6, right: 0), [column])], action: {
                if let value = tag?.base as? SelectionValue { selection?.wrappedValue = value }
            })
            items.append(Node(.frame(w: nil, h: nil, maxW: .infinity, maxH: nil, ax: 0.5, ay: 0.5), [cell]))
        }
        let bar = Node(.stack(vertical: false, spacing: 0, cross: 0.5), items)
        let barBg = env.values.colorScheme == .dark ? RGBA(r: 28, g: 28, b: 30, a: 240) : RGBA(r: 249, g: 249, b: 249, a: 240)
        let barBackdrop = Node(.fill(barBg, radius: 0))
        barBackdrop.colorView = true
        let framedBar = Node(.layer(back: true), [bar, barBackdrop])
        let body = Node(.frame(w: nil, h: nil, maxW: .infinity, maxH: .infinity, ax: 0.5, ay: 0.5), [page])
        return [Node(.stack(vertical: true, spacing: 0, cross: 0.5), [body, framedBar])]
    }
}

extension TabView where SelectionValue == Int {
    public init(@ViewBuilder content: () -> Content) {
        selection = nil
        self.content = content()
    }
}

extension View {
    public func tabItem<V: View>(@ViewBuilder _ label: () -> V) -> some View {
        let item = label()
        return _EnvModified(content: self, apply: { $0 }, wrap: { nodes, env in
            nodes.first?.tabItem = _oiResolve(item, env)
            return nodes
        })
    }
    public func tabViewStyle<S: TabViewStyle>(_ style: S) -> some View {
        _Modified(content: self, apply: { env in
            var env = env
            env.pageStyle = style is PageTabViewStyle
            return env
        }, wrap: nil)
    }
}
