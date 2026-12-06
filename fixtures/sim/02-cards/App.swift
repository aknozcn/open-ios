import SwiftUI

@main
struct CardsApp: App {
    @State private var taps = 0

    var body: some Scene {
        WindowGroup {
            ZStack {
                Color.gray.opacity(0.2)
                VStack(spacing: 12) {
                    ForEach(0..<3) { i in
                        HStack {
                            Text("Row \(i)").bold()
                            Spacer()
                            Circle().fill(Color.green).frame(width: 12, height: 12)
                        }
                        .padding(12)
                        .background(Color.white)
                        .cornerRadius(10)
                    }
                    Divider()
                    Button("Taps: \(taps)") { taps += 1 }
                        .padding()
                        .frame(maxWidth: .infinity)
                        .background(Color.blue.opacity(0.9))
                        .foregroundStyle(Color.white)
                        .cornerRadius(12)
                }
                .padding(20)
            }
        }
    }
}
