import COpenIOSHost
import Foundation

/// The host connection: input, the update loop and the headless script. Layout
/// and drawing belong to the Rust engine; this file only resolves the views,
/// sends the changes (see `Scene.swift`) and reads results back. Main thread only.
enum _OIRuntime {
    nonisolated(unsafe) static var host: OpaquePointer?
    nonisolated(unsafe) static var app: (any App)?
    nonisolated(unsafe) static var device = OiDevice()
    nonisolated(unsafe) static var root: Node?
    nonisolated(unsafe) static var pending = false
    /// The scene id of the button the pointer went down on.
    nonisolated(unsafe) static var pressed: UInt64?
    /// Where the pointer was when the wheel turned (the window sends it first).
    nonisolated(unsafe) static var pointer: (x: Float, y: Float) = (0, 0)
    /// The headless script's clock for scroll motion (microseconds); only the
    /// script moves it, so a run is the same every time.
    nonisolated(unsafe) static var scriptClock: UInt64 = 0
    nonisolated(unsafe) static var windowed = false
    /// Windowed or headless: state changes schedule an update.
    nonisolated(unsafe) static var live = false
    nonisolated(unsafe) static var trace = false
    /// True when the window belongs to an `openios live` process (frames go to it).
    nonisolated(unsafe) static var piped = false
    /// The animation of the `withAnimation` that is running, and the one its
    /// state change left for the next update (the update runs later).
    nonisolated(unsafe) static var transaction: WireAnimSpec?
    nonisolated(unsafe) static var transactionForUpdate: WireAnimSpec?

