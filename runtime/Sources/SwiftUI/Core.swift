// OpenIOS simulator runtime: a clean-room, API-compatible subset of SwiftUI.
// Written from public API knowledge only. A preview approximation, not iOS.
// Foundation and Observation are re-exported, as on Apple platforms, so a file
// that only says `import SwiftUI` still sees CGFloat, URL, Date, @Observable.
@_exported import Foundation
@_exported import Observation
import OpenIOSScenario

@MainActor @preconcurrency
public protocol View {
    associatedtype Body: View
    @ViewBuilder @MainActor var body: Body { get }
}

@MainActor @preconcurrency
public protocol Scene {
    associatedtype Body: Scene
    @SceneBuilder @MainActor var body: Body { get }
}

@MainActor @preconcurrency
public protocol App {
    associatedtype Body: Scene
    @SceneBuilder @MainActor var body: Body { get }
    init()
}

extension Never: View, Scene {
    public typealias Body = Never
    public var body: Never { return fatalError("Never has no body") }
}

extension App {
    public static func main() { _OIRuntime.run(Self.self) }  // MainActor via the protocol
}

@propertyWrapper
public struct State<Value>: DynamicProperty {
    /// Storage shared by every copy of the view struct. When the tree is rebuilt
    /// the fresh box forwards to the one kept for this view's identity.
    final class Box {
        var stored: Value
        var target: Box?
        var value: Value {
            get { target?.value ?? stored }
            set {
                if let target { target.value = newValue } else { stored = newValue }
            }
        }
        init(_ value: Value) { stored = value }
    }
    let box: Box
    public init(wrappedValue: Value) { box = Box(wrappedValue) }
    public init(initialValue: Value) { box = Box(initialValue) }
    public var wrappedValue: Value {
        get { box.value }
        nonmutating set {
            box.value = newValue
            _OIRuntime.invalidate()
        }
    }
    public var projectedValue: Binding<Value> {
        let box = self.box
        return Binding(get: { box.value }, set: { box.value = $0; _OIRuntime.invalidate() })
    }
}

@propertyWrapper
@dynamicMemberLookup
public struct Binding<Value> {
    let getter: () -> Value
    let setter: (Value) -> Void
    public init(get: @escaping () -> Value, set: @escaping (Value) -> Void) {
        getter = get
        setter = set
    }
    public init(projectedValue: Binding<Value>) { self = projectedValue }
    public static func constant(_ value: Value) -> Binding<Value> {
        Binding(get: { value }, set: { _ in })
    }
    public subscript<Subject>(dynamicMember keyPath: WritableKeyPath<Value, Subject>) -> Binding<Subject> {
        Binding<Subject>(
            get: { getter()[keyPath: keyPath] },
            set: { newValue in
                var whole = getter()
                whole[keyPath: keyPath] = newValue
                setter(whole)
            })
    }
    public var wrappedValue: Value {
        get { getter() }
        nonmutating set { setter(newValue) }
    }
    public var projectedValue: Binding<Value> { self }
}

// MARK: builders

@resultBuilder
public enum ViewBuilder {
    public static func buildBlock() -> EmptyView { EmptyView() }
    /// Partial blocks lift the usual limit of ten children.
    public static func buildPartialBlock<C: View>(first: C) -> C { first }
    public static func buildPartialBlock<A: View, B: View>(accumulated: A, next: B) -> TupleView<(A, B)> {
        TupleView((accumulated, next), [accumulated, next])
    }
    public static func buildLimitedAvailability<C: View>(_ c: C) -> C { c }
    public static func buildArray<C: View>(_ items: [C]) -> _ViewArray { _ViewArray(items: items) }
    public static func buildOptional<C: View>(_ c: C?) -> C? { c }
    public static func buildEither<T: View, F: View>(first: T) -> _ConditionalContent<T, F> { .init(first: first) }
    public static func buildEither<T: View, F: View>(second: F) -> _ConditionalContent<T, F> { .init(second: second) }
}

@resultBuilder
public enum SceneBuilder {
    public static func buildBlock<C: Scene>(_ c: C) -> C { c }
}

public struct _ViewArray: View, _Primitive {
    let items: [any View]
    public typealias Body = Never
    public var body: Never { fatalError() }
    func _nodes(_ env: _Env) -> [Node] { items.flatMap { _oiResolve($0, env) } }
}

public struct EmptyView: View, _Primitive {
    public init() {}
    public typealias Body = Never
    public var body: Never { fatalError() }
    func _nodes(_ env: _Env) -> [Node] { [] }
}

public struct TupleView<T>: View, _Primitive {
    let value: T
    let items: [any View]
    init(_ value: T, _ items: [any View]) { self.value = value; self.items = items }
    public typealias Body = Never
    public var body: Never { fatalError() }
    func _nodes(_ env: _Env) -> [Node] { items.flatMap { _oiResolve($0, env) } }
}

public struct _ConditionalContent<T: View, F: View>: View, _Primitive {
    let content: any View
    /// 0 for the `if` branch, 1 for `else`: each is its own identity.
    let arm: Int
    init(first: T) { content = first; arm = 0 }
    init(second: F) { content = second; arm = 1 }
    public typealias Body = Never
    public var body: Never { fatalError() }
    func _nodes(_ env: _Env) -> [Node] {
        _OIContext.branch(at: _OIContext.path, arm)
        return _OIContext.keyed("#a\(arm);") { _oiResolve(content, env) }
    }
}

extension Optional: View where Wrapped: View {
    public typealias Body = Never
    public var body: Never { fatalError() }
}

extension Optional: _Primitive where Wrapped: View {
    func _nodes(_ env: _Env) -> [Node] {
        switch self {
        case .some(let view): return _oiResolve(view, env)
        case .none: return []
        }
    }
}

public struct WindowGroup<Content: View>: Scene, _SceneContent {
    let content: Content
    public init(@ViewBuilder content: () -> Content) { self.content = content() }
    public typealias Body = Never
    public var body: Never { fatalError() }
    func _rootView() -> any View { _oiSimulatedRoot(content) }
}

/// Lets the scenario module ask for a new frame when a simulated service is
/// first used or a problem is reported. Installed on the first update.
func _oiInstallScenarioHook() {
    OpenIOSScenario.invalidateHook = { DispatchQueue.main.async { _OIRuntime.invalidate() } }
}

/// Hook for sibling runtime modules (SwiftData): ask for a new frame after
/// data changed outside `@State`. Not part of the SwiftUI API.
public func _OIInvalidate() { _OIRuntime.invalidate() }
