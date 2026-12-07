@_exported import CoreGraphics
@_exported import QuartzCore
import Foundation
import SwiftUI

// UIKit views and controllers. The tree is real (subviews, geometry, targets),
// but nothing is drawn and no touch or key events are delivered: UIKit does not
// exist on Windows, and the simulator renders SwiftUI only. A UIKit view hosted
// through UIViewRepresentable is shown as a labelled placeholder.

// MARK: - Layout

public struct UILayoutPriority: RawRepresentable, Hashable, Comparable, Sendable {
    public let rawValue: Float
    public init(rawValue: Float) { self.rawValue = rawValue }
    public init(_ rawValue: Float) { self.rawValue = rawValue }
    public static let required = UILayoutPriority(1000)
    public static let defaultHigh = UILayoutPriority(750)
    public static let defaultLow = UILayoutPriority(250)
    public static func < (lhs: UILayoutPriority, rhs: UILayoutPriority) -> Bool { lhs.rawValue < rhs.rawValue }
}

public enum NSLayoutConstraintAxis: Int, Sendable { case horizontal, vertical }

public final class NSLayoutConstraint {
    public var constant: CGFloat
    public var isActive = false

    init(constant: CGFloat) { self.constant = constant }

    public static func activate(_ constraints: [NSLayoutConstraint]) {
        for constraint in constraints { constraint.isActive = true }
    }

    public static func deactivate(_ constraints: [NSLayoutConstraint]) {
        for constraint in constraints { constraint.isActive = false }
    }
}

open class NSLayoutAnchor<AnchorType> {
    public init() {}

    public func constraint(equalTo anchor: NSLayoutAnchor<AnchorType>, constant: CGFloat = 0) -> NSLayoutConstraint {
        NSLayoutConstraint(constant: constant)
    }

    public func constraint(greaterThanOrEqualTo anchor: NSLayoutAnchor<AnchorType>, constant: CGFloat = 0) -> NSLayoutConstraint {
        NSLayoutConstraint(constant: constant)
    }

    public func constraint(lessThanOrEqualTo anchor: NSLayoutAnchor<AnchorType>, constant: CGFloat = 0) -> NSLayoutConstraint {
        NSLayoutConstraint(constant: constant)
    }
}

public class NSLayoutXAxisAnchor: NSLayoutAnchor<NSLayoutXAxisAnchor> {}
public class NSLayoutYAxisAnchor: NSLayoutAnchor<NSLayoutYAxisAnchor> {}

public class NSLayoutDimension: NSLayoutAnchor<NSLayoutDimension> {
    public func constraint(equalToConstant constant: CGFloat) -> NSLayoutConstraint {
        NSLayoutConstraint(constant: constant)
    }

    public func constraint(greaterThanOrEqualToConstant constant: CGFloat) -> NSLayoutConstraint {
        NSLayoutConstraint(constant: constant)
    }
}

public final class UILayoutGuide {
    public let leadingAnchor = NSLayoutXAxisAnchor()
    public let trailingAnchor = NSLayoutXAxisAnchor()
    public let topAnchor = NSLayoutYAxisAnchor()
    public let bottomAnchor = NSLayoutYAxisAnchor()
    public let widthAnchor = NSLayoutDimension()
    public let heightAnchor = NSLayoutDimension()
}

// MARK: - Responder, view

open class UIResponder: NSObject {
    public private(set) var isFirstResponder = false

    open var canBecomeFirstResponder: Bool { false }
    open var keyCommands: [UIKeyCommand]? { nil }

    @discardableResult
    open func becomeFirstResponder() -> Bool {
        guard canBecomeFirstResponder else { return false }
        isFirstResponder = true
        return true
    }

    @discardableResult
    open func resignFirstResponder() -> Bool {
        isFirstResponder = false
        return true
    }
}

open class UIView: UIResponder {
    public static let noIntrinsicMetric: CGFloat = -1

    open class var layerClass: AnyClass { CALayer.self }

    public let layer: CALayer
    open var frame: CGRect { didSet { layer.frame = frame } }
    open var bounds: CGRect { CGRect(origin: .zero, size: frame.size) }
    open var backgroundColor: UIColor?
    open var tintColor: UIColor?
    open var isUserInteractionEnabled = true
    open var isHidden = false
    open var alpha: CGFloat = 1
    open var translatesAutoresizingMaskIntoConstraints = true
    open private(set) var subviews: [UIView] = []
    open private(set) weak var superview: UIView?

    public let leadingAnchor = NSLayoutXAxisAnchor()
    public let trailingAnchor = NSLayoutXAxisAnchor()
    public let centerXAnchor = NSLayoutXAxisAnchor()
    public let topAnchor = NSLayoutYAxisAnchor()
    public let bottomAnchor = NSLayoutYAxisAnchor()
    public let centerYAnchor = NSLayoutYAxisAnchor()
    public let widthAnchor = NSLayoutDimension()
    public let heightAnchor = NSLayoutDimension()

