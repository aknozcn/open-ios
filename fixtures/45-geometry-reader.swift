import SwiftUI

// GeometryReader: the content is built from the size the reader takes.
struct ContentView: View {
    var body: some View {
        VStack(spacing: 12) {
            GeometryReader { geo in
                HStack(spacing: 0) {
                    Color.blue.frame(width: geo.size.width * 0.25)
                    Color.green.frame(width: geo.size.width * 0.5)
                    Color.orange
                }
            }
            .frame(height: 60)
            GeometryReader { geo in
                Color.red.frame(width: geo.size.width / 2, height: geo.size.height / 2)
            }
            .frame(width: 200, height: 120)
            .background(Color.black.opacity(0.1))
            GeometryReader { geo in
                Color.purple
                    .frame(width: max(geo.size.width - 100, 20), height: min(geo.size.height, 40))
                    .offset(x: geo.frame(in: .local).midX / 4)
            }
            .frame(height: 50)
        }
        .padding()
    }
}
