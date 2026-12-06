@_exported import CoreMedia
import Foundation
import QuartzCore

/// A player that never plays. `play()` only flips `rate`; no frames are decoded
/// and no time observer ever fires. Check `isOpenIOSSimulatorStub`.
public final class AVPlayer: @unchecked Sendable {
    public static let isOpenIOSSimulatorStub = true

    public enum ActionAtItemEnd: Int, Sendable { case advance, pause, none }

    public let url: URL?
    public var actionAtItemEnd: ActionAtItemEnd = .pause
    public private(set) var rate: Float = 0

    public init(url: URL) {
        self.url = url
        OpenIOSStub.note("AVFoundation", "AVPlayer does not decode or play video.")
    }

    public init() { url = nil }

    public func play() { rate = 1 }
    public func pause() { rate = 0 }

    public func seek(to time: CMTime, toleranceBefore: CMTime, toleranceAfter: CMTime) {}

    /// The observer is returned but never called back.
    public func addPeriodicTimeObserver(forInterval interval: CMTime,
                                        queue: DispatchQueue?,
                                        using block: @escaping @Sendable (CMTime) -> Void) -> Any {
        NSObject()
    }

    public func removeTimeObserver(_ observer: Any) {}
}

public final class AVPlayerLayer: CALayer {
    public var player: AVPlayer?
    public var videoGravity: AVLayerVideoGravity = .resizeAspect

    public required init() { super.init() }
}
