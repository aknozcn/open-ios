import COpenIOSHost
import Foundation

// Environment, state identity, lifecycle and the dynamic property wrappers.
//
// Approximations: a view's @State is kept by its position in the view tree
// (index path plus type), not by Apple's structural identity; storage of views
// that disappear is never freed; @Environment is bound when the owning view
// is resolved, so values changed later are not seen by stored closures.

// MARK: resolution context

/// Where the resolver currently is. Main thread only.
enum _OIContext {
    nonisolated(unsafe) static var env = _Env()
    nonisolated(unsafe) static var path = ""
    nonisolated(unsafe) static var counters: [Int] = [0]
    /// Persistent @State boxes by view identity.
    nonisolated(unsafe) static var store: [String: [AnyObject]] = [:]
    /// The property label of each box in `store` (for the restart snapshot).
    nonisolated(unsafe) static var storeLabels: [String: [String]] = [:]
    /// One-shot markers (onAppear, task) and remembered values (onChange).
    nonisolated(unsafe) static var once: Set<String> = []
    nonisolated(unsafe) static var memory: [String: Any] = [:]
    /// Work to run after the frame is submitted.
    nonisolated(unsafe) static var after: [() -> Void] = []
    /// Diagnostics, in first-seen order: "kind|detail".
    nonisolated(unsafe) static var notes: [String] = []
    /// Nodes created so far at each path in this pass (see `nodeKey`).
    nonisolated(unsafe) static var nodeCounts: [String: Int] = [:]
    /// The branch or the keys last seen under a path, to drop the state of
    /// what disappeared.
    nonisolated(unsafe) static var lastArm: [String: Int] = [:]
    nonisolated(unsafe) static var lastKeys: [String: [String]] = [:]
    /// View types that have no dynamic properties (found once by `Mirror`).
    nonisolated(unsafe) static var plainTypes: Set<ObjectIdentifier> = []

    /// The identity of the next node created at the current path: the path
    /// of the view that creates it plus how many nodes it made before.
    static func nodeKey() -> String {
        let n = nodeCounts[path, default: 0]
        nodeCounts[path] = n + 1
        return path + "#n\(n)"
    }

    /// Runs `body` one level down under a path suffix, with fresh child counters
    /// so the children's identity does not depend on their siblings' order.
    static func keyed<T>(_ suffix: String, _ body: () -> T) -> T {
        let saved = path
        path += suffix
        counters.append(0)
        defer {
            counters.removeLast()
            path = saved
        }
        return body()
    }

    /// Forgets the state and one-shot markers of every view under `prefix`.
    static func drop(prefix: String) {
        store = store.filter { !$0.key.hasPrefix(prefix) }
        storeLabels = storeLabels.filter { !$0.key.hasPrefix(prefix) }
        once = once.filter { !$0.hasPrefix(prefix) }
        memory = memory.filter { !$0.key.hasPrefix(prefix) }
    }

    /// Records which branch of a conditional is shown at `at`; the other
    /// branch loses its state when the branch changes.
    static func branch(at: String, _ arm: Int) {
        if let last = lastArm[at], last != arm { drop(prefix: at + "#a\(last);") }
        lastArm[at] = arm
    }

    /// Records the keys shown under `at` (ForEach ids, `.id`); the state of keys
    /// that are gone is dropped.
    static func keys(at: String, _ keys: [String]) {
        if let last = lastKeys[at] {
            let now = Set(keys)
            for key in last where !now.contains(key) { drop(prefix: at + "#id:" + key + ";") }
        }
        lastKeys[at] = keys
    }

    struct Saved {
        let env: _Env
        let path: String
    }

    static func enter(_ env: _Env, _ view: Any) -> Saved {
        let saved = Saved(env: self.env, path: path)
        let index = counters[counters.count - 1]
        counters[counters.count - 1] = index + 1
        counters.append(0)
        path += "/\(index).\(_OIState.typeTag(type(of: view)))"
        self.env = env
        return saved
    }

