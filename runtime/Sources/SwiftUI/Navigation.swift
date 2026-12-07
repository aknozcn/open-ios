import Foundation

// Toolbar types, gestures, animation and the other accepted-and-ignored
// modifiers. NavigationStack and NavigationLink are in NavStack.swift, sheets,
// alerts and confirmation dialogs in Presentation.swift, TabView in
// TabBar.swift. Gestures and animations are accepted and ignored.

public struct NavigationPath {
    var items: [AnyHashable] = []
    public init() {}
    public var count: Int { items.count }
    public var isEmpty: Bool { items.isEmpty }
    public mutating func append<V: Hashable>(_ value: V) { items.append(AnyHashable(value)) }
    public mutating func removeLast(_ k: Int = 1) { items.removeLast(min(k, items.count)) }
}

/// A path whose elements are all `Codable` can be written and read back, which
/// is how an `openios live` restart keeps a navigation path kept in `@State`.
/// A path with an element that is not `Codable` fails to encode, so it is
/// counted as not kept instead of coming back with a hole in it.
extension NavigationPath: Codable {
    struct Item: Codable {
        var type: String
        var json: String
    }

    public init(from decoder: Decoder) throws {
        let stored = try decoder.singleValueContainer().decode([Item].self)
        self.init()
        for item in stored {
            guard let type = _typeByName(item.type),
                  let value = _oiDecodeJSON(type, item.json),
                  let hashable = value as? any Hashable
            else {
                throw DecodingError.dataCorrupted(.init(codingPath: decoder.codingPath, debugDescription: "unknown path element type"))
            }
            items.append(AnyHashable(hashable))
        }
    }

    public func encode(to encoder: Encoder) throws {
        var stored: [Item] = []
        for item in items {
            guard let json = _oiJSON(of: item.base) else {
                throw EncodingError.invalidValue(item.base, .init(codingPath: encoder.codingPath, debugDescription: "path element is not Codable"))
            }
            stored.append(Item(type: _mangledTypeName(type(of: item.base)) ?? "", json: json))
        }
        var container = encoder.singleValueContainer()
        try container.encode(stored)
    }
}

public enum Visibility { case automatic, visible, hidden }
public enum PresentationDetent: Hashable {
    case medium, large
    case height(CGFloat)
    case fraction(CGFloat)
}
public enum ToolbarPlacement { case automatic, navigationBar, tabBar, bottomBar }

public struct ToolbarItemPlacement {
    let leading: Bool
    public static let automatic = ToolbarItemPlacement(leading: false)
    public static let principal = ToolbarItemPlacement(leading: false)
    public static let primaryAction = ToolbarItemPlacement(leading: false)
    public static let confirmationAction = ToolbarItemPlacement(leading: false)
    public static let topBarTrailing = ToolbarItemPlacement(leading: false)
    public static let navigationBarTrailing = ToolbarItemPlacement(leading: false)
    public static let topBarLeading = ToolbarItemPlacement(leading: true)
    public static let navigationBarLeading = ToolbarItemPlacement(leading: true)
    public static let cancellationAction = ToolbarItemPlacement(leading: true)
    public static let bottomBar = ToolbarItemPlacement(leading: false)
    public static let keyboard = ToolbarItemPlacement(leading: false)
    public static let destructiveAction = ToolbarItemPlacement(leading: false)
}

@MainActor public protocol ToolbarContent {}
@MainActor protocol _OIToolbarSource {
    func _oiItems(_ env: _Env) -> [(leading: Bool, nodes: [Node])]
}

@resultBuilder
public enum ToolbarContentBuilder {
    public static func buildBlock() -> _ToolbarList { _ToolbarList(items: []) }
    public static func buildPartialBlock<C: ToolbarContent>(first: C) -> _ToolbarList { _ToolbarList(items: [first]) }
    public static func buildPartialBlock<C: ToolbarContent>(accumulated: _ToolbarList, next: C) -> _ToolbarList {
        _ToolbarList(items: accumulated.items + [next])
    }
    public static func buildOptional(_ c: _ToolbarList?) -> _ToolbarList { c ?? _ToolbarList(items: []) }
    public static func buildEither(first: _ToolbarList) -> _ToolbarList { first }
    public static func buildEither(second: _ToolbarList) -> _ToolbarList { second }
}

