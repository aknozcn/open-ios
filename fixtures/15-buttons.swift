import SwiftUI

struct ContentView: View {
    @State private var title = "From state"
    @State private var radius: CGFloat = 12

    var body: some View {
        VStack(spacing: 16) {
            Button("Plain button") { }
            Button(title) { print("never runs") }
            Button(action: { }) {
                Text("Action and label").font(.headline)
            }
            Button {
                print("never runs")
            } label: {
                HStack {
                    Circle().frame(width: 12, height: 12)
                    Text("Trailing label closure")
                }
            }
            Button("Tinted") { }
                .tint(.purple)
            VStack(spacing: 8) {
                Button("Inherited tint") { }
                Rectangle()
                    .fill(Color.accentColor)
                    .frame(width: 80, height: 8)
                Text("Accent opacity")
                    .foregroundColor(.accentColor.opacity(0.5))
            }
            .tint(.orange)
            Button {
            } label: {
                Text("Filled")
                    .bold()
                    .foregroundStyle(.white)
                    .frame(maxWidth: .infinity)
                    .padding()
                    .background(Color.accentColor)
                    .cornerRadius(radius)
            }
            Button("Bordered by hand") { }
                .padding(.horizontal, 24)
                .padding(.vertical, 10)
                .background(Capsule().fill(.blue.opacity(0.15)))
        }
        .padding()
    }
}