    static func leave(_ saved: Saved) {
        counters.removeLast()
        env = saved.env
        path = saved.path
    }

    /// Runs `body` as if the resolver were at `path` with `env` (lazy builders).
    static func scoped<T>(path: String, env: _Env, _ body: () -> T) -> T {
        let saved = Saved(env: self.env, path: self.path)
        let savedCounters = counters
        self.path = path
        self.env = env
        counters = [0]
        defer {
            self.env = saved.env
            self.path = saved.path
            counters = savedCounters
        }
        return body()
    }

    static func note(_ kind: String, _ detail: String) {
        let line = "\(kind)|\(detail)"
        guard !notes.contains(line) else { return }
        notes.append(line)
        FileHandle.standardError.write(Data("note: \(kind): \(detail)\n".utf8))
        // Under `openios live` the window process lists it too.
        if let host = _OIRuntime.host {
            let bytes = Array(line.utf8)
            _ = bytes.withUnsafeBufferPointer { oi_host_note(host, $0.baseAddress, $0.count) }
        }
    }

    /// Re-links @State boxes and binds @Environment values of a freshly built view.
    static func adoptState(_ view: Any) {
        // Whether a view type has dynamic properties is a property of the type:
        // look once, then skip the reflection.
        let type = ObjectIdentifier(Swift.type(of: view))
        if plainTypes.contains(type) { return }
        var boxes = store[path] ?? []
        var labels = storeLabels[path] ?? []
        var index = 0
        var touched = false
        var found = false
        for child in Mirror(reflecting: view).children {
            if let bindable = child.value as? _OIEnvironmentBindable {
                bindable._oiBind(env.values)
                found = true
            }
            guard let stateful = child.value as? _OIStateful else { continue }
            let existing = index < boxes.count ? boxes[index] : nil
            let adopted = stateful._oiAdopt(existing)
            if index < boxes.count {
                boxes[index] = adopted
            } else {
                boxes.append(adopted)
                labels.append(child.label ?? "")
                // A value saved before the restart goes back into the new box.
                _OIState.claim(path: path, label: child.label ?? "", box: adopted)
            }
            index += 1
            touched = true
            found = true
        }
        if touched {
            store[path] = boxes
            storeLabels[path] = labels
        } else if !found {
            plainTypes.insert(type)
        }
    }
}

protocol _OIStateful { func _oiAdopt(_ existing: AnyObject?) -> AnyObject }
protocol _OIEnvironmentBindable { func _oiBind(_ values: EnvironmentValues) }

extension State: _OIStateful {
    func _oiAdopt(_ existing: AnyObject?) -> AnyObject {
        if let existing = existing as? Box, existing !== box {
            box.target = existing
            return existing
        }
        return box
    }
}

// MARK: environment

public protocol EnvironmentKey {
    associatedtype Value
    static var defaultValue: Value { get }
}

public struct EnvironmentValues {
    var storage: [ObjectIdentifier: Any] = [:]
    var objects: [ObjectIdentifier: AnyObject] = [:]
    public init() {}
    public subscript<K: EnvironmentKey>(key: K.Type) -> K.Value {
        get { (storage[ObjectIdentifier(key)] as? K.Value) ?? K.defaultValue }
        set { storage[ObjectIdentifier(key)] = newValue }
    }
}

public enum ColorScheme: Equatable, Hashable, CaseIterable { case light, dark }
public enum ScenePhase: Equatable, Hashable { case background, inactive, active }
public enum LayoutDirection: Equatable, Hashable { case leftToRight, rightToLeft }
public enum UserInterfaceSizeClass: Equatable, Hashable { case compact, regular }

public struct DismissAction {
    let handler: () -> Void
    public init() { handler = {} }
    init(_ handler: @escaping () -> Void) { self.handler = handler }
    public func callAsFunction() { handler() }
}

public struct OpenURLAction {
    public enum Result { case handled, discarded, systemAction }
    public init() {}
    public func callAsFunction(_ url: URL) {
        _OIContext.note("link", "open \(url.absoluteString) is not performed in the simulator")
    }
}

