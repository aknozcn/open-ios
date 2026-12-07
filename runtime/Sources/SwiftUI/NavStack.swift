import Foundation

// NavigationStack: the state machine of the page stack. The engine draws the
// navigation bar (`Kind::NavPage`); this file decides which page is shown.
//
// Only the top page is drawn. The pages below it are resolved too (so their
// `navigationDestination` registrations and their @State stay alive) but their
// nodes are dropped. A stack is a list of entries: values (resolved through the
// `navigationDestination(for:)` registered by the pages) and views (from
// `NavigationLink(destination:)`). With a `path:` binding the values live in
// the binding, and views pushed on top of them are kept here.
//
// Approximations: no push or pop animation, no swipe-back gesture, no
// large-title collapse while scrolling; the stack itself is not kept when the
// app is rebuilt for a live reload (only a bound `path` is).

/// What one page of the stack collects while its content is resolved.
final class _PageMeta {
    var title: String?
    /// `nil` = automatic (large).
    var large: Bool?
    var leading: [Node] = []
    var trailing: [Node] = []
    var backHidden = false
    /// `navigationDestination(isPresented:)` that is on.
    var presented: [(binding: Binding<Bool>, build: () -> any View)] = []
}

enum _NavEntry {
    case value(AnyHashable)
    case view(serial: Int, build: () -> any View)
}

/// The part of a stack that survives between frames.
final class _NavState {
    /// Entries pushed here: views, and values when there is no `path:` binding.
    /// `anchor` is the length of the bound path when the entry was pushed.
    var pushed: [(entry: _NavEntry, anchor: Int)] = []
    var serial = 0
}

/// A `path:` binding, whatever its type.
struct _NavPathBridge {
    let count: () -> Int
    let value: (Int) -> AnyHashable
    let append: (AnyHashable) -> Void
    let removeLast: () -> Void
}

enum _NavStore {
    nonisolated(unsafe) static var states: [String: _NavState] = [:]
    static func state(for path: String) -> _NavState {
        if let state = states[path] { return state }
        let state = _NavState()
        states[path] = state
        return state
    }
}

/// The stack being resolved; links and modifiers inside talk to it.
enum _NavCtx {
    nonisolated(unsafe) static var current: _NavContext?
}

@MainActor
final class _NavContext {
    let state: _NavState
    let bridge: _NavPathBridge?
    let path: String
    var destinations: [ObjectIdentifier: (Any) -> (any View)?] = [:]
    var meta = _PageMeta()
    /// How many of the entries of the last frame came from `isPresented`
    /// bindings (they sit on top of everything else).
    var virtual: [Binding<Bool>] = []

    init(state: _NavState, bridge: _NavPathBridge?, path: String) {
        self.state = state
        self.bridge = bridge
        self.path = path
    }

    /// The pushed entries from the first page up, without `isPresented` ones.
    func entries() -> [_NavEntry] {
        guard let bridge else { return state.pushed.map { $0.entry } }
        let count = bridge.count()
        state.pushed.removeAll { $0.anchor > count }
        return (0..<count).map { _NavEntry.value(bridge.value($0)) } + state.pushed.map { $0.entry }
    }

    func push(_ value: AnyHashable) {
        if let bridge { bridge.append(value) } else { state.pushed.append((.value(value), 0)) }
        _OIRuntime.invalidate()
    }

    func push(view build: @escaping () -> any View) {
        state.serial += 1
        state.pushed.append((.view(serial: state.serial, build: build), bridge?.count() ?? 0))
        _OIRuntime.invalidate()
    }

    /// Pops pages until `length` pushed pages are left (the root is not counted).
    func pop(toLength length: Int) {
        while entries().count + virtual.count > length {
            if let last = virtual.popLast() {
                last.wrappedValue = false
            } else if !state.pushed.isEmpty {
                state.pushed.removeLast()
            } else if let bridge, bridge.count() > 0 {
                bridge.removeLast()
            } else {
                break
            }
        }
        _OIContext.drop(prefix: path + "#pg\(length + 1)")
        _OIRuntime.invalidate()
    }

    func register(_ type: ObjectIdentifier, _ build: @escaping (Any) -> (any View)?) {
        destinations[type] = build
    }
}

public struct NavigationStack<Root: View>: View, _Primitive {
    let root: Root
    let bridge: _NavPathBridge?

