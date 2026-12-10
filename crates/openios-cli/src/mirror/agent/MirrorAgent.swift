// OpenIOS mirror agent. Added to an app ONLY by `openios build --mirror` /
// `openios run --mirror`. DEVELOPMENT BUILDS ONLY, NEVER FOR THE APP STORE:
// touch injection below calls private UIKit selectors and private IOKit
// symbols (looked up at run time, checked, never assumed).
//
// What it does: keeps the app alive in the background with a silent audio
// loop, listens on the local network (Bonjour `_openios-mirror._tcp`), and for
// ONE authenticated PC sends software-rendered PNG frames of the key window and
// applies mouse and keyboard input. Frames come from `CALayer.render(in:)`:
// blur/material and some Core Animation effects are missing.
//
// It starts by itself: a constructor in the app's image registers it for the
// end of launch.
//
// Wire format, phone -> PC: 1 byte kind, u32 big-endian length, payload.
//   'F' frame: u16 width_pt, u16 height_pt, u8 scale, then PNG bytes (big-endian)
//   'S' status JSON, 'E' error text "<code>: <text>"
// PC -> phone: newline-terminated UTF-8 lines. First line must be
//   hello <token> <protocolVersion>
// then: fps N | scale S | touch down|move|up X Y | text <percent-encoded UTF-8>
//       | key backspace|return | refresh | ping

import AVFoundation
import Foundation
import Network
import SwiftUI
import UIKit

/// Called by a C constructor (agent/ctor.c) when the app's image is loaded: no
/// code of the user's app has to call the agent. It only registers for the end
/// of launch; the agent starts there. (A Swift `@section("__DATA,__mod_init_func")`
/// initializer does not link: lld refuses the reference its accessor makes.)
@_cdecl("openios_mirror_register")
func openiosMirrorRegister() {
    OpeniOSMirrorAgent.registerForLaunch()
}

@MainActor protocol OpeniOSMirrorForceRender {
    func _renderForTest(interval: Double)
}

extension _UIHostingView: OpeniOSMirrorForceRender {}

extension UIResponder {
    nonisolated(unsafe) fileprivate static weak var openiosMirrorFirst: UIResponder?
    @objc fileprivate func openiosMirrorCaptureFirst(_ sender: Any?) {
        UIResponder.openiosMirrorFirst = self
    }
}

private final class MirrorClient {
    let conn: NWConnection
    var authed = false
    var inbox = Data()
    var framesInFlight = 0
    init(_ conn: NWConnection) { self.conn = conn }
}

final class OpeniOSMirrorAgent: @unchecked Sendable {
    static let shared = OpeniOSMirrorAgent()
    static let version = 1
    static let serviceType = "_openios-mirror._tcp"
    static let preferredPort: UInt16 = 47011

    /// Called from the static initializer: only registers, starts later.
    static func registerForLaunch() {
        let center = NotificationCenter.default
        for name in [UIApplication.didFinishLaunchingNotification, UIApplication.didBecomeActiveNotification] {
            center.addObserver(forName: name, object: nil, queue: .main) { _ in
                OpeniOSMirrorAgent.shared.start()
            }
        }
    }

    private var started = false
    private var token = ""
    private var bundleID = ""
    private var appName = ""
    private let netQueue = DispatchQueue(label: "openios.mirror.net")
    private var listener: NWListener?
    private var clients: [ObjectIdentifier: MirrorClient] = [:]
    private var active: MirrorClient?

    private var engine: AVAudioEngine?
    private var player: AVAudioPlayerNode?
    private var audioRunning = false

    private var timer: DispatchSourceTimer?
    private var fps = 10
    private var scale = 2
    private var lastPNG: Data?
    private var lastRenderMs = 0.0
    private var lastEncodeMs = 0.0
    private var motionUntil = Date.distantPast
    private var lastFrameScale = 0
    private var lastSize = CGSize.zero
    private var framesThisSecond = 0
    private var sentFPS = 0
    private var totalFrames = 0
    private var lastStatus = Date.distantPast
    private var lastTick = Date()
    private let touches = TouchInjector()
    private var reportedErrors = Set<String>()

    private func log(_ text: String) { print("OPENIOS-MIRROR " + text) }