private struct ColorSchemeKey: EnvironmentKey { static var defaultValue: ColorScheme { .light } }
private struct ScenePhaseKey: EnvironmentKey { static var defaultValue: ScenePhase { .active } }
private struct DismissKey: EnvironmentKey { static var defaultValue: DismissAction { DismissAction() } }
private struct LocaleKey: EnvironmentKey { static var defaultValue: Locale { Locale.current } }
private struct OpenURLKey: EnvironmentKey { static var defaultValue: OpenURLAction { OpenURLAction() } }
private struct EnabledKey: EnvironmentKey { static var defaultValue: Bool { true } }
private struct ScaleKey: EnvironmentKey { static var defaultValue: CGFloat { 3 } }
private struct DirectionKey: EnvironmentKey { static var defaultValue: LayoutDirection { .leftToRight } }
private struct SizeClassKey: EnvironmentKey { static var defaultValue: UserInterfaceSizeClass? { .compact } }
private struct BoolKey: EnvironmentKey { static var defaultValue: Bool { false } }

extension EnvironmentValues {
    public var colorScheme: ColorScheme {
        get { self[ColorSchemeKey.self] }
        set { self[ColorSchemeKey.self] = newValue }
    }
    public var scenePhase: ScenePhase {
        get { self[ScenePhaseKey.self] }
        set { self[ScenePhaseKey.self] = newValue }
    }
    public var dismiss: DismissAction {
        get { self[DismissKey.self] }
        set { self[DismissKey.self] = newValue }
    }
    public var locale: Locale {
        get { self[LocaleKey.self] }
        set { self[LocaleKey.self] = newValue }
    }
    public var openURL: OpenURLAction {
        get { self[OpenURLKey.self] }
        set { self[OpenURLKey.self] = newValue }
    }
    public var isEnabled: Bool {
        get { self[EnabledKey.self] }
        set { self[EnabledKey.self] = newValue }
    }
    public var displayScale: CGFloat {
        get { self[ScaleKey.self] }
        set { self[ScaleKey.self] = newValue }
    }
    public var layoutDirection: LayoutDirection {
        get { self[DirectionKey.self] }
        set { self[DirectionKey.self] = newValue }
    }
    public var horizontalSizeClass: UserInterfaceSizeClass? {
        get { self[SizeClassKey.self] }
        set { self[SizeClassKey.self] = newValue }
    }
    public var verticalSizeClass: UserInterfaceSizeClass? {
        get { self[SizeClassKey.self] }
        set { self[SizeClassKey.self] = newValue }
    }
}

public protocol DynamicProperty {}

@propertyWrapper
public struct Environment<Value>: DynamicProperty, _OIEnvironmentBindable {
    final class Bound { var values: EnvironmentValues? }
    let read: (EnvironmentValues) -> Value
    let bound = Bound()
    public init(_ keyPath: KeyPath<EnvironmentValues, Value>) {
        read = { $0[keyPath: keyPath] }
    }
    public init(_ objectType: Value.Type) where Value: AnyObject & Observable {
        read = { values in
            guard let object = values.objects[ObjectIdentifier(objectType)] as? Value else {
                fatalError("No \(objectType) in the environment; add .environment(_:) above this view")
            }
            return object
        }
    }
    public init<T: AnyObject & Observable>(_ objectType: T.Type) where Value == T? {
        read = { values in values.objects[ObjectIdentifier(objectType)] as? T }
    }
    func _oiBind(_ values: EnvironmentValues) { bound.values = values }
    public var wrappedValue: Value { read(bound.values ?? _OIContext.env.values) }
}

// MARK: Bindable, AppStorage, AnyView

