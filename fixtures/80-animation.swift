import SwiftUI

// The interpreter shows the end state of an animated change and says so: the
// compiled runtime plays it (fixtures/sim/07-graph/anim).
struct AnimationView: View {
    @State private var expanded = true

    var body: some View {
        VStack(spacing: 16) {
            Button("Toggle") {
                withAnimation(.spring(duration: 0.4, bounce: 0.2)) { expanded.toggle() }
            }
            Rectangle()
                .fill(Color.blue)
                .frame(width: 200, height: 60)
                .animation(.easeInOut(duration: 0.3), value: expanded)
            Text("Details")
                .transition(.move(edge: .bottom).combined(with: .opacity))
        }
    }
}
