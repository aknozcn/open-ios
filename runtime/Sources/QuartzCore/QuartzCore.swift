@_exported import CoreGraphics

/// Backing layer of a `UIView`. Geometry is stored, nothing is composited.
open class CALayer {
    open var frame: CGRect = .zero
    open var bounds: CGRect = .zero
    open var cornerRadius: CGFloat = 0
    open var cornerCurve: CornerCurve = .circular
    open var backgroundColor: CGColor?

    public required init() {}

    public enum CornerCurve: Sendable { case circular, continuous }
}

/// Implicit-animation grouping. Without a renderer there is nothing to animate,
/// so this only tracks the disable-actions flag.
public final class CATransaction {
    nonisolated(unsafe) private static var depth = 0
    nonisolated(unsafe) private static var actionsDisabled = false

    public static func begin() { depth += 1 }
    public static func commit() {
        depth = max(0, depth - 1)
        if depth == 0 { actionsDisabled = false }
    }
    public static func setDisableActions(_ flag: Bool) { actionsDisabled = flag }
    public static func disableActions() -> Bool { actionsDisabled }
}

/// A display link that never fires: the simulator host drives frames itself.
/// Use `isOpenIOSSimulatorStub` to detect it.
public final class CADisplayLink {
    public static let isOpenIOSSimulatorStub = true

    public private(set) var timestamp: CFTimeInterval = 0
    public private(set) var targetTimestamp: CFTimeInterval = 0
    public var preferredFramesPerSecond = 0
    public var isPaused = false
    public private(set) var isInvalidated = false
    public let target: AnyObject
    public let selector: Selector

    public init(target: Any, selector: Selector) {
        self.target = target as AnyObject
        self.selector = selector
        OpenIOSStub.note("QuartzCore", "CADisplayLink never fires; the scroll clock does not run.")
    }

    public func add(to runLoop: RunLoop, forMode mode: RunLoop.Mode) {}
    public func invalidate() { isInvalidated = true }
}
