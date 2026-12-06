@_exported import FoundationCompat
import Foundation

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

public final class PHAssetResourceCreationOptions {
    public var shouldMoveFile = false
    public init() {}
}

/// The photo library does not exist in the simulator: access is always denied
/// and no change is ever applied.
public final class PHPhotoLibrary: @unchecked Sendable {
    public static let isOpenIOSSimulatorStub = true

    nonisolated(unsafe) private static let sharedLibrary = PHPhotoLibrary()

    public static func shared() -> PHPhotoLibrary { sharedLibrary }

    public static func requestAuthorization(for accessLevel: PHAccessLevel) async -> PHAuthorizationStatus {
        OpenIOSStub.note("Photos", "the photo library is not available; access is always denied.")
        return .denied
    }

    public static func authorizationStatus(for accessLevel: PHAccessLevel) -> PHAuthorizationStatus { .denied }

    public func performChanges(_ changeBlock: @escaping @Sendable () -> Void) async throws {
        throw OpenIOSStubError(framework: "Photos", operation: "PHPhotoLibrary.performChanges")
    }
}

public final class PHAssetCreationRequest {
    public class func forAsset() -> PHAssetCreationRequest { PHAssetCreationRequest() }

    public func addResource(with type: PHAssetResourceType,
                            fileURL: URL,
                            options: PHAssetResourceCreationOptions?) {}
}
