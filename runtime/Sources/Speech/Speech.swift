import AVFoundation
import Foundation
import OpenIOSScenario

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
    public private(set) var isFinishing = false
    public func cancel() { isCancelled = true }
    public func finish() { isFinishing = true }
}

extension SFSpeechRecognizerAuthorizationStatus {
    init(_ status: PermissionStatus) {
        switch status {
        case .notDetermined: self = .notDetermined
        case .restricted: self = .restricted
        case .denied: self = .denied
        case .authorized, .limited, .provisional: self = .authorized
        }
    }
}

/// There is no speech model in the simulator. Without a scenario,
/// `init?(locale:)` returns nil, the same answer a device gives for a language
/// it cannot recognise, so apps take their "voice tracking unavailable" path,
/// and authorization is always denied. A scenario with a `speech` section makes
/// a recognizer that replays the scripted transcript; it recognises nothing
/// from the audio the app appends.
public final class SFSpeechRecognizer: @unchecked Sendable {
    public static let isOpenIOSSimulatorStub = true

    public let locale: Locale
    public var supportsOnDeviceRecognition: Bool { true }
    public var isAvailable: Bool { true }
    public var defaultTaskHint: SFSpeechRecognitionTaskHint = .unspecified

    private static func normalized(_ identifier: String) -> String {
        identifier.replacingOccurrences(of: "_", with: "-").lowercased()
    }

    public init?(locale: Locale) {
        guard let speech = OpenIOSScenario.scenario.speech else {
            OpenIOSStub.note("Speech", "no recognizer exists; SFSpeechRecognizer(locale:) returns nil.")
            return nil
        }
        guard Self.normalized(locale.identifier) == Self.normalized(speech.locale) else {
            OpenIOSStub.note("Speech", "the scenario only scripts \(speech.locale); other locales return nil.")
            return nil
        }
        self.locale = locale
        Self.noteUse()
    }

    public convenience init?() { self.init(locale: Locale(identifier: OpenIOSScenario.scenario.speech?.locale ?? "en-US")) }

    public static func supportedLocales() -> Set<Locale> {
        OpenIOSScenario.scenario.speech.map { [Locale(identifier: $0.locale)] } ?? []
    }

    public static func authorizationStatus() -> SFSpeechRecognizerAuthorizationStatus {
        guard OpenIOSScenario.isLoaded else {
            OpenIOSStub.note("Speech", "speech recognition permission is always denied.")
            return .denied
        }
        noteUse()
        return SFSpeechRecognizerAuthorizationStatus(OpenIOSScenario.status(of: .speech))
    }

    public static func requestAuthorization(_ handler: @escaping @Sendable (SFSpeechRecognizerAuthorizationStatus) -> Void) {
        if OpenIOSScenario.isLoaded { OpenIOSScenario.request(.speech) }
        handler(authorizationStatus())
    }

    static func noteUse() {
        let status = OpenIOSScenario.status(of: .speech).rawValue
        let lines = OpenIOSScenario.scenario.speech?.lines.count ?? 0
        let script = lines == 0 ? "no transcript" : "scripted transcript, \(lines) line\(lines == 1 ? "" : "s")"
        OpenIOSScenario.markActive("speech", "Speech: \(script), permission \(status)")
    }

    /// Replays the scripted transcript, partial results first. Without a
    /// scenario it completes at once with an error and no result. With
    /// permission denied it fails the way a device does. Headless runs deliver
    /// every result at once, in order.
    public func recognitionTask(with request: SFSpeechRecognitionRequest,
                                resultHandler: @escaping @Sendable (SFSpeechRecognitionResult?, Error?) -> Void) -> SFSpeechRecognitionTask {
        let task = SFSpeechRecognitionTask()
        guard let speech = OpenIOSScenario.scenario.speech else {
            resultHandler(nil, OpenIOSStubError(framework: "Speech", operation: "SFSpeechRecognizer.recognitionTask"))
            return task
        }
        Self.noteUse()
        guard OpenIOSScenario.isGranted(.speech) else {
            resultHandler(nil, OpenIOSStubError(framework: "Speech",
                                                operation: "SFSpeechRecognizer.recognitionTask (speech permission is \(OpenIOSScenario.status(of: .speech).rawValue) in the scenario)"))
            return task
        }
        let partial = request.shouldReportPartialResults
        for line in speech.lines where partial || line.isFinal {
            let deliver: @Sendable () -> Void = {
                guard !task.isCancelled else { return }
                resultHandler(SFSpeechRecognitionResult(text: line.text, isFinal: line.isFinal), nil)
            }
            if OpenIOSScenario.isHeadless {
                deliver()
            } else {
                DispatchQueue.main.asyncAfter(deadline: .now() + .milliseconds(line.atMs), execute: deliver)
            }
        }
        return task
    }
}
