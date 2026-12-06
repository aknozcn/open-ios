import SwiftUI

struct ContentView: View {
    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            Color.red
                .padding()
                .background(.gray)
            Color.green
                .padding(32)
                .background(.yellow)
            Color.blue
                .padding(.horizontal, 60)
                .background(.mint)
            Color.orange
                .padding([.top, .leading])
                .background(.brown)
            Color.purple
                .padding(EdgeInsets(top: 4, leading: 80, bottom: 30, trailing: 8))
                .background(.cyan)
            Text("Padded, then colored")
                .padding()
                .background(.yellow)
            Text("Colored, then padded")
                .background(.yellow)
                .padding()
        }
        .padding(.bottom)
    }
}