    @MainActor static func run<A: App>(_ type: A.Type) {
        let environment = ProcessInfo.processInfo.environment
        trace = environment["OPENIOS_SIM_TRACE"] != nil
        app = A()
        _ = oi_device_default(&device)
        let headless = environment["OPENIOS_SIM_HEADLESS"] != nil
        let scale = Float(environment["OPENIOS_SIM_SCALE"] ?? "") ?? (headless ? device.scale : 1)
        host = oi_host_create(scale)
        _OILayouts.install(host)
        _OIState.load()
        if headless {
            live = true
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
        piped = oi_host_piped(host) == 1
        live = true
        update()
        _OIState.reportRestore()
        RunLoop.main.run()
    }

    static func invalidate() {
        if let transaction { transactionForUpdate = transaction }
        guard live, !pending else { return }
        pending = true
        DispatchQueue.main.async { MainActor.assumeIsolated { update() } }
    }

    // MARK: input

    @MainActor static func handle(_ kind: UInt32, _ x: Float, _ y: Float) {
        switch kind {
        case 1:
            pressed = hitButton(x, y)
            drag(x)
        case 2:
            let target = hitButton(x, y)
            if let target, target == pressed { _OIScene.buttons[target]?.action?() }
            pressed = nil
        // The wheel: kind 3 reports where the pointer is, kind 4 how far the
        // content should move (x, y are deltas, in points; see EVENT_SCROLL).
        case 3:
            pointer = (x, y)
            drag(x)
        case 4, 5: wheel(x, y)
        case 9: exit(0)
        case 20:
            // The live loop is about to replace this process: keep the state. This
            // process keeps running until the new one shows its first frame, so a
            // new app that fails to start leaves the old one on screen.
            let result = _OIState.save()
            _ = oi_host_report_state(host, 1, UInt32(result.saved), 0, UInt32(result.skipped))
        case 21: deliverText()
        case 23:
            // A key from the window: x is the character (see EVENT_KEY).
            if !_OIFocus.typed(scalar: UInt32(max(0, x))) {
                _OIContext.note("input", "a key was ignored: no text field has focus")
            }
        case 22:
            // The window took the gesture back (a scroll will claim drags in a later
            // phase): the press in progress is no tap.
            pressed = nil
        default: break
        }
        // Tells the window process this event is done. It is queued behind the
        // update an action scheduled, so the frame it caused is already sent.
        if piped && kind != 9 {
            DispatchQueue.main.async { _ = oi_host_ack_input(host) }
        }
    }

    /// Typed text from the control channel goes to the focused text field; with no field
    /// focused it is said instead of dropped.
    @MainActor static func deliverText() {
        let text = Self.text { oi_host_take_text(host, $0, $1) }
        guard !text.isEmpty else { return }
        if !_OIFocus.typed(text) {
            _OIContext.note("input", "typed text was ignored: no text field has focus")
        }
    }

    /// While the pointer is down on a slider: sets its value from the pointer's x.
    @MainActor static func drag(_ x: Float) {
        guard let pressed, let node = _OIScene.buttons[pressed], let set = node.drag, let f = frame(of: node) else { return }
        // The knob (28 points) stays inside the track: its centre travels from 14 to w - 14.
        let travel = max(f.w - 28, 1)
        set(max(0, min(1, (x - f.x - 14) / travel)))
    }

    /// Hands the wheel to the engine's compositor, which scrolls the innermost
    /// scroll region under the pointer, and shows the result. The offset lives in
    /// the engine; nothing is re-resolved here.
    @MainActor static func wheel(_ dx: Float, _ dy: Float) {
        guard oi_scene_input(host, UInt32(OI_INPUT_WHEEL), pointer.x, pointer.y, dx, dy) != 0 else { return }
        let status = oi_scene_render(host)
        if status != 0 { report("render failed (\(status))") }
    }

    /// The scene id of the innermost button at the point, from the engine's
    /// layout of the last frame.
    static func hitButton(_ x: Float, _ y: Float) -> UInt64? {
        let id = oi_scene_hit_test(host, x, y)
        return id == 0 ? nil : id
    }

    // MARK: frame

    static func micros(_ since: DispatchTime) -> UInt64 {
        (DispatchTime.now().uptimeNanoseconds - since.uptimeNanoseconds) / 1000
    }

    @MainActor static func update(_ depth: Int = 0) {
        pending = false
        guard let app else { return }
        let animation = transactionForUpdate
        transactionForUpdate = nil
        let started = DispatchTime.now()
        var nodes: [Node] = []
        _OIContext.path = ""
        _OIContext.counters = [0]
        _OIContext.nodeCounts = [:]
        // Reads of @Observable models while resolving schedule the next frame.
        withObservationTracking({
            if let view = (sceneRoot(app.body)) { nodes = _oiResolve(view, _Env()) }
        }, onChange: { _OIRuntime.invalidate() })
        let top = nodes.count == 1 ? nodes[0] : Node(.stack(vertical: true, spacing: 0, cross: 0.5), nodes)
        root = top
        let resolved = micros(started)
        var ops = _OIScene.diff(top)
        // The animations that apply to this commit: the whole scene's, then the views' own
        // (the innermost wins in the engine).
        if !ops.isEmpty {
            if let animation { ops.append(.animate(id: _OIScene.pendingRoot, spec: animation)) }
            for (id, spec) in _OIScene.animates { ops.append(.animate(id: id, spec: spec)) }
        }
        let lowered = micros(started) - resolved
        var bytes = 0
        var committed: UInt64 = 0
        if !ops.isEmpty {
            var writer = SceneWriter()
            ops.forEach { writer.append($0) }
            let data = writer.finished()
            bytes = data.count
            let sent = DispatchTime.now()
            let status = data.withUnsafeBufferPointer { oi_scene_commit(host, $0.baseAddress, $0.count) }
            if status == 0 {
                _OIScene.accept()
                _OIScene.commits += 1
                committed = micros(sent)
                let render = oi_scene_render(host)
                if render != 0 { report("render failed (\(render))") }
                reportDiagnostics()
            } else {
                report("scene commit failed (\(status)): \(lastError())")
            }
        }
        if trace {
            print("FRAME", texts(top).joined(separator: "|"))
            print("COMMIT ops=\(ops.count) bytes=\(bytes) nodes=\(_OIScene.order.count) resolve_us=\(resolved) lower_us=\(lowered) commit_us=\(committed)")
            fflush(nil)
            DispatchQueue.main.asyncAfter(deadline: .now() + 0.3) {
                var raster: UInt64 = 0, present: UInt64 = 0
                oi_host_stats(host, &raster, &present)
                print("STATS raster_us=\(raster) present_us=\(present)")
                fflush(nil)
            }
        }
        // GeometryReaders whose proxy changed: rebuild their content (engine caps the rounds).
        if _OIGeometry.take(host), depth < 16 { update(depth + 1) }
        // onAppear, task and onChange work queued while resolving.
        let work = _OIContext.after
        _OIContext.after = []
        for job in work { job() }
    }

    static func report(_ message: String) {
        FileHandle.standardError.write(Data("error: \(message)\n".utf8))
    }

    static func text(_ read: (UnsafeMutablePointer<UInt8>?, Int) -> Int) -> String {
        let size = read(nil, 0)
        guard size > 0 else { return "" }
        var buffer = [UInt8](repeating: 0, count: size)
        let n = buffer.withUnsafeMutableBufferPointer { read($0.baseAddress, size) }
        return String(decoding: buffer.prefix(min(n, size)), as: UTF8.self)
    }

    static func lastError() -> String { text { oi_scene_last_error(host, $0, $1) } }

    /// Layout warnings from the engine (a missing glyph, overflow) become notes.
    static func reportDiagnostics() {
        let count = oi_scene_diag_count(host)
        for i in 0..<count {
            _OIContext.note("layout", text { oi_scene_diag(host, i, $0, $1) })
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

    /// The frame of a node after layout (points), if the engine placed it.
    static func frame(of node: Node) -> (x: Float, y: Float, w: Float, h: Float)? {
        var f: [Float] = [0, 0, 0, 0]
        guard oi_scene_frame(host, node.frameId, &f) == 0 else { return nil }
        return (f[0], f[1], f[2], f[3])
    }

    // MARK: headless script ("shot:path;tapbutton:0;tap:x,y")

    @MainActor static func runScript(_ script: String) {
        update()
        _OIState.reportRestore()
        for step in script.split(separator: ";") {
            let parts = step.split(separator: ":", maxSplits: 1).map(String.init)
            guard parts.count == 2 else { continue }
            switch parts[0] {
            case "shot":
                _ = Array(parts[1].utf8).withUnsafeBufferPointer { oi_host_screenshot(host, $0.baseAddress, $0.count) }
                dumpFrames(parts[1])
            case "save":
                // The state snapshot an `openios live` restart keeps (needs OPENIOS_SIM_STATE_DIR).
                let result = _OIState.save()
                print("STATE saved=\(result.saved) skipped=\(result.skipped)")
            case "tap":
                let xy = parts[1].split(separator: ",").compactMap { Float($0) }
                if xy.count == 2 { tap(xy[0], xy[1]) }
            case "drag":
                // "drag:x0,y0,x1,y1": press at the first point, move to the second, release.
                let v = parts[1].split(separator: ",").compactMap { Float($0) }
                if v.count == 4 {
                    handle(1, v[0], v[1])
                    handle(3, v[2], v[3])
                    handle(2, v[2], v[3])
                    update()
                }
            case "dragbutton":
                // "dragbutton:n,a,b": press button number n at a fraction a of its width,
                // move to the fraction b, release (a slider drag).
                let v = parts[1].split(separator: ",").compactMap { Float($0) }
                let buttons = collectButtons(root)
                if v.count == 3, Int(v[0]) < buttons.count, let f = frame(of: buttons[Int(v[0])]) {
                    let y = f.y + f.h / 2
                    handle(1, f.x + f.w * v[1], y)
                    handle(3, f.x + f.w * v[2], y)
                    handle(2, f.x + f.w * v[2], y)
                    update()
                }
            case "tapbutton":
                let buttons = collectButtons(root)
                if let i = Int(parts[1]), i < buttons.count {
                    if let f = frame(of: buttons[i]) { tap(f.x + f.w / 2, f.y + f.h / 2) }
                }
            case "type":
                // "type:text": the text goes to the focused text field, as the host keyboard sends it.
                if !_OIFocus.typed(parts[1]) { print("script: type: no text field has focus") }
                update()
            case "key":
                // "key:name": delete, forward, return, left or right.
                let scalars: [String: UInt32] = [
                    "delete": 8, "forward": 127, "return": 13, "left": 0xF702, "right": 0xF703,
                ]
                if let scalar = scalars[parts[1]] {
                    if !_OIFocus.typed(scalar: scalar) { print("script: key: no text field has focus") }
                } else {
                    print("script: key: unknown key \(parts[1])")
                }
                update()
            case "tapkey":
                // "tapkey:label": a key of the on-screen keyboard stand-in (a letter, "space", "return", ...).
                let keys = collectButtons(root).filter {
                    if case .chrome(.keyCap(let label, _, _, _)) = $0.children.first?.kind { return label == parts[1] }
                    return false
                }
                if let f = keys.first.flatMap({ frame(of: $0) }) {
                    tap(f.x + f.w / 2, f.y + f.h / 2)
                } else {
                    print("script: tapkey: no key \(parts[1])")
                }
            case "swipe":
                // "swipe:x0,y0,x1,y1,ms[,hold_ms]": press at the first point, move to the
                // second in 16 ms steps over `ms`, hold still for `hold_ms`, release. The
                // compositor decides whether it is a scroll (then it flings, springs back);
                // time moves on with the gesture, not afterwards (see `tick`).
                let v = parts[1].split(separator: ",").compactMap { Float($0) }
                if v.count >= 5 { swipe(v[0], v[1], v[2], v[3], UInt64(max(v[4], 1)), UInt64(max(v.count > 5 ? v[5] : 0, 0))) }
            case "swheel":
                // "swheel:x,y,dx,dy[,pixels]": an eased wheel turn at the script clock.
                let v = parts[1].split(separator: ",").compactMap { Float($0) }
                if v.count >= 4 {
                    _ = oi_scene_wheel(host, v[0], v[1], v[2], v[3], v.count > 4 && v[4] != 0 ? 1 : 0, scriptClock)
                    _ = oi_scene_render(host)
                }
            case "tick":
                // "tick:ms": the script clock moves on by `ms`, scroll motion follows, and
                // the result is drawn. Prints TICK|clock_ms|active (1 while something moves).
                let ms = UInt64(max(Double(parts[1]) ?? 0, 0))
                scriptClock += ms * 1000
                let active = oi_scene_advance(host, scriptClock)
                _ = oi_scene_render(host)
                print("TICK|\(scriptClock / 1000)|\(active)")
            case "wheel":
                // "wheel:x,y,dx,dy": a wheel turn at the point, as the window sends it.
                let v = parts[1].split(separator: ",").compactMap { Float($0) }
                if v.count == 4 {
                    handle(3, v[0], v[1])
                    handle(4, v[2], v[3])
                }
            case "scrollto":
                // "scrollto:n,x,y": scroll view number n (tree order) to offset (x, y).
                let v = parts[1].split(separator: ",").compactMap { Float($0) }
                let views = collectScrollViews(root)
                if v.count == 3, Int(v[0]) < views.count {
                    let status = oi_scene_scroll_to(host, views[Int(v[0])].frameId, v[1], v[2])
                    if status == 0 { _ = oi_scene_render(host) } else { print("script: scrollto status \(status)") }
                }
            case "offset":
                // Prints the scroll offset of scroll view number n.
                let views = collectScrollViews(root)
                var out: [Float] = [0, 0]
                if let n = Int(parts[1]), n < views.count,
                    oi_scene_scroll_offset(host, views[n].frameId, &out) == 0
                {
                    print("OFFSET|\(n)|\(out[0])|\(out[1])")
                } else {
                    print("OFFSET|\(parts[1])|none")
                }
            case "dump":
                // The engine's layout JSON of the current scene (same format as --dump-layout).
                let json = text { oi_scene_dump(host, $0, $1) }
                try? json.write(toFile: parts[1], atomically: true, encoding: .utf8)
            case "wait":
                // Lets queued updates, tasks and timers run.
                RunLoop.main.run(until: Date().addingTimeInterval((Double(parts[1]) ?? 0) / 1000))
            default: print("script: unknown step \(parts[0])")
            }
        }
        var raster: UInt64 = 0, present: UInt64 = 0
        oi_host_stats(host, &raster, &present)
        print("STATS raster_us=\(raster) present_us=\(present)")
    }

    /// A pointer gesture through the compositor, as the window process routes it.
    @MainActor static func swipe(_ x0: Float, _ y0: Float, _ x1: Float, _ y1: Float, _ ms: UInt64, _ hold: UInt64) {
        func send(_ kind: UInt32, _ x: Float, _ y: Float) {
            let result = oi_scene_pointer(host, kind, x, y, scriptClock)
            switch result {
            case 0: handle(kind, x, y)
            case 1: handle(22, x, y)
            default: break
            }
            _ = oi_scene_render(host)
        }
        send(1, x0, y0)
        var spent: UInt64 = 0
        while spent < ms {
            let step = min(16, ms - spent)
            spent += step
            scriptClock += step * 1000
            let f = Float(spent) / Float(ms)
            send(3, x0 + (x1 - x0) * f, y0 + (y1 - y0) * f)
        }
        scriptClock += hold * 1000
        send(2, x1, y1)
        update()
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

    static func collectScrollViews(_ n: Node?) -> [Node] {
        guard let n else { return [] }
        var out: [Node] = []
        if case .scrollView = n.kind { out.append(n) }
        for c in n.children { out += collectScrollViews(c) }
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
            case .opacity: kind = "opacity"
            case .offset: kind = "offset"
            case .scale: kind = "scale"
            case .rotation: kind = "rotation"
            case .transition: kind = "transition"
            case .layoutPriority: kind = "priority"
            case .fixedSize: kind = "fixedsize"
            case .ignoresSafeArea: kind = "safearea"
            case .viewThatFits: kind = "viewthatfits"
            case .scrollView: kind = "scrollview"
            case .lazyStack(let v, _, _): kind = v ? "lazyvstack" : "lazyhstack"
            case .grid(let v, _, _, _): kind = v ? "lazyvgrid" : "lazyhgrid"
            case .alignmentGuide: kind = "guide"
            case .chrome(let spec): (kind, text) = spec.dump
            case .geometryReader: kind = "geometryreader"
            case .customLayout: kind = "customlayout"
            case .symbol(let name, _, _, _, _, _): kind = "symbol"; text = name
            case .toggleSwitch(let on, _): kind = "switch"; text = on ? "on" : "off"
            case .slider(let fraction, _): kind = "slider"; text = "\(fraction)"
            case .progress: kind = "progress"
            case .stepper: kind = "stepper"
            }
            let f = frame(of: n) ?? (0, 0, 0, 0)
            out.append("FRAME|\(kind)|\(f.x)|\(f.y)|\(f.w)|\(f.h)|\(text)")
            for c in n.children { walk(c, &out) }
        }
        var lines: [String] = []
        if let root { walk(root, &lines) }
        print("SHOT \(path)")
        lines.forEach { print($0) }
        _OIContext.notes.forEach { print("NOTE|\($0)") }
    }
}
