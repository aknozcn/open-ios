import Foundation

// Audio session and engine. The simulator has no audio hardware: the session
// refuses to activate, and the engine's input reports a zero-channel format,
// which is exactly how a real device with no microphone looks.

public final class AVAudioSession: @unchecked Sendable {
    public static let isOpenIOSSimulatorStub = true

    public struct Category: RawRepresentable, Hashable, Sendable {
        public let rawValue: String
        public init(rawValue: String) { self.rawValue = rawValue }
        public static let playAndRecord = Category(rawValue: "AVAudioSessionCategoryPlayAndRecord")
        public static let record = Category(rawValue: "AVAudioSessionCategoryRecord")
        public static let playback = Category(rawValue: "AVAudioSessionCategoryPlayback")
        public static let ambient = Category(rawValue: "AVAudioSessionCategoryAmbient")
    }

    public struct Mode: RawRepresentable, Hashable, Sendable {
        public let rawValue: String
        public init(rawValue: String) { self.rawValue = rawValue }
        public static let `default` = Mode(rawValue: "AVAudioSessionModeDefault")
        public static let videoRecording = Mode(rawValue: "AVAudioSessionModeVideoRecording")
        public static let measurement = Mode(rawValue: "AVAudioSessionModeMeasurement")
    }

    public struct CategoryOptions: OptionSet, Sendable {
        public let rawValue: UInt
        public init(rawValue: UInt) { self.rawValue = rawValue }
        public static let mixWithOthers = CategoryOptions(rawValue: 1)
        public static let duckOthers = CategoryOptions(rawValue: 2)
        public static let defaultToSpeaker = CategoryOptions(rawValue: 8)
        public static let allowBluetoothHFP = CategoryOptions(rawValue: 4)
    }

    public struct SetActiveOptions: OptionSet, Sendable {
        public let rawValue: UInt
        public init(rawValue: UInt) { self.rawValue = rawValue }
        public static let notifyOthersOnDeactivation = SetActiveOptions(rawValue: 1)
    }

    nonisolated(unsafe) private static let shared = AVAudioSession()

    public static func sharedInstance() -> AVAudioSession { shared }

    public private(set) var category: Category = .ambient

    public func setCategory(_ category: Category, mode: Mode, options: CategoryOptions = []) throws {
        self.category = category
    }

    /// Deactivating always works; activating fails because there is no audio route.
    public func setActive(_ active: Bool, options: SetActiveOptions = []) throws {
        guard active else { return }
        throw AVStub.error("AVAudioSession.setActive")
    }
}

public final class AVAudioFormat: @unchecked Sendable {
    public let sampleRate: Double
    public let channelCount: UInt32

    public init(sampleRate: Double, channelCount: UInt32) {
        self.sampleRate = sampleRate
        self.channelCount = channelCount
    }
}

public final class AVAudioPCMBuffer: @unchecked Sendable {
    public let format: AVAudioFormat
    public var frameLength: UInt32 = 0

    public init(format: AVAudioFormat) { self.format = format }
}

public final class AVAudioTime: @unchecked Sendable {
    public init() {}
}

public final class AVAudioInputNode: @unchecked Sendable {
    /// Zero channels at zero hertz: no input device.
    public func outputFormat(forBus bus: Int) -> AVAudioFormat { AVAudioFormat(sampleRate: 0, channelCount: 0) }

    public func installTap(onBus bus: Int,
                           bufferSize: UInt32,
                           format: AVAudioFormat?,
                           block: @escaping @Sendable (AVAudioPCMBuffer, AVAudioTime) -> Void) {}

    public func removeTap(onBus bus: Int) {}
}

public final class AVAudioEngine: @unchecked Sendable {
    public let inputNode = AVAudioInputNode()

    public init() {}

    public func prepare() {}

    public func start() throws { throw AVStub.error("AVAudioEngine.start") }

    public func stop() {}
}
