import COpenIOSHost
import Foundation

/// Layout, hit testing, display list and the host connection. Main thread only.
enum _OIRuntime {
    nonisolated(unsafe) static var host: OpaquePointer?
    nonisolated(unsafe) static var app: (any App)?
    nonisolated(unsafe) static var device = OiDevice()
    nonisolated(unsafe) static var root: Node?
    nonisolated(unsafe) static var pending = false
    nonisolated(unsafe) static var pressed: Node?
    nonisolated(unsafe) static var windowed = false
    nonisolated(unsafe) static var trace = false

    @MainActor static func run<A: App>(_ type: A.Type) {
        let environment = ProcessInfo.processInfo.environment
        trace = environment["OPENIOS_SIM_TRACE"] != nil
        app = A()
        _ = oi_device_default(&device)
        let headless = environment["OPENIOS_SIM_HEADLESS"] != nil
        let scale = Float(environment["OPENIOS_SIM_SCALE"] ?? "") ?? (headless ? device.scale : 1)
        host = oi_host_create(scale)
        if headless {
            runScript(environment["OPENIOS_SIM_SCRIPT"] ?? "")
            oi_host_stop(host)
            exit(0)
        }
        let title = Array("OpenIOS simulator - preview approximation, not iOS".utf8)
        let callback: OiEventFn = { kind, x, y, _ in
            DispatchQueue.main.async { MainActor.assumeIsolated { _OIRuntime.handle(kind, x, y) } }
        }
        let status = title.withUnsafeBufferPointer {
            oi_host_start_window(host, device.width_pt, device.height_pt, $0.baseAddress, $0.count, callback, nil)
        }
        if status != 0 {
            FileHandle.standardError.write(Data("error: cannot open the window (\(status))\n".utf8))
            exit(1)
        }
        windowed = true
        update()
        RunLoop.main.run()
    }

    static func invalidate() {
        guard windowed, !pending else { return }
        pending = true
        DispatchQueue.main.async { MainActor.assumeIsolated { update() } }
    }

    // MARK: input

    @MainActor static func handle(_ kind: UInt32, _ x: Float, _ y: Float) {
        switch kind {
        case 1: pressed = hitButton(x, y)
        case 2:
            let target = hitButton(x, y)
            if let target, target === pressed { target.action?() }
            pressed = nil
        case 9: exit(0)
        default: break
        }
    }

    static func hitButton(_ x: Float, _ y: Float) -> Node? {
        func find(_ node: Node) -> Node? {
            for child in node.children.reversed() { if let hit = find(child) { return hit } }
            if case .button = node.kind, x >= node.x, x < node.x + node.w, y >= node.y, y < node.y + node.h {
                return node
            }
            return nil
        }
        return root.flatMap(find)
    }

    // MARK: frame

    @MainActor static func update(_ depth: Int = 0) {
        pending = false
        guard let app else { return }
        var nodes: [Node] = []
        _OIContext.path = ""
        _OIContext.counters = [0]
        // Reads of @Observable models while resolving schedule the next frame.
        withObservationTracking({
            if let view = (sceneRoot(app.body)) { nodes = _oiResolve(view, _Env()) }
        }, onChange: { _OIRuntime.invalidate() })
        let top = nodes.count == 1 ? nodes[0] : Node(.stack(vertical: true, spacing: 0, cross: 0.5), nodes)
        let safeW = device.width_pt
        let safeH = device.height_pt - device.safe_top - device.safe_bottom
        let size = measure(top, safeW, safeH)
        place(top, (safeW - size.0) / 2, device.safe_top + (safeH - size.1) / 2, size.0, size.1)
        root = top
        var list = DisplayListWriter(width: device.width_pt, height: device.height_pt)
        emit(top, &list)
        let status = list.bytes.withUnsafeBufferPointer { oi_host_submit(host, $0.baseAddress, $0.count) }
        if status != 0 { FileHandle.standardError.write(Data("error: submit failed (\(status))\n".utf8)) }
        if trace {
            print("FRAME", texts(top).joined(separator: "|"))
            fflush(nil)
            DispatchQueue.main.asyncAfter(deadline: .now() + 0.3) {
                var raster: UInt64 = 0, present: UInt64 = 0
                oi_host_stats(host, &raster, &present)
                print("STATS raster_us=\(raster) present_us=\(present)")
                fflush(nil)
            }
        }
    }

