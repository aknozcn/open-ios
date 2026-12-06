// The PersistentModel contract that `@Model` expands against, plus
// relationship bookkeeping. Preview approximation, not iOS.
import Foundation
import Observation

/// Type-erased part of a model's storage.
public protocol _OIBackingBase: AnyObject {
    var _oiValues: [AnyKeyPath: Any] { get set }
    var _oiID: PersistentIdentifier { get }
    var _oiContext: ModelContext? { get set }
}

public protocol BackingData<Model>: _OIBackingBase {
    associatedtype Model: PersistentModel
    func getValue<Value>(forKey: KeyPath<Model, Value>) -> Value
    func setValue<Value>(forKey: KeyPath<Model, Value>, to: Value)
}

nonisolated(unsafe) private var nextIdentifier: UInt64 = 0

/// A dictionary of property values keyed by key path.
public final class _OIBacking<M: PersistentModel>: BackingData {
    public typealias Model = M
    public var _oiValues: [AnyKeyPath: Any] = [:]
    public let _oiID: PersistentIdentifier
    public weak var _oiContext: ModelContext?

    init() {
        nextIdentifier += 1
        _oiID = PersistentIdentifier(raw: nextIdentifier, entityName: String(describing: M.self))
    }

    /// A model read back from the store file keeps the identifier it had.
    init(restoring id: PersistentIdentifier) {
        nextIdentifier = max(nextIdentifier, id.raw)
        _oiID = id
    }

    public func getValue<Value>(forKey key: KeyPath<M, Value>) -> Value {
        if let v = _oiValues[key] as? Value { return v }
        if let d = M.schemaMetadata.first(where: { $0.keypath == key })?.defaultValue as? Value { return d }
        fatalError("SwiftData (OpenIOS preview): no value for \(key) of \(M.self)")
    }

    public func setValue<Value>(forKey key: KeyPath<M, Value>, to value: Value) {
        _oiValues[key] = value
    }
}

public protocol PersistentModel: AnyObject, Observable, Hashable, Identifiable {
    init(backingData: any BackingData<Self>)
    var persistentBackingData: any BackingData<Self> { get set }
    static var schemaMetadata: [Schema.PropertyMetadata] { get }
}

extension PersistentModel {
    public static func createBackingData<T: PersistentModel>() -> any BackingData<T> {
        _OIBacking<T>()
    }

    public static func == (a: Self, b: Self) -> Bool { a === b }
    public func hash(into hasher: inout Hasher) { hasher.combine(ObjectIdentifier(self)) }

    public var persistentModelID: PersistentIdentifier { persistentBackingData._oiID }
    /// A model that declares its own `id` keeps it.
    public var id: PersistentIdentifier { persistentModelID }
    public var modelContext: ModelContext? { persistentBackingData._oiContext }
    var _oiBacking: any _OIBackingBase { persistentBackingData }

    public func getValue<Value>(forKey key: KeyPath<Self, Value>) -> Value {
        persistentBackingData.getValue(forKey: key)
    }

    public func setValue<Value>(forKey key: KeyPath<Self, Value>, to newValue: Value) {
        let backing = persistentBackingData
        let old = backing._oiValues[key]
        backing.setValue(forKey: key, to: newValue)
        _oiSyncInverse(key, old: old, new: newValue)
        backing._oiContext?._oiChanged(self)
    }
}

// MARK: relationships

protocol _OIModelArray {
    var _oiElements: [any PersistentModel] { get }
    func _oiAppending(_ model: any PersistentModel) -> Any
    func _oiRemoving(_ model: any PersistentModel) -> Any
    /// An array of this type holding the models that fit it.
    static func _oiMake(_ models: [any PersistentModel]) -> Any
}

extension Array: _OIModelArray where Element: PersistentModel {
    var _oiElements: [any PersistentModel] { self }
    func _oiAppending(_ model: any PersistentModel) -> Any {
        guard let m = model as? Element, !contains(where: { $0 === m }) else { return self }
        return self + [m]
    }
    func _oiRemoving(_ model: any PersistentModel) -> Any {
        filter { $0 !== model }
    }
    static func _oiMake(_ models: [any PersistentModel]) -> Any {
        models.compactMap { $0 as? Element }
    }
}

func _oiModels(in value: Any?) -> [any PersistentModel] {
    guard let value else { return [] }
    if let array = value as? any _OIModelArray { return array._oiElements }
    if let model = value as? any PersistentModel { return [model] }
    return []
}

func _oiRelationship(_ type: any PersistentModel.Type, _ key: AnyKeyPath) -> Schema.Relationship? {
    type.schemaMetadata.first(where: { $0.keypath == key })?.metadata as? Schema.Relationship
}

extension PersistentModel {
    /// The key of the other side of the relationship `key`, found from this
    /// side's `inverse:` or from the related type declaring `inverse: key`.
    func _oiInverseKey(of key: AnyKeyPath, related: any PersistentModel) -> AnyKeyPath? {
        if let inverse = _oiRelationship(Self.self, key)?.inverse { return inverse }
        return type(of: related).schemaMetadata.first(where: {
            ($0.metadata as? Schema.Relationship)?.inverse == key
        })?.keypath
    }

    func _oiSyncInverse(_ key: AnyKeyPath, old: Any?, new: Any?) {
        let before = _oiModels(in: old)
        let after = _oiModels(in: new)
        for gone in before where !after.contains(where: { $0 === gone }) {
            if let inverse = _oiInverseKey(of: key, related: gone) {
                gone._oiLink(inverse, self, add: false)
            }
        }
        for added in after where !before.contains(where: { $0 === added }) {
            if let inverse = _oiInverseKey(of: key, related: added) {
                added._oiLink(inverse, self, add: true)
            }
        }
    }

    /// Adds or removes `other` at `key` without notifying anyone (inverse upkeep).
    func _oiLink(_ key: AnyKeyPath, _ other: any PersistentModel, add: Bool) {
        let backing = persistentBackingData
        let current = backing._oiValues[key]
            ?? Self.schemaMetadata.first(where: { $0.keypath == key })?.defaultValue
        if let array = current as? any _OIModelArray {
            backing._oiValues[key] = add ? array._oiAppending(other) : array._oiRemoving(other)
            return
        }
        if add {
            if let old = current as? any PersistentModel, old !== other,
               let back = _oiInverseKey(of: key, related: old) {
                old._oiLink(back, self, add: false)
            }
            backing._oiValues[key] = other
        } else if let old = current as? any PersistentModel, old === other {
            backing._oiValues[key] = Optional<Any>.none as Any
        }
        backing._oiContext?._oiChanged(self)
    }

    /// Every model reachable through relationships, with the rule of each edge.
    func _oiRelated() -> [(rule: Schema.Relationship.DeleteRule, model: any PersistentModel)] {
        var out: [(Schema.Relationship.DeleteRule, any PersistentModel)] = []
        for property in Self.schemaMetadata {
            guard let relationship = property.metadata as? Schema.Relationship else { continue }
            let value = persistentBackingData._oiValues[property.keypath] ?? property.defaultValue
            for model in _oiModels(in: value) { out.append((relationship.deleteRule, model)) }
        }
        return out
    }

    /// Detaches this model from everything that points at it.
    func _oiUnlinkAll() {
        for property in Self.schemaMetadata where property.metadata is Schema.Relationship {
            let value = persistentBackingData._oiValues[property.keypath] ?? property.defaultValue
            for other in _oiModels(in: value) {
                if let inverse = _oiInverseKey(of: property.keypath, related: other) {
                    other._oiLink(inverse, self, add: false)
                }
            }
        }
    }
}
