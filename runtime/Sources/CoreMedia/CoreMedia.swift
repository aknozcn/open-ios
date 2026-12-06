@_exported import CoreGraphics
import CoreVideo

public typealias CMTimeValue = Int64
public typealias CMTimeScale = Int32

/// Rational time. The arithmetic is real; only the flag handling is reduced to
/// "valid / numeric / indefinite".
public struct CMTime: Equatable, Hashable, Comparable, Sendable {
    public var value: CMTimeValue
    public var timescale: CMTimeScale
    var state: State

    enum State: Sendable { case numeric, invalid, indefinite }

    public init(value: CMTimeValue, timescale: CMTimeScale) {
        self.value = value
        self.timescale = timescale
        self.state = timescale > 0 ? .numeric : .invalid
    }

    public init(seconds: Double, preferredTimescale: CMTimeScale) {
        guard seconds.isFinite, preferredTimescale > 0 else {
            self = seconds.isNaN ? .invalid : .indefinite
            return
        }
        self.init(value: CMTimeValue((seconds * Double(preferredTimescale)).rounded()),
                  timescale: preferredTimescale)
    }

    private init(state: State) {
        value = 0
        timescale = 0
        self.state = state
    }

    public static let zero = CMTime(value: 0, timescale: 1)
    public static let invalid = CMTime(state: .invalid)
    public static let indefinite = CMTime(state: .indefinite)

    public var isValid: Bool { state != .invalid }
    public var isNumeric: Bool { state == .numeric }
    public var isIndefinite: Bool { state == .indefinite }

    public var seconds: Double {
        guard isNumeric else { return .nan }
        return Double(value) / Double(timescale)
    }

    public static func + (lhs: CMTime, rhs: CMTime) -> CMTime { CMTimeAdd(lhs, rhs) }
    public static func - (lhs: CMTime, rhs: CMTime) -> CMTime { CMTimeSubtract(lhs, rhs) }

    public static func < (lhs: CMTime, rhs: CMTime) -> Bool {
        guard lhs.isNumeric, rhs.isNumeric else { return false }
        // Cross-multiply in Int128-free form via Double only when scales differ.
        if lhs.timescale == rhs.timescale { return lhs.value < rhs.value }
        return lhs.seconds < rhs.seconds
    }
}

public func CMTimeGetSeconds(_ time: CMTime) -> Double { time.seconds }

public func CMTimeAdd(_ lhs: CMTime, _ rhs: CMTime) -> CMTime {
    guard lhs.isNumeric, rhs.isNumeric else { return .invalid }
    if lhs.timescale == rhs.timescale {
        return CMTime(value: lhs.value + rhs.value, timescale: lhs.timescale)
    }
    let scale = max(lhs.timescale, rhs.timescale)
    return CMTime(seconds: lhs.seconds + rhs.seconds, preferredTimescale: scale)
}

public func CMTimeSubtract(_ lhs: CMTime, _ rhs: CMTime) -> CMTime {
    guard lhs.isNumeric, rhs.isNumeric else { return .invalid }
    if lhs.timescale == rhs.timescale {
        return CMTime(value: lhs.value - rhs.value, timescale: lhs.timescale)
    }
    let scale = max(lhs.timescale, rhs.timescale)
    return CMTime(seconds: lhs.seconds - rhs.seconds, preferredTimescale: scale)
}

public struct CMTimeRange: Equatable, Sendable {
    public var start: CMTime
    public var duration: CMTime

    public init(start: CMTime, duration: CMTime) {
        self.start = start
        self.duration = duration
    }

    public init(start: CMTime, end: CMTime) {
        self.start = start
        self.duration = CMTimeSubtract(end, start)
    }

    public static let zero = CMTimeRange(start: .zero, duration: .zero)
    public static let invalid = CMTimeRange(start: .invalid, duration: .invalid)

    public var end: CMTime { CMTimeAdd(start, duration) }
    public var isValid: Bool { start.isValid && duration.isValid }
}

/// A buffer of audio or video samples. Without a scenario the simulator never
/// produces one; with a camera scenario the simulated camera hands the app
/// buffers whose pixels are a test pattern or a scenario image.
public final class CMSampleBuffer: @unchecked Sendable {
    public var presentationTimeStamp: CMTime = .zero
    /// The video frame, when this buffer carries one.
    public let imageBuffer: CVPixelBuffer?

    public init() { imageBuffer = nil }

    public init(imageBuffer: CVPixelBuffer, presentationTimeStamp: CMTime) {
        self.imageBuffer = imageBuffer
        self.presentationTimeStamp = presentationTimeStamp
    }

    public static let isOpenIOSSimulatorStub = true
}

public func CMSampleBufferGetImageBuffer(_ buffer: CMSampleBuffer) -> CVImageBuffer? { buffer.imageBuffer }

public func CMSampleBufferGetPresentationTimeStamp(_ buffer: CMSampleBuffer) -> CMTime {
    buffer.presentationTimeStamp
}

public struct CMVideoDimensions: Equatable, Sendable {
    public var width: Int32
    public var height: Int32

    public init(width: Int32, height: Int32) {
        self.width = width
        self.height = height
    }
}

public final class CMFormatDescription: @unchecked Sendable {
    public var dimensions = CMVideoDimensions(width: 0, height: 0)

    public init() {}
}

public typealias CMVideoFormatDescription = CMFormatDescription

public func CMVideoFormatDescriptionGetDimensions(_ description: CMVideoFormatDescription) -> CMVideoDimensions {
    description.dimensions
}
