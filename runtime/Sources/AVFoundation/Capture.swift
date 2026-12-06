@_exported import CoreMedia
@_exported import CoreVideo
@_exported import CoreGraphics
import Foundation
import OpenIOSScenario
import QuartzCore

// Camera and microphone capture. There is no camera or microphone in the
// simulator. By default no device is discovered, authorization is reported as
// denied, and every attempt to start capture fails with `OpenIOSStubError`.
// A scenario file (runtime/README.md) can grant permissions and add a simulated
// camera whose frames are a test pattern or an image; those frames are always
// labelled SIMULATED, in the picture and in the preview window.

extension AVMediaType {
    /// The scenario permission behind a media type, if it has one.
    var scenarioPermission: PermissionKind? {
        switch self {
        case .video: .camera
        case .audio: .microphone
        default: nil
        }
    }
}

extension AVAuthorizationStatus {
    init(_ status: PermissionStatus) {
        switch status {
        case .notDetermined: self = .notDetermined
        case .restricted: self = .restricted
        case .denied: self = .denied
        case .authorized, .limited, .provisional: self = .authorized
        }
    }
}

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
        public let devices: [AVCaptureDevice]

        public init(deviceTypes: [DeviceType], mediaType: AVMediaType?, position: Position) {
            if mediaType == .video || (mediaType == nil && deviceTypes.contains(.builtInWideAngleCamera)),
               let camera = AVCaptureDevice.simulatedCamera {
                devices = position == .unspecified || position == camera.position ? [camera] : []
            } else {
                devices = []
                OpenIOSStub.note("AVFoundation", "no camera or microphone exists in the simulator.")
            }
        }
    }

    /// The camera a scenario adds, or nil without a `camera` section.
    nonisolated(unsafe) static let simulatedCamera: AVCaptureDevice? = {
        guard OpenIOSScenario.scenario.camera != nil else { return nil }
        return AVCaptureDevice(simulated: true)
    }()

    public let uniqueID: String
    public let localizedName: String
    public let position: Position
    let isSimulatedCamera: Bool
    public var formats: [AVCaptureDeviceFormat] = []
    public var activeFormat = AVCaptureDeviceFormat()
    public var activeVideoMinFrameDuration = CMTime.invalid
    public var activeVideoMaxFrameDuration = CMTime.invalid

    init(simulated: Bool = false) {
        isSimulatedCamera = simulated
        uniqueID = simulated ? "openios-sim-camera" : "openios-sim-none"
        localizedName = simulated ? "Simulated camera" : "No camera"
        position = .back
    }

    /// Reads the scenario permission; without a scenario file it is denied,
    /// as there is no hardware to grant access to.
    public class func authorizationStatus(for mediaType: AVMediaType) -> AVAuthorizationStatus {
        guard let kind = mediaType.scenarioPermission else { return .denied }
        let status = AVAuthorizationStatus(OpenIOSScenario.status(of: kind))
        noteUse(kind)
        return status
    }

    public class func requestAccess(for mediaType: AVMediaType) async -> Bool {
        guard let kind = mediaType.scenarioPermission else { return false }
        OpenIOSScenario.request(kind)
        noteUse(kind)
        return OpenIOSScenario.isGranted(kind)
    }

    /// Without a scenario camera there is no device, so this is nil.
    public class func `default`(for mediaType: AVMediaType) -> AVCaptureDevice? {
        mediaType == .video ? simulatedCamera : nil
    }

    /// Tells the preview window which simulated service the app touched.
    static func noteUse(_ kind: PermissionKind) {
        let status = OpenIOSScenario.status(of: kind).rawValue
        if OpenIOSScenario.isLoaded {
            switch kind {
            case .camera:
                let source: String
                switch OpenIOSScenario.scenario.camera?.source {
                case .testPattern: source = "test pattern"
                case .image: source = "image file"
                case nil: source = "no camera"
                }
                let size = OpenIOSScenario.cameraSize.map { " \($0.width)x\($0.height)" } ?? ""
                OpenIOSScenario.markActive("camera", "Camera: \(source)\(size), permission \(status)")
            case .microphone:
                OpenIOSScenario.markActive("microphone", "Microphone: permission \(status), no audio is captured")
            default: break
            }
        } else {
            OpenIOSStub.note("AVFoundation", "camera and microphone access is always denied.")
        }
    }

    public func lockForConfiguration() throws {
        if !isSimulatedCamera { throw AVStub.error("AVCaptureDevice.lockForConfiguration") }
    }
    public func unlockForConfiguration() {}
}

// MARK: - Session

public class AVCaptureInput: Equatable {
    public init() {}

    public static func == (lhs: AVCaptureInput, rhs: AVCaptureInput) -> Bool { lhs === rhs }
}

public final class AVCaptureDeviceInput: AVCaptureInput {
    public let device: AVCaptureDevice