@dynamicMemberLookup
@propertyWrapper
public struct Bindable<Value: AnyObject> {
    public var wrappedValue: Value
    public init(wrappedValue: Value) { self.wrappedValue = wrappedValue }
    public init(_ wrappedValue: Value) { self.wrappedValue = wrappedValue }
    public var projectedValue: Bindable<Value> { self }
    public subscript<Subject>(dynamicMember keyPath: ReferenceWritableKeyPath<Value, Subject>) -> Binding<Subject> {
        let object = wrappedValue
        return Binding(
            get: { object[keyPath: keyPath] },
            set: { object[keyPath: keyPath] = $0; _OIRuntime.invalidate() })
    }
}

@propertyWrapper
public struct AppStorage<Value>: DynamicProperty {
    let key: String
    let fallback: Value
    let store: UserDefaults
    let read: (UserDefaults, String) -> Value?
    let write: (UserDefaults, String, Value) -> Void
    public var wrappedValue: Value {
        get { read(store, key) ?? fallback }
        nonmutating set {
            write(store, key, newValue)
            _OIRuntime.invalidate()
        }
    }
    public var projectedValue: Binding<Value> {
        Binding(get: { wrappedValue }, set: { wrappedValue = $0 })
    }
    init(
        _ key: String, _ fallback: Value, _ store: UserDefaults?,
        read: @escaping (UserDefaults, String) -> Value?,
        write: @escaping (UserDefaults, String, Value) -> Void
    ) {
        self.key = key
        self.fallback = fallback
        self.store = store ?? .standard
        self.read = read
        self.write = write
    }
}

extension AppStorage {
    public init(wrappedValue: Bool, _ key: String, store: UserDefaults? = nil) where Value == Bool {
        self.init(key, wrappedValue, store, read: { $0.object(forKey: $1) as? Bool }, write: { $0.set($2, forKey: $1) })
    }
    public init(wrappedValue: Int, _ key: String, store: UserDefaults? = nil) where Value == Int {
        self.init(key, wrappedValue, store, read: { $0.object(forKey: $1) as? Int }, write: { $0.set($2, forKey: $1) })
    }
    public init(wrappedValue: Double, _ key: String, store: UserDefaults? = nil) where Value == Double {
        self.init(key, wrappedValue, store, read: { $0.object(forKey: $1) as? Double }, write: { $0.set($2, forKey: $1) })
    }
    public init(wrappedValue: String, _ key: String, store: UserDefaults? = nil) where Value == String {
        self.init(key, wrappedValue, store, read: { $0.string(forKey: $1) }, write: { $0.set($2, forKey: $1) })
    }
    public init(wrappedValue: Data, _ key: String, store: UserDefaults? = nil) where Value == Data {
        self.init(key, wrappedValue, store, read: { $0.data(forKey: $1) }, write: { $0.set($2, forKey: $1) })
    }
    public init(wrappedValue: Value, _ key: String, store: UserDefaults? = nil)
    where Value: RawRepresentable, Value.RawValue == String {
        self.init(key, wrappedValue, store,
                  read: { d, k in d.string(forKey: k).flatMap(Value.init(rawValue:)) },
                  write: { $0.set($2.rawValue, forKey: $1) })
    }
    public init(wrappedValue: Value, _ key: String, store: UserDefaults? = nil)
    where Value: RawRepresentable, Value.RawValue == Int {
        self.init(key, wrappedValue, store,
                  read: { d, k in (d.object(forKey: k) as? Int).flatMap(Value.init(rawValue:)) },
                  write: { $0.set($2.rawValue, forKey: $1) })
    }
}

public struct AnyView: View, _Primitive {
    let content: any View
    public init<V: View>(_ view: V) { content = view }
    public init<V: View>(erasing view: V) { content = view }
    public typealias Body = Never
    public var body: Never { fatalError() }
    func _nodes(_ env: _Env) -> [Node] { _oiResolve(content, env) }
}

// MARK: environment modifiers

extension View {
    public func environment<V>(_ keyPath: WritableKeyPath<EnvironmentValues, V>, _ value: V) -> some View {
        _Modified(content: self, apply: { env in
            var env = env
            env.values[keyPath: keyPath] = value
            return env
        }, wrap: nil)
    }

