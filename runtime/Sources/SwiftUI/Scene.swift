import COpenIOSHost
import Foundation

/// Lowers the resolved `Node` tree to engine scene nodes and sends only what
/// changed since the last update (see `crates/openios-engine/schema/scene.schema`).
///
/// A scene node id comes from the identity of the view that made the node (its
/// path, see `_OIContext`), so it stays the same while the view stays in the
/// tree: the id of a key is assigned the first time the key is seen and kept.
/// Main thread only.
enum _OIScene {
    struct Entry: Equatable {
        var kind: WireKind
        var children: [UInt64]
    }

    nonisolated(unsafe) static var ids: [String: UInt64] = [:]
    nonisolated(unsafe) static var nextId: UInt64 = 1
    /// What the engine holds now.
    nonisolated(unsafe) static var snapshot: [UInt64: Entry] = [:]
    nonisolated(unsafe) static var root: UInt64 = 0
    nonisolated(unsafe) static var pendingRoot: UInt64 = 0
    /// The pass in progress, in creation order.
    nonisolated(unsafe) static var current: [UInt64: Entry] = [:]
    nonisolated(unsafe) static var order: [UInt64] = []
    /// Buttons of the last pass by scene id, to run their action on a tap.
    nonisolated(unsafe) static var buttons: [UInt64: Node] = [:]
    /// `GeometryReader` scene ids of the last pass, and the nodes of custom layouts.
    nonisolated(unsafe) static var readers: [UInt64: String] = [:]
    nonisolated(unsafe) static var layouts: [UInt64: Node] = [:]
    nonisolated(unsafe) static var commits = 0
    /// `.animation(_:value:)` of the pass in progress: scene id and animation.
    nonisolated(unsafe) static var animates: [(UInt64, WireAnimSpec)] = []

    static let span = WireSpan(line: 1, col: 1)
    static let center = WireAlignment(x: 0.5, y: 0.5)

    /// FNV-1a over the identity path: the same view hashes the same in every run.
    static func keyHash(_ key: String) -> UInt64 {
        var hash: UInt64 = 0xcbf2_9ce4_8422_2325
        for byte in key.utf8 {
            hash ^= UInt64(byte)
            hash = hash &* 0x0000_0100_0000_01b3
        }
        return hash
    }

    static func id(for key: String) -> UInt64 {
        if let id = ids[key] { return id }
        let id = nextId
        nextId += 1
        ids[key] = id
        return id
    }

    /// Adds one scene node to the pass and returns its id.
    @discardableResult
    static func emit(_ key: String, _ kind: WireKind, _ children: [UInt64] = []) -> UInt64 {
        var key = key
        var id = id(for: key)
        // Two nodes with one key would break the tree: tell them apart.
        while current[id] != nil {
            key += "'"
            id = self.id(for: key)
        }
        current[id] = Entry(kind: kind, children: children)
        order.append(id)
        return id
    }

    static func wire(_ c: RGBA) -> WireColor { WireColor(r: c.r, g: c.g, b: c.b, a: c.a) }

    static func shape(_ radius: Float) -> WireShapeKind {
        if radius > 0 { return .roundedRectangle(radius: radius) }
        if radius == 0 { return .rectangle }
        if radius == -2 { return .circle }
        return .capsule
    }

    /// Baseline alignment of a frame is not supported: centred, with a note.
    static func frameAlign(_ y: Float) -> Float {
        if y >= 0 { return y }
        _OIContext.note("unsupported-alignment", "baseline alignment is not supported in .frame (using center)")
        return 0.5
    }

    static func frameDim(_ fixed: Float?, _ min: Float?, _ ideal: Float?, _ max: Float?) -> WireFrameDim {
        if let fixed { return .fixed(fixed) }
        return .flexible(min: min, ideal: ideal, max: max)
    }

    static func placeholder(_ key: String, _ name: String, _ why: String) -> UInt64 {
        _OIContext.note("unsupported-engine", "\(name): \(why)")
        return emit(key, .placeholder(name: name))
    }

    /// One scene node for a list of children: the only one, or a stack.
    static func group(_ nodes: [Node], _ key: String) -> UInt64 {
        if nodes.count == 1 { return lower(nodes[0]) }
        return emit(key, .stack(axis: .vertical, spacing: 0, alignment: center), nodes.map(lower))
    }

