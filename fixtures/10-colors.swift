import SwiftUI

struct ContentView: View {
    var body: some View {
        VStack(spacing: 4) {
            HStack(spacing: 4) {
                Color.red
                Color.orange
                Color.yellow
                Color.green
            }
            HStack(spacing: 4) {
                Color.mint
                Color.teal
                Color.cyan
                Color.blue
            }
            HStack(spacing: 4) {
                Color.indigo
                Color.purple
                Color.pink
                Color.brown
            }
            HStack(spacing: 4) {
                Color.gray
                Color.black
                Color.primary
                Color.secondary
            }
            HStack(spacing: 4) {
                Color(red: 0.2, green: 0.4, blue: 0.6)
                Color.accentColor
                Color.white
                Color.clear
            }
            VStack {
                Text("Inherited red")
                Text("Overridden blue").foregroundStyle(.blue)
                Text("Secondary").foregroundStyle(.secondary)
                Capsule().frame(width: 120, height: 24)
            }
            .foregroundColor(.red)
        }
        .padding(8)
    }
}