    func start() {
        guard !started else { return }
        let info = Bundle.main.infoDictionary ?? [:]
        // Never listen without a token.
        guard let token = info["OpenIOSMirrorToken"] as? String, token.count >= 32 else {
            log("no OpenIOSMirrorToken in Info.plist; not listening")
            return
        }
        started = true
        setvbuf(stdout, nil, _IONBF, 0)
        self.token = token
        bundleID = Bundle.main.bundleIdentifier ?? "unknown"
        appName = (info["CFBundleDisplayName"] as? String) ?? (info["CFBundleName"] as? String) ?? bundleID
        observeAudio()
        restartAudio()
        startListener()
        scheduleTimer()
        log("started bundle \(bundleID) protocol \(OpeniOSMirrorAgent.version)")
    }

    // MARK: keep-alive audio

    private func observeAudio() {
        NotificationCenter.default.addObserver(
            forName: AVAudioSession.interruptionNotification, object: nil, queue: .main
        ) { [weak self] note in
            let raw = note.userInfo?[AVAudioSessionInterruptionTypeKey] as? UInt ?? 0
            if AVAudioSession.InterruptionType(rawValue: raw) == .ended { self?.restartAudio() }
        }
        NotificationCenter.default.addObserver(
            forName: AVAudioSession.mediaServicesWereResetNotification, object: nil, queue: .main
        ) { [weak self] _ in self?.restartAudio() }
    }

    private func restartAudio() {
        player?.stop()
        engine?.stop()
        audioRunning = false
        do {
            let session = AVAudioSession.sharedInstance()
            try session.setCategory(.playback, options: [.mixWithOthers])
            try session.setActive(true)
            let engine = AVAudioEngine()
            let player = AVAudioPlayerNode()
            guard let format = AVAudioFormat(standardFormatWithSampleRate: 44100, channels: 1),
                  let buffer = AVAudioPCMBuffer(pcmFormat: format, frameCapacity: 44100)
            else { return }
            buffer.frameLength = 44100  // zero-filled: silence
            engine.attach(player)
            engine.connect(player, to: engine.mainMixerNode, format: format)
            try engine.start()
            player.scheduleBuffer(buffer, at: nil, options: .loops, completionHandler: nil)
            player.play()
            self.engine = engine
            self.player = player
            audioRunning = true
        } catch {
            log("audio error \(error)")
        }
    }

    // MARK: network

    /// Listens on the preferred port, or on any free port when another app
    /// built with --mirror already holds it (the PC finds the port by Bonjour).
    private func startListener(preferred: Bool = true) {
        let port = preferred ? NWEndpoint.Port(rawValue: OpeniOSMirrorAgent.preferredPort) : nil
        let made = try? (port.map { try NWListener(using: .tcp, on: $0) } ?? NWListener(using: .tcp))
        guard let l = made else {
            if preferred { startListener(preferred: false) } else { log("cannot create a listener") }
            return
        }
        // The instance name is the bundle id, so the PC can pick the app.
        l.service = NWListener.Service(name: String(bundleID.prefix(60)), type: OpeniOSMirrorAgent.serviceType)
        l.newConnectionHandler = { [weak self] conn in
            DispatchQueue.main.async { self?.accept(conn) }
        }
        l.stateUpdateHandler = { [weak self, weak l] state in
            self?.log("listener \(state) port \(l?.port?.rawValue ?? 0)")
            // A port in use is reported here, not by the initializer.
            if case .failed = state, preferred {
                DispatchQueue.main.async {
                    guard let self = self, self.listener === l else { return }
                    l?.cancel()
                    self.startListener(preferred: false)
                }
            }
        }
        l.start(queue: netQueue)
        listener = l
    }

    private func accept(_ conn: NWConnection) {
        let client = MirrorClient(conn)
        clients[ObjectIdentifier(client)] = client
        conn.stateUpdateHandler = { [weak self, weak client] state in
            switch state {
            case .failed, .cancelled:
                DispatchQueue.main.async {
                    if let self = self, let client = client { self.forget(client) }
                }
            default: break
            }
        }
        conn.start(queue: netQueue)
        receive(client)
        DispatchQueue.main.asyncAfter(deadline: .now() + 5) { [weak self, weak client] in
            if let self = self, let client = client, !client.authed {
                self.reject(client, "auth: no hello within 5 seconds")
            }
        }
    }

    private func forget(_ client: MirrorClient) {
        clients[ObjectIdentifier(client)] = nil
        if active === client {
            active = nil
            lastPNG = nil
            log("client gone")
        }
    }