    @MainActor static func sceneRoot(_ scene: any Scene) -> (any View)? {
        if let group = scene as? _SceneContent { return group._rootView() }
        if scene is Never { return nil }
        return sceneRoot(scene.body)
    }

    static func texts(_ node: Node) -> [String] {
        if case .text(let s, _, _, _) = node.kind { return [s] }
        return node.children.flatMap(texts)
    }

    // MARK: layout

    static func measureText(_ s: String, _ size: Float, _ weight: Int, _ maxW: Float?) -> (Float, Float) {
        var w: Float = 0, h: Float = 0
        let bytes = Array(s.utf8)
        _ = bytes.withUnsafeBufferPointer {
            oi_text_measure(host, $0.baseAddress, $0.count, size, UInt32(weight), maxW ?? 0, &w, &h)
        }
        return (w, h)
    }

    /// True when `n` takes leftover space along the stack's main axis.
    static func flex(_ n: Node, _ vertical: Bool) -> Bool {
        switch n.kind {
        case .spacer, .fill: return true
        case .frame(_, _, let maxW, let maxH, _, _): return (vertical ? maxH : maxW) == .infinity
        case .padding, .layer, .clip: return n.children.count >= 1 && flex(n.children[0], vertical)
        default: return false
        }
    }

    static func measure(_ n: Node, _ pw: Float?, _ ph: Float?) -> (Float, Float) {
        switch n.kind {
        case .text(let s, let size, let weight, _): return measureText(s, size, weight, pw)
        case .spacer: return (0, 0)
        case .fill: return (pw ?? 0, ph ?? 0)
        case .button: return n.children.first.map { measure($0, pw, ph) } ?? (0, 0)
        case .layer, .clip: return n.children.first.map { measure($0, pw, ph) } ?? (0, 0)
        case .frame(let w, let h, let maxW, let maxH, _, _):
            let cw = w ?? maxW.flatMap { m in pw.map { min($0, m) } } ?? pw
            let ch = h ?? maxH.flatMap { m in ph.map { min($0, m) } } ?? ph
            let inner = n.children.first.map { measure($0, cw, ch) } ?? (0, 0)
            func pick(_ fixed: Float?, _ cap: Float?, _ proposed: Float?, _ own: Float) -> Float {
                if let fixed { return fixed }
                if let cap { return cap == .infinity ? (proposed ?? own) : min(proposed ?? cap, cap) }
                return own
            }
            return (pick(w, maxW, pw, inner.0), pick(h, maxH, ph, inner.1))
        case .zstack:
            var size: (Float, Float) = (0, 0)
            for c in n.children {
                let s = measure(c, pw, ph)
                size = (max(size.0, s.0), max(size.1, s.1))
            }
            return size
        case .padding(let t, let l, let b, let r):
            let inner = _oiGroup(n.children)
            let s = measure(inner, pw.map { $0 - l - r }, ph.map { $0 - t - b })
            return (s.0 + l + r, s.1 + t + b)
        case .stack(let vertical, let spacing, _):
            var main: Float = 0, cross: Float = 0, flexible = 0
            for c in n.children {
                let s = measure(c, pw, ph)
                cross = max(cross, vertical ? s.0 : s.1)
                if flex(c, vertical) { flexible += 1; continue }
                main += vertical ? s.1 : s.0
            }
            main += Float(max(n.children.count - 1, 0)) * (spacing ?? 8)
            if flexible > 0, let proposed = vertical ? ph : pw { main = max(main, proposed) }
            return vertical ? (cross, main) : (main, cross)
        }
    }