public struct _ToolbarList: ToolbarContent, _OIToolbarSource {
    let items: [any ToolbarContent]
    func _oiItems(_ env: _Env) -> [(leading: Bool, nodes: [Node])] { items.flatMap { ($0 as? _OIToolbarSource)?._oiItems(env) ?? [] } }
}

public struct ToolbarItem<ID, Content: View>: ToolbarContent, _OIToolbarSource {
    let placement: ToolbarItemPlacement
    let content: Content
    init(_placement: ToolbarItemPlacement, _content: Content) {
        placement = _placement
        content = _content
    }
    func _oiItems(_ env: _Env) -> [(leading: Bool, nodes: [Node])] {
        [(placement.leading, _oiResolve(content, env))]
    }
}

extension ToolbarItem where ID == Void {
    public init(placement: ToolbarItemPlacement = .automatic, @ViewBuilder content: () -> Content) {
        self.init(_placement: placement, _content: content())
    }
}

public struct ToolbarItemGroup<Content: View>: ToolbarContent, _OIToolbarSource {
    let placement: ToolbarItemPlacement
    let content: Content
    public init(placement: ToolbarItemPlacement = .automatic, @ViewBuilder content: () -> Content) {
        self.placement = placement
        self.content = content()
    }
    func _oiItems(_ env: _Env) -> [(leading: Bool, nodes: [Node])] {
        [(placement.leading, _oiResolve(content, env))]
    }
}

public enum TitleDisplayMode { case automatic, inline, large, inlineLarge }
public struct NavigationBarItem {
    public typealias TitleDisplayMode = SwiftUI.TitleDisplayMode
}

extension View {
    public func toolbarColorScheme(_ scheme: ColorScheme?, for bars: ToolbarPlacement...) -> some View { self }
    public func toolbarBackground<S: ShapeStyle>(_ style: S, for bars: ToolbarPlacement...) -> some View { self }
    public func toolbarBackground(_ visibility: Visibility, for bars: ToolbarPlacement...) -> some View { self }
    public func toolbar(_ visibility: Visibility, for bars: ToolbarPlacement...) -> some View { self }
}

extension View {
    public func contextMenu<M: View>(@ViewBuilder menuItems: () -> M) -> some View { self }
}

// MARK: gestures, animation and other accepted-and-ignored modifiers

public protocol Gesture {}

public struct DragGesture: Gesture {
    public struct Value {
        public var location: CGPoint
        public var startLocation: CGPoint
        public var translation: CGSize
        public var predictedEndTranslation: CGSize
        public var time: Date
    }
    public init(minimumDistance: CGFloat = 10, coordinateSpace: CoordinateSpace = .local) {}
    public func onChanged(_ action: @escaping (Value) -> Void) -> DragGesture { self }
    public func onEnded(_ action: @escaping (Value) -> Void) -> DragGesture { self }
}

public struct TapGesture: Gesture {
    public init(count: Int = 1) {}
    public func onEnded(_ action: @escaping () -> Void) -> TapGesture { self }
}

public struct CoordinateSpaceName {}

extension View {
    public func gesture<G: Gesture>(_ gesture: G) -> some View { self }
    public func simultaneousGesture<G: Gesture>(_ gesture: G) -> some View { self }
    public func highPriorityGesture<G: Gesture>(_ gesture: G) -> some View { self }
    public func onTapGesture(count: Int = 1, perform action: @escaping () -> Void) -> some View {
        _Modified(content: self, apply: { $0 }, wrap: { nodes in
            [Node(.button, [_oiGroup(nodes)], action: action)]
        })
    }
    public func allowsHitTesting(_ enabled: Bool) -> some View { self }
    public func coordinateSpace(name: some Hashable) -> some View { self }
}

/// How a change moves (see `Animation` of SwiftUI). The engine runs it between
/// the scene states, so the view is not resolved again while it plays.
public struct Animation: Equatable {
    var spec: WireAnimSpec

    init(_ curve: WireCurve) {
        spec = WireAnimSpec(curve: curve, delay: 0, repeatCount: 1, forever: false, autoreverses: false, speed: 1)
    }

    /// Spring with the damping ratio that `bounce` means (0 critical, 1 undamped).
    static func bounceSpring(_ duration: Double, _ bounce: Double) -> Animation {
        let b = max(-0.99, min(1, bounce))
        let damping = b >= 0 ? 1 - b : 1 / (1 + b)
        return Animation(.spring(response: Float(max(duration, 0.001)), damping: Float(damping)))
    }