    private func receive(_ client: MirrorClient) {
        client.conn.receive(minimumIncompleteLength: 1, maximumLength: 16384) { [weak self, weak client] data, _, done, error in
            DispatchQueue.main.async {
                guard let self = self, let client = client, self.clients[ObjectIdentifier(client)] != nil else { return }
                if let data = data {
                    client.inbox.append(data)
                    self.drain(client)
                }
                if done || error != nil {
                    client.conn.cancel()
                    self.forget(client)
                } else if self.clients[ObjectIdentifier(client)] != nil {
                    self.receive(client)
                }
            }
        }
    }

    private func drain(_ client: MirrorClient) {
        while let nl = client.inbox.firstIndex(of: 10) {
            let line = String(decoding: client.inbox[client.inbox.startIndex..<nl], as: UTF8.self)
                .trimmingCharacters(in: .whitespacesAndNewlines)
            client.inbox.removeSubrange(client.inbox.startIndex...nl)
            if clients[ObjectIdentifier(client)] == nil { return }
            handle(line, from: client)
        }
        if client.inbox.count > 65536 { reject(client, "protocol: line too long") }
    }

    private func message(kind: UInt8, payload: Data) -> Data {
        var msg = Data([kind])
        var len = UInt32(payload.count).bigEndian
        withUnsafeBytes(of: &len) { msg.append(contentsOf: $0) }
        msg.append(payload)
        return msg
    }

    private func send(_ client: MirrorClient, kind: UInt8, payload: Data) {
        client.conn.send(content: message(kind: kind, payload: payload), completion: .contentProcessed { _ in })
    }

    private func sendError(_ client: MirrorClient, _ text: String) {
        send(client, kind: 0x45, payload: Data(text.utf8))
    }

    /// Reports an error once per distinct text, to the active client.
    private func report(_ text: String) {
        log("error " + text)
        guard let client = active, reportedErrors.insert(text).inserted else { return }
        sendError(client, text)
    }

    private func reject(_ client: MirrorClient, _ text: String) {
        log("reject " + text)
        clients[ObjectIdentifier(client)] = nil
        if active === client { active = nil }
        client.conn.send(
            content: message(kind: 0x45, payload: Data(text.utf8)),
            completion: .contentProcessed { _ in client.conn.cancel() })
    }

    private func sameText(_ a: String, _ b: String) -> Bool {
        let x = Array(a.utf8), y = Array(b.utf8)
        guard x.count == y.count else { return false }
        var diff: UInt8 = 0
        for i in 0..<x.count { diff |= x[i] ^ y[i] }
        return diff == 0
    }

    // MARK: commands

    private func handle(_ line: String, from client: MirrorClient) {
        if !client.authed {
            let parts = line.split(separator: " ")
            guard parts.count == 3, parts[0] == "hello" else {
                reject(client, "auth: the first line must be 'hello <token> <version>'")
                return
            }
            guard sameText(String(parts[1]), token) else {
                reject(client, "auth: wrong token")
                return
            }
            guard Int(parts[2]) == OpeniOSMirrorAgent.version else {
                reject(client, "protocol: this app speaks version \(OpeniOSMirrorAgent.version), not \(parts[2])")
                return
            }
            // The newest authenticated PC replaces the old one.
            if let old = active, old !== client {
                clients[ObjectIdentifier(old)] = nil
                old.conn.cancel()
            }
            client.authed = true
            active = client
            lastPNG = nil
            reportedErrors.removeAll()
            log("client authenticated")
            sendStatus()
            return
        }
        let parts = line.split(separator: " ", maxSplits: 1, omittingEmptySubsequences: true)
        guard let command = parts.first else { return }
        let rest = parts.count > 1 ? String(parts[1]) : ""
        switch command {
        case "fps":
            if let n = Int(rest) {
                fps = min(30, max(1, n))
                scheduleTimer()
            }
        case "scale":
            if let n = Int(rest) {
                scale = min(3, max(1, n))
                lastPNG = nil
            }
        case "refresh":
            lastPNG = nil
        case "ping":
            sendStatus()
        case "debug":
            if let client = active {
                send(client, kind: 0x44, payload: Data(debugReport(rest).utf8))
            }
        case "touch":
            let a = rest.split(separator: " ")
            guard a.count == 3, let x = Double(a[1]), let y = Double(a[2]), x.isFinite, y.isFinite else {
                report("protocol: touch needs 'down|move|up X Y'")
                return
            }
            guard let window = keyWindow() else {
                report("touch: the app has no window")
                return
            }
            if let problem = touches.handle(phase: String(a[0]), point: CGPoint(x: x, y: y), window: window) {
                report(problem)
            }
        case "text":
            let text = rest.removingPercentEncoding ?? rest
            typeText(text)
        case "key":
            switch rest {
            case "backspace": withKeyInput { $0.deleteBackward() }
            case "return": typeText("\n")
            default: report("protocol: unknown key '\(rest)'")
            }
        default:
            report("protocol: unknown command '\(command)'")
        }
    }

