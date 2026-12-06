import Foundation

// Paints: solid colors, linear gradients and materials as shape styles.
// Approximations: only LinearGradient is drawn (radial and angular gradients
// are not provided); a material is a flat translucent fill, with no blur;
// foregroundStyle with a gradient uses the first stop's color. A gradient fill
// is lowered to a flat fill with the average of its stops.

enum _Paint {
    case solid(Color)
    case gradient(stops: [(Float, Color)], x0: Float, y0: Float, x1: Float, y1: Float)
    case material(thickness: Float)
}

protocol _OIPaintable { var _paint: _Paint { get } }

extension Color: _OIPaintable { var _paint: _Paint { .solid(self) } }

public struct UnitPoint: Equatable {
    public var x: CGFloat, y: CGFloat
    public init(x: CGFloat, y: CGFloat) { self.x = x; self.y = y }
    public static let zero = UnitPoint(x: 0, y: 0)
    public static let center = UnitPoint(x: 0.5, y: 0.5)
    public static let leading = UnitPoint(x: 0, y: 0.5)
    public static let trailing = UnitPoint(x: 1, y: 0.5)
    public static let top = UnitPoint(x: 0.5, y: 0)
    public static let bottom = UnitPoint(x: 0.5, y: 1)
    public static let topLeading = UnitPoint(x: 0, y: 0)
    public static let topTrailing = UnitPoint(x: 1, y: 0)
    public static let bottomLeading = UnitPoint(x: 0, y: 1)
    public static let bottomTrailing = UnitPoint(x: 1, y: 1)
}

public struct Gradient: Equatable {
    public struct Stop: Equatable {
        public var color: Color
        public var location: CGFloat
        public init(color: Color, location: CGFloat) { self.color = color; self.location = location }
        public static func == (l: Stop, r: Stop) -> Bool { l.location == r.location && l.color.rgba.r == r.color.rgba.r }
    }
    public var stops: [Stop]
    public init(stops: [Stop]) { self.stops = stops }
    public init(colors: [Color]) {
        let last = Double(max(colors.count - 1, 1))
        stops = colors.enumerated().map { Stop(color: $1, location: CGFloat(Double($0) / last)) }
    }
}

public struct LinearGradient: ShapeStyle, View, _Primitive, _OIPaintable {
    let gradient: Gradient
    let start: UnitPoint
    let end: UnitPoint
    public init(gradient: Gradient, startPoint: UnitPoint, endPoint: UnitPoint) {
        self.gradient = gradient; start = startPoint; end = endPoint
    }
    public init(colors: [Color], startPoint: UnitPoint, endPoint: UnitPoint) {
        self.init(gradient: Gradient(colors: colors), startPoint: startPoint, endPoint: endPoint)
    }
    public init(stops: [Gradient.Stop], startPoint: UnitPoint, endPoint: UnitPoint) {
        self.init(gradient: Gradient(stops: stops), startPoint: startPoint, endPoint: endPoint)
    }
    public typealias Body = Never
    public var body: Never { fatalError() }
    var _paint: _Paint {
        .gradient(
            stops: gradient.stops.map { (Float($0.location), $0.color) },
            x0: Float(start.x), y0: Float(start.y), x1: Float(end.x), y1: Float(end.y))
    }
    func _nodes(_ env: _Env) -> [Node] { [_oiPaintNode(_paint, env, radius: 0)] }
}

public struct Material: ShapeStyle, _OIPaintable {
    let thickness: Float
    var _paint: _Paint { .material(thickness: thickness) }
}

extension ShapeStyle where Self == Material {
    public static var ultraThinMaterial: Material { Material(thickness: 0.25) }
    public static var thinMaterial: Material { Material(thickness: 0.4) }
    public static var regularMaterial: Material { Material(thickness: 0.6) }
    public static var thickMaterial: Material { Material(thickness: 0.75) }
    public static var ultraThickMaterial: Material { Material(thickness: 0.9) }
    public static var bar: Material { Material(thickness: 0.85) }
}

/// A node that paints the whole rect with `paint`.
func _oiPaintNode(_ paint: _Paint, _ env: _Env, radius: Float) -> Node {
    let node = _oiPaintNodeRaw(paint, env, radius: radius)
    node.colorView = radius == 0
    return node
}

private func _oiPaintNodeRaw(_ paint: _Paint, _ env: _Env, radius: Float) -> Node {
    switch paint {
    case .solid(let color):
        return Node(.fill(env.tinted(color.resolved(env)), radius: radius))
    case .gradient(let stops, _, _, _, _):
        _OIContext.note("gradient", "drawn as a flat fill")
        let cs = stops.map { $0.1.resolved(env) }
        let n = max(cs.count, 1)
        let avg = RGBA(
            r: UInt8(cs.map { Int($0.r) }.reduce(0, +) / n), g: UInt8(cs.map { Int($0.g) }.reduce(0, +) / n),
            b: UInt8(cs.map { Int($0.b) }.reduce(0, +) / n), a: UInt8(cs.map { Int($0.a) }.reduce(0, +) / n))
        return Node(.fill(env.tinted(avg), radius: radius))
    case .material(let thickness):
        let dark = env.values.colorScheme == .dark
        let base: UInt8 = dark ? 40 : 245
        let alpha = UInt8(max(0, min(255, thickness * 255 * 0.85)))
        return Node(.fill(env.tinted(RGBA(r: base, g: base, b: base, a: alpha)), radius: radius))
    }
}

/// A single color standing for the style (text foregrounds).
@MainActor func _oiSolid<S: ShapeStyle>(_ style: S, _ env: _Env) -> RGBA? {
    switch (style as? _OIPaintable)?._paint {
    case .solid(let color): return color.resolved(env)
    case .gradient(let stops, _, _, _, _): return stops.first?.1.resolved(env)
    case .material(let thickness):
        return (_oiPaintNode(.material(thickness: thickness), env, radius: 0).kindColor)
    case nil: return nil
    }
}

extension Node {
    var kindColor: RGBA? {
        if case .fill(let c, _) = kind { return c }
        return nil
    }
}