    /// Fails without a simulated camera, and, as on a device, when the scenario denies camera access.
    public init(device: AVCaptureDevice) throws {
        self.device = device
        super.init()
        guard device.isSimulatedCamera else { throw AVStub.error("AVCaptureDeviceInput") }
        guard OpenIOSScenario.isGranted(.camera) else {
            throw OpenIOSStubError(framework: "AVFoundation",
                                   operation: "AVCaptureDeviceInput (camera permission is \(OpenIOSScenario.status(of: .camera).rawValue) in the scenario)")
        }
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

    open func connection(with mediaType: AVMediaType) -> AVCaptureConnection? { nil }
}

public protocol AVCaptureVideoDataOutputSampleBufferDelegate: AnyObject {
    func captureOutput(_ output: AVCaptureOutput, didOutput sampleBuffer: CMSampleBuffer, from connection: AVCaptureConnection)
}

public protocol AVCaptureAudioDataOutputSampleBufferDelegate: AnyObject {
    func captureOutput(_ output: AVCaptureOutput, didOutput sampleBuffer: CMSampleBuffer, from connection: AVCaptureConnection)
}

public final class AVCaptureVideoDataOutput: AVCaptureOutput {
    public var alwaysDiscardsLateVideoFrames = true
    public var videoSettings: [String: Any]! = [kCVPixelBufferPixelFormatTypeKey: kCVPixelFormatType_32BGRA]
    weak var sampleDelegate: AVCaptureVideoDataOutputSampleBufferDelegate?
    var sampleQueue: DispatchQueue?
    let simulatedConnection = AVCaptureConnection()

    /// The delegate gets frames from the scenario camera once the session runs.
    public func setSampleBufferDelegate(_ delegate: AVCaptureVideoDataOutputSampleBufferDelegate?, queue: DispatchQueue?) {
        sampleDelegate = delegate
        sampleQueue = queue
    }

    public override func connection(with mediaType: AVMediaType) -> AVCaptureConnection? {
        mediaType == .video && AVCaptureDevice.simulatedCamera != nil ? simulatedConnection : nil
    }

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
    private var runToken = 0

    public init() {}

    public func beginConfiguration() {}
    public func commitConfiguration() {}

    public func canAddInput(_ input: AVCaptureInput) -> Bool { true }
    public func addInput(_ input: AVCaptureInput) { inputs.append(input) }
    public func removeInput(_ input: AVCaptureInput) { inputs.removeAll { $0 === input } }

    public func canAddOutput(_ output: AVCaptureOutput) -> Bool { true }
    public func addOutput(_ output: AVCaptureOutput) { outputs.append(output) }

    /// Runs only with a simulated camera: permission granted, a camera input
    /// added. Otherwise nothing runs, as before. Frames go to the video data
    /// output's delegate; headless runs deliver them all at once and in order.
    public func startRunning() {
        let hasCamera = inputs.contains { ($0 as? AVCaptureDeviceInput)?.device.isSimulatedCamera == true }
        guard hasCamera, OpenIOSScenario.isGranted(.camera), let camera = OpenIOSScenario.scenario.camera else {
            if OpenIOSScenario.isLoaded {
                AVCaptureDevice.noteUse(.camera)
            } else {
                OpenIOSStub.note("AVFoundation", "AVCaptureSession does not run.")
            }
            return
        }
        isRunning = true
        runToken += 1
        let token = runToken
        AVCaptureDevice.noteUse(.camera)
        let outputs = self.outputs.compactMap { $0 as? AVCaptureVideoDataOutput }
        let interval = 1.0 / camera.frameRate
        for index in 0..<camera.frameCount {
            let deliver: @Sendable () -> Void = { [weak self] in
                guard let self, self.isRunning, self.runToken == token else { return }
                guard let frame = OpenIOSScenario.cameraFrame(index: index),
                      let buffer = AVCaptureSession.pixelBuffer(frame) else { return }
                let sample = CMSampleBuffer(imageBuffer: buffer,
                                            presentationTimeStamp: CMTime(seconds: Double(index) * interval, preferredTimescale: 600))
                for output in outputs {
                    output.sampleDelegate?.captureOutput(output, didOutput: sample, from: output.simulatedConnection)
                }
            }
            if OpenIOSScenario.isHeadless {
                deliver()
            } else {
                let queue = outputs.first?.sampleQueue ?? .main
                queue.asyncAfter(deadline: .now() + interval * Double(index), execute: deliver)
            }
        }
    }

    public func stopRunning() {
        isRunning = false
        runToken += 1
    }

    static func pixelBuffer(_ frame: ScenarioFrame) -> CVPixelBuffer? {
        var buffer: CVPixelBuffer?
        let pool = CVPixelBufferPool(width: frame.width, height: frame.height)
        guard CVPixelBufferPoolCreatePixelBuffer(kCFAllocatorDefault, pool, &buffer) == kCVReturnSuccess,
              let buffer, let base = CVPixelBufferGetBaseAddress(buffer) else { return nil }
        let stride = CVPixelBufferGetBytesPerRow(buffer)
        frame.bgra.withUnsafeBytes { source in
            for y in 0..<frame.height {
                (base + y * stride).copyMemory(from: source.baseAddress! + y * frame.width * 4, byteCount: frame.width * 4)
            }
        }
        return buffer
    }
}

public final class AVCaptureVideoPreviewLayer: CALayer {
    public var session: AVCaptureSession?
    public var videoGravity: AVLayerVideoGravity = .resizeAspect
    public private(set) var connection: AVCaptureConnection?

    public required init() { super.init() }
}