    /// `debug windows` | `debug hit X Y`: what the agent sees, for diagnosing taps.
    private func debugReport(_ request: String) -> String {
        let parts = request.split(separator: " ")
        var out: [String] = []
        let key = keyWindow()
        for scene in UIApplication.shared.connectedScenes {
            guard let ws = scene as? UIWindowScene else { continue }
            out.append("scene state=\(ws.activationState.rawValue)")
            for w in ws.windows {
                out.append("  window \(type(of: w)) level=\(w.windowLevel.rawValue) key=\(w.isKeyWindow) hidden=\(w.isHidden) alpha=\(w.alpha) frame=\(w.frame) chosen=\(w === key)")
            }
        }
        if parts.first == "hit", parts.count == 3, let x = Double(parts[1]), let y = Double(parts[2]), let w = key {
            var chain: [String] = []
            var v: UIView? = w.hitTest(CGPoint(x: x, y: y), with: nil)
            while let view = v, chain.count < 12 {
                let grs = (view.gestureRecognizers ?? []).map { "\(type(of: $0))[s=\($0.state.rawValue)]" }.joined(separator: ",")
                chain.append("\(type(of: view))(ui=\(view.isUserInteractionEnabled),gr=\(grs))")
                v = view.superview
            }
            out.append("hit: " + (chain.isEmpty ? "nil" : chain.joined(separator: " < ")))
        }
        return out.joined(separator: "\n")
    }

