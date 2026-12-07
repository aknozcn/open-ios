import SwiftUI
import UIKit

/// A text view with two paragraphs in different sizes and colours.
struct NoteView: UIViewRepresentable {
    func makeUIView(context: Context) -> UITextView {
        let view = UITextView()
        view.backgroundColor = .clear
        view.textContainerInset = UIEdgeInsets(top: 10, left: 12, bottom: 10, right: 12)
        let text = NSMutableAttributedString(
            string: "First paragraph\nSecond paragraph",
            attributes: [.font: UIFont.systemFont(ofSize: 20), .foregroundColor: UIColor.black])
        text.addAttribute(.font, value: UIFont.systemFont(ofSize: 30), range: NSRange(location: 16, length: 16))
        view.attributedText = text
        return view
    }

    func updateUIView(_ view: UITextView, context: Context) {}
}

/// A label and a view the simulator cannot draw.
struct BadgeView: UIViewRepresentable {
    func makeUIView(context: Context) -> UILabel {
        let label = UILabel()
        label.text = "Label text"
        return label
    }

    func updateUIView(_ view: UILabel, context: Context) {}
}

struct PlainView: UIViewRepresentable {
    func makeUIView(context: Context) -> UIView { UIView() }
    func updateUIView(_ view: UIView, context: Context) {}
}

@main
struct HostApp: App {
    var body: some Scene {
        WindowGroup {
            VStack(spacing: 0) {
                Text("Top")
                NoteView()
                BadgeView().frame(height: 40)
                PlainView()
            }
        }
    }
}
