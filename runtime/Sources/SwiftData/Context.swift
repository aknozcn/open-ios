// ModelContainer / ModelContext over an in-memory object store.
// Nothing is written to disk, whatever the configuration says. Preview
// approximation, not iOS.
import Foundation
import SwiftUI

public struct FetchDescriptor<T: PersistentModel> {
    public var predicate: Predicate<T>?
    public var sortBy: [SortDescriptor<T>]
    public var fetchLimit: Int?
    public var fetchOffset: Int?
    public var includePendingChanges: Bool = true
    public var propertiesToFetch: [PartialKeyPath<T>] = []
    public var relationshipKeyPathsForPrefetching: [PartialKeyPath<T>] = []

    public init(predicate: Predicate<T>? = nil, sortBy: [SortDescriptor<T>] = []) {
        self.predicate = predicate
        self.sortBy = sortBy
    }
}

public final class ModelContainer: @unchecked Sendable {
    /// The container a `.modelContainer(...)` modifier installed last; `@Query` reads it.
    nonisolated(unsafe) static var _oiMain: ModelContainer?

    public let schema: Schema
    public let configurations: [ModelConfiguration]
    /// Saved models in insertion order.
    var stored: [any PersistentModel] = []
    /// Property values as of the last save, for `rollback()`.
    var snapshots: [PersistentIdentifier: [AnyKeyPath: Any]] = [:]
    private var main: ModelContext?

    init(schema: Schema, configurations: [ModelConfiguration]) {
        self.schema = schema
        self.configurations = configurations
        // Under `openios live` the saved models of the last run come back.
        _OIStore.load(into: self)
    }

    public convenience init(for schema: Schema, configurations: [ModelConfiguration]) throws {
        self.init(schema: schema, configurations: configurations)
    }

    public convenience init(for schema: Schema, configurations: ModelConfiguration...) throws {
        try self.init(for: schema, configurations: configurations)
    }

    public convenience init(for types: any PersistentModel.Type..., configurations: ModelConfiguration...) throws {
        try self.init(for: Schema(types), configurations: configurations)
    }

    public var mainContext: ModelContext {
        if let main { return main }
        let context = ModelContext(self)
        main = context
        return context
    }

    public func erase() {
        stored = []
        snapshots = [:]
        _OIStore.save(self)
    }
}

public final class ModelContext: @unchecked Sendable {
    public let container: ModelContainer
    public var autosaveEnabled = true
    private(set) var pendingInserts: [any PersistentModel] = []
    private(set) var pendingDeletes: [any PersistentModel] = []
    private var changed: [PersistentIdentifier] = []

    public init(_ container: ModelContainer) { self.container = container }

    public var hasChanges: Bool {
        !pendingInserts.isEmpty || !pendingDeletes.isEmpty || !changed.isEmpty
    }
    public var insertedModelsArray: [any PersistentModel] { pendingInserts }
    public var deletedModelsArray: [any PersistentModel] { pendingDeletes }
    public var changedModelsArray: [any PersistentModel] {
        container.stored.filter { changed.contains($0.persistentModelID) }
    }

    // MARK: edit

    /// Inserts `model` and everything it points at.
    public func insert<T: PersistentModel>(_ model: T) {
        var queue: [any PersistentModel] = [model]
        while let next = queue.popLast() {
            if knows(next) { continue }
            next._oiBacking._oiContext = self
            pendingInserts.append(next)
            queue.append(contentsOf: next._oiRelated().map(\.model))
        }
        _OIInvalidate()
    }

    /// Marks `model` and everything its cascade rules reach for deletion at `save()`.
    public func delete<T: PersistentModel>(_ model: T) {
        var queue: [any PersistentModel] = [model]
        while let next = queue.popLast() {
            if pendingDeletes.contains(where: { $0 === next }) { continue }
            if let at = pendingInserts.firstIndex(where: { $0 === next }) {
                pendingInserts.remove(at: at)
                next._oiUnlinkAll()
                next._oiBacking._oiContext = nil
                continue
            }
            guard container.stored.contains(where: { $0 === next }) else { continue }
            pendingDeletes.append(next)
            queue.append(contentsOf: next._oiRelated().filter { $0.rule == .cascade }.map(\.model))
        }
        _OIInvalidate()
    }

    public func delete<T: PersistentModel>(
        model: T.Type, where predicate: Predicate<T>? = nil, includeSubclasses: Bool = true
    ) throws {
        for match in try fetch(FetchDescriptor<T>(predicate: predicate)) { delete(match) }
    }

    public func save() throws {
        if container.configurations.contains(where: { !$0.allowsSave }) { throw SwiftDataError.saveNotAllowed }
        for gone in pendingDeletes {
            gone._oiUnlinkAll()
            gone._oiBacking._oiContext = nil
            container.stored.removeAll { $0 === gone }
            container.snapshots[gone.persistentModelID] = nil
        }
        container.stored.append(contentsOf: pendingInserts)
        for model in container.stored + pendingInserts {
            container.snapshots[model.persistentModelID] = model._oiBacking._oiValues
        }
        pendingInserts = []
        pendingDeletes = []
        changed = []
        _OIStore.save(container)
        _OIInvalidate()
    }

    /// Drops unsaved inserts and deletes and restores values as of the last save.
    public func rollback() {
        for model in pendingInserts {
            model._oiBacking._oiContext = nil
        }
        pendingInserts = []
        pendingDeletes = []
        changed = []
        for model in container.stored {
            if let saved = container.snapshots[model.persistentModelID] {
                model._oiBacking._oiValues = saved
            }
        }
        _OIInvalidate()
    }

    public func transaction(_ block: () throws -> Void) throws {
        try block()
        try save()
    }

    public func model(for id: PersistentIdentifier) -> (any PersistentModel)? {
        (container.stored + pendingInserts).first { $0.persistentModelID == id }
    }

    // MARK: read

    public func fetch<T: PersistentModel>(_ descriptor: FetchDescriptor<T>) throws -> [T] {
        var pool: [any PersistentModel] = container.stored
        if descriptor.includePendingChanges {
            pool.removeAll { m in pendingDeletes.contains { $0 === m } }
            pool.append(contentsOf: pendingInserts)
        }
        var found = pool.compactMap { $0 as? T }
        if let predicate = descriptor.predicate {
            found = try found.filter { try predicate.evaluate($0) }
        }
        if !descriptor.sortBy.isEmpty { found = found.sorted(using: descriptor.sortBy) }
        if let offset = descriptor.fetchOffset { found = Array(found.dropFirst(max(0, offset))) }
        if let limit = descriptor.fetchLimit { found = Array(found.prefix(max(0, limit))) }
        return found
    }

    public func fetchCount<T: PersistentModel>(_ descriptor: FetchDescriptor<T>) throws -> Int {
        var counting = descriptor
        counting.fetchLimit = nil
        counting.fetchOffset = nil
        counting.sortBy = []
        return try fetch(counting).count
    }

    // MARK: internals

    private func knows(_ model: any PersistentModel) -> Bool {
        pendingInserts.contains { $0 === model } || container.stored.contains { $0 === model }
    }

    func _oiChanged(_ model: any PersistentModel) {
        let id = model.persistentModelID
        if !changed.contains(id) { changed.append(id) }
        _OIInvalidate()
    }
}
