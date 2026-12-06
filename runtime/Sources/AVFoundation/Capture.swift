@_exported import CoreMedia
@_exported import CoreVideo
@_exported import CoreGraphics
import Foundation
import QuartzCore

// Camera and microphone capture. There is no camera or microphone in the
// simulator: no device is ever discovered, authorization is reported as denied,
// and every attempt to start capture fails with `OpenIOSStubError`.

enum AVStub {
    static func error(_ operation: String) -> OpenIOSStubError {
        OpenIOSStub.note("AVFoundation", "no camera, microphone, encoder or player exists in the simulator.")
        return OpenIOSStubError(framework: "AVFoundation", operation: operation)
    }
}

public struct AVMediaType: RawRepresentable, Hashable, Sendable {
    public let rawValue: String
    public init(rawValue: String) { self.rawValue = rawValue }
    public static let video = AVMediaType(rawValue: "vide")
    public static let audio = AVMediaType(rawValue: "soun")
}

public enum AVAuthorizationStatus: Int, Sendable {
    case notDetermined, restricted, denied, authorized
}

/// Errors AVFoundation reports; `code` mirrors the subset the stubs can produce.
public struct AVError: Error, Sendable {
    public struct Code: RawRepresentable, Hashable, Sendable {
        public let rawValue: Int
        public init(rawValue: Int) { self.rawValue = rawValue }
        public static let deviceNotConnected = Code(rawValue: -11814)
        public static let operationNotSupportedForAsset = Code(rawValue: -11838)
    }

    public let code: Code
    public var localizedDescription: String { "AVFoundation is a stub in the OpenIOS simulator (code \(code.rawValue))." }
    public init(_ code: Code) { self.code = code }
}

public struct AVFileType: RawRepresentable, Hashable, Sendable {
    public let rawValue: String
    public init(rawValue: String) { self.rawValue = rawValue }
    public static let mov = AVFileType(rawValue: "com.apple.quicktime-movie")
    public static let mp4 = AVFileType(rawValue: "public.mpeg-4")
}

public struct AVLayerVideoGravity: RawRepresentable, Hashable, Sendable {
    public let rawValue: String
    public init(rawValue: String) { self.rawValue = rawValue }
    public static let resize = AVLayerVideoGravity(rawValue: "AVLayerVideoGravityResize")
    public static let resizeAspect = AVLayerVideoGravity(rawValue: "AVLayerVideoGravityResizeAspect")
    public static let resizeAspectFill = AVLayerVideoGravity(rawValue: "AVLayerVideoGravityResizeAspectFill")
}

public struct AVFrameRateRange: Sendable {
    public let minFrameRate: Float64
    public let maxFrameRate: Float64
}

public final class AVCaptureDeviceFormat: @unchecked Sendable {
    public let formatDescription = CMVideoFormatDescription()
    public let videoSupportedFrameRateRanges: [AVFrameRateRange] = []
}

// MARK: - Device

public final class AVCaptureDevice: @unchecked Sendable {
    public static let isOpenIOSSimulatorStub = true

    public struct DeviceType: RawRepresentable, Hashable, Sendable {
        public let rawValue: String
        public init(rawValue: String) { self.rawValue = rawValue }
        public static let builtInWideAngleCamera = DeviceType(rawValue: "AVCaptureDeviceTypeBuiltInWideAngleCamera")
        public static let builtInMicrophone = DeviceType(rawValue: "AVCaptureDeviceTypeBuiltInMicrophone")
    }

    public enum Position: Int, Sendable { case unspecified, back, front }

    public final class DiscoverySession: @unchecked Sendable {
        public let devices: [AVCaptureDevice] = []

        public init(deviceTypes: [DeviceType], mediaType: AVMediaType?, position: Position) {
            OpenIOSStub.note("AVFoundation", "no camera or microphone exists in the simulator.")
        }
    }

    public let uniqueID = "openios-sim-none"
    public var formats: [AVCaptureDeviceFormat] = []
    public var activeFormat = AVCaptureDeviceFormat()
    public var activeVideoMinFrameDuration = CMTime.invalid
    public var activeVideoMaxFrameDuration = CMTime.invalid

    init() {}

    /// Permission is always reported as denied: there is no hardware to grant access to.
    public class func authorizationStatus(for mediaType: AVMediaType) -> AVAuthorizationStatus {
        OpenIOSStub.note("AVFoundation", "camera and microphone access is always denied.")
        return .denied
    }

    public class func requestAccess(for mediaType: AVMediaType) async -> Bool {
        OpenIOSStub.note("AVFoundation", "camera and microphone access is always denied.")
        return false
    }

    /// No device exists, so this is always nil.
    public class func `default`(for mediaType: AVMediaType) -> AVCaptureDevice? { nil }

    public func lockForConfiguration() throws { throw AVStub.error("AVCaptureDevice.lockForConfiguration") }
    public func unlockForConfiguration() {}
}

// MARK: - Session

public class AVCaptureInput: Equatable {
    public init() {}

