import Foundation

// Sheets, full screen covers, alerts and confirmation dialogs.
//
// A presentation modifier does not change the view it is attached to. While the
// tree is resolved it adds the presented content to a queue; the root of the app
// (`_OIPresentationHost`) then stacks one `Kind::Modal` per queued presentation
// over the whole screen, first queued = lowest (a sheet shown from a sheet is on
// top of it). The engine draws the dimmed backdrop and the card, and sends taps
// to the topmost modal only. The flags (`isPresented`, `item`) are the state: a
// button or a tap outside only writes them.
//
// A popup menu (`Picker`, `Menu`) is queued the same way and drawn as `Kind::MenuPopup`.
//
// Approximations: no animation, no swipe to dismiss (a tap on the dimmed area
// dismisses a sheet instead), the view under a sheet is not scaled back, and
// dialogs are drawn in the light scheme.

enum _PresentQueue {
    nonisolated(unsafe) static var items: [_Presentation] = []
    /// The presentations whose content is being resolved, innermost last.
    nonisolated(unsafe) static var open: [_Presentation] = []
}

final class _Presentation {
    var style: WireModalStyle
    var detent: Float = 0
    var dismiss: (() -> Void)?
    var node: Node?
    /// For a popup menu: the key of the node it hangs from (the style is then unused).
    var menuAnchor: String?
    init(style: WireModalStyle, dismiss: (() -> Void)?) {
        self.style = style
        self.dismiss = dismiss
    }
}

/// The root of the app: the content with the queued presentations over it.
struct _OIPresentationHost: View, _Primitive {
    let content: any View
    typealias Body = Never
    var body: Never { fatalError() }
    func _nodes(_ env: _Env) -> [Node] {
        _PresentQueue.items = []
        _PresentQueue.open = []
        var top = _oiGroup(_oiResolve(content, env))
        let queued = _PresentQueue.items
        _PresentQueue.items = []
        for presentation in queued {
            guard let shown = presentation.node else { continue }
            if let anchor = presentation.menuAnchor {
                let dark = env.values.colorScheme == .dark
                top = Node(.chrome(.menuPopup(anchorKey: anchor, dark: dark)), [top, shown], action: presentation.dismiss)
                continue
            }
            let dismiss = presentation.dismiss != nil && presentation.style != .alert && presentation.style != .cover
            let modal = Node(
                .chrome(.modal(style: presentation.style, detent: presentation.detent, dismiss: dismiss)),
                [top, shown], action: dismiss ? presentation.dismiss : nil)
            top = modal
        }
        return [top]
    }
}

/// Queues a presentation: `build` resolves its content in the environment it
/// should see. The slot is taken before the content is resolved so that what is
/// presented from inside the content ends up above it.
@MainActor func _oiPresent(
    style: WireModalStyle, dismiss: @escaping () -> Void, _ build: (_Presentation) -> Node
) {
    let presentation = _Presentation(style: style, dismiss: dismiss)
    _PresentQueue.items.append(presentation)
    _PresentQueue.open.append(presentation)
    presentation.node = build(presentation)
    _PresentQueue.open.removeLast()
}

/// Queues a popup menu that hangs from `anchor` (a node of the tree being resolved): `build` makes
/// the card. A tap outside it runs `dismiss`.
@MainActor func _oiPresentMenu(anchor: Node, dismiss: @escaping () -> Void, _ build: () -> Node) {
    let presentation = _Presentation(style: .sheet, dismiss: dismiss)
    presentation.menuAnchor = anchor.key
    _PresentQueue.items.append(presentation)
    _PresentQueue.open.append(presentation)
    presentation.node = build()
    _PresentQueue.open.removeLast()
}

/// Runs `onDismiss` (after the frame) when a presentation that was shown last
/// frame is not shown now, however it went away.
@MainActor private func _oiTrackDismissal(_ shown: Bool, _ onDismiss: (() -> Void)?) {
    let key = "presented:" + _OIContext.path
    let was = _OIContext.memory[key] as? Bool ?? false
    _OIContext.memory[key] = shown
    if was && !shown, let onDismiss { _OIContext.after.append(onDismiss) }
}

extension PresentationDetent {
    /// The height as a fraction of the screen (0 = the full height).
    var fraction: Float {
        switch self {
        case .medium: return 0.5
        case .large: return 1
        case .fraction(let f): return Float(f)
        case .height(let h): return Float(h) / max(1, Float(_OIRuntime.device.height_pt))
        }
    }
}

