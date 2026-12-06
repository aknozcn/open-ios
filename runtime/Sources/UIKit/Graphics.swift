@_exported import CoreGraphics
@_exported import QuartzCore
import Foundation
import SwiftUI

// Colours, fonts and text attributes. They are plain values: nothing here
// measures or draws text, because the simulator has no TextKit.

// MARK: - Insets

public struct UIEdgeInsets: Equatable, Sendable {
    public var top: CGFloat, left: CGFloat, bottom: CGFloat, right: CGFloat

    public init() { top = 0; left = 0; bottom = 0; right = 0 }

    public init(top: CGFloat, left: CGFloat, bottom: CGFloat, right: CGFloat) {
        self.top = top; self.left = left; self.bottom = bottom; self.right = right
    }

    public static let zero = UIEdgeInsets()
}

public struct NSDirectionalEdgeInsets: Equatable, Sendable {
    public var top: CGFloat, leading: CGFloat, bottom: CGFloat, trailing: CGFloat

    public init() { top = 0; leading = 0; bottom = 0; trailing = 0 }

    public init(top: CGFloat, leading: CGFloat, bottom: CGFloat, trailing: CGFloat) {
        self.top = top; self.leading = leading; self.bottom = bottom; self.trailing = trailing
    }

    public static let zero = NSDirectionalEdgeInsets()
}

// MARK: - Traits

public enum UIUserInterfaceStyle: Int, Sendable {
    case unspecified, light, dark
}

public final class UITraitCollection: @unchecked Sendable {
    public let userInterfaceStyle: UIUserInterfaceStyle

    public init(userInterfaceStyle: UIUserInterfaceStyle) { self.userInterfaceStyle = userInterfaceStyle }

    /// The simulator draws in light appearance.
    public static let current = UITraitCollection(userInterfaceStyle: .light)
}

// MARK: - Colour

public class UIColor: @unchecked Sendable {
    public let red: CGFloat
    public let green: CGFloat
    public let blue: CGFloat
    public let alpha: CGFloat
    private let provider: ((UITraitCollection) -> UIColor)?

    public init(red: CGFloat, green: CGFloat, blue: CGFloat, alpha: CGFloat) {
        self.red = red; self.green = green; self.blue = blue; self.alpha = alpha
        provider = nil
    }

    public convenience init(white: CGFloat, alpha: CGFloat) {
        self.init(red: white, green: white, blue: white, alpha: alpha)
    }

    /// A colour that depends on the trait collection, resolved when used.
    public init(dynamicProvider: @escaping (UITraitCollection) -> UIColor) {
        let resolved = dynamicProvider(.current)
        red = resolved.red; green = resolved.green; blue = resolved.blue; alpha = resolved.alpha
        provider = dynamicProvider
    }

    public convenience init(_ dynamicProvider: @escaping (UITraitCollection) -> UIColor) {
        self.init(dynamicProvider: dynamicProvider)
    }

    /// Converts a SwiftUI colour. SwiftUI's colour is read back by reflection.
    public convenience init(_ color: Color) {
        let c = Self.components(of: color)
        self.init(red: c.red, green: c.green, blue: c.blue, alpha: c.alpha)
    }

    public func resolvedColor(with traits: UITraitCollection) -> UIColor { provider?(traits) ?? self }

    public func withAlphaComponent(_ alpha: CGFloat) -> UIColor {
        UIColor(red: red, green: green, blue: blue, alpha: alpha)
    }

    public static let white = UIColor(white: 1, alpha: 1)
    public static let black = UIColor(white: 0, alpha: 1)
    public static let clear = UIColor(white: 0, alpha: 0)
    public static let label = UIColor { $0.userInterfaceStyle == .dark ? .white : .black }
    public static let secondaryLabel = UIColor(red: 0.24, green: 0.24, blue: 0.26, alpha: 0.6)
    public static let systemBackground = UIColor { $0.userInterfaceStyle == .dark ? .black : .white }
    public static let secondarySystemBackground = UIColor(red: 0.95, green: 0.95, blue: 0.97, alpha: 1)

