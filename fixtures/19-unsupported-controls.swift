import SwiftUI

struct ContentView: View {
    @State private var due = Date()

    var body: some View {
        VStack(spacing: 16) {
            DatePicker("Due", selection: $due)
            Gauge(value: 0.5) { Text("Level") }
            Image(systemName: "lock")
                .frame(width: 120, height: 60)
            Text("Shadow is ignored")
                .shadow(radius: 4)
            Button("Bordered style is ignored") { }
                .buttonStyle(.borderedProminent)
            Button("Destructive role is red", role: .destructive) { }
            Text("Light and rounded are approximated")
                .font(.system(size: 17, weight: .light, design: .rounded))
        }
        .padding()
    }
}
