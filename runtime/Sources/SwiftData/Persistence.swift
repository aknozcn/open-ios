// The container's store in a file, so saved models survive an `openios live`
// restart. Only active when the app runs under it (`OPENIOS_SIM_STATE_DIR`);
// otherwise the store stays in memory as before. Attributes that are
// `Codable` are written as JSON, relationships as (entity, id) references.
// A value that is neither is left out and comes back as its default. Preview
// approximation, not iOS.
import Foundation
import SwiftUI

enum _OIStore {
    struct Ref: Codable {
        var entity: String
        var id: UInt64
    }

    struct Value: Codable {
        var json: String?
        var refs: [Ref]?
        /// A to-one relationship (as opposed to a to-many array).
        var single: Bool?
    }

    struct Record: Codable {
        var entity: String
        var id: UInt64
        var values: [String: Value]
    }

    struct File: Codable {
        var version: Int
        var records: [Record]
    }

    static let version = 1

    /// The store file of a schema, if the live loop gave this app a state folder.
    static func path(for schema: Schema) -> String? {
        guard let dir = _OIJSON.stateDirectory else { return nil }
        let names = schema.entities.map { String(reflecting: $0) }.sorted().joined(separator: ",")
        var hash: UInt64 = 0xcbf2_9ce4_8422_2325
        for byte in names.utf8 {
            hash ^= UInt64(byte)
            hash = hash &* 0x0000_0100_0000_01b3
        }
        let folder = (dir as NSString).appendingPathComponent("swiftdata")
        return (folder as NSString).appendingPathComponent("store-\(String(hash, radix: 36)).json")
    }

    static func save(_ container: ModelContainer) {
        guard let path = path(for: container.schema) else { return }
        var records: [Record] = []
        for model in container.stored {
            let type = Swift.type(of: model)
            let id = model.persistentModelID
            var values: [String: Value] = [:]
            for property in type.schemaMetadata {
                let value = model._oiBacking._oiValues[property.keypath] ?? property.defaultValue
                // A property that holds models is a relationship with or without `@Relationship`.
                let holdsModels = value is _OIModelArray || value is any PersistentModel
                if property.metadata is Schema.Relationship || holdsModels {
                    let refs = _oiModels(in: value)
                        .filter { other in container.stored.contains { $0 === other } }
                        .map { Ref(entity: $0.persistentModelID.entityName, id: $0.persistentModelID.raw) }
                    values[property.name] = Value(refs: refs, single: !(value is _OIModelArray))
                } else if let value, let json = _OIJSON.encode(value) {
                    values[property.name] = Value(json: json)
                }
            }
            records.append(Record(entity: id.entityName, id: id.raw, values: values))
        }
        guard let data = try? JSONEncoder().encode(File(version: version, records: records)) else { return }
        try? FileManager.default.createDirectory(
            atPath: (path as NSString).deletingLastPathComponent, withIntermediateDirectories: true)
        let temp = path + ".tmp"
        if (try? data.write(to: URL(fileURLWithPath: temp))) != nil {
            try? FileManager.default.removeItem(atPath: path)
            try? FileManager.default.moveItem(atPath: temp, toPath: path)
        }
    }

    private static func make<T: PersistentModel>(_ type: T.Type, _ id: PersistentIdentifier) -> any PersistentModel {
        T(backingData: _OIBacking<T>(restoring: id))
    }

    static func load(into container: ModelContainer) {
        guard let path = path(for: container.schema),
              let data = FileManager.default.contents(atPath: path),
              let file = try? JSONDecoder().decode(File.self, from: data), file.version == version
        else { return }
        var types: [String: any PersistentModel.Type] = [:]
        for type in container.schema.entities { types[String(describing: type)] = type }
        // First every model, then their values (references need all of them).
        var made: [(Record, any PersistentModel)] = []
        var index: [String: any PersistentModel] = [:]
        for record in file.records {
            guard let type = types[record.entity] else { continue }
            let model = make(type, PersistentIdentifier(raw: record.id, entityName: record.entity))
            made.append((record, model))
            index["\(record.entity)#\(record.id)"] = model
        }
        let context = container.mainContext
        for (record, model) in made {
            let backing = model._oiBacking
            for property in Swift.type(of: model).schemaMetadata {
                guard let value = record.values[property.name] else { continue }
                let valueType = Swift.type(of: property.keypath).valueType
                if let refs = value.refs {
                    let models = refs.compactMap { index["\($0.entity)#\($0.id)"] }
                    if value.single == true {
                        if let first = models.first { backing._oiValues[property.keypath] = first }
                    } else if let array = valueType as? any _OIModelArray.Type {
                        backing._oiValues[property.keypath] = array._oiMake(models)
                    }
                } else if let json = value.json, let decoded = _OIJSON.decode(valueType, json) {
                    backing._oiValues[property.keypath] = decoded
                }
            }
            backing._oiContext = context
            container.stored.append(model)
            container.snapshots[model.persistentModelID] = backing._oiValues
        }
    }
}