    /// The animation of `withAnimation { }`: a smooth spring.
    public static let `default` = Animation.bounceSpring(0.5, 0)
    public static func easeIn(duration: Double = 0.35) -> Animation { Animation(.easeIn(duration: Float(duration))) }
    public static func easeOut(duration: Double = 0.35) -> Animation { Animation(.easeOut(duration: Float(duration))) }
    public static func easeInOut(duration: Double = 0.35) -> Animation { Animation(.easeInOut(duration: Float(duration))) }
    public static func linear(duration: Double = 0.35) -> Animation { Animation(.linear(duration: Float(duration))) }
    public static var easeIn: Animation { easeIn() }
    public static var easeOut: Animation { easeOut() }
    public static var easeInOut: Animation { easeInOut() }
    public static var linear: Animation { linear() }
    public static func spring(duration: Double = 0.5, bounce: Double = 0, blendDuration: Double = 0) -> Animation {
        bounceSpring(duration, bounce)
    }
    public static func spring(response: Double, dampingFraction: Double, blendDuration: Double = 0) -> Animation {
        Animation(.spring(response: Float(max(response, 0.001)), damping: Float(max(dampingFraction, 0))))
    }
    public static var spring: Animation { spring() }
    public static func smooth(duration: Double = 0.5, extraBounce: Double = 0) -> Animation { bounceSpring(duration, extraBounce) }
    public static var smooth: Animation { smooth() }
    public static func snappy(duration: Double = 0.5, extraBounce: Double = 0) -> Animation { bounceSpring(duration, 0.15 + extraBounce) }
    public static var snappy: Animation { snappy() }
    public static func bouncy(duration: Double = 0.5, extraBounce: Double = 0) -> Animation { bounceSpring(duration, 0.3 + extraBounce) }
    public static var bouncy: Animation { bouncy() }
    /// The engine solves the spring in closed form: the end is where it is within a thousandth.
    public static func interpolatingSpring(mass: Double = 1, stiffness: Double, damping: Double, initialVelocity: Double = 0) -> Animation {
        Animation(.interpolatingSpring(mass: Float(mass), stiffness: Float(stiffness), damping: Float(damping)))
    }
    public static func interpolatingSpring(duration: Double = 0.5, bounce: Double = 0, initialVelocity: Double = 0) -> Animation {
        bounceSpring(duration, bounce)
    }
    public func repeatForever(autoreverses: Bool = true) -> Animation {
        var a = self
        a.spec.forever = true
        a.spec.autoreverses = autoreverses
        return a
    }
    public func repeatCount(_ count: Int, autoreverses: Bool = true) -> Animation {
        var a = self
        a.spec.repeatCount = UInt32(max(count, 1))
        a.spec.autoreverses = autoreverses
        return a
    }
    public func delay(_ delay: Double) -> Animation {
        var a = self
        a.spec.delay += Float(max(delay, 0))
        return a
    }
    public func speed(_ speed: Double) -> Animation {
        var a = self
        a.spec.speed *= Float(speed)
        return a
    }

    /// `.animation(nil)` and `withAnimation(nil)`: the change happens at once.
    static let none = Animation(.none)
}

/// Runs `body`; the state changes it makes are shown with `animation`.
@MainActor public func withAnimation<R>(_ animation: Animation? = .default, _ body: () throws -> R) rethrows -> R {
    let saved = _OIRuntime.transaction
    _OIRuntime.transaction = (animation ?? Animation.none).spec
    defer { _OIRuntime.transaction = saved }
    return try body()
}

/// What a view does while it is inserted or removed: the engine's
/// `TransitionEffect` for each (see `.transition`).
public struct AnyTransition {
    var insertion: WireTransitionEffect
    var removal: WireTransitionEffect

    static let none = WireTransitionEffect(opacity: false, edge: 0, scale: 1, offsetX: 0, offsetY: 0)
    init(_ both: WireTransitionEffect) { insertion = both; removal = both }
    init(insertion: WireTransitionEffect, removal: WireTransitionEffect) { self.insertion = insertion; self.removal = removal }