    public func environment<T: AnyObject & Observable>(_ object: T?) -> some View {
        _Modified(content: self, apply: { env in
            var env = env
            if let object { env.values.objects[ObjectIdentifier(T.self)] = object }
            return env
        }, wrap: nil)
    }

    public func preferredColorScheme(_ scheme: ColorScheme?) -> some View {
        _Modified(content: self, apply: { env in
            var env = env
            if let scheme { env.values.colorScheme = scheme }
            return env
        }, wrap: nil)
    }

    public func disabled(_ disabled: Bool) -> some View {
        _Modified(content: self, apply: { env in
            var env = env
            if disabled { env.enabled = false; env.values.isEnabled = false }
            return env
        }, wrap: { nodes in
            disabled ? nodes.map { Node(.layer(back: false), [$0]) } : nodes
        })
    }

    public func tint(_ color: Color?) -> some View {
        _EnvModified(content: self, apply: { env in
            var env = env
            if let color { env.tint = color.resolved(env) }
            return env
        }, wrap: { nodes, _ in nodes })
    }

    public func buttonStyle<S: ButtonStyle>(_ style: S) -> some View {
        _Modified(content: self, apply: { env in
            var env = env
            env.buttonStyle = style
            return env
        }, wrap: nil)
    }

    /// Changes the identity of the view (and so restarts its state).
    public func id<ID: Hashable>(_ id: ID) -> some View {
        _IDView(content: self, key: "\(id)")
    }
}

struct _IDView<Content: View>: View, _Primitive {
    let content: Content
    let key: String
    typealias Body = Never
    var body: Never { fatalError() }
    func _nodes(_ env: _Env) -> [Node] {
        _OIContext.keys(at: _OIContext.path, [key])
        return _OIContext.keyed("#id:" + key + ";") { _oiResolve(content, env) }
    }
}

// MARK: lifecycle

extension View {
    public func onAppear(perform action: (() -> Void)? = nil) -> some View {
        _EnvModified(content: self, apply: { $0 }, wrap: { nodes, _ in
            let key = _OIContext.path + "#appear"
            if let action, !_OIContext.once.contains(key) {
                _OIContext.once.insert(key)
                _OIContext.after.append(action)
            }
            return nodes
        })
    }

    public func onDisappear(perform action: (() -> Void)? = nil) -> some View { self }

    public func task(
        priority: TaskPriority = .userInitiated, _ action: @escaping @Sendable () async -> Void
    ) -> some View {
        _EnvModified(content: self, apply: { $0 }, wrap: { nodes, _ in
            let key = _OIContext.path + "#task"
            if !_OIContext.once.contains(key) {
                _OIContext.once.insert(key)
                _OIContext.after.append { Task(priority: priority) { await action() } }
            }
            return nodes
        })
    }

    public func task<ID: Equatable>(
        id: ID, priority: TaskPriority = .userInitiated, _ action: @escaping @Sendable () async -> Void
    ) -> some View {
        _EnvModified(content: self, apply: { $0 }, wrap: { nodes, _ in
            let key = _OIContext.path + "#taskid"
            if (_OIContext.memory[key] as? ID) != id {
                _OIContext.memory[key] = id
                _OIContext.after.append { Task(priority: priority) { await action() } }
            }
            return nodes
        })
    }

    public func onChange<V: Equatable>(
        of value: V, initial: Bool = false, _ action: @escaping (V, V) -> Void
    ) -> some View {
        _EnvModified(content: self, apply: { $0 }, wrap: { nodes, _ in
            let key = _OIContext.path + "#change"
            if let old = _OIContext.memory[key] as? V {
                if old != value { _OIContext.after.append { action(old, value) } }
            } else if initial {
                _OIContext.after.append { action(value, value) }
            }
            _OIContext.memory[key] = value
            return nodes
        })
    }

    public func onChange<V: Equatable>(of value: V, initial: Bool = false, _ action: @escaping () -> Void) -> some View {
        onChange(of: value, initial: initial) { _, _ in action() }
    }

    public func onOpenURL(perform action: @escaping (URL) -> Void) -> some View { self }
}