    public static func == (lhs: AVCaptureInput, rhs: AVCaptureInput) -> Bool { lhs === rhs }
}

public final class AVCaptureDeviceInput: AVCaptureInput {
    public let device: AVCaptureDevice

    public init(device: AVCaptureDevice) throws {
        self.device = device
        super.init()
        throw AVStub.error("AVCaptureDeviceInput")
    }
}

public final class AVCaptureConnection {
    public var isVideoMirroringSupported: Bool { false }
    public var automaticallyAdjustsVideoMirroring = false
    public var isVideoMirrored = false
    public var videoRotationAngle: CGFloat = 0

    init() {}

    public func isVideoRotationAngleSupported(_ angle: CGFloat) -> Bool { false }
}

open class AVCaptureOutput: Equatable {
    public init() {}

    public static func == (lhs: AVCaptureOutput, rhs: AVCaptureOutput) -> Bool { lhs === rhs }

    public func connection(with mediaType: AVMediaType) -> AVCaptureConnection? { nil }
}

public protocol AVCaptureVideoDataOutputSampleBufferDelegate: AnyObject {
    func captureOutput(_ output: AVCaptureOutput, didOutput sampleBuffer: CMSampleBuffer, from connection: AVCaptureConnection)
}

public protocol AVCaptureAudioDataOutputSampleBufferDelegate: AnyObject {
    func captureOutput(_ output: AVCaptureOutput, didOutput sampleBuffer: CMSampleBuffer, from connection: AVCaptureConnection)
}

public final class AVCaptureVideoDataOutput: AVCaptureOutput {
    public var alwaysDiscardsLateVideoFrames = true

    public func setSampleBufferDelegate(_ delegate: AVCaptureVideoDataOutputSampleBufferDelegate?, queue: DispatchQueue?) {}

    public func recommendedVideoSettingsForAssetWriter(writingTo outputFileType: AVFileType) -> [String: Any]? { nil }
}

public final class AVCaptureAudioDataOutput: AVCaptureOutput {
    public func setSampleBufferDelegate(_ delegate: AVCaptureAudioDataOutputSampleBufferDelegate?, queue: DispatchQueue?) {}

    public func recommendedAudioSettingsForAssetWriter(writingTo outputFileType: AVFileType) -> [String: Any]? { nil }
}

public final class AVCaptureMovieFileOutput: AVCaptureOutput {}

public let AVCaptureSessionInterruptionReasonKey = "AVCaptureSessionInterruptionReasonKey"
public let AVCaptureSessionErrorKey = "AVCaptureSessionErrorKey"

public final class AVCaptureSession: @unchecked Sendable {
    public static let isOpenIOSSimulatorStub = true

    public struct Preset: RawRepresentable, Hashable, Sendable {
        public let rawValue: String
        public init(rawValue: String) { self.rawValue = rawValue }
        public static let high = Preset(rawValue: "AVCaptureSessionPresetHigh")
        public static let hd1920x1080 = Preset(rawValue: "AVCaptureSessionPreset1920x1080")
        public static let hd4K3840x2160 = Preset(rawValue: "AVCaptureSessionPreset3840x2160")
    }

    public enum InterruptionReason: Int, Sendable {
        case videoDeviceNotAvailableInBackground = 1
        case audioDeviceInUseByAnotherClient = 2
        case videoDeviceInUseByAnotherClient = 3
        case videoDeviceNotAvailableWithMultipleForegroundApps = 4
        case videoDeviceNotAvailableDueToSystemPressure = 5
    }

    public static let wasInterruptedNotification = Notification.Name("AVCaptureSessionWasInterruptedNotification")
    public static let interruptionEndedNotification = Notification.Name("AVCaptureSessionInterruptionEndedNotification")
    public static let runtimeErrorNotification = Notification.Name("AVCaptureSessionRuntimeErrorNotification")

    public var sessionPreset: Preset = .high
    public private(set) var inputs: [AVCaptureInput] = []
    public private(set) var outputs: [AVCaptureOutput] = []
    public private(set) var isRunning = false

    public init() {}

    public func beginConfiguration() {}
    public func commitConfiguration() {}

    public func canAddInput(_ input: AVCaptureInput) -> Bool { true }
    public func addInput(_ input: AVCaptureInput) { inputs.append(input) }
    public func removeInput(_ input: AVCaptureInput) { inputs.removeAll { $0 === input } }

    public func canAddOutput(_ output: AVCaptureOutput) -> Bool { true }
    public func addOutput(_ output: AVCaptureOutput) { outputs.append(output) }

    /// Does nothing: with no capture device the session never runs.
    public func startRunning() { OpenIOSStub.note("AVFoundation", "AVCaptureSession does not run.") }
    public func stopRunning() { isRunning = false }
}

public final class AVCaptureVideoPreviewLayer: CALayer {
    public var session: AVCaptureSession?
    public var videoGravity: AVLayerVideoGravity = .resizeAspect
    public private(set) var connection: AVCaptureConnection?

    public required init() { super.init() }
}
