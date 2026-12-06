import SwiftUI

// A custom Layout: only the compiled runtime can run sizeThatFits and
// placeSubviews. The interpreter shows a placeholder and says so.
struct EqualRow: Layout {
    var spacing: CGFloat = 8

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        let width = proposal.replacingUnspecifiedDimensions().width
        let height = subviews.map { $0.sizeThatFits(.unspecified).height }.max() ?? 0
        return CGSize(width: width, height: height)
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        let count = CGFloat(subviews.count)
        let share = (bounds.width - spacing * (count - 1)) / max(count, 1)
        var x = bounds.minX
        for subview in subviews {
            let slot = ProposedViewSize(width: share, height: bounds.height)
            subview.place(at: CGPoint(x: x, y: bounds.minY), anchor: .topLeading, proposal: slot)
            x = x + share + spacing
        }
    }
}

struct ContentView: View {
    var body: some View {
        VStack(spacing: 16) {
            EqualRow {
                Color.red.frame(height: 40)
                Color.green.frame(height: 40)
                Color.blue.frame(height: 40)
            }
            Text("below the row")
        }
        .padding()
    }
}