    public static let opacity = AnyTransition(WireTransitionEffect(opacity: true, edge: 0, scale: 1, offsetX: 0, offsetY: 0))
    public static let scale = scale(scale: 0)
    public static let identity = AnyTransition(none)
    public static let slide = AnyTransition(
        insertion: WireTransitionEffect(opacity: false, edge: 2, scale: 1, offsetX: 0, offsetY: 0),
        removal: WireTransitionEffect(opacity: false, edge: 4, scale: 1, offsetX: 0, offsetY: 0))
    public static func move(edge: Edge) -> AnyTransition {
        let code: UInt8
        switch edge {
        case .top: code = 1
        case .leading: code = 2
        case .bottom: code = 3
        case .trailing: code = 4
        }
        return AnyTransition(WireTransitionEffect(opacity: false, edge: code, scale: 1, offsetX: 0, offsetY: 0))
    }
    public static func scale(scale: CGFloat) -> AnyTransition {
        AnyTransition(WireTransitionEffect(opacity: false, edge: 0, scale: max(Float(scale), 0.001), offsetX: 0, offsetY: 0))
    }
    public static func scale(scale: CGFloat, anchor: UnitPoint) -> AnyTransition { self.scale(scale: scale) }
    public static func offset(x: CGFloat = 0, y: CGFloat = 0) -> AnyTransition {
        AnyTransition(WireTransitionEffect(opacity: false, edge: 0, scale: 1, offsetX: Float(x), offsetY: Float(y)))
    }
    public static func offset(_ offset: CGSize) -> AnyTransition { self.offset(x: offset.width, y: offset.height) }
    public static func asymmetric(insertion: AnyTransition, removal: AnyTransition) -> AnyTransition {
        AnyTransition(insertion: insertion.insertion, removal: removal.removal)
    }
    /// Both at once: fades combine, scales multiply, shifts add; with two edges the later wins.
    public func combined(with other: AnyTransition) -> AnyTransition {
        func merge(_ a: WireTransitionEffect, _ b: WireTransitionEffect) -> WireTransitionEffect {
            WireTransitionEffect(
                opacity: a.opacity || b.opacity, edge: b.edge != 0 ? b.edge : a.edge, scale: a.scale * b.scale,
                offsetX: a.offsetX + b.offsetX, offsetY: a.offsetY + b.offsetY)
        }
        return AnyTransition(insertion: merge(insertion, other.insertion), removal: merge(removal, other.removal))
    }
    /// The animation of a transition on its own is not supported: the transaction's applies.
    public func animation(_ animation: Animation?) -> AnyTransition { self }
}

public struct Angle {
    public var radians: Double
    public static func degrees(_ d: Double) -> Angle { Angle(radians: d * .pi / 180) }
    public static func radians(_ r: Double) -> Angle { Angle(radians: r) }
}

public enum ContentMode { case fit, fill }
public enum TextAlignment { case leading, center, trailing }
public enum TruncationMode { case head, tail, middle }
public struct AccessibilityTraits: OptionSet {
    public let rawValue: Int
    public init(rawValue: Int) { self.rawValue = rawValue }
    public static let isButton = AccessibilityTraits(rawValue: 1)
    public static let isHeader = AccessibilityTraits(rawValue: 2)
    public static let isSelected = AccessibilityTraits(rawValue: 4)
    public static let isImage = AccessibilityTraits(rawValue: 8)
    public static let isStaticText = AccessibilityTraits(rawValue: 16)
    public static let updatesFrequently = AccessibilityTraits(rawValue: 32)
}
public struct ScrollDismissesKeyboardMode {
    public static let automatic = ScrollDismissesKeyboardMode()
    public static let immediately = ScrollDismissesKeyboardMode()
    public static let interactively = ScrollDismissesKeyboardMode()
    public static let never = ScrollDismissesKeyboardMode()
}
public struct ScrollBounceBehavior {
    public static let automatic = ScrollBounceBehavior()
    public static let always = ScrollBounceBehavior()
    public static let basedOnSize = ScrollBounceBehavior()
}
public struct TextInputAutocapitalization: Equatable {
    let raw: UInt8
    public static let never = TextInputAutocapitalization(raw: 0)
    public static let words = TextInputAutocapitalization(raw: 1)
    public static let sentences = TextInputAutocapitalization(raw: 2)
    public static let characters = TextInputAutocapitalization(raw: 3)
}
public enum AccessibilityAdjustmentDirection { case increment, decrement }
public struct SubmitTriggers: OptionSet {
    public let rawValue: Int
    public init(rawValue: Int) { self.rawValue = rawValue }
    public static let text = SubmitTriggers(rawValue: 1)
    public static let search = SubmitTriggers(rawValue: 2)
}
public struct SubmitLabel {
    public static let done = SubmitLabel()
    public static let go = SubmitLabel()
    public static let search = SubmitLabel()
    public static let next = SubmitLabel()
    public static let `return` = SubmitLabel()
    public static let send = SubmitLabel()
    public static let join = SubmitLabel()
    public static let route = SubmitLabel()
    public static let `continue` = SubmitLabel()
}
public enum AccessibilityChildBehavior { case ignore, combine, contain }

