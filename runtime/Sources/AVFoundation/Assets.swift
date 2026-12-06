@_exported import CoreMedia
import Foundation

// Media files. Nothing is decoded or encoded in the simulator: creating a
// writer or reading an asset fails with `OpenIOSStubError`.

public let AVVideoCodecKey = "AVVideoCodecKey"
public let AVVideoWidthKey = "AVVideoWidthKey"
public let AVVideoHeightKey = "AVVideoHeightKey"

public struct AVVideoCodecType: RawRepresentable, Hashable, Sendable {
    public let rawValue: String
    public init(rawValue: String) { self.rawValue = rawValue }
    public static let h264 = AVVideoCodecType(rawValue: "avc1")
    public static let hevc = AVVideoCodecType(rawValue: "hvc1")
}

public let AVAssetExportPresetPassthrough = "AVAssetExportPresetPassthrough"
public let AVAssetExportPresetHighestQuality = "AVAssetExportPresetHighestQuality"

// MARK: - Writer

public final class AVAssetWriter {
    public enum Status: Int, Sendable { case unknown, writing, completed, failed, cancelled }

    public let outputURL: URL
    public let fileType: AVFileType
    public private(set) var status: Status = .failed
    public private(set) var error: Error?

    /// Always throws: there is no encoder to write with.
    public init(outputURL: URL, fileType: AVFileType) throws {
        self.outputURL = outputURL
        self.fileType = fileType
        throw AVStub.error("AVAssetWriter")
    }

    public func canAdd(_ input: AVAssetWriterInput) -> Bool { false }
    public func add(_ input: AVAssetWriterInput) {}
    public func startWriting() -> Bool { false }
    public func startSession(atSourceTime startTime: CMTime) {}
    public func endSession(atSourceTime endTime: CMTime) {}
    public func finishWriting() async {}
    public func cancelWriting() { status = .cancelled }
}

public final class AVAssetWriterInput {
    public let mediaType: AVMediaType
    public var expectsMediaDataInRealTime = false
    public var transform = CGAffineTransform.identity
    public var isReadyForMoreMediaData: Bool { false }

    public init(mediaType: AVMediaType, outputSettings: [String: Any]?) {
        self.mediaType = mediaType
    }

    public func append(_ sampleBuffer: CMSampleBuffer) -> Bool { false }
    public func markAsFinished() {}
}

public final class AVAssetWriterInputPixelBufferAdaptor {
    public let assetWriterInput: AVAssetWriterInput
    /// nil: the writer never starts, so no pool is created.
    public var pixelBufferPool: CVPixelBufferPool? { nil }

    public init(assetWriterInput: AVAssetWriterInput, sourcePixelBufferAttributes: [String: Any]?) {
        self.assetWriterInput = assetWriterInput
    }

    public func append(_ pixelBuffer: CVPixelBuffer, withPresentationTime presentationTime: CMTime) -> Bool { false }
}

// MARK: - Reading

/// A typed key for `load(_:)`, like Apple's `AVAsyncProperty`.
public struct AVAsyncProperty<Root, Value>: Sendable {
    let name: String
}

extension AVAsyncProperty where Root == AVAsset, Value == CMTime {
    public static var duration: AVAsyncProperty<AVAsset, CMTime> { .init(name: "duration") }
}

extension AVAsyncProperty where Root == AVAssetTrack, Value == CGSize {
    public static var naturalSize: AVAsyncProperty<AVAssetTrack, CGSize> { .init(name: "naturalSize") }
}

public final class AVAssetTrack: @unchecked Sendable {
    public func load<T>(_ property: AVAsyncProperty<AVAssetTrack, T>) async throws -> T {
        throw AVStub.error("AVAssetTrack.load(\(property.name))")
    }
}

open class AVAsset: @unchecked Sendable {
    public init() {}

    public func load<T>(_ property: AVAsyncProperty<AVAsset, T>) async throws -> T {
        throw AVStub.error("AVAsset.load(\(property.name))")
    }

    public func loadTracks(withMediaType mediaType: AVMediaType) async throws -> [AVAssetTrack] {
        throw AVStub.error("AVAsset.loadTracks")
    }
}

public final class AVURLAsset: AVAsset, @unchecked Sendable {
    public let url: URL

    public init(url: URL, options: [String: Any]? = nil) {
        self.url = url
        super.init()
    }
}

public final class AVAssetImageGenerator: @unchecked Sendable {
    public let asset: AVAsset
    public var appliesPreferredTrackTransform = false
    public var maximumSize = CGSize.zero

    public init(asset: AVAsset) { self.asset = asset }

    public func image(at requestedTime: CMTime) async throws -> (image: CGImage, actualTime: CMTime) {
        throw AVStub.error("AVAssetImageGenerator.image")
    }
}

// MARK: - Export

public final class AVAssetExportSession: @unchecked Sendable {
    public enum Status: Int, Sendable { case unknown, waiting, exporting, completed, failed, cancelled }

    public enum State: Sendable {
        case pending
        case waiting
        case exporting(progress: Progress)
    }

    public let asset: AVAsset
    public let presetName: String
    public var timeRange = CMTimeRange.zero
    public var outputURL: URL?
    public var outputFileType: AVFileType?
    public private(set) var status: Status = .unknown
    public private(set) var error: Error?
    public var progress: Float { 0 }

    /// Fails (nil) like an asset with no compatible export preset.
    public init?(asset: AVAsset, presetName: String) {
        return nil
    }

    public func exportAsynchronously(completionHandler handler: @escaping @Sendable () -> Void) {
        status = .failed
        error = AVStub.error("AVAssetExportSession")
        handler()
    }

    public func export(to url: URL, as fileType: AVFileType) async throws {
        throw AVStub.error("AVAssetExportSession.export")
    }

    public func states(updateInterval: TimeInterval) -> AsyncStream<State> {
        AsyncStream { $0.finish() }
    }
}
