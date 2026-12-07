import SwiftUI

struct ContentView: View {
    var body: some View {
        VStack(spacing: 12) {
            Text("maxWidth, leading")
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(.yellow)
            Color.red
                .frame(maxWidth: 200, maxHeight: 60)
            Color.green
                .frame(minWidth: 100, idealWidth: 150, maxWidth: 300, minHeight: 20, maxHeight: 40)
            Text("fixed 160 x 60, trailing")
                .frame(width: 160, height: 60, alignment: .trailing)
                .background(.mint)
            HStack(spacing: 0) {
                Color.orange
                Color.blue.frame(minWidth: 293)
            }
            .frame(height: 50)
            Color.pink
                .frame(width: 93, height: 59)
                .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .bottomTrailing)
                .background(Color.gray, alignment: .center)
        }
    }
}