    /// Lowers `n` (and its children); returns the id of its outermost scene node.
    @discardableResult
    static func lower(_ n: Node) -> UInt64 {
        let id = lowerNode(n)
        if let spec = n.animate { animates.append((id, spec)) }
        return id
    }

    static func lowerNode(_ n: Node) -> UInt64 {
        let key = n.key
        if let name = n.placeholder {
            let id = placeholder(key, name, "no engine equivalent")
            n.frameId = id
            return id
        }
        switch n.kind {
        case .text(let content, let size, let weight, let color):
            // Style is environment, as in SwiftUI: foreground and font wrappers.
            let text = emit(key + "/t", .text(content: content))
            var inner = text
            if let limit = n.lineLimit {
                inner = emit(key + "/l", .modified(.environment(.lineLimit(UInt32(max(limit, 1))))), [inner])
            }
            let font = WireFont(size: size, weight: UInt16(max(1, min(1000, weight))))
            inner = emit(key + "/f", .modified(.environment(.font(font))), [inner])
            n.frameId = text
            return emit(key + "/c", .modified(.environment(.foreground(.fixed(wire(color))))), [inner])
        case .button:
            let id = emit(key, .button, [group(n.children, key + "/g")])
            buttons[id] = n
            n.frameId = id
            return id
        case .stack(let vertical, let spacing, let cross):
            let kind = WireKind.stack(
                axis: vertical ? .vertical : .horizontal, spacing: spacing,
                alignment: WireAlignment(x: cross, y: cross))
            let id = emit(key, kind, n.children.map(lower))
            n.frameId = id
            return id
        case .spacer:
            let id = emit(key, .spacer(minLength: n.spacerMin))
            n.frameId = id
            return id
        case .padding(let top, let left, let bottom, let right):
            let insets = WireInsets(top: top, leading: left, bottom: bottom, trailing: right)
            let id = emit(key, .modified(.padding(insets)), [group(n.children, key + "/g")])
            n.frameId = id
            return id
        case .fill(let color, let radius):
            let id: UInt64
            if n.isDivider {
                id = emit(key, .divider)
            } else if n.colorView && radius == 0 {
                id = emit(key, .color(.fixed(wire(color))))
            } else if radius == -3 {
                id = placeholder(key, "Ellipse", "the engine has no ellipse shape")
            } else {
                id = emit(key, .shape(shape: shape(radius), fill: .fixed(wire(color))))
            }
            n.frameId = id
            return id
        case .frame(let w, let h, let maxW, let maxH, let minW, let idealW, let minH, let idealH, let ax, let ay):
            let frame = WireModifier.frame(
                width: frameDim(w, minW, idealW, maxW), height: frameDim(h, minH, idealH, maxH), alignment: WireAlignment(x: ax, y: frameAlign(ay)))
            let id = emit(key, .modified(frame), [group(n.children, key + "/g")])
            n.frameId = id
            return id
        case .zstack(let ax, let ay):
            let id = emit(key, .zStack(alignment: WireAlignment(x: ax, y: ay)), n.children.map(lower))
            n.frameId = id
            return id
        case .layer(let back):
            guard let primary = n.children.first else {
                let id = emit(key, .stack(axis: .vertical, spacing: 0, alignment: center))
                n.frameId = id
                return id
            }
            var current = lower(primary)
            let others = Array(n.children.dropFirst())
            // Wrapping goes inside out. Backgrounds draw outer to inner, so the
            // first of several is the outermost; overlays draw inner to outer.
            let ordered = back ? Array(others.reversed()) : others
            for (i, decoration) in ordered.enumerated() {
                // The engine aligns the decoration itself: drop the Swift fill-frame.
                var content = decoration
                var alignment = center
                if let align = decoration.decoAlign, let inner = decoration.children.first {
                    content = inner
                    alignment = WireAlignment(x: align.x, y: align.y)
                }
                let bleeds = isPlainColor(content)
                let view = lower(content)
                decoration.frameId = view
                let modifier: WireModifier = back
                    ? .background(alignment: alignment, bleeds: bleeds)
                    : .overlay(alignment: alignment, bleeds: bleeds)
                current = emit(key + "/d\(i)", .modified(modifier), [current, view])
            }
            n.frameId = current
            return current
        case .layoutPriority(let value):
            let id = emit(key, .modified(.layoutPriority(value)), [group(n.children, key + "/g")])
            n.frameId = id
            return id
        case .fixedSize(let horizontal, let vertical):
            let id = emit(key, .modified(.fixedSize(horizontal: horizontal, vertical: vertical)), [group(n.children, key + "/g")])
            n.frameId = id
            return id
        case .ignoresSafeArea(let edges):
            let id = emit(key, .modified(.ignoresSafeArea(edges: edges)), [group(n.children, key + "/g")])
            n.frameId = id
            return id
        case .chrome(.textInput(_, _, _, _, _, _, _, let size, let weight, let color, let tint)):
            // Like text: the font, the foreground and the tint are environment.
            guard case .chrome(let spec) = n.kind else { return 0 }
            let leaf = emit(key, spec.wire)
            n.frameId = leaf
            let font = WireFont(size: size, weight: UInt16(max(1, min(1000, weight))))
            let sized = emit(key + "/f", .modified(.environment(.font(font))), [leaf])
            let tinted = emit(key + "/t", .modified(.environment(.tint(.fixed(wire(tint))))), [sized])
            return emit(key + "/c", .modified(.environment(.foreground(.fixed(wire(color))))), [tinted])
        case .chrome(let spec):
            let id = emit(key, spec.wire, n.children.map(lower))
            // A modal that a tap outside dismisses takes taps like a button.
            if n.action != nil { buttons[id] = n }
            n.frameId = id
            if let tint = n.chromeTint {
                return emit(key + "/c", .modified(.environment(.foreground(.fixed(wire(tint))))), [id])
            }
            return id
        case .alignmentGuide(let vertical, let guideKey, let offset, let width, let height):
            let modifier = WireModifier.alignmentGuide(
                axis: vertical ? .vertical : .horizontal, key: guideKey, offset: offset, width: width, height: height)
            let id = emit(key, .modified(modifier), [group(n.children, key + "/g")])
            n.frameId = id
            return id
        case .viewThatFits(let horizontal, let vertical):
            let id = emit(key, .viewThatFits(horizontal: horizontal, vertical: vertical), n.children.map(lower))
            n.frameId = id
            return id
        case .scrollView(let horizontal, let vertical):
            // The offset is not part of the scene: the engine's compositor keeps it,
            // matched by node id (and by `keyHash`, a stable hash of the identity path).
            let content = emit(
                key,
                .scroll(horizontal: horizontal, vertical: vertical, indicators: n.scrollIndicators, keyHash: keyHash(key)),
                [group(n.children, key + "/g")])
            n.frameId = content
            // Whether the user may scroll is environment, as in SwiftUI.
            var outer = content
            if n.scrollDisabled {
                outer = emit(key + "/sd", .modified(.environment(.scrollDisabled(true))), [outer])
            }
            return outer
        case .lazyStack(let vertical, let spacing, let cross):
            let kind = WireKind.lazyStack(
                axis: vertical ? .vertical : .horizontal, spacing: spacing,
                alignment: WireAlignment(x: cross, y: cross))
            let id = emit(key, kind, n.children.map(lower))
            n.frameId = id
            return id
        case .grid(let vertical, let tracks, let spacing, let cross):
            let wire = tracks.map { WireGridTrack(size: $0.size, spacing: $0.spacing, alignment: $0.alignment) }
            let kind = WireKind.grid(
                axis: vertical ? .vertical : .horizontal, tracks: wire, spacing: spacing,
                alignment: WireAlignment(x: cross, y: cross))
            let id = emit(key, kind, n.children.map(lower))
            n.frameId = id
            return id
        case .geometryReader:
            let id = emit(key, .geometryReader, n.children.map(lower))
            readers[id] = key
            n.frameId = id
            return id
        case .customLayout(let name, let epoch):
            let id = emit(key, .customLayout(name: name, epoch: epoch), n.children.map(lower))
            layouts[id] = n
            n.frameId = id
            return id
        case .symbol(let name, let size, let weight, let color, let mode, let resizable):
            // Like text: the font and the foreground color are environment.
            let leaf = emit(key + "/s", .symbol(name: name, mode: mode, resizable: resizable))
            let font = WireFont(size: size, weight: UInt16(max(1, min(1000, weight))))
            let sized = emit(key + "/f", .modified(.environment(.font(font))), [leaf])
            n.frameId = leaf
            return emit(key + "/c", .modified(.environment(.foreground(.fixed(wire(color))))), [sized])
        case .toggleSwitch(let on, let tint):
            return control(n, .`switch`(on: on), tint: tint)
        case .slider(let fraction, let tint):
            return control(n, .slider(fraction: fraction), tint: tint)
        case .progress(let fraction, let tint):
            return control(n, .progress(fraction: fraction), tint: tint)
        case .stepper(let color):
            return control(n, .stepper, tint: nil, color: color)
        case .offset(let x, let y):
            let id = emit(key, .modified(.offset(x: x, y: y)), [group(n.children, key + "/g")])
            n.frameId = id
            return id
        case .scale(let x, let y, let ax, let ay):
            let id = emit(key, .modified(.scaleEffect(x: x, y: y, anchor: WireAlignment(x: ax, y: ay))), [group(n.children, key + "/g")])
            n.frameId = id
            return id
        case .rotation(let degrees, let ax, let ay):
            let id = emit(key, .modified(.rotationEffect(degrees: degrees, anchor: WireAlignment(x: ax, y: ay))), [group(n.children, key + "/g")])
            n.frameId = id
            return id
        case .transition(let insertion, let removal):
            let id = emit(key, .modified(.transition(insertion: insertion, removal: removal)), [group(n.children, key + "/g")])
            n.frameId = id
            return id
        case .opacity(let value):
            let id = emit(key, .modified(.opacity(value)), [group(n.children, key + "/g")])
            n.frameId = id
            return id
        case .clip(let radius):
            var shape = shape(radius)
            if radius == -3 {
                _OIContext.note("unsupported-engine", "Ellipse clip is approximated by a capsule")
                shape = .capsule
            }
            let id = emit(key, .modified(.clip(shape)), [group(n.children, key + "/g")])
            n.frameId = id
            return id
        }
    }