    private func firstResponder() -> UIResponder? {
        UIResponder.openiosMirrorFirst = nil
        UIApplication.shared.sendAction(#selector(UIResponder.openiosMirrorCaptureFirst(_:)), to: nil, from: nil, for: nil)
        return UIResponder.openiosMirrorFirst
    }

    private func withKeyInput(_ body: (UIKeyInput) -> Void) {
        guard let input = firstResponder() as? UIKeyInput else {
            report("text: no text field is focused (tap one first)")
            return
        }
        body(input)
    }

    private func typeText(_ text: String) {
        withKeyInput { $0.insertText(text) }
    }

    // MARK: frames

    private func keyWindow() -> UIWindow? {
        for scene in UIApplication.shared.connectedScenes {
            guard let windowScene = scene as? UIWindowScene else { continue }
            if let w = windowScene.windows.first(where: { $0.isKeyWindow }) { return w }
        }
        for scene in UIApplication.shared.connectedScenes {
            if let windowScene = scene as? UIWindowScene, let w = windowScene.windows.first { return w }
        }
        return nil
    }

    private func scheduleTimer() {
        timer?.cancel()
        let t = DispatchSource.makeTimerSource(queue: .main)
        t.schedule(deadline: .now() + 0.1, repeating: 1.0 / Double(fps))
        t.setEventHandler { [weak self] in self?.tick() }
        t.resume()
        timer = t
    }

    private func forceRender(_ window: UIWindow, interval: Double) {
        var stack: [UIView] = [window]
        while let view = stack.popLast() {
            if let host = view as? OpeniOSMirrorForceRender {
                MainActor.assumeIsolated { host._renderForTest(interval: interval) }
            }
            stack.append(contentsOf: view.subviews)
        }
        CATransaction.flush()
    }

    private func tick() {
        if Date().timeIntervalSince(lastStatus) >= 1.0 {
            lastStatus = Date()
            sentFPS = framesThisSecond
            framesThisSecond = 0
            sendStatus()
        }
        guard let client = active, client.authed, client.framesInFlight < 2, let window = keyWindow() else { return }
        let now = Date()
        if UIApplication.shared.applicationState != .active {
            // Harmless in front; in the background it makes SwiftUI produce a frame.
            forceRender(window, interval: now.timeIntervalSince(lastTick))
        }
        lastTick = now
        window.layoutIfNeeded()
        let format = UIGraphicsImageRendererFormat()
        // While the picture is moving, draw at 1x (a quarter of the pixels at
        // 2x); once it settles, one more frame at the full scale sharpens it.
        let frameScale = now < motionUntil ? 1 : scale
        format.scale = CGFloat(frameScale)
        format.opaque = true
        let renderer = UIGraphicsImageRenderer(bounds: window.bounds, format: format)
        let image = renderer.image { ctx in window.layer.render(in: ctx.cgContext) }
        let rendered = Date()
        lastRenderMs = rendered.timeIntervalSince(now) * 1000
        guard let png = image.pngData() else { return }
        lastEncodeMs = Date().timeIntervalSince(rendered) * 1000
        lastSize = window.bounds.size
        if png == lastPNG { return }
        // A change at an unchanged scale is real motion (not just sharpening).
        if frameScale == lastFrameScale { motionUntil = now.addingTimeInterval(0.35) }
        lastFrameScale = frameScale
        lastPNG = png
        var payload = Data()
        let w = UInt16(min(65535, max(0, Int(window.bounds.width.rounded()))))
        let h = UInt16(min(65535, max(0, Int(window.bounds.height.rounded()))))
        payload.append(contentsOf: [UInt8(w >> 8), UInt8(w & 0xff), UInt8(h >> 8), UInt8(h & 0xff), UInt8(frameScale)])
        payload.append(png)
        client.framesInFlight += 1
        client.conn.send(content: message(kind: 0x46, payload: payload), completion: .contentProcessed { [weak client] _ in
            DispatchQueue.main.async { client?.framesInFlight -= 1 }
        })
        framesThisSecond += 1
        totalFrames += 1
    }

    private func sendStatus() {
        guard let client = active else { return }
        let state: String
        switch UIApplication.shared.applicationState {
        case .active: state = "active"
        case .inactive: state = "inactive"
        case .background: state = "background"
        @unknown default: state = "unknown"
        }
        let info: [String: Any] = [
            "appState": state,
            "fps": sentFPS,
            "targetFps": fps,
            "renderMs": (lastRenderMs * 10).rounded() / 10,
            "encodeMs": (lastEncodeMs * 10).rounded() / 10,
            "width": Int(lastSize.width.rounded()),
            "height": Int(lastSize.height.rounded()),
            "scale": scale,
            "protocol": OpeniOSMirrorAgent.version,
            "app": appName,
            "bundleId": bundleID,
            "frames": totalFrames,
            "audio": audioRunning,
        ]
        guard let data = try? JSONSerialization.data(withJSONObject: info, options: [.sortedKeys]) else { return }
        send(client, kind: 0x53, payload: data)
        log("status " + String(decoding: data, as: UTF8.self))
    }
}

/// Synthesizes UIKit touches inside this process (the technique of KIF and
/// EarlGrey). Private API: development builds only.
final class TouchInjector {
    private var touch: UITouch?
    private var startPoint = CGPoint.zero

    private typealias HandFn = @convention(c) (
        CFAllocator?, UInt64, UInt32, UInt32, UInt32, UInt32, UInt32,
        Double, Double, Double, Double, Double, UInt8, UInt8, UInt32
    ) -> UnsafeMutableRawPointer?
    private typealias FingerFn = @convention(c) (
        CFAllocator?, UInt64, UInt32, UInt32, UInt32,
        Double, Double, Double, Double, Double, UInt8, UInt8, UInt32
    ) -> UnsafeMutableRawPointer?
    private typealias AppendFn = @convention(c) (UnsafeMutableRawPointer?, UnsafeMutableRawPointer?, UInt32) -> Void
    private typealias SetIntFn = @convention(c) (UnsafeMutableRawPointer?, UInt32, Int) -> Void

    private struct Missing: Error { let name: String }

    private func symbol<T>(_ name: String, as: T.Type) throws -> T {
        _ = dlopen("/System/Library/Frameworks/IOKit.framework/IOKit", RTLD_NOW)
        guard let p = dlsym(UnsafeMutableRawPointer(bitPattern: -2), name) else { throw Missing(name: name) }
        return unsafeBitCast(p, to: T.self)
    }

    private func selector(_ object: NSObject, _ names: [String]) throws -> Selector {
        for name in names {
            let s = NSSelectorFromString(name)
            if object.responds(to: s) { return s }
        }
        throw Missing(name: names[0])
    }

