import SwiftUI

struct ContentView: View {
    var body: some View {
        VStack(spacing: 16) {
            Rectangle()
                .fill(Color.red)
                .frame(width: 200, height: 80)
            RoundedRectangle(cornerRadius: 24)
                .fill(.green)
                .frame(width: 200, height: 80)
            Circle()
                .fill(.blue)
                .frame(width: 200, height: 100)
            Capsule()
                .fill(.purple)
                .frame(width: 200, height: 60)
            Capsule()
                .frame(width: 40, height: 120)
            HStack(spacing: 11) {
                Circle()
                Circle().fill(.pink)
                Circle().fill(.teal)
            }
        }
    }
}