    /// A leaf the engine draws itself. A tint or foreground color set on the
    /// view is environment, as in SwiftUI; the leaf's frame is the node's.
    static func control(_ n: Node, _ kind: WireKind, tint: RGBA?, color: RGBA? = nil) -> UInt64 {
        let leaf = emit(n.key, kind)
        n.frameId = leaf
        var outer = leaf
        if let tint { outer = emit(n.key + "/t", .modified(.environment(.tint(.fixed(wire(tint))))), [outer]) }
        if let color { outer = emit(n.key + "/c", .modified(.environment(.foreground(.fixed(wire(color))))), [outer]) }
        return outer
    }

    /// A `Color` view used as a background: it extends into the safe area.
    static func isPlainColor(_ n: Node) -> Bool {
        if case .fill(_, let radius) = n.kind { return n.colorView && radius == 0 }
        return false
    }

    /// Lowers `top` and returns the operations that turn the engine's scene
    /// into it. Nothing is sent when nothing changed.
    static func diff(_ top: Node) -> [WireOp] {
        current = [:]
        order = []
        animates = []
        buttons = [:]
        readers = [:]
        layouts = [:]
        _OILayouts.pass += 1
        let newRoot = lower(top)
        pendingRoot = newRoot
        var ops: [WireOp] = []
        for id in order {
            guard let entry = current[id] else { continue }
            if let old = snapshot[id] {
                if old.kind != entry.kind {
                    ops.append(.setProps(id: id, kind: entry.kind, span: span, viewName: nil))
                }
                if old.children != entry.children {
                    ops.append(.setChildren(id: id, children: entry.children))
                }
            } else {
                let node = WireSceneNode(
                    id: id, kind: entry.kind, children: entry.children, span: span, viewName: nil)
                ops.append(.create(node))
            }
        }
        for id in snapshot.keys.sorted() where current[id] == nil { ops.append(.remove(id)) }
        if newRoot != root { ops.append(.setRoot(newRoot)) }
        return ops
    }

    /// Records that the engine now holds the pass just diffed.
    static func accept() {
        let removed = snapshot.keys.contains { current[$0] == nil }
        snapshot = current
        root = pendingRoot
        // Keys of nodes that are gone will get fresh ids if they come back.
        if removed { ids = ids.filter { current[$0.value] != nil } }
    }
}