    private func setObject(_ o: NSObject, _ name: String, _ value: AnyObject?) throws {
        let s = try selector(o, [name])
        typealias F = @convention(c) (AnyObject, Selector, AnyObject?) -> Void
        unsafeBitCast(o.method(for: s), to: F.self)(o, s, value)
    }

    private func setInt(_ o: NSObject, _ name: String, _ value: Int) throws {
        let s = try selector(o, [name])
        typealias F = @convention(c) (AnyObject, Selector, Int) -> Void
        unsafeBitCast(o.method(for: s), to: F.self)(o, s, value)
    }

    private func setBool(_ o: NSObject, _ name: String, _ value: Bool) throws {
        let s = try selector(o, [name])
        typealias F = @convention(c) (AnyObject, Selector, Bool) -> Void
        unsafeBitCast(o.method(for: s), to: F.self)(o, s, value)
    }

    private func setDouble(_ o: NSObject, _ name: String, _ value: Double) throws {
        let s = try selector(o, [name])
        typealias F = @convention(c) (AnyObject, Selector, Double) -> Void
        unsafeBitCast(o.method(for: s), to: F.self)(o, s, value)
    }

    private func setLocation(_ o: NSObject, _ point: CGPoint, reset: Bool) throws {
        let s = try selector(o, ["_setLocationInWindow:resetPrevious:"])
        typealias F = @convention(c) (AnyObject, Selector, CGPoint, Bool) -> Void
        unsafeBitCast(o.method(for: s), to: F.self)(o, s, point, reset)
    }

    private func setHID(_ o: NSObject, _ names: [String], _ event: UnsafeMutableRawPointer?) throws {
        let s = try selector(o, names)
        typealias F = @convention(c) (AnyObject, Selector, UnsafeMutableRawPointer?) -> Void
        unsafeBitCast(o.method(for: s), to: F.self)(o, s, event)
    }

    private func call(_ o: NSObject, _ name: String) throws {
        let s = try selector(o, [name])
        typealias F = @convention(c) (AnyObject, Selector) -> Void
        unsafeBitCast(o.method(for: s), to: F.self)(o, s)
    }

    /// A digitizer hand event with one finger (the shape UIKit expects).
    private func hidEvent(phase: Int, point: CGPoint, window: UIWindow) throws -> UnsafeMutableRawPointer? {
        let hand = try symbol("IOHIDEventCreateDigitizerEvent", as: HandFn.self)
        let finger = try symbol("IOHIDEventCreateDigitizerFingerEvent", as: FingerFn.self)
        let append = try symbol("IOHIDEventAppendEvent", as: AppendFn.self)
        let setInt = try symbol("IOHIDEventSetIntegerValue", as: SetIntFn.self)
        let time = mach_absolute_time()
        let touching: UInt8 = phase == 3 ? 0 : 1
        let mask: UInt32 = phase == 1 ? 4 : 3  // position, or range | touch
        let w = max(1, window.bounds.width), h = max(1, window.bounds.height)
        guard let parent = hand(kCFAllocatorDefault, time, 3, 0, 0, mask, 0, 0, 0, 0, 0, 0, touching, touching, 0) else {
            return nil
        }
        setInt(parent, 0xb0019, 1)  // kIOHIDEventFieldDigitizerIsDisplayIntegrated
        if let child = finger(
            kCFAllocatorDefault, time, 1, 2, mask,
            Double(point.x / w), Double(point.y / h), 0, 0, 0, touching, touching, 0)
        {
            append(parent, child, 0)
            Unmanaged<AnyObject>.fromOpaque(child).release()
        }
        return parent
    }

    /// `phase` is down, move or up. Returns an error text on failure.
    private var downPoint: CGPoint?
    private var axEnabled = false

    /// SwiftUI builds its accessibility tree only when automation asks for it.
    private func enableAccessibilityTree() {
        guard !axEnabled else { return }
        axEnabled = true
        if let lib = dlopen("/usr/lib/libAccessibility.dylib", RTLD_NOW),
           let sym = dlsym(lib, "_AXSSetAutomationEnabled") {
            unsafeBitCast(sym, to: (@convention(c) (Bool) -> Void).self)(true)
        }
    }

