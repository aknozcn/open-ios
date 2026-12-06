import SwiftUI

struct ContentView: View {
    var body: some View {
        VStack(spacing: 0) {
            ScrollView(.horizontal) {
                LazyHStack(spacing: 8) {
                    Capsule().fill(Color.blue).frame(width: 90, height: 32)
                    Capsule().fill(Color.green).frame(width: 70, height: 32)
                    Capsule().fill(Color.orange).frame(width: 110, height: 32)
                    Capsule().fill(Color.pink).frame(width: 80, height: 32)
                    Capsule().fill(Color.purple).frame(width: 100, height: 32)
                }
                .padding(16)
            }
            .frame(height: 64)
            ScrollView {
                LazyVStack(alignment: .leading, spacing: 12) {
                    Text("First row")
                    Text("Second row")
                    Text("A third row that is a little longer")
                    Color.blue.frame(height: 80)
                    Text("Fourth row")
                    Color.green.frame(height: 80)
                    Text("Fifth row")
                    Color.orange.frame(height: 80)
                    Text("Sixth row")
                    Color.red.frame(height: 80)
                    Text("Seventh row")
                    Color.purple.frame(height: 80)
                }
                .padding(16)
            }
        }
    }
}
