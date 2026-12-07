import SwiftUI
import UIKit

/// A text view with two paragraphs in different sizes and colours.
struct NoteView: UIViewRepresentable {
    func makeUIView(context: Context) -> UITextView {
        let view = UITextView()
        view.backgroundColor = .clear
        view.textContainerInset = UIEdgeInsets(top: 10, left: 12, bottom: 10, right: 12)
        let text = NSMutableAttributedString(string: "")
        let small: [NSAttributedString.Key: Any] = [.font: UIFont.systemFont(ofSize: 20), .foregroundColor: UIColor.black]
        let large: [NSAttributedString.Key: Any] = [.font: UIFont.systemFont(ofSize: 30), .foregroundColor: UIColor.black]
        text.append(NSAttributedString(string: "First paragraph\n", attributes: small))
        text.append(NSAttributedString(string: "Second paragraph\n", attributes: large))
        text.append(NSAttributedString(
            string: "A long paragraph that wraps over many lines because it keeps going and going and going and going and going and going and going and going and going and going and going and going and going",
            attributes: small))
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
                NoteView().frame(height: 100)
                BadgeView().frame(height: 40)
                PlainView()
            }
        }
    }
}