    /// Activates the smallest accessibility element that contains `point`.
    private func activate(at point: CGPoint, in root: NSObject) -> Bool {
        var best: (NSObject, CGFloat)?
        func walk(_ o: NSObject, _ depth: Int) {
            guard depth < 40 else { return }
            if o.isAccessibilityElement {
                let f = o.accessibilityFrame
                if f.contains(point) {
                    let area = f.width * f.height
                    if best == nil || area < best!.1 { best = (o, area) }
                }
            }
            if let list = o.accessibilityElements as? [NSObject] {
                list.forEach { walk($0, depth + 1) }
            } else {
                let n = o.accessibilityElementCount()
                if n != NSNotFound && n > 0 {
                    for i in 0..<n { if let e = o.accessibilityElement(at: i) as? NSObject { walk(e, depth + 1) } }
                }
            }
            if let v = o as? UIView { v.subviews.forEach { walk($0, depth + 1) } }
        }
        walk(root, 0)
        guard let (element, _) = best else { return false }
        return element.accessibilityActivate()
    }

    func handle(phase name: String, point: CGPoint, window: UIWindow) -> String? {
        do {
            switch name {
            case "down":
                downPoint = point
                try send(phase: 0, point: point, window: window)
            case "move":
                guard touch != nil else { return nil }
                if let d = downPoint, hypot(d.x - point.x, d.y - point.y) > 10 { downPoint = nil }
                try send(phase: 1, point: point, window: window)
            case "up":
                guard touch != nil else { return nil }
                try send(phase: 3, point: point, window: window)
                touch = nil
                // SwiftUI's own tap gestures ignore synthesized touches, but its
                // buttons answer to accessibility activation (public API).
                if downPoint != nil, let hit = window.hitTest(point, with: nil),
                   String(describing: type(of: hit)).contains("HostingView") {
                    downPoint = nil
                    enableAccessibilityTree()
                    if !activate(at: point, in: hit) { return "tap: nothing to activate at \(Int(point.x)),\(Int(point.y))" }
                }
            default:
                return "protocol: touch phase must be down, move or up"
            }
            return nil
        } catch let missing as Missing {
            touch = nil
            return "selector: \(missing.name) is missing on this iOS version; touch injection is unavailable"
        } catch {
            touch = nil
            return "touch: \(error)"
        }
    }

    private func send(phase: Int, point: CGPoint, window: UIWindow) throws {
        let app = UIApplication.shared
        let now = ProcessInfo.processInfo.systemUptime
        let eventSel = NSSelectorFromString("_touchesEvent")
        guard app.responds(to: eventSel) else { throw Missing(name: "_touchesEvent") }
        guard let event = app.perform(eventSel)?.takeUnretainedValue() as? UIEvent else {
            throw Missing(name: "_touchesEvent")
        }
        let current: UITouch
        if phase == 0 {
            let make: NSObject.Type = UITouch.self
            guard let fresh = make.init() as? UITouch else { throw Missing(name: "UITouch.init") }
            current = fresh
            touch = fresh
            try setInt(fresh, "setTapCount:", 1)
            try setInt(fresh, "setPhase:", 0)
            try setObject(fresh, "setWindow:", window)
            try setLocation(fresh, point, reset: true)
            try setObject(fresh, "setView:", window.hitTest(point, with: nil))
            try setBool(fresh, "_setIsFirstTouchForView:", true)
            if fresh.responds(to: NSSelectorFromString("setIsTap:")) { try setBool(fresh, "setIsTap:", true) }
        } else if let existing = touch {
            current = existing
            try setInt(existing, "setPhase:", phase)
            try setLocation(existing, point, reset: false)
            try setBool(existing, "_setIsFirstTouchForView:", false)
        } else {
            return
        }
        try setDouble(current, "setTimestamp:", now)
        let hid = try hidEvent(phase: phase, point: point, window: window)
        defer { if let hid = hid { Unmanaged<AnyObject>.fromOpaque(hid).release() } }
        try setHID(current, ["_setHidEvent:", "_setHIDEvent:"], hid)
        try call(event, "_clearTouches")
        let add = try selector(event, ["_addTouch:forDelayedDelivery:"])
        typealias AddFn = @convention(c) (AnyObject, Selector, AnyObject, Bool) -> Void
        unsafeBitCast(event.method(for: add), to: AddFn.self)(event, add, current, false)
        try setHID(event, ["_setHIDEvent:", "_setHidEvent:"], hid)
        app.sendEvent(event)
    }
}