    public init(@ViewBuilder root: () -> Root) {
        self.root = root()
        bridge = nil
    }
    public init<D: MutableCollection & RandomAccessCollection & RangeReplaceableCollection>(
        path: Binding<D>, @ViewBuilder root: () -> Root
    ) where D.Element: Hashable {
        self.root = root()
        bridge = _NavPathBridge(
            count: { path.wrappedValue.count },
            value: { i in
                let items = path.wrappedValue
                return AnyHashable(items[items.index(items.startIndex, offsetBy: i)])
            },
            append: { value in
                if let element = value.base as? D.Element { path.wrappedValue.append(element) }
            },
            removeLast: { if !path.wrappedValue.isEmpty { path.wrappedValue.removeLast() } })
    }
    public init(path: Binding<NavigationPath>, @ViewBuilder root: () -> Root) {
        self.root = root()
        bridge = _NavPathBridge(
            count: { path.wrappedValue.count },
            value: { path.wrappedValue.items[$0] },
            append: { value in
                var copy = path.wrappedValue
                copy.items.append(value)
                path.wrappedValue = copy
            },
            removeLast: {
                var copy = path.wrappedValue
                copy.removeLast()
                path.wrappedValue = copy
            })
    }
    public typealias Body = Never
    public var body: Never { fatalError() }

    func _nodes(_ env: _Env) -> [Node] {
        let path = _OIContext.path
        let ctx = _NavContext(state: _NavStore.state(for: path), bridge: bridge, path: path)
        let saved = _NavCtx.current
        _NavCtx.current = ctx
        defer { _NavCtx.current = saved }

        var titles: [String?] = []
        var shown: (nodes: [Node], meta: _PageMeta) = ([], _PageMeta())
        var index = 0
        let stored = ctx.entries()

        func resolve(_ view: any View, _ suffix: String) {
            let meta = _PageMeta()
            ctx.meta = meta
            var inner = env
            let depth = index
            if depth > 0 { inner.values.dismiss = DismissAction { ctx.pop(toLength: depth - 1) } }
            let nodes = _OIContext.keyed(suffix) { _oiResolve(view, inner) }
            titles.append(meta.title)
            shown = (nodes, meta)
        }

        resolve(root, "#pg0;")
        for entry in stored {
            index += 1
            switch entry {
            case .value(let value):
                if let build = ctx.destinations[ObjectIdentifier(type(of: value.base))],
                    let view = build(value.base)
                {
                    resolve(view, "#pg\(index);")
                } else {
                    _OIContext.note(
                        "navigation", "no navigationDestination(for: \(type(of: value.base)).self) is registered")
                    titles.append(nil)
                    let missing = Node(.fill(RGBA(r: 0, g: 0, b: 0, a: 0), radius: 0))
                    missing.placeholder = "navigationDestination(for: \(type(of: value.base)).self)"
                    shown = ([missing], _PageMeta())
                }
            case .view(let serial, let build):
                resolve(build(), "#pg\(index);v\(serial);")
            }
        }
        // `navigationDestination(isPresented:)` pages open on top of the others.
        ctx.virtual = []
        var guardCount = 0
        while let next = shown.meta.presented.first, guardCount < 16 {
            guardCount += 1
            index += 1
            ctx.virtual.append(next.binding)
            resolve(next.build(), "#pg\(index);b;")
        }

        let meta = shown.meta
        var leading: [Node] = []
        if index > 0 && !meta.backHidden {
            let previous = titles.count >= 2 ? titles[titles.count - 2] : nil
            let label = Node(.chrome(.navBack(label: previous ?? "Back")))
            label.chromeTint = env.tint
            let depth = index
            leading.append(Node(.button, [label], action: { ctx.pop(toLength: depth - 1) }))
        }
        leading += meta.leading
        var kids = [_oiGroup(shown.nodes)]
        if !leading.isEmpty { kids.append(Node(.stack(vertical: false, spacing: 8, cross: 0.5), leading)) }
        if !meta.trailing.isEmpty { kids.append(Node(.stack(vertical: false, spacing: 12, cross: 0.5), meta.trailing)) }
        let large = meta.title != nil && (meta.large ?? true)
        let page = Node(
            .chrome(.navPage(title: meta.title, large: large, leading: !leading.isEmpty, trailing: !meta.trailing.isEmpty)),
            kids)
        return [page]
    }
}

public struct NavigationLink<Label: View, Destination: View>: View, _Primitive {
    enum Target {
        case view(() -> any View)
        case value(AnyHashable?)
    }
    let label: Label
    let target: Target

