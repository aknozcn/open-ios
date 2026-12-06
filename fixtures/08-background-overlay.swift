import SwiftUI

struct ContentView: View {
    var body: some View {
        VStack(spacing: 40) {
            Color.clear
                .frame(width: 93, height: 59)
                .background(Color.blue.frame(width: 193, height: 100))
            Color.red
                .frame(width: 193, height: 100)
                .overlay(Color.blue.frame(width: 50, height: 50), alignment: .topTrailing)
            Text("Capsule behind")
                .padding(.horizontal, 20)
                .padding(.vertical, 10)
                .background(Capsule().fill(.yellow))
            RoundedRectangle(cornerRadius: 12)
                .fill(.indigo)
                .frame(width: 220, height: 100)
                .overlay(alignment: .bottomLeading) {
                    Text("Overlay")
                        .foregroundColor(.white)
                        .padding(10)
                }
            Text("Two layers")
                .padding(30)
                .background {
                    Circle().fill(.mint)
                    Circle().fill(.white).padding(8)
                }
        }
    }
}