    static func place(_ n: Node, _ x: Float, _ y: Float, _ w: Float, _ h: Float) {
        n.x = x; n.y = y; n.w = w; n.h = h
        switch n.kind {
        case .text, .spacer, .fill: break
        case .button, .clip:
            if let c = n.children.first { placeCentered(c, x, y, w, h) }
        case .layer:
            for (i, c) in n.children.enumerated() {
                if i == 0 { placeCentered(c, x, y, w, h) } else { place(c, x, y, w, h) }
            }
        case .frame(_, _, _, _, let ax, let ay):
            if let c = n.children.first { placeAligned(c, x, y, w, h, ax, ay) }
        case .zstack(let ax, let ay):
            for c in n.children { placeAligned(c, x, y, w, h, ax, ay) }
        case .padding(let t, let l, let b, let r):
            placeCentered(_oiGroup(n.children), x + l, y + t, w - l - r, h - t - b)
        case .stack(let vertical, let spacing, let crossFactor):
            let gap = spacing ?? 8
            var sizes: [(Float, Float)] = []
            var used: Float = 0, flexible = 0
            for c in n.children {
                let s = measure(c, w, h)
                sizes.append(s)
                if flex(c, vertical) { flexible += 1 } else { used += vertical ? s.1 : s.0 }
            }
            used += Float(max(n.children.count - 1, 0)) * gap
            let extra = flexible > 0 ? max(0, (vertical ? h : w) - used) / Float(flexible) : 0
            var cursor: Float = 0
            for (c, s) in zip(n.children, sizes) {
                var size = s
                if flex(c, vertical) { if vertical { size.1 = extra } else { size.0 = extra } }
                if vertical {
                    place(c, x + (w - size.0) * crossFactor, y + cursor, size.0, size.1)
                    cursor += size.1 + gap
                } else {
                    place(c, x + cursor, y + (h - size.1) * crossFactor, size.0, size.1)
                    cursor += size.0 + gap
                }
            }
        }
    }

    static func placeCentered(_ c: Node, _ x: Float, _ y: Float, _ w: Float, _ h: Float) {
        placeAligned(c, x, y, w, h, 0.5, 0.5)
    }

    static func placeAligned(_ c: Node, _ x: Float, _ y: Float, _ w: Float, _ h: Float, _ ax: Float, _ ay: Float) {
        let s = measure(c, w, h)
        place(c, x + (w - s.0) * ax, y + (h - s.1) * ay, s.0, s.1)
    }

    // MARK: display list

    static func emit(_ n: Node, _ list: inout DisplayListWriter, clip: (Node, Float)? = nil) {
        switch n.kind {
        case .text(let s, let size, let weight, let color):
            list.text(s, x: n.x, y: n.y, size: size, weight: weight, color: color, maxW: n.w + 0.5)
        case .fill(let color, let radius):
            var r = radius < 0 ? min(n.w, n.h) / 2 : radius
            if let (box, cr) = clip, abs(box.w - n.w) < 0.5, abs(box.h - n.h) < 0.5 { r = max(r, cr) }
            list.rect(n.x, n.y, n.w, n.h, radius: r, color: color)
        case .layer(let back):
            guard let primary = n.children.first else { return }
            let others = n.children.dropFirst()
            if back { for c in others { emit(c, &list, clip: clip) } }
            emit(primary, &list, clip: clip)
            if !back { for c in others { emit(c, &list, clip: clip) } }
            return
        case .clip(let radius):
            for c in n.children { emit(c, &list, clip: (n, radius)) }
            return
        default: break
        }
        for c in n.children { emit(c, &list, clip: clip) }
    }

    // MARK: headless script ("shot:path;tapbutton:0;tap:x,y")

