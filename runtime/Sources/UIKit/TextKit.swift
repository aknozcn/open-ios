import Foundation

// TextKit 1 types. Storage and containers hold their values; the layout manager
// performs no layout: it reports zero glyphs and zero line fragments. Code that
// measures text through it (the prompter's layout map) therefore sees an empty
// layout. Check `NSLayoutManager.isOpenIOSSimulatorStub`.

open class NSTextContainer: @unchecked Sendable {
    open var size: CGSize
    open var lineFragmentPadding: CGFloat = 5
    open var widthTracksTextView = false
    open var heightTracksTextView = false

    public init(size: CGSize) { self.size = size }
    public convenience init() { self.init(size: .zero) }
}

open class NSLayoutManager: @unchecked Sendable {
    public static let isOpenIOSSimulatorStub = true

    open private(set) var textContainers: [NSTextContainer] = []
    open weak var textStorage: NSTextStorage?

    public init() {}

    open func addTextContainer(_ container: NSTextContainer) { textContainers.append(container) }

    open func ensureLayout(for container: NSTextContainer) {
        OpenIOSStub.note("UIKit", "text layout is not implemented; NSLayoutManager reports no lines.")
    }

    open func glyphRange(for container: NSTextContainer) -> NSRange { NSRange(location: 0, length: 0) }

    open func usedRect(for container: NSTextContainer) -> CGRect { .zero }

    open func characterRange(forGlyphRange glyphRange: NSRange,
                             actualGlyphRange: NSRangePointer?) -> NSRange {
        glyphRange
    }

    /// Never calls `block`: there are no line fragments.
    open func enumerateLineFragments(
        forGlyphRange glyphRange: NSRange,
        using block: (CGRect, CGRect, NSTextContainer, NSRange, UnsafeMutablePointer<ObjCBool>) -> Void
    ) {}
}

open class NSTextStorage: NSMutableAttributedString, @unchecked Sendable {
    open private(set) var layoutManagers: [NSLayoutManager] = []

    public convenience init() { self.init(string: "", attributes: nil) }

    public required init?(coder: NSCoder) { nil }

    public required override init(string str: String, attributes attrs: [NSAttributedString.Key: Any]?) {
        super.init(string: str, attributes: attrs)
    }

    open func addLayoutManager(_ manager: NSLayoutManager) {
        layoutManagers.append(manager)
        manager.textStorage = self
    }
}
