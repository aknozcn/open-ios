import SwiftUI

// A custom Layout: a row that measures and places its subviews through the
// engine's callbacks. Tapping the button changes the layout's own property,
// which must lay out again.
struct RowLayout: Layout {
    var spacing: CGFloat = 0

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        var width: CGFloat = 0
        var height: CGFloat = 0
        for subview in subviews {
            let size = subview.sizeThatFits(.unspecified)
            width += size.width + (width > 0 ? spacing : 0)
            height = max(height, size.height)
        }
        return CGSize(width: width, height: height)
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        var x = bounds.minX
        for subview in subviews {
            let size = subview.sizeThatFits(.unspecified)
            subview.place(at: CGPoint(x: x, y: bounds.midY), anchor: .leading, proposal: .unspecified)
            x += size.width + spacing
        }
    }
}

@main
struct LayoutApp: App {
    @State private var spacing: CGFloat = 10
    var body: some Scene {
        WindowGroup {
            VStack(spacing: 20) {
                RowLayout(spacing: spacing) {
                    Color.red.frame(width: 40, height: 20)
                    Color.blue.frame(width: 60, height: 30)
                    RowLayout(spacing: 4) {
                        Color.green.frame(width: 10, height: 10)
                        Color.orange.frame(width: 10, height: 10)
                    }
                }
                Button("Widen") { spacing = 30 }
            }
        }
    }
}
