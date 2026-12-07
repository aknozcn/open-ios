import SwiftUI

@main
struct TransitionApp: App {
    @State private var shown = false
    @State private var tick = 0
    var body: some Scene {
        WindowGroup {
            VStack(spacing: 24) {
                Button("Toggle") {
                    withAnimation(.easeInOut(duration: 1)) { shown.toggle() }
                }
                if shown {
                    Rectangle()
                        .fill(Color.blue)
                        .frame(width: 120, height: 60)
                        .transition(.move(edge: .leading).combined(with: .opacity))
                }
                Rectangle()
                    .fill(Color.green)
                    .frame(width: 60, height: 60)
                    .opacity(tick == 0 ? 1 : 0.2)
                    .animation(.linear(duration: 1), value: tick)
                Button("Fade") { tick += 1 }
            }
        }
    }
}
