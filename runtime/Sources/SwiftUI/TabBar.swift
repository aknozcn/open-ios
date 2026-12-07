import Foundation

// TabView: the selected tab's content above a tab bar the engine draws
// (`Kind::TabView`). The selection is the state: a `selection:` binding, or a
// value kept here by the view's identity. Switching is a tap on a tab bar
// button. Only the selected tab is shown; the others are resolved too, so their
// @State stays alive. Approximations: no badge, no more-tab, no page dots.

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
        let key = "tabs:" + _OIContext.path
        // A tab's tag, else its position.
        func tag(_ i: Int) -> AnyHashable { tabs[i].tag ?? AnyHashable(i) }
        let current: AnyHashable? = selection.map { AnyHashable($0.wrappedValue) }
            ?? (_OIContext.memory[key] as? Int).map { AnyHashable($0) }
        let chosen = current.flatMap { current in tabs.indices.first { tag($0) == current } } ?? 0
        let page = tabs[chosen]
        if env.pageStyle { return [page] }
        var kids = [page]
        for (i, tab) in tabs.enumerated() {
            let value = tag(i)
            let label = Node(.chrome(.tabItem(title: tab.tabTitle ?? "", icon: tab.tabIcon, selected: i == chosen)))
            label.chromeTint = env.tint
            let binding = selection
            kids.append(Node(.button, [label], action: {
                if let binding {
                    if let typed = value.base as? SelectionValue { binding.wrappedValue = typed }
                } else {
                    _OIContext.memory[key] = i
                    _OIRuntime.invalidate()
                }
            }))
        }
        return [Node(.chrome(.tabView(selected: chosen)), kids)]
    }
}

extension TabView where SelectionValue == Int {
    public init(@ViewBuilder content: () -> Content) {
        selection = nil
        self.content = content()
    }
}

/// Views that hold other views, for finding the text and icon of a tab label.
protocol _OIViewList { var _oiViews: [any View] { get } }
extension TupleView: _OIViewList { var _oiViews: [any View] { items } }
extension _ViewArray: _OIViewList { var _oiViews: [any View] { items } }
extension _ConditionalContent: _OIViewList { var _oiViews: [any View] { [content] } }
protocol _OILabelLike { var _oiTitle: any View { get }; var _oiIcon: any View { get } }
extension Label: _OILabelLike {
    var _oiTitle: any View { title }
    var _oiIcon: any View { icon }
}

/// The title and the SF Symbol name in a `.tabItem` label: `Label`, `Text` and
/// `Image(systemName:)`, alone or listed.
@MainActor func _oiTabLabel(_ view: any View, _ out: inout (title: String?, icon: String?)) {
    if let text = view as? Text {
        if out.title == nil { out.title = text.content }
    } else if let image = view as? Image {
        if case .symbol(let name) = image.source, out.icon == nil { out.icon = name }
    } else if let label = view as? _OILabelLike {
        _oiTabLabel(label._oiTitle, &out)
        _oiTabLabel(label._oiIcon, &out)
    } else if let list = view as? _OIViewList {
        for item in list._oiViews { _oiTabLabel(item, &out) }
    }
}

extension Node {
    var isButton: Bool {
        if case .button = kind { return true }
        return false
    }
}

extension View {
    public func tabItem<V: View>(@ViewBuilder _ label: () -> V) -> some View {
        let item = label()
        return _EnvModified(content: self, apply: { $0 }, wrap: { nodes, env in
            var found: (title: String?, icon: String?) = (nil, nil)
            _oiTabLabel(item, &found)
            nodes.first?.tabTitle = found.title
            nodes.first?.tabIcon = found.icon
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
