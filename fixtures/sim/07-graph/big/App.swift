import SwiftUI

@main
struct BigApp: App {
    @State private var n = 0
    var body: some Scene {
        WindowGroup {
            VStack(spacing: 0) {
                Button("Tick \(n)") { n += 1 }
                ForEach(0..<250, id: \.self) { i in
                    HStack {
                        Text("Row \(i)")
                        Spacer()
                        Text("\(i * 3)")
                        Circle().frame(width: 4, height: 4)
                    }
                }
            }
        }
    }
}
