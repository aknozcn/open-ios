// Schema, configuration and identifiers. Preview approximation, not iOS.
import Foundation

public final class Schema: @unchecked Sendable {
    public struct Version: Hashable, Sendable {
        public var major: Int, minor: Int, patch: Int
        public init(_ major: Int, _ minor: Int, _ patch: Int) {
            self.major = major
            self.minor = minor
            self.patch = patch
        }
    }

    /// What `@Model` emits for each stored property.
    public struct PropertyMetadata: @unchecked Sendable {
        public let name: String
        public let keypath: AnyKeyPath
        public let defaultValue: Any?
        public let metadata: Any?
        public init(name: String, keypath: AnyKeyPath, defaultValue: Any?, metadata: Any?) {
            self.name = name
            self.keypath = keypath
            self.defaultValue = defaultValue
            self.metadata = metadata
        }
    }

    /// `@Attribute(...)` options. Recorded, not enforced (no `.unique` upserts yet).
    public struct Attribute: Sendable {
        public struct Option: Hashable, Sendable {
            let name: String
            public static let unique = Option(name: "unique")
            public static let externalStorage = Option(name: "externalStorage")
            public static let allowsCloudEncryption = Option(name: "allowsCloudEncryption")
            public static let ephemeral = Option(name: "ephemeral")
            public static let preserveValueOnDeletion = Option(name: "preserveValueOnDeletion")
            public static let spotlight = Option(name: "spotlight")
        }
        public var options: [Option]
        public var originalName: String?
        public var hashModifier: String?
        public init(_ options: Option..., originalName: String? = nil, hashModifier: String? = nil) {
            self.options = options
            self.originalName = originalName
            self.hashModifier = hashModifier
        }
    }

    public struct Relationship: @unchecked Sendable {
        public struct Option: Hashable, Sendable {
            let name: String
            public static let unique = Option(name: "unique")
        }
        public enum DeleteRule: Hashable, Sendable {
            case noAction, nullify, cascade, deny
        }
        public var options: [Option]
        public var deleteRule: DeleteRule
        public var minimumModelCount: Int?
        public var maximumModelCount: Int?
        public var originalName: String?
        public var inverse: AnyKeyPath?
        public var hashModifier: String?
        public init(
            _ options: Option...,
            deleteRule: DeleteRule = .nullify,
            minimumModelCount: Int? = 0,
            maximumModelCount: Int? = 0,
            originalName: String? = nil,
            inverse: AnyKeyPath? = nil,
            hashModifier: String? = nil
        ) {
            self.options = options
            self.deleteRule = deleteRule
            self.minimumModelCount = minimumModelCount
            self.maximumModelCount = maximumModelCount
            self.originalName = originalName
            self.inverse = inverse
            self.hashModifier = hashModifier
        }
    }

    public let entities: [any PersistentModel.Type]
    public let version: Version

    public init(_ types: [any PersistentModel.Type], version: Version = Version(1, 0, 0)) {
        entities = types
        self.version = version
    }

    public convenience init(_ types: any PersistentModel.Type...) {
        self.init(types)
    }
}

public struct ModelConfiguration: Hashable, Sendable {
    public enum GroupContainer: Hashable, Sendable {
        case automatic, none
        case identifier(String)
    }
    public enum CloudKitDatabase: Hashable, Sendable {
        case automatic, none
        case `private`(String)
    }

    public var name: String?
    public var isStoredInMemoryOnly: Bool
    public var allowsSave: Bool
    public var url: URL?

    public init(
        _ name: String? = nil,
        schema: Schema? = nil,
        isStoredInMemoryOnly: Bool = false,
        allowsSave: Bool = true,
        groupContainer: GroupContainer = .automatic,
        cloudKitDatabase: CloudKitDatabase = .automatic
    ) {
        self.name = name
        self.isStoredInMemoryOnly = isStoredInMemoryOnly
        self.allowsSave = allowsSave
    }

    public init(
        _ name: String? = nil,
        schema: Schema? = nil,
        url: URL,
        allowsSave: Bool = true,
        cloudKitDatabase: CloudKitDatabase = .automatic
    ) {
        self.name = name
        self.isStoredInMemoryOnly = false
        self.allowsSave = allowsSave
        self.url = url
    }

    public static func == (a: ModelConfiguration, b: ModelConfiguration) -> Bool {
        a.name == b.name && a.isStoredInMemoryOnly == b.isStoredInMemoryOnly && a.url == b.url
    }
    public func hash(into hasher: inout Hasher) {
        hasher.combine(name)
        hasher.combine(isStoredInMemoryOnly)
    }
}

public struct PersistentIdentifier: Hashable, Sendable, Codable {
    let raw: UInt64
    public let entityName: String
}

public enum SwiftDataError: Error, Equatable {
    case saveNotAllowed
    case invalidRequest(String)
}
