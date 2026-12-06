@_exported import FoundationCompat
import Foundation

public struct NLLanguage: RawRepresentable, Hashable, Sendable {
    public let rawValue: String
    public init(rawValue: String) { self.rawValue = rawValue }
    public init(_ rawValue: String) { self.rawValue = rawValue }

    public static let undetermined = NLLanguage("und")
    public static let english = NLLanguage("en")
    public static let german = NLLanguage("de")
    public static let french = NLLanguage("fr")
    public static let spanish = NLLanguage("es")
    public static let italian = NLLanguage("it")
    public static let portuguese = NLLanguage("pt")
    public static let turkish = NLLanguage("tr")
}

/// Language identification is a trained model on Apple platforms; the
/// simulator has none. It never reports a language, so callers take their
/// "unknown language" path. Check `isOpenIOSSimulatorStub`.
public final class NLLanguageRecognizer {
    public static let isOpenIOSSimulatorStub = true

    public var languageConstraints: [NLLanguage] = []
    public private(set) var dominantLanguage: NLLanguage?

    public init() {}

    public func processString(_ string: String) {
        OpenIOSStub.note("NaturalLanguage", "language detection is not implemented; dominantLanguage stays nil.")
        dominantLanguage = nil
    }

    public func languageHypotheses(withMaximum maxHypotheses: Int) -> [NLLanguage: Double] { [:] }

    public func reset() { dominantLanguage = nil }
}