    public init(frame: CGRect) {
        self.frame = frame
        let type = (Self.layerClass as? CALayer.Type) ?? CALayer.self
        layer = type.init()
        layer.frame = frame
        super.init()
    }

    public convenience override init() { self.init(frame: .zero) }

    public required init?(coder: NSCoder) {
        frame = .zero
        layer = CALayer()
        super.init()
    }

    open var intrinsicContentSize: CGSize { CGSize(width: UIView.noIntrinsicMetric, height: UIView.noIntrinsicMetric) }

    open func layoutSubviews() {}
    open func addSubview(_ view: UIView) {
        view.superview = self
        subviews.append(view)
    }

    open func removeFromSuperview() {
        superview?.subviews.removeAll { $0 === self }
        superview = nil
    }

    open func setContentHuggingPriority(_ priority: UILayoutPriority, for axis: NSLayoutConstraintAxis) {}
    open func setContentCompressionResistancePriority(_ priority: UILayoutPriority, for axis: NSLayoutConstraintAxis) {}

    /// Runs `actions` at once: the simulator has no animation layer to suppress.
    public class func performWithoutAnimation(_ actions: () -> Void) { actions() }
}

public enum UIInputViewStyle: Int, Sendable { case `default`, keyboard }

open class UIInputView: UIView {
    public let inputViewStyle: UIInputViewStyle

    public init(frame: CGRect, inputViewStyle: UIInputViewStyle) {
        self.inputViewStyle = inputViewStyle
        super.init(frame: frame)
    }

    public required init?(coder: NSCoder) {
        inputViewStyle = .default
        super.init(coder: coder)
    }
}

// MARK: - Scroll view, text view

public enum UIScrollViewContentInsetAdjustmentBehavior: Int, Sendable { case automatic, scrollableAxes, never, always }
public enum UIScrollViewKeyboardDismissMode: Int, Sendable { case none, onDrag, interactive, onDragWithAccessory, interactiveWithAccessory }

open class UIScrollView: UIView {
    open var contentOffset = CGPoint.zero
    open var contentSize = CGSize.zero
    open var isScrollEnabled = true
    open var alwaysBounceVertical = false
    open var showsVerticalScrollIndicator = true
    open var showsHorizontalScrollIndicator = true
    open var contentInsetAdjustmentBehavior: UIScrollViewContentInsetAdjustmentBehavior = .automatic
    open var keyboardDismissMode: UIScrollViewKeyboardDismissMode = .none

    public let contentLayoutGuide = UILayoutGuide()
    public let frameLayoutGuide = UILayoutGuide()

    open func setContentOffset(_ contentOffset: CGPoint, animated: Bool) { self.contentOffset = contentOffset }
}

public enum UITextAutocorrectionType: Int, Sendable { case `default`, no, yes }
public enum UITextAutocapitalizationType: Int, Sendable { case none, words, sentences, allCharacters }
public enum UITextSpellCheckingType: Int, Sendable { case `default`, no, yes }

public protocol UITextViewDelegate: AnyObject {
    func textViewDidChange(_ textView: UITextView)
    func textViewDidBeginEditing(_ textView: UITextView)
    func textViewDidEndEditing(_ textView: UITextView)
}

// Optional in UIKit; defaults make every method optional here too.
extension UITextViewDelegate {
    public func textViewDidChange(_ textView: UITextView) {}
    public func textViewDidBeginEditing(_ textView: UITextView) {}
    public func textViewDidEndEditing(_ textView: UITextView) {}
}

open class UITextView: UIScrollView {
    public let textStorage: NSTextStorage
    public let layoutManager: NSLayoutManager
    public let textContainer: NSTextContainer

    open weak var delegate: UITextViewDelegate?
    open var isEditable = true
    open var isSelectable = true
    open var textContainerInset = UIEdgeInsets(top: 8, left: 0, bottom: 8, right: 0)
    open var selectedRange = NSRange(location: 0, length: 0)
    open var autocorrectionType: UITextAutocorrectionType = .default
    open var autocapitalizationType: UITextAutocapitalizationType = .sentences
    open var spellCheckingType: UITextSpellCheckingType = .default
    open var inputAccessoryView: UIView?

    open var text: String! {
        get { textStorage.string }
        set { textStorage.setAttributedString(NSAttributedString(string: newValue ?? "")) }
    }

    open var attributedText: NSAttributedString! {
        get { textStorage }
        set { textStorage.setAttributedString(newValue ?? NSAttributedString(string: "")) }
    }