    /// Reads `Color.rgba` (internal to the SwiftUI runtime) through reflection.
    static func components(of color: Color) -> (red: CGFloat, green: CGFloat, blue: CGFloat, alpha: CGFloat) {
        for child in Mirror(reflecting: color).children where child.label == "rgba" {
            var values: [String: UInt8] = [:]
            for part in Mirror(reflecting: child.value).children {
                if let name = part.label, let byte = part.value as? UInt8 { values[name] = byte }
            }
            func unit(_ key: String, _ fallback: CGFloat) -> CGFloat {
                values[key].map { CGFloat($0) / 255 } ?? fallback
            }
            return (unit("r", 0), unit("g", 0), unit("b", 0), unit("a", 1))
        }
        return (0, 0, 0, 1)
    }
}

extension Color {
    /// SwiftUI colour from a UIKit colour (resolved in light appearance).
    public init(uiColor: UIColor) {
        let c = uiColor.resolvedColor(with: .current)
        self.init(red: Double(c.red), green: Double(c.green), blue: Double(c.blue), opacity: Double(c.alpha))
    }
}

// MARK: - Fonts

public class UIFont: @unchecked Sendable {
    public struct Weight: RawRepresentable, Hashable, Sendable {
        public let rawValue: CGFloat
        public init(rawValue: CGFloat) { self.rawValue = rawValue }
        public static let ultraLight = Weight(rawValue: -0.8)
        public static let light = Weight(rawValue: -0.4)
        public static let regular = Weight(rawValue: 0)
        public static let medium = Weight(rawValue: 0.23)
        public static let semibold = Weight(rawValue: 0.3)
        public static let bold = Weight(rawValue: 0.4)
        public static let heavy = Weight(rawValue: 0.56)
        public static let black = Weight(rawValue: 0.62)
    }

    public struct TextStyle: RawRepresentable, Hashable, Sendable {
        public let rawValue: String
        public init(rawValue: String) { self.rawValue = rawValue }
        public static let largeTitle = TextStyle(rawValue: "largeTitle")
        public static let title1 = TextStyle(rawValue: "title1")
        public static let title2 = TextStyle(rawValue: "title2")
        public static let title3 = TextStyle(rawValue: "title3")
        public static let headline = TextStyle(rawValue: "headline")
        public static let subheadline = TextStyle(rawValue: "subheadline")
        public static let body = TextStyle(rawValue: "body")
        public static let callout = TextStyle(rawValue: "callout")
        public static let footnote = TextStyle(rawValue: "footnote")
        public static let caption1 = TextStyle(rawValue: "caption1")
        public static let caption2 = TextStyle(rawValue: "caption2")
    }

    public let pointSize: CGFloat
    public let weight: Weight
    public let isMonospaced: Bool

    public init(size: CGFloat, weight: Weight = .regular, monospaced: Bool = false) {
        pointSize = size
        self.weight = weight
        isMonospaced = monospaced
    }

    public static func systemFont(ofSize size: CGFloat, weight: Weight = .regular) -> UIFont {
        UIFont(size: size, weight: weight)
    }

    public static func systemFont(ofSize size: CGFloat) -> UIFont { UIFont(size: size) }

    public static func monospacedSystemFont(ofSize size: CGFloat, weight: Weight) -> UIFont {
        UIFont(size: size, weight: weight, monospaced: true)
    }
}

extension UIFont: Hashable {
    public static func == (lhs: UIFont, rhs: UIFont) -> Bool {
        lhs.pointSize == rhs.pointSize && lhs.weight == rhs.weight && lhs.isMonospaced == rhs.isMonospaced
    }

