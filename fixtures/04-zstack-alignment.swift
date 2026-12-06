import SwiftUI

struct ContentView: View {
    var body: some View {
        VStack(spacing: 30) {
            ZStack(alignment: .bottomTrailing) {
                Color.red.frame(width: 193, height: 159)
                Color.blue.frame(width: 50, height: 50)
            }
            ZStack(alignment: .topLeading) {
                RoundedRectangle(cornerRadius: 20)
                    .fill(.yellow)
                    .frame(width: 200, height: 120)
                Text("Top leading")
                    .padding(12)
            }
            ZStack {
                Circle().fill(.indigo)
                Circle().fill(.white).padding(20)
                Text("ZStack")
            }
            .frame(width: 140, height: 140)
        }
    }
}
