import Foundation

// Containers: Group, List, Form, Section, ViewThatFits, TabView.
// ScrollView and the lazy containers are in Scroll.swift, GeometryReader and
// custom layouts in Geometry.swift. List and Form are a scroll view of
// `Kind::ListSection` nodes (the engine draws the rows' card, separators, header
// and footer) over the page color; rows are laid out in full, not lazily.
// Swipe actions, row edit mode and row insets are only reported as diagnostics.
// ViewThatFits is a scene node (the engine shows the first child that fits);
// TabView shows the selected tab above a simple bar.

public struct Group<Content: View>: View, _Primitive {
    let content: Content
    public init(@ViewBuilder content: () -> Content) { self.content = content() }
    public typealias Body = Never
    public var body: Never { fatalError() }
    func _nodes(_ env: _Env) -> [Node] { _oiResolve(content, env) }
}

private let pageGray = RGBA(r: 242, g: 242, b: 247, a: 255)

/// `.listStyle` values as `_Env.listStyle` holds them (the engine's `list_style`).
public protocol ListStyle {}
public struct PlainListStyle: ListStyle { public init() {} }
public struct InsetGroupedListStyle: ListStyle { public init() {} }
public struct GroupedListStyle: ListStyle { public init() {} }
public struct InsetListStyle: ListStyle { public init() {} }
public struct SidebarListStyle: ListStyle { public init() {} }
public struct DefaultListStyle: ListStyle { public init() {} }
extension ListStyle where Self == PlainListStyle { public static var plain: PlainListStyle { .init() } }
extension ListStyle where Self == InsetGroupedListStyle {
    public static var insetGrouped: InsetGroupedListStyle { .init() }
}
extension ListStyle where Self == GroupedListStyle { public static var grouped: GroupedListStyle { .init() } }
extension ListStyle where Self == InsetListStyle { public static var inset: InsetListStyle { .init() } }
extension ListStyle where Self == SidebarListStyle { public static var sidebar: SidebarListStyle { .init() } }
extension ListStyle where Self == DefaultListStyle { public static var automatic: DefaultListStyle { .init() } }

extension View {
    public func listStyle<S: ListStyle>(_ style: S) -> some View {
        _Modified(content: self, apply: { env in
            var env = env
            switch style {
            case is PlainListStyle, is InsetListStyle: env.listStyle = 0
            case is GroupedListStyle: env.listStyle = 2
            case is SidebarListStyle:
                _OIContext.note("list-style", "the sidebar list style is drawn as inset grouped")
                env.listStyle = 1
            default: env.listStyle = 1
            }
            return env
        }, wrap: nil)
    }
    public func listRowBackground<V: View>(_ view: V?) -> some View {
        _OIContext.note("list-row", "listRowBackground is not drawn in the simulator")
        return self
    }
    public func listRowInsets(_ insets: EdgeInsets?) -> some View {
        _OIContext.note("list-row", "listRowInsets is not applied in the simulator")
        return self
    }
    public func listRowSeparator(_ visibility: Visibility, edges: VerticalEdge.Set = .all) -> some View {
        _OIContext.note("list-row", "listRowSeparator is not applied in the simulator")
        return self
    }
    public func listRowSeparatorTint(_ color: Color?) -> some View { self }
    public func listSectionSeparator(_ visibility: Visibility, edges: VerticalEdge.Set = .all) -> some View { self }
    /// Swipe actions are only reported: the rows are not swiped in the simulator.
    public func swipeActions<T: View>(
        edge: HorizontalEdge = .trailing, allowsFullSwipe: Bool = true, @ViewBuilder content: () -> T
    ) -> some View {
        _OIContext.note("swipe-actions", "swipe actions are not shown: a row is not swiped in the simulator")
        return self
    }
}

extension ForEach {
    /// Deleting rows (swipe or edit mode) is not simulated.
    public func onDelete(perform action: ((IndexSet) -> Void)?) -> some View {
        _OIContext.note("list-edit", "onDelete is not available: rows are not swiped or edited in the simulator")
        return self
    }
    public func onMove(perform action: ((IndexSet, Int) -> Void)?) -> some View {
        _OIContext.note("list-edit", "onMove is not available: rows are not reordered in the simulator")
        return self
    }
}