    public func hash(into hasher: inout Hasher) {
        hasher.combine(pointSize)
        hasher.combine(weight)
        hasher.combine(isMonospaced)
    }
}

/// `AttributeContainer.font`, as in Apple's UIKit attribute scope.
public enum UIKitFontAttribute: AttributedStringKey {
    public typealias Value = UIFont
    public static let name = "NSFont"
}

extension AttributeScopes {
    public struct UIKitAttributes: AttributeScope {
        public let font: UIKitFontAttribute
    }

    public var uiKit: UIKitAttributes.Type { UIKitAttributes.self }
}

extension AttributeDynamicLookup {
    public subscript<T: AttributedStringKey>(dynamicMember keyPath: KeyPath<AttributeScopes.UIKitAttributes, T>) -> T {
        self[T.self]
    }
}

/// Dynamic Type scaling. The simulator runs at the default content size, so a
/// scaled font equals its base font.
public final class UIFontMetrics: @unchecked Sendable {
    public let textStyle: UIFont.TextStyle

    public init(forTextStyle textStyle: UIFont.TextStyle) { self.textStyle = textStyle }

    public func scaledFont(for font: UIFont) -> UIFont { font }
    public func scaledValue(for value: CGFloat) -> CGFloat { value }
}

extension Font {
    /// SwiftUI font from a UIKit font (size and weight only).
    public init(_ font: UIFont) {
        let weight: Font.Weight = switch font.weight.rawValue {
        case ..<0.15: .regular
        case ..<0.27: .medium
        case ..<0.35: .semibold
        default: .bold
        }
        self = Font.system(size: font.pointSize, weight: weight)
    }
}

// MARK: - Text attributes

public enum NSTextAlignment: Int, Sendable {
    case left, center, right, justified, natural
}

public enum NSLineBreakMode: Int, Sendable {
    case byWordWrapping, byCharWrapping, byClipping, byTruncatingHead, byTruncatingTail, byTruncatingMiddle
}

open class NSParagraphStyle: @unchecked Sendable {
    public var alignment: NSTextAlignment = .natural
    public var lineHeightMultiple: CGFloat = 0
    public var paragraphSpacing: CGFloat = 0
    public var paragraphSpacingBefore: CGFloat = 0
    public var lineBreakMode: NSLineBreakMode = .byWordWrapping
    public var hyphenationFactor: Float = 0

    public init() {}
}

open class NSMutableParagraphStyle: NSParagraphStyle, @unchecked Sendable {}

extension NSAttributedString.Key {
    public static let font = NSAttributedString.Key("NSFont")
    public static let foregroundColor = NSAttributedString.Key("NSColor")
    public static let backgroundColor = NSAttributedString.Key("NSBackgroundColor")
    public static let kern = NSAttributedString.Key("NSKern")
    public static let paragraphStyle = NSAttributedString.Key("NSParagraphStyle")
}

// MARK: - Rich-text documents

extension NSAttributedString {
    public struct DocumentType: RawRepresentable, Hashable, Sendable {
        public let rawValue: String
        public init(rawValue: String) { self.rawValue = rawValue }
        public static let plain = DocumentType(rawValue: "NSPlainText")
        public static let rtf = DocumentType(rawValue: "NSRTF")
        public static let html = DocumentType(rawValue: "NSHTML")
    }

    public struct DocumentReadingOptionKey: RawRepresentable, Hashable, Sendable {
        public let rawValue: String
        public init(rawValue: String) { self.rawValue = rawValue }
        public static let documentType = DocumentReadingOptionKey(rawValue: "DocumentType")
    }

    /// Always throws: the simulator has no RTF or HTML importer.
    public convenience init(data: Data,
                            options: [DocumentReadingOptionKey: Any] = [:],
                            documentAttributes: UnsafeMutablePointer<NSDictionary?>?) throws {
        throw OpenIOSStubError(framework: "UIKit", operation: "NSAttributedString(data:options:documentAttributes:)")
    }
}