    public init(frame: CGRect, textContainer: NSTextContainer?) {
        let storage = NSTextStorage()
        let manager = NSLayoutManager()
        let container = textContainer ?? NSTextContainer(size: CGSize(width: frame.width, height: .greatestFiniteMagnitude))
        manager.addTextContainer(container)
        storage.addLayoutManager(manager)
        textStorage = storage
        layoutManager = manager
        self.textContainer = container
        super.init(frame: frame)
    }

    public override convenience init(frame: CGRect) { self.init(frame: frame, textContainer: nil) }

    public required init?(coder: NSCoder) {
        textStorage = NSTextStorage()
        layoutManager = NSLayoutManager()
        textContainer = NSTextContainer(size: .zero)
        super.init(coder: coder)
    }
}

// MARK: - Controls

public struct UIControlState: OptionSet, Sendable {
    public let rawValue: UInt
    public init(rawValue: UInt) { self.rawValue = rawValue }
    public static let normal = UIControlState([])
    public static let highlighted = UIControlState(rawValue: 1)
}

public struct UIControlEvents: OptionSet, Sendable {
    public let rawValue: UInt
    public init(rawValue: UInt) { self.rawValue = rawValue }
    public static let touchUpInside = UIControlEvents(rawValue: 1 << 6)
}

public final class UIAction {
    public let handler: (UIAction) -> Void
    public init(handler: @escaping (UIAction) -> Void) { self.handler = handler }
}

open class UIControl: UIView {
    public typealias State = UIControlState
    public typealias Event = UIControlEvents

    public private(set) var actions: [(UIAction, Event)] = []

    open func addAction(_ action: UIAction, for events: Event) { actions.append((action, events)) }
}

open class UILabel: UIView {
    open var text: String?
    open var font: UIFont = .systemFont(ofSize: 17)
    open var textColor: UIColor = .label
    open var textAlignment: NSTextAlignment = .natural
}

open class UIButton: UIControl {
    public enum ButtonType: Int, Sendable { case custom, system }

    public struct Configuration {
        public enum CornerStyle: Int, Sendable { case dynamic, fixed, capsule, large, medium, small }

        public var cornerStyle: CornerStyle = .dynamic
        public var baseBackgroundColor: UIColor?
        public var baseForegroundColor: UIColor?
        public var contentInsets = NSDirectionalEdgeInsets.zero
        public var attributedTitle: AttributedString?
        public var title: String?

        public static func plain() -> Configuration { Configuration() }
        public static func gray() -> Configuration { Configuration() }
        public static func filled() -> Configuration { Configuration() }
    }

    public let titleLabel: UILabel? = UILabel(frame: .zero)
    open var configuration: Configuration?

    public init(type: ButtonType) { super.init(frame: .zero) }

    public convenience init(configuration: Configuration) {
        self.init(type: .custom)
        self.configuration = configuration
    }

    public required init?(coder: NSCoder) { super.init(coder: coder) }

    open func setTitle(_ title: String?, for state: UIControl.State) { titleLabel?.text = title }
    open func setTitleColor(_ color: UIColor?, for state: UIControl.State) {}
}

public enum UIStackAxis: Int, Sendable { case horizontal, vertical }

open class UIStackView: UIView {
    public enum Alignment: Int, Sendable { case fill, leading, top, firstBaseline, center, trailing, bottom }

    open var axis: NSLayoutConstraintAxis = .horizontal
    open var spacing: CGFloat = 0
    open var alignment: Alignment = .fill
    open private(set) var arrangedSubviews: [UIView] = []

    open func addArrangedSubview(_ view: UIView) {
        arrangedSubviews.append(view)
        addSubview(view)
    }
}

open class UIActivityIndicatorView: UIView {
    public enum Style: Int, Sendable { case medium, large }

    public private(set) var isAnimating = false

    public init(style: Style) { super.init(frame: .zero) }

    public required init?(coder: NSCoder) { super.init(coder: coder) }

    open func startAnimating() { isAnimating = true }
    open func stopAnimating() { isAnimating = false }
}

// MARK: - View controllers

open class UIViewController: UIResponder {
    open private(set) lazy var view: UIView = UIView(frame: .zero)

    public required init?(coder: NSCoder) { super.init() }

    public override init() { super.init() }

    open func viewDidLoad() {}
    open func viewDidAppear(_ animated: Bool) {}
}

open class UIActivityViewController: UIViewController {
    public let activityItems: [Any]

    public init(activityItems: [Any], applicationActivities: [Any]?) {
        self.activityItems = activityItems
        super.init()
    }

    public required init?(coder: NSCoder) {
        activityItems = []
        super.init(coder: coder)
    }
}

// MARK: - Keys

