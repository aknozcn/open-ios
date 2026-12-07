import Foundation
import SwiftUI

// Hosting of `UIViewRepresentable` views. The simulator has no UIKit renderer, so
// a hosted view is approximated: the text of a UITextView or UILabel is drawn
// (font size and weight, colour and alignment of the first run of each paragraph,
// insets, and the scroll offset), every other view is a labelled placeholder that
// fills the space a UIKit view would. Nothing is editable and no layout manager
// runs; the one-line stub note says so.

/// Keeps the made view and coordinator alive across body evaluations.
final class _OIHostBox<View: UIView, Coordinator> {
    var view: View?
    var coordinator: Coordinator?
}

/// One paragraph of hosted text with the style of its first run.
struct _OIHostedParagraph {
    var text: String
    var font: UIFont
    var color: UIColor
    var alignment: NSTextAlignment
    var spacing: CGFloat
}

/// Splits `text` into paragraphs. `defaults` styles runs without attributes.
func _oiParagraphs(_ text: NSAttributedString, font defaultFont: UIFont, color defaultColor: UIColor,
                   alignment defaultAlignment: NSTextAlignment) -> [_OIHostedParagraph] {
    let whole = text.string as NSString
    var result: [_OIHostedParagraph] = []
    var start = 0
    while start <= whole.length {
        var end = whole.range(of: "\n", options: [], range: NSRange(location: start, length: whole.length - start)).location
        if end == NSNotFound { end = whole.length }
        let line = whole.substring(with: NSRange(location: start, length: end - start))
        var font = defaultFont, color = defaultColor, alignment = defaultAlignment, spacing: CGFloat = 0
        if end > start || start < text.length {
            let at = min(start, max(text.length - 1, 0))
            if text.length > 0 {
                let attributes = text.attributes(at: at, effectiveRange: nil)
                if let f = attributes[.font] as? UIFont { font = f }
                if let c = attributes[.foregroundColor] as? UIColor { color = c }
                if let p = attributes[.paragraphStyle] as? NSParagraphStyle {
                    alignment = p.alignment == .natural ? defaultAlignment : p.alignment
                    spacing = p.paragraphSpacing
                }
            }
        }
        result.append(_OIHostedParagraph(text: line, font: font, color: color, alignment: alignment, spacing: spacing))
        if end >= whole.length { break }
        start = end + 1
    }
    return result
}

struct _OIHostedText: View {
    let paragraphs: [_OIHostedParagraph]
    let insets: UIEdgeInsets
    let offset: CGPoint
    let background: UIColor?

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            ForEach(0..<paragraphs.count, id: \.self) { i in
                paragraph(paragraphs[i])
            }
        }
        // A text view scrolls: its text keeps its own height instead of being squeezed
        // (and cut with an ellipsis) into the height the view was given.
        .fixedSize(horizontal: false, vertical: true)
        .padding(.top, insets.top)
        .padding(.leading, insets.left)
        .padding(.trailing, insets.right)
        .offset(x: -offset.x, y: -offset.y)
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
        .clipped()
        .background(background.map { Color(uiColor: $0) } ?? Color.clear)
    }

    private func paragraph(_ p: _OIHostedParagraph) -> some View {
        let alignment: Alignment = switch p.alignment {
        case .center: .center
        case .right: .trailing
        default: .leading
        }
        return Text(p.text.isEmpty ? " " : p.text)
            .font(Font(p.font))
            .foregroundColor(Color(uiColor: p.color))
            .frame(maxWidth: .infinity, alignment: alignment)
            .padding(.bottom, p.spacing)
    }
}

struct _OIHostedUIView<R: UIViewRepresentable>: View {
    let representable: R
    @State private var box = _OIHostBox<R.UIViewType, R.Coordinator>()

    var body: some View {
        content
    }

    @ViewBuilder private var content: some View {
        let view = hostedView()
        if let textView = view as? UITextView {
            _OIHostedText(
                paragraphs: _oiParagraphs(textView.textStorage, font: .systemFont(ofSize: 17), color: .label, alignment: .natural),
                insets: textView.textContainerInset, offset: textView.contentOffset, background: textView.backgroundColor)
        } else if let label = view as? UILabel {
            _OIHostedText(
                paragraphs: _oiParagraphs(NSAttributedString(string: label.text ?? ""), font: label.font,
                                          color: label.textColor, alignment: label.textAlignment),
                insets: UIEdgeInsets(top: 0, left: 0, bottom: 0, right: 0), offset: .zero, background: label.backgroundColor)
        } else {
            _OIPlaceholderView(label: "UIKit view: \(type(of: view))")
        }
    }

    private func hostedView() -> R.UIViewType {
        if box.view == nil {
            let coordinator = representable.makeCoordinator()
            box.coordinator = coordinator
            OpenIOSStub.note("UIKit", "hosted UIKit views are approximated: only the text of a UITextView or UILabel is drawn, nothing is editable.")
            box.view = representable.makeUIView(context: UIViewRepresentableContext(coordinator: coordinator))
        }
        let view = box.view!
        if let coordinator = box.coordinator {
            representable.updateUIView(view, context: UIViewRepresentableContext(coordinator: coordinator))
        }
        return view
    }
}