    @MainActor static func runScript(_ script: String) {
        update()
        for step in script.split(separator: ";") {
            let parts = step.split(separator: ":", maxSplits: 1).map(String.init)
            guard parts.count == 2 else { continue }
            switch parts[0] {
            case "shot":
                _ = Array(parts[1].utf8).withUnsafeBufferPointer { oi_host_screenshot(host, $0.baseAddress, $0.count) }
                dumpFrames(parts[1])
            case "tap":
                let xy = parts[1].split(separator: ",").compactMap { Float($0) }
                if xy.count == 2 { tap(xy[0], xy[1]) }
            case "tapbutton":
                let buttons = collectButtons(root)
                if let i = Int(parts[1]), i < buttons.count {
                    let b = buttons[i]
                    tap(b.x + b.w / 2, b.y + b.h / 2)
                }
            default: print("script: unknown step \(parts[0])")
            }
        }
        var raster: UInt64 = 0, present: UInt64 = 0
        oi_host_stats(host, &raster, &present)
        print("STATS raster_us=\(raster) present_us=\(present)")
    }

    @MainActor static func tap(_ x: Float, _ y: Float) {
        handle(1, x, y)
        handle(2, x, y)
        update()
    }

    static func collectButtons(_ n: Node?) -> [Node] {
        guard let n else { return [] }
        var out: [Node] = []
        if case .button = n.kind { out.append(n) }
        for c in n.children { out += collectButtons(c) }
        return out
    }

    /// One line per laid-out node: kind|x|y|w|h|text (points).
    static func dumpFrames(_ path: String) {
        func walk(_ n: Node, _ out: inout [String]) {
            var kind = "other", text = ""
            switch n.kind {
            case .text(let s, _, _, _): kind = "text"; text = s
            case .button: kind = "button"
            case .stack(let v, _, _): kind = v ? "vstack" : "hstack"
            case .spacer: kind = "spacer"
            case .padding: kind = "padding"
            case .fill: kind = "fill"
            case .frame: kind = "frame"
            case .zstack: kind = "zstack"
            case .layer: kind = "layer"
            case .clip: kind = "clip"
            }
            out.append("FRAME|\(kind)|\(n.x)|\(n.y)|\(n.w)|\(n.h)|\(text)")
            for c in n.children { walk(c, &out) }
        }
        var lines: [String] = []
        if let root { walk(root, &lines) }
        print("SHOT \(path)")
        lines.forEach { print($0) }
        _OIContext.notes.forEach { print("NOTE|\($0)") }
    }
}

struct DisplayListWriter {
    var bytes: [UInt8] = []

    init(width: Float, height: Float) {
        bytes += Array("OIDL".utf8)
        u32(1); f32(width); f32(height); u32(0xFFFF_FFFF)
    }

    mutating func u32(_ v: UInt32) { withUnsafeBytes(of: v.littleEndian) { bytes += $0 } }
    mutating func f32(_ v: Float) { u32(v.bitPattern) }
    mutating func u16(_ v: UInt16) { withUnsafeBytes(of: v.littleEndian) { bytes += $0 } }

    mutating func rect(_ x: Float, _ y: Float, _ w: Float, _ h: Float, radius: Float, color: RGBA) {
        bytes.append(1)
        f32(x); f32(y); f32(w); f32(h); f32(radius)
        u32(UInt32(color.r) << 24 | UInt32(color.g) << 16 | UInt32(color.b) << 8 | UInt32(color.a))
    }

    mutating func text(_ s: String, x: Float, y: Float, size: Float, weight: Int, color: RGBA, maxW: Float) {
        let utf8 = Array(s.utf8)
        bytes.append(2)
        f32(x); f32(y); f32(size)
        u16(UInt16(weight))
        u32(UInt32(color.r) << 24 | UInt32(color.g) << 16 | UInt32(color.b) << 8 | UInt32(color.a))
        f32(maxW)
        u32(UInt32(utf8.count))
        bytes += utf8
    }
}
