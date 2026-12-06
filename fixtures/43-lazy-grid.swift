import SwiftUI

struct ContentView: View {
    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 16) {
                Text("Fixed, flexible, flexible")
                    .font(.headline)
                LazyVGrid(columns: [GridItem(.fixed(80)), GridItem(.flexible()), GridItem(.flexible(minimum: 60, maximum: 120))], spacing: 8) {
                    Color.red.frame(height: 50)
                    Color.orange.frame(height: 50)
                    Color.yellow.frame(height: 50)
                    Color.green.frame(height: 70)
                    Color.blue.frame(height: 50)
                    Color.purple.frame(height: 50)
                }
                Text("Adaptive")
                    .font(.headline)
                LazyVGrid(columns: [GridItem(.adaptive(minimum: 70))], spacing: 12) {
                    Color.red.frame(height: 60)
                    Color.orange.frame(height: 60)
                    Color.yellow.frame(height: 60)
                    Color.green.frame(height: 60)
                    Color.blue.frame(height: 60)
                    Color.purple.frame(height: 60)
                    Color.pink.frame(height: 60)
                }
                Text("Rows")
                    .font(.headline)
                ScrollView(.horizontal) {
                    LazyHGrid(rows: [GridItem(.fixed(50)), GridItem(.fixed(50), spacing: 4)], spacing: 6) {
                        Color.blue.frame(width: 70)
                        Color.cyan.frame(width: 90)
                        Color.mint.frame(width: 70)
                        Color.teal.frame(width: 110)
                        Color.indigo.frame(width: 70)
                        Color.brown.frame(width: 90)
                    }
                }
                .frame(height: 120)
            }
            .padding(16)
        }
    }
}