extension View {
    public func sheet<C: View>(
        isPresented: Binding<Bool>, onDismiss: (() -> Void)? = nil, @ViewBuilder content: @escaping () -> C
    ) -> some View {
        _present(.sheet, isPresented: isPresented, onDismiss: onDismiss, content: content)
    }
    public func fullScreenCover<C: View>(
        isPresented: Binding<Bool>, onDismiss: (() -> Void)? = nil, @ViewBuilder content: @escaping () -> C
    ) -> some View {
        _present(.cover, isPresented: isPresented, onDismiss: onDismiss, content: content)
    }
    public func sheet<I: Identifiable, C: View>(
        item: Binding<I?>, onDismiss: (() -> Void)? = nil, @ViewBuilder content: @escaping (I) -> C
    ) -> some View {
        _present(.sheet, item: item, onDismiss: onDismiss, content: content)
    }
    public func fullScreenCover<I: Identifiable, C: View>(
        item: Binding<I?>, onDismiss: (() -> Void)? = nil, @ViewBuilder content: @escaping (I) -> C
    ) -> some View {
        _present(.cover, item: item, onDismiss: onDismiss, content: content)
    }

    func _present<C: View>(
        _ style: WireModalStyle, isPresented: Binding<Bool>, onDismiss: (() -> Void)?,
        content: @escaping () -> C
    ) -> some View {
        _EnvModified(content: self, apply: { $0 }, wrap: { nodes, env in
            let shown = isPresented.wrappedValue
            _oiTrackDismissal(shown, onDismiss)
            guard shown else { return nodes }
            _oiPresent(style: style, dismiss: { isPresented.wrappedValue = false }) { presentation in
                var inner = env
                inner.values.dismiss = DismissAction { isPresented.wrappedValue = false }
                let resolved = _oiResolve(content(), inner)
                return _oiGroup(resolved)
            }
            return nodes
        })
    }

    func _present<I: Identifiable, C: View>(
        _ style: WireModalStyle, item: Binding<I?>, onDismiss: (() -> Void)?,
        content: @escaping (I) -> C
    ) -> some View {
        _EnvModified(content: self, apply: { $0 }, wrap: { nodes, env in
            let value = item.wrappedValue
            _oiTrackDismissal(value != nil, onDismiss)
            guard let value else { return nodes }
            _oiPresent(style: style, dismiss: { item.wrappedValue = nil }) { presentation in
                var inner = env
                inner.values.dismiss = DismissAction { item.wrappedValue = nil }
                return _oiGroup(_oiResolve(content(value), inner))
            }
            return nodes
        })
    }

    /// The smallest detent is the one a sheet opens at.
    public func presentationDetents(_ detents: Set<PresentationDetent>) -> some View {
        _EnvModified(content: self, apply: { $0 }, wrap: { nodes, _ in
            if let presentation = _PresentQueue.open.last, let smallest = detents.map(\.fraction).min() {
                presentation.detent = smallest >= 1 ? 0 : smallest
            }
            return nodes
        })
    }

    // MARK: alerts and confirmation dialogs

    public func alert<A: View>(
        _ title: LocalizedStringKey, isPresented: Binding<Bool>, @ViewBuilder actions: () -> A
    ) -> some View {
        _dialog(title.value, actionSheet: false, isPresented: isPresented, actions: actions(), message: EmptyView())
    }
    public func alert<A: View, M: View>(
        _ title: LocalizedStringKey, isPresented: Binding<Bool>, @ViewBuilder actions: () -> A,
        @ViewBuilder message: () -> M
    ) -> some View {
        _dialog(title.value, actionSheet: false, isPresented: isPresented, actions: actions(), message: message())
    }
    /// Shown while `isPresented` is set and `data` is non-nil.
    public func alert<T, A: View>(
        _ title: LocalizedStringKey, isPresented: Binding<Bool>, presenting data: T?,
        @ViewBuilder actions: (T) -> A
    ) -> some View {
        _dialog(
            title.value, actionSheet: false, isPresented: _oiPresenting(isPresented, data),
            actions: data.map(actions), message: EmptyView())
    }
    public func alert<T, A: View, M: View>(
        _ title: LocalizedStringKey, isPresented: Binding<Bool>, presenting data: T?,
        @ViewBuilder actions: (T) -> A, @ViewBuilder message: (T) -> M
    ) -> some View {
        _dialog(
            title.value, actionSheet: false, isPresented: _oiPresenting(isPresented, data),
            actions: data.map(actions), message: data.map(message))
    }
    public func confirmationDialog<A: View>(
        _ title: LocalizedStringKey, isPresented: Binding<Bool>, titleVisibility: Visibility = .automatic,
        @ViewBuilder actions: () -> A
    ) -> some View {
        _dialog(
            title.value, actionSheet: true, titleVisible: titleVisibility == .visible,
            isPresented: isPresented, actions: actions(), message: EmptyView())
    }
    public func confirmationDialog<A: View, M: View>(
        _ title: LocalizedStringKey, isPresented: Binding<Bool>, titleVisibility: Visibility = .automatic,
        @ViewBuilder actions: () -> A, @ViewBuilder message: () -> M
    ) -> some View {
        _dialog(
            title.value, actionSheet: true, titleVisible: titleVisibility == .visible,
            isPresented: isPresented, actions: actions(), message: message())
    }
    public func confirmationDialog<T, A: View>(
        _ title: LocalizedStringKey, isPresented: Binding<Bool>, titleVisibility: Visibility = .automatic,
        presenting data: T?, @ViewBuilder actions: (T) -> A
    ) -> some View {
        _dialog(
            title.value, actionSheet: true, titleVisible: titleVisibility == .visible,
            isPresented: _oiPresenting(isPresented, data), actions: data.map(actions), message: EmptyView())
    }

