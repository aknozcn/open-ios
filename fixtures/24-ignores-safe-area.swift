import SwiftUI

struct ContentView: View {
    var body: some View {
        ZStack {
            Color.blue
                .ignoresSafeArea()
            VStack {
                Color.orange
                    .frame(height: 60)
                    .ignoresSafeArea(edges: .top)
                Spacer()
                Text("Edge to edge")
                    .foregroundColor(.white)
            }
        }
    }
}