public struct UIKeyModifierFlags: OptionSet, Sendable {
    public let rawValue: Int
    public init(rawValue: Int) { self.rawValue = rawValue }
    public static let shift = UIKeyModifierFlags(rawValue: 1 << 17)
    public static let command = UIKeyModifierFlags(rawValue: 1 << 20)
}

public final class UIKeyCommand {
    public static let inputUpArrow = "UIKeyInputUpArrow"
    public static let inputDownArrow = "UIKeyInputDownArrow"
    public static let inputLeftArrow = "UIKeyInputLeftArrow"
    public static let inputRightArrow = "UIKeyInputRightArrow"
    public static let inputPageUp = "UIKeyInputPageUp"
    public static let inputPageDown = "UIKeyInputPageDown"

    public let input: String?
    public let modifierFlags: UIKeyModifierFlags
    public let action: Selector
    public var title = ""
    public var wantsPriorityOverSystemBehavior = false

    public init(input: String, modifierFlags: UIKeyModifierFlags, action: Selector) {
        self.input = input
        self.modifierFlags = modifierFlags
        self.action = action
    }
}

// MARK: - Singletons

/// Text only. The simulator has no system pasteboard bridge.
public final class UIPasteboard: @unchecked Sendable {
    public static let isOpenIOSSimulatorStub = true

    nonisolated(unsafe) public static let general = UIPasteboard()

    /// In-process only; never reaches the Windows clipboard.
    public var string: String?
}

public final class UIApplication: @unchecked Sendable {
    nonisolated(unsafe) public static let shared = UIApplication()

    public var isIdleTimerDisabled = false
}

public class UIFeedbackGenerator {
    public init() {}
}

/// Haptics do nothing on Windows.
public final class UIImpactFeedbackGenerator: UIFeedbackGenerator {
    public enum FeedbackStyle: Int, Sendable { case light, medium, heavy, soft, rigid }

    public init(style: FeedbackStyle) { super.init() }

    public func prepare() {}
    public func impactOccurred() {}
}

public final class UINotificationFeedbackGenerator: UIFeedbackGenerator {
    public enum FeedbackType: Int, Sendable { case success, warning, error }

    public func prepare() {}
    public func notificationOccurred(_ type: FeedbackType) {}
}

/// Carries encoded bytes or a `CGImage` handle. Nothing is decoded.
public final class UIImage: @unchecked Sendable {
    public static let isOpenIOSSimulatorStub = true

    public let cgImage: CGImage?
    let data: Data?

    /// nil when `data` is empty: nothing can decode it here.
    public init?(data: Data) {
        guard !data.isEmpty else { return nil }
        self.data = data
        cgImage = nil
    }

    public init(cgImage: CGImage) {
        self.cgImage = cgImage
        data = cgImage.data
    }

    public func jpegData(compressionQuality: CGFloat) -> Data? { data }
    public func pngData() -> Data? { data }
}

// MARK: - SwiftUI bridging

extension Image {
    /// Nothing is decoded, so the image is drawn as a labelled placeholder.
    public init(uiImage: UIImage) { self.init(_oiPlaceholder: "UIImage") }
}

public struct UIViewRepresentableContext<Representable: UIViewRepresentable> {
    public let coordinator: Representable.Coordinator
}

@MainActor
public protocol UIViewRepresentable: View {
    associatedtype UIViewType: UIView
    associatedtype Coordinator = Void
    typealias Context = UIViewRepresentableContext<Self>

    func makeUIView(context: Context) -> UIViewType
    func updateUIView(_ uiView: UIViewType, context: Context)
    func makeCoordinator() -> Coordinator
}

extension UIViewRepresentable where Coordinator == Void {
    public func makeCoordinator() {}
}

extension UIViewRepresentable {
    /// The simulator does not run UIKit: text views are drawn as text, anything
    /// else as a labelled placeholder (see Hosting.swift).
    public var body: some View {
        _OIHostedUIView(representable: self)
    }
}

public struct UIViewControllerRepresentableContext<Representable: UIViewControllerRepresentable> {
    public let coordinator: Representable.Coordinator
}

@MainActor
public protocol UIViewControllerRepresentable: View {
    associatedtype UIViewControllerType: UIViewController
    associatedtype Coordinator = Void
    typealias Context = UIViewControllerRepresentableContext<Self>

    func makeUIViewController(context: Context) -> UIViewControllerType
    func updateUIViewController(_ uiViewController: UIViewControllerType, context: Context)
    func makeCoordinator() -> Coordinator
}

extension UIViewControllerRepresentable where Coordinator == Void {
    public func makeCoordinator() {}
}

extension UIViewControllerRepresentable {
    public var body: some View {
        _OIPlaceholderView(label: "UIKit view controller (not rendered in the OpenIOS simulator)")
    }
}
