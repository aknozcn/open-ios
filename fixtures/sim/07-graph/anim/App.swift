import SwiftUI

@main
struct AnimApp: App {
    @State private var moved = false
    var body: some Scene {
        WindowGroup {
            VStack(spacing: 24) {
                Button("Toggle") {
                    withAnimation(.linear(duration: 1)) { moved.toggle() }
                }
                ZStack(alignment: .leading) {
                    Color.clear.frame(width: 300, height: 90)
                    Rectangle()
                        .fill(Color.red)
                        .frame(width: 80, height: 80)
                        .scaleEffect(moved ? 0.5 : 1)
                        .opacity(moved ? 0.4 : 1)
                        .offset(x: moved ? 200 : 0)
                }
            }
        }
    }
}
