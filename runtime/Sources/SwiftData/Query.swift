// `@Query` storage and the `.modelContainer(...)` modifiers. Preview
// approximation, not iOS.
import Foundation
import SwiftUI

/// What the `@Query` macro stores in `_name`; the macro's getter reads `wrappedValue`.
public struct Query<Element: PersistentModel, Result> {
    let descriptor: FetchDescriptor<Element>

    public init(_ descriptor: FetchDescriptor<Element>) { self.descriptor = descriptor }
}

extension Query where Result == [Element] {
    public init(filter: Predicate<Element>? = nil, sort: [SortDescriptor<Element>] = []) {
        self.init(FetchDescriptor(predicate: filter, sortBy: sort))
    }

    public init<Value: Comparable>(
        filter: Predicate<Element>? = nil, sort keyPath: KeyPath<Element, Value>, order: SortOrder = .forward
    ) {
        self.init(filter: filter, sort: [SortDescriptor(keyPath, order: order)])
    }

    public init<Value: Comparable>(
        filter: Predicate<Element>? = nil, sort keyPath: KeyPath<Element, Value?>, order: SortOrder = .forward
    ) {
        self.init(filter: filter, sort: [SortDescriptor(keyPath, order: order)])
    }

    /// Fetched fresh on every read, from the container the app installed.
    public var wrappedValue: [Element] {
        guard let context = ModelContainer._oiMain?.mainContext else { return [] }
        return (try? context.fetch(descriptor)) ?? []
    }
}

// MARK: container modifiers

public struct _OIContainerScene<Content: Scene>: Scene {
    let content: Content
    let container: ModelContainer
    public var body: Content {
        ModelContainer._oiMain = container
        return content
    }
}

public struct _OIContainerView<Content: View>: View {
    let content: Content
    let container: ModelContainer
    public var body: Content {
        ModelContainer._oiMain = container
        return content
    }
}

extension Scene {
    public func modelContainer(_ container: ModelContainer) -> some Scene {
        _OIContainerScene(content: self, container: container)
    }

    public func modelContainer(for types: any PersistentModel.Type..., inMemory: Bool = false) -> some Scene {
        _OIContainerScene(content: self, container: _oiContainer(types, inMemory))
    }
}

extension View {
    public func modelContainer(_ container: ModelContainer) -> some View {
        _OIContainerView(content: self, container: container)
    }

    public func modelContainer(for types: any PersistentModel.Type..., inMemory: Bool = false) -> some View {
        _OIContainerView(content: self, container: _oiContainer(types, inMemory))
    }
}

/// `modelContainer(for:)` runs again on every update; the store must not be
/// replaced each time, so one container is kept per schema.
nonisolated(unsafe) private var _oiContainers: [String: ModelContainer] = [:]

private func _oiContainer(_ types: [any PersistentModel.Type], _ inMemory: Bool) -> ModelContainer {
    let key = types.map { String(reflecting: $0) }.sorted().joined(separator: ",") + (inMemory ? "|mem" : "")
    if let kept = _oiContainers[key] { return kept }
    let container = ModelContainer(schema: Schema(types), configurations: [ModelConfiguration(isStoredInMemoryOnly: inMemory)])
    _oiContainers[key] = container
    return container
}

// MARK: environment

private struct ModelContextKey: EnvironmentKey {
    /// The installed container's main context; before any `.modelContainer(...)`
    /// an empty in-memory one (the app would crash on iOS here).
    static var defaultValue: ModelContext {
        if let main = ModelContainer._oiMain?.mainContext { return main }
        return ModelContext(ModelContainer(schema: Schema([]), configurations: [ModelConfiguration(isStoredInMemoryOnly: true)]))
    }
}

extension EnvironmentValues {
    public var modelContext: ModelContext {
        get { self[ModelContextKey.self] }
        set { self[ModelContextKey.self] = newValue }
    }
}
