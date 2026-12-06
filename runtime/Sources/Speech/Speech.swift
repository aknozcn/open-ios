import AVFoundation
import Foundation

public enum SFSpeechRecognizerAuthorizationStatus: Int, Sendable {
    case notDetermined, denied, restricted, authorized
}

public enum SFSpeechRecognitionTaskHint: Int, Sendable {
    case unspecified, dictation, search, confirmation
}

public final class SFTranscription: @unchecked Sendable {
    public let formattedString: String
    init(_ text: String) { formattedString = text }
}

public final class SFSpeechRecognitionResult: @unchecked Sendable {
    public let bestTranscription: SFTranscription
    public let isFinal: Bool
    init(text: String, isFinal: Bool) {
        bestTranscription = SFTranscription(text)
        self.isFinal = isFinal
    }
}

public class SFSpeechRecognitionRequest {
    public var shouldReportPartialResults = true
    public var requiresOnDeviceRecognition = false
    public var taskHint: SFSpeechRecognitionTaskHint = .unspecified
    public var addsPunctuation = false
}

/// Audio is accepted and discarded: nothing is ever recognised.
public final class SFSpeechAudioBufferRecognitionRequest: SFSpeechRecognitionRequest {
    public override init() { super.init() }

    public func append(_ audioPCMBuffer: AVAudioPCMBuffer) {}
    public func appendAudioSampleBuffer(_ sampleBuffer: CMSampleBuffer) {}
    public func endAudio() {}
}

public final class SFSpeechRecognitionTask: @unchecked Sendable {
    public private(set) var isCancelled = false
    public func cancel() { isCancelled = true }
}

/// There is no speech model in the simulator. `init?(locale:)` returns nil, the
/// same answer a device gives for a language it cannot recognise, so apps take
/// their "voice tracking unavailable" path. Authorization is always denied.
public final class SFSpeechRecognizer: @unchecked Sendable {
    public static let isOpenIOSSimulatorStub = true

    public let locale: Locale
    public var supportsOnDeviceRecognition: Bool { false }
    public var isAvailable: Bool { false }

    public init?(locale: Locale) {
        OpenIOSStub.note("Speech", "no recognizer exists; SFSpeechRecognizer(locale:) returns nil.")
        return nil
    }

    public static func supportedLocales() -> Set<Locale> { [] }

    public static func authorizationStatus() -> SFSpeechRecognizerAuthorizationStatus {
        OpenIOSStub.note("Speech", "speech recognition permission is always denied.")
        return .denied
    }

    public static func requestAuthorization(_ handler: @escaping @Sendable (SFSpeechRecognizerAuthorizationStatus) -> Void) {
        handler(authorizationStatus())
    }

    /// Completes at once with an error and no result.
    public func recognitionTask(with request: SFSpeechRecognitionRequest,
                                resultHandler: @escaping @Sendable (SFSpeechRecognitionResult?, Error?) -> Void) -> SFSpeechRecognitionTask {
        resultHandler(nil, OpenIOSStubError(framework: "Speech", operation: "SFSpeechRecognizer.recognitionTask"))
        return SFSpeechRecognitionTask()
    }
}