public struct Section<Parent: View, Content: View, Footer: View>: View, _Primitive {
    let header: Parent?
    let content: Content
    let footer: Footer?
    public typealias Body = Never
    public var body: Never { fatalError() }
    func _nodes(_ env: _Env) -> [Node] {
        let style = env.listStyle == 255 ? 1 : env.listStyle
        var small = env
        small.size = 13
        small.weight = 400
        small.color = Color.secondary.resolved(env)
        var kids: [Node] = []
        if let header {
            small.uppercase = style != 0
            kids.append(_oiGroup(_OIContext.keyed("#header;") { _oiResolve(header, small) }))
        }
        if let footer {
            small.uppercase = false
            kids.append(_oiGroup(_OIContext.keyed("#footer;") { _oiResolve(footer, small) }))
        }
        let hasHeader = header != nil
        let hasFooter = footer != nil
        let rows = _OIContext.keyed("#rows;") { _oiResolve(content, env) }
        let dark = env.values.colorScheme == .dark
        return [Node(.chrome(.listSection(style: style, header: hasHeader, footer: hasFooter, dark: dark)), kids + rows)]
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
    public init(header: Parent, @ViewBuilder content: () -> Content) {
        self.header = header; footer = nil; self.content = content()
    }
}
extension Section {
    public init(@ViewBuilder content: () -> Content, @ViewBuilder header: () -> Parent, @ViewBuilder footer: () -> Footer) {
        self.header = header(); self.footer = footer(); self.content = content()
    }
    public init(header: Parent, footer: Footer, @ViewBuilder content: () -> Content) {
        self.header = header; self.footer = footer; self.content = content()
    }
}
extension Section where Parent == EmptyView {
    public init(@ViewBuilder content: () -> Content, @ViewBuilder footer: () -> Footer) {
        header = nil; self.footer = footer(); self.content = content()
    }
    public init(footer: Footer, @ViewBuilder content: () -> Content) {
        header = nil; self.footer = footer; self.content = content()
    }
}

/// The scrolling page of a `List` or `Form`: the sections (loose rows share one section) in a
/// scroll view over the page color. Rows are laid out in full, not lazily.
@MainActor private func listPage(_ resolved: [Node], _ env: _Env, style: UInt8) -> [Node] {
    let dark = env.values.colorScheme == .dark
    var sections: [Node] = []
    var loose: [Node] = []
    func flush() {
        guard !loose.isEmpty else { return }
        sections.append(Node(.chrome(.listSection(style: style, header: false, footer: false, dark: dark)), loose))
        loose = []
    }
    for node in resolved {
        if case .chrome(let spec) = node.kind, case .listSection = spec {
            flush()
            sections.append(node)
        } else {
            loose.append(node)
        }
    }
    flush()
    let column = Node(.stack(vertical: true, spacing: 0, cross: 0.5), sections)
    // Room under the last card, as iOS leaves it.
    let padded = Node(.padding(top: 0, left: 0, bottom: style == 0 ? 0 : 20, right: 0), [column])
    let scroll = Node(.scrollView(horizontal: false, vertical: true), [padded])
    scroll.scrollIndicators = env.scrollIndicators
    scroll.scrollDisabled = env.scrollDisabled
    let page = style == 0 ? (dark ? RGBA.black : RGBA.white) : (dark ? RGBA.black : pageGray)
    let backdrop = Node(.fill(page, radius: 0))
    backdrop.colorView = true
    return [Node(.layer(back: true), [scroll, backdrop])]
}

public struct Form<Content: View>: View, _Primitive {
    let content: Content
    public init(@ViewBuilder content: () -> Content) { self.content = content() }
    public typealias Body = Never
    public var body: Never { fatalError() }
    func _nodes(_ env: _Env) -> [Node] {
        var inner = env
        let style = env.listStyle == 255 ? 1 : env.listStyle
        inner.listStyle = style
        return listPage(_oiResolve(content, inner), env, style: style)
    }
}

public struct List<Content: View>: View, _Primitive {
    let content: Content
    public init(@ViewBuilder content: () -> Content) { self.content = content() }
    public typealias Body = Never
    public var body: Never { fatalError() }
    func _nodes(_ env: _Env) -> [Node] {
        var inner = env
        let style = env.listStyle == 255 ? 1 : env.listStyle
        inner.listStyle = style
        return listPage(_oiResolve(content, inner), env, style: style)
    }
}

extension List {
    public init<Data: RandomAccessCollection, ID: Hashable, Row: View>(
        _ data: Data, id: KeyPath<Data.Element, ID>, @ViewBuilder rowContent: @escaping (Data.Element) -> Row
    ) where Content == ForEach<Data, ID, Row> {
        content = ForEach(data, id: id, content: rowContent)
    }
    public init<Data: RandomAccessCollection, Row: View>(
        _ data: Data, @ViewBuilder rowContent: @escaping (Data.Element) -> Row
    ) where Data.Element: Identifiable, Content == ForEach<Data, Data.Element.ID, Row> {
        content = ForEach(data, id: \.id, content: rowContent)
    }
    public init<Row: View>(
        _ data: Range<Int>, @ViewBuilder rowContent: @escaping (Int) -> Row
    ) where Content == ForEach<Range<Int>, Int, Row> {
        content = ForEach(data, id: \.self, content: rowContent)
    }
    /// A selection is not shown (rows have no edit mode in the simulator).
    public init<V: Hashable>(selection: Binding<V?>, @ViewBuilder content: () -> Content) {
        _OIContext.note("list-selection", "List selection is not drawn in the simulator")
        self.content = content()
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