    public init(destination: Destination, @ViewBuilder label: () -> Label) {
        self.label = label()
        target = .view({ destination })
    }
    public init(@ViewBuilder destination: () -> Destination, @ViewBuilder label: () -> Label) {
        self.label = label()
        let built = destination()
        target = .view({ built })
    }
    public typealias Body = Never
    public var body: Never { fatalError() }

    func _nodes(_ env: _Env) -> [Node] {
        // Like a button, the label takes the tint.
        var inner = env
        if !env.colorSet { inner.color = env.tintColor }
        let parts = _oiResolve(label, inner)
        guard let ctx = _NavCtx.current else {
            _OIContext.note("navigation", "NavigationLink outside a NavigationStack does nothing")
            return [Node(.button, [_oiGroup(parts)], action: {})]
        }
        let target = self.target
        let enabled = env.enabled
        let action: () -> Void = {
            guard enabled else { return }
            switch target {
            case .view(let build): ctx.push(view: build)
            case .value(let value): if let value { ctx.push(value) }
            }
        }
        return [Node(.button, [_oiGroup(parts)], action: action)]
    }
}

extension NavigationLink where Label == Text {
    public init(_ titleKey: LocalizedStringKey, destination: Destination) {
        self.init(destination: destination) { Text(titleKey) }
    }
    public init(_ titleKey: LocalizedStringKey, @ViewBuilder destination: () -> Destination) {
        self.init(destination: destination) { Text(titleKey) }
    }
    public init<S: StringProtocol>(_ title: S, destination: Destination) {
        self.init(destination: destination) { Text(title) }
    }
    public init<S: StringProtocol>(_ title: S, @ViewBuilder destination: () -> Destination) {
        self.init(destination: destination) { Text(title) }
    }
}

extension NavigationLink where Destination == Never {
    public init<V: Hashable>(value: V?, @ViewBuilder label: () -> Label) {
        self.label = label()
        target = .value(value.map { AnyHashable($0) })
    }
}
extension NavigationLink where Label == Text, Destination == Never {
    public init<V: Hashable>(_ title: LocalizedStringKey, value: V?) {
        label = Text(title)
        target = .value(value.map { AnyHashable($0) })
    }
    public init<S: StringProtocol, V: Hashable>(_ title: S, value: V?) {
        label = Text(title)
        target = .value(value.map { AnyHashable($0) })
    }
}

extension View {
    public func navigationTitle(_ title: LocalizedStringKey) -> some View { _title(title.value) }
    public func navigationTitle<S: StringProtocol>(_ title: S) -> some View { _title(String(title)) }
    func _title(_ title: String) -> some View {
        _EnvModified(content: self, apply: { $0 }, wrap: { nodes, _ in
            _NavCtx.current?.meta.title = title
            return nodes
        })
    }
    public func navigationBarTitleDisplayMode(_ mode: TitleDisplayMode) -> some View {
        _EnvModified(content: self, apply: { $0 }, wrap: { nodes, _ in
            _NavCtx.current?.meta.large = mode == .large || mode == .automatic
            return nodes
        })
    }
    public func navigationBarBackButtonHidden(_ hidden: Bool = true) -> some View {
        _EnvModified(content: self, apply: { $0 }, wrap: { nodes, _ in
            _NavCtx.current?.meta.backHidden = hidden
            return nodes
        })
    }
    public func toolbar<C: ToolbarContent>(@ToolbarContentBuilder content: () -> C) -> some View {
        let toolbar = content()
        return _EnvModified(content: self, apply: { $0 }, wrap: { nodes, env in
            guard let ctx = _NavCtx.current else { return nodes }
            for item in (toolbar as? _OIToolbarSource)?._oiItems(env) ?? [] {
                if item.leading { ctx.meta.leading += item.nodes } else { ctx.meta.trailing += item.nodes }
            }
            return nodes
        })
    }
    public func navigationDestination<D: Hashable, C: View>(
        for data: D.Type, @ViewBuilder destination: @escaping (D) -> C
    ) -> some View {
        _EnvModified(content: self, apply: { $0 }, wrap: { nodes, _ in
            _NavCtx.current?.register(ObjectIdentifier(D.self)) { value in
                (value as? D).map { destination($0) as any View }
            }
            return nodes
        })
    }
    public func navigationDestination<C: View>(
        isPresented: Binding<Bool>, @ViewBuilder destination: () -> C
    ) -> some View {
        let built = destination()
        return _EnvModified(content: self, apply: { $0 }, wrap: { nodes, _ in
            if isPresented.wrappedValue { _NavCtx.current?.meta.presented.append((isPresented, { built })) }
            return nodes
        })
    }
}