    func _dialog<A: View, M: View>(
        _ title: String, actionSheet: Bool, titleVisible: Bool = true, isPresented: Binding<Bool>,
        actions: A?, message: M?
    ) -> some View {
        _EnvModified(content: self, apply: { $0 }, wrap: { nodes, env in
            guard isPresented.wrappedValue, let actions else { return nodes }
            let close = { isPresented.wrappedValue = false }
            _oiPresent(style: actionSheet ? .actionSheet : .alert, dismiss: close) { _ in
                var inner = env
                inner.buttonStyle = nil
                inner.dialogButtons = true
                inner.values.dismiss = DismissAction(close)
                let primary = _oiPrimary(env)
                var kids: [Node] = []
                let showTitle = !title.isEmpty && titleVisible
                if showTitle {
                    kids.append(Node(.text(title, size: actionSheet ? 13 : 17, weight: 600, color: actionSheet ? RGBA(r: 0x8E, g: 0x8E, b: 0x93, a: 255) : primary)))
                }
                var textEnv = inner
                textEnv.size = 13
                textEnv.weight = 400
                textEnv.color = actionSheet ? RGBA(r: 0x8E, g: 0x8E, b: 0x93, a: 255) : primary
                let messageNodes = message.map { _oiResolve($0, textEnv) } ?? []
                let hasMessage = !messageNodes.isEmpty
                if hasMessage { kids.append(_oiGroup(messageNodes)) }
                var buttons = _oiResolve(actions, inner)
                // Every button closes the dialog after its own action.
                for button in buttons where button.action != nil || button.isButton {
                    let own = button.action
                    button.action = { own?(); close() }
                }
                // The cancel button goes last (a confirmation dialog adds one
                // when there is none); an alert shows it first of two.
                let cancel = buttons.firstIndex { $0.buttonRole == .cancel }
                if actionSheet {
                    if let cancel {
                        buttons.append(buttons.remove(at: cancel))
                    } else {
                        let label = Node(.text("Cancel", size: 17, weight: 600, color: env.tintColor))
                        buttons.append(Node(.button, [label], action: close))
                    }
                } else if buttons.isEmpty {
                    let label = Node(.text("OK", size: 17, weight: 600, color: env.tintColor))
                    buttons.append(Node(.button, [label], action: close))
                } else if let cancel, buttons.count > 1 {
                    let item = buttons.remove(at: cancel)
                    if buttons.count == 1 { buttons.insert(item, at: 0) } else { buttons.append(item) }
                }
                kids += buttons
                return Node(.chrome(.dialog(actionSheet: actionSheet, title: showTitle, message: hasMessage, cancelLast: actionSheet)), kids)
            }
            return nodes
        })
    }

    public func fileImporter<T>(
        isPresented: Binding<Bool>, allowedContentTypes: [T], allowsMultipleSelection: Bool = false,
        onCompletion: @escaping (Result<[URL], Error>) -> Void
    ) -> some View { self }
    public func fileImporter<T>(
        isPresented: Binding<Bool>, allowedContentTypes: [T], onCompletion: @escaping (Result<URL, Error>) -> Void
    ) -> some View { self }
    public func presentationDragIndicator(_ visibility: Visibility) -> some View { self }
    public func presentationBackground<S: ShapeStyle>(_ style: S) -> some View { self }
    public func interactiveDismissDisabled(_ disabled: Bool = true) -> some View { self }
}

func _oiPresenting<T>(_ isPresented: Binding<Bool>, _ data: T?) -> Binding<Bool> {
    Binding(get: { isPresented.wrappedValue && data != nil }, set: { isPresented.wrappedValue = $0 })
}