extension Text {
    public enum Case { case uppercase, lowercase }
}

extension View {
    /// While `value` changes, the changes of the view animate with `animation`.
    public func animation<V: Equatable>(_ animation: Animation?, value: V) -> some View {
        _EnvModified(content: self, apply: { $0 }, wrap: { nodes, _ in
            let key = _OIContext.path + "#anim"
            let changed = (_OIContext.memory[key] as? V).map { $0 != value } ?? false
            _OIContext.memory[key] = value
            if changed { for node in nodes { node.animate = (animation ?? Animation.none).spec } }
            return nodes
        })
    }
    /// The old form without a value: every change below it animates.
    public func animation(_ animation: Animation?) -> some View {
        _Modified(content: self, apply: { $0 }, wrap: { nodes in
            for node in nodes { node.animate = (animation ?? Animation.none).spec }
            return nodes
        })
    }
    public func transition(_ t: AnyTransition) -> some View {
        _Modified(content: self, apply: { $0 }, wrap: { nodes in
            [Node(.transition(insertion: t.insertion, removal: t.removal), nodes)]
        })
    }
    public func scaleEffect(_ s: CGFloat, anchor: UnitPoint = .center) -> some View {
        scaleEffect(x: s, y: s, anchor: anchor)
    }
    public func scaleEffect(x: CGFloat = 1, y: CGFloat = 1, anchor: UnitPoint = .center) -> some View {
        _Modified(content: self, apply: { $0 }, wrap: { nodes in
            [Node(.scale(x: Float(x), y: Float(y), ax: Float(anchor.x), ay: Float(anchor.y)), nodes)]
        })
    }
    public func rotationEffect(_ angle: Angle, anchor: UnitPoint = .center) -> some View {
        _Modified(content: self, apply: { $0 }, wrap: { nodes in
            [Node(.rotation(degrees: Float(angle.radians * 180 / .pi), ax: Float(anchor.x), ay: Float(anchor.y)), nodes)]
        })
    }
    /// Not run: the view just stays where it is, and the preview says so.
    public func matchedGeometryEffect<ID: Hashable>(
        id: ID, in namespace: Namespace.ID, properties: MatchedGeometryProperties = .frame,
        anchor: UnitPoint = .center, isSource: Bool = true
    ) -> some View {
        _EnvModified(content: self, apply: { $0 }, wrap: { nodes, _ in
            _OIContext.note("unsupported-animation", "matchedGeometryEffect is not animated: the view jumps to its new place")
            return nodes
        })
    }
    public func blur(radius: CGFloat) -> some View { self }
    public func shadow(color: Color = Color(red: 0, green: 0, blue: 0, opacity: 0.25), radius: CGFloat, x: CGFloat = 0, y: CGFloat = 0) -> some View { self }
    public func zIndex(_ value: Double) -> some View { self }
    public func layoutPriority(_ value: Double) -> some View {
        _Modified(content: self, apply: { $0 }, wrap: { nodes in
            [Node(.layoutPriority(Float(value)), nodes)]
        })
    }
    public func mask<M: View>(_ mask: M) -> some View { self }
    public func aspectRatio(_ ratio: CGFloat? = nil, contentMode: ContentMode) -> some View { self }
    public func scaledToFill() -> some View { self }
    public func scaledToFit() -> some View { self }
    public func badge(_ count: Int) -> some View { self }
    public func statusBarHidden(_ hidden: Bool = true) -> some View { self }
    public func persistentSystemOverlays(_ visibility: Visibility) -> some View { self }
    public func scrollDismissesKeyboard(_ mode: ScrollDismissesKeyboardMode) -> some View { self }
    public func scrollBounceBehavior(_ behavior: ScrollBounceBehavior, axes: Axis.Set = .vertical) -> some View { self }
    public func scrollContentBackground(_ visibility: Visibility) -> some View { self }
    public func textInputAutocapitalization(_ autocapitalization: TextInputAutocapitalization?) -> some View {
        _Modified(content: self, apply: { env in
            var env = env
            env.autocapitalize = autocapitalization != .never && autocapitalization != nil
            return env
        }, wrap: nil)
    }
    public func autocorrectionDisabled(_ disable: Bool = true) -> some View { self }
    public func submitLabel(_ label: SubmitLabel) -> some View { self }
    public func refreshable(action: @escaping @Sendable () async -> Void) -> some View { self }

