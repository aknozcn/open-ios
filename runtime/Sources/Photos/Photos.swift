@_exported import FoundationCompat
import Foundation
import OpenIOSScenario

// The photo library. By default it does not exist in the simulator: access is
// always denied and no change is ever applied. A scenario file with a `photos`
// section and a granted `photos` permission gives the app a small library of
// scripted assets (metadata only, no pixels) that it can list and add to for
// the length of the run.

public enum PHAuthorizationStatus: Int, Sendable {
    case notDetermined, restricted, denied, authorized, limited
}

public enum PHAccessLevel: Int, Sendable {
    case addOnly = 1
    case readWrite = 2
}

public enum PHAssetResourceType: Int, Sendable {
    case photo = 1
    case video = 2
}

public enum PHAssetMediaType: Int, Sendable {
    case unknown, image, video, audio
}

public final class PHAssetResourceCreationOptions {
    public var shouldMoveFile = false
    public init() {}
}

extension PHAuthorizationStatus {
    init(_ status: PermissionStatus) {
        switch status {
        case .notDetermined: self = .notDetermined
        case .restricted: self = .restricted
        case .denied: self = .denied
        case .authorized, .provisional: self = .authorized
        case .limited: self = .limited
        }
    }
}

/// The scripted library plus what the app added during this run.
private enum SimulatedLibrary {
    private static let lock = NSLock()
    nonisolated(unsafe) private static var added: [PHAsset] = []

    static func assets() -> [PHAsset] {
        let scripted = (OpenIOSScenario.scenario.photos?.assets ?? []).map { PHAsset($0) }
        lock.lock()
        defer { lock.unlock() }
        return scripted + added
    }

    static func add(_ asset: PHAsset) {
        lock.lock()
        added.append(asset)
        lock.unlock()
    }

    static func note() {
        let status = OpenIOSScenario.status(of: .photos).rawValue
        let count = assets().count
        OpenIOSScenario.markActive("photos", "Photos: \(count) scripted asset\(count == 1 ? "" : "s") (no pixels), permission \(status)")
    }
}

/// A library entry. Only metadata exists: there is no image data to load.
public final class PHAsset: @unchecked Sendable {
    public let localIdentifier: String
    public let mediaType: PHAssetMediaType
    public let pixelWidth: Int
    public let pixelHeight: Int
    public let creationDate: Date?
    public let duration: TimeInterval

    init(_ scripted: PhotoAssetScenario) {
        localIdentifier = scripted.id
        mediaType = scripted.isVideo ? .video : .image
        pixelWidth = scripted.width
        pixelHeight = scripted.height
        creationDate = scripted.createdAt
        duration = scripted.durationSeconds
    }

    init(added type: PHAssetResourceType, number: Int) {
        localIdentifier = "sim-added-\(number)"
        mediaType = type == .video ? .video : .image
        pixelWidth = 0
        pixelHeight = 0
        creationDate = OpenIOSScenario.now
        duration = 0
    }

    /// Empty unless a scenario grants access and lists assets.
    public class func fetchAssets(with mediaType: PHAssetMediaType, options: PHFetchOptions?) -> PHFetchResult<PHAsset> {
        guard OpenIOSScenario.isGranted(.photos) else {
            OpenIOSStub.note("Photos", "the photo library is not available; access is always denied.")
            return PHFetchResult(objects: [])
        }
        SimulatedLibrary.note()
        var found = SimulatedLibrary.assets().filter { $0.mediaType == mediaType }
        if options?.sortDescriptors != nil {
            OpenIOSStub.note("Photos", "sort descriptors are ignored; assets come in the order the scenario lists them.")
        }
        if let limit = options?.fetchLimit, limit > 0 { found = Array(found.prefix(limit)) }
        return PHFetchResult(objects: found)
    }
}

public final class PHFetchOptions {
    public var fetchLimit = 0
    /// Kept so code that sets it compiles; the order is the scenario's.
    public var sortDescriptors: [NSSortDescriptor]?
    public init() {}
}

public final class PHFetchResult<ObjectType>: @unchecked Sendable where ObjectType: AnyObject {
    let objects: [ObjectType]
    init(objects: [ObjectType]) { self.objects = objects }

    public var count: Int { objects.count }
    public var firstObject: ObjectType? { objects.first }
    public var lastObject: ObjectType? { objects.last }
    public func object(at index: Int) -> ObjectType { objects[index] }

    public func enumerateObjects(_ block: (ObjectType, Int, UnsafeMutablePointer<ObjCBool>) -> Void) {
        var stop = ObjCBool(false)
        for (index, object) in objects.enumerated() {
            block(object, index, &stop)
            if stop.boolValue { break }
        }
    }
}

/// Authorization and changes follow the scenario; without one the library
/// does not exist: access is always denied and no change is ever applied.
public final class PHPhotoLibrary: @unchecked Sendable {
    public static let isOpenIOSSimulatorStub = true

    nonisolated(unsafe) private static let sharedLibrary = PHPhotoLibrary()

    public static func shared() -> PHPhotoLibrary { sharedLibrary }

    public static func requestAuthorization(for accessLevel: PHAccessLevel) async -> PHAuthorizationStatus {
        guard OpenIOSScenario.isLoaded else {
            OpenIOSStub.note("Photos", "the photo library is not available; access is always denied.")
            return .denied
        }
        OpenIOSScenario.request(.photos)
        SimulatedLibrary.note()
        return PHAuthorizationStatus(OpenIOSScenario.status(of: .photos))
    }

    public static func authorizationStatus(for accessLevel: PHAccessLevel) -> PHAuthorizationStatus {
        guard OpenIOSScenario.isLoaded else { return .denied }
        SimulatedLibrary.note()
        return PHAuthorizationStatus(OpenIOSScenario.status(of: .photos))
    }

    /// Runs the change block when access is granted. Added resources become
    /// metadata-only assets that last until the process ends.
    public func performChanges(_ changeBlock: @escaping @Sendable () -> Void) async throws {
        guard OpenIOSScenario.isGranted(.photos) else {
            throw OpenIOSStubError(framework: "Photos", operation: "PHPhotoLibrary.performChanges")
        }
        SimulatedLibrary.note()
        changeBlock()
        SimulatedLibrary.note()
    }
}

public final class PHAssetCreationRequest {
    public class func forAsset() -> PHAssetCreationRequest { PHAssetCreationRequest() }

    nonisolated(unsafe) private static var counter = 0

    /// The file is not read or kept; only an entry for it is added.
    public func addResource(with type: PHAssetResourceType,
                            fileURL: URL,
                            options: PHAssetResourceCreationOptions?) {
        Self.counter += 1
        SimulatedLibrary.add(PHAsset(added: type, number: Self.counter))
    }
}