    public func accessibilityIdentifier(_ identifier: String) -> some View { self }
    public func accessibilityLabel(_ label: LocalizedStringKey) -> some View { self }
    public func accessibilityLabel<S: StringProtocol>(_ label: S) -> some View { self }
    public func accessibilityLabel(_ label: Text) -> some View { self }
    public func accessibilityHint(_ hint: LocalizedStringKey) -> some View { self }
    public func accessibilityValue(_ value: LocalizedStringKey) -> some View { self }
    public func accessibilityValue<S: StringProtocol>(_ value: S) -> some View { self }
    public func accessibilityValue(_ value: Text) -> some View { self }
    /// Accessibility actions are not exposed by the simulator (nothing to adjust).
    public func accessibilityAdjustableAction(
        _ handler: @escaping (AccessibilityAdjustmentDirection) -> Void
    ) -> some View { self }

    public func accessibilityHidden(_ hidden: Bool) -> some View { self }
    public func accessibilityElement(children: AccessibilityChildBehavior = .ignore) -> some View { self }
    public func accessibilityAddTraits(_ traits: AccessibilityTraits) -> some View { self }

    public func lineSpacing(_ spacing: CGFloat) -> some View { self }
    public func multilineTextAlignment(_ alignment: TextAlignment) -> some View { self }
    public func truncationMode(_ mode: TruncationMode) -> some View {
        _Modified(content: self, apply: { env in
            if mode != .tail { _OIContext.note("unsupported-truncation", "only tail truncation is supported (using tail)") }
            return env
        }, wrap: nil)
    }
    public func minimumScaleFactor(_ factor: CGFloat) -> some View {
        _Modified(content: self, apply: { env in
            _OIContext.note("unsupported-modifier", "minimumScaleFactor is not supported (ignored)")
            return env
        }, wrap: nil)
    }
    public func tracking(_ tracking: CGFloat) -> some View { self }
    public func kerning(_ kerning: CGFloat) -> some View { self }
    public func baselineOffset(_ offset: CGFloat) -> some View { self }
    public func monospacedDigit() -> some View { self }
    public func monospaced(_ isActive: Bool = true) -> some View { self }
    public func italic(_ isActive: Bool = true) -> some View { self }
    public func underline(_ isActive: Bool = true) -> some View { self }
    public func strikethrough(_ isActive: Bool = true) -> some View { self }
    public func textSelection<S>(_ selectability: S) -> some View { self }
    public func lineLimit(_ limit: Int?) -> some View {
        _Modified(content: self, apply: { env in
            var env = env
            env.lineLimit = limit
            return env
        }, wrap: nil)
    }
    public func textCase(_ textCase: Text.Case?) -> some View {
        _Modified(content: self, apply: { env in
            var env = env
            env.uppercase = textCase == .uppercase
            return env
        }, wrap: nil)
    }
}

/// Hook for the AVKit shim: a labelled placeholder box for media surfaces
/// (VideoPlayer and similar) that the simulator cannot render.
public struct _OIPlaceholderView: View, _Primitive {
    let label: String
    public init(label: String) { self.label = label }
    public typealias Body = Never
    public var body: Never { fatalError() }
    func _nodes(_ env: _Env) -> [Node] {
        _OIContext.note("placeholder", label)
        let text = Node(.text(label, size: 13, weight: 500, color: env.tinted(env.color)))
        let box = Node(.frame(w: nil, h: nil, maxW: .infinity, maxH: .infinity, ax: 0.5, ay: 0.5), [text])
        return [Node(.layer(back: true), [box, Node(.fill(RGBA(r: 128, g: 128, b: 128, a: 60), radius: 8))])]
    }
}

/// `@Namespace`: the id `matchedGeometryEffect` groups views by.
@propertyWrapper public struct Namespace: DynamicProperty {
    public struct ID: Hashable { public init() {} }
    public var wrappedValue: ID { ID() }
    public init() {}
}

public struct MatchedGeometryProperties: OptionSet {
    public let rawValue: Int
    public init(rawValue: Int) { self.rawValue = rawValue }
    public static let position = MatchedGeometryProperties(rawValue: 1)
    public static let size = MatchedGeometryProperties(rawValue: 2)
    public static let frame = MatchedGeometryProperties(rawValue: 3)
}
