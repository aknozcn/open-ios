import SwiftUI

struct ContentView: View {
    var body: some View {
        VStack(spacing: 24) {
            Color(red: 0.2, green: 0.4, blue: 0.8, opacity: 0.5)
                .frame(width: 200, height: 40)
            Text("Corner radius")
                .foregroundStyle(.white)
                .padding()
                .background(.indigo)
                .cornerRadius(14)
            HStack(spacing: 16) {
                Color.orange
                    .frame(width: 80, height: 80)
                    .clipShape(Circle())
                Color.green
                    .frame(width: 100, height: 60)
                    .clipShape(Capsule())
                Color.teal
                    .frame(width: 80, height: 80)
                    .clipShape(RoundedRectangle(cornerRadius: 24))
                Circle()
                    .fill(.pink)
                    .frame(width: 110, height: 110)
                    .frame(width: 60, height: 60)
                    .clipShape(Rectangle())
            }
            HStack(spacing: 24) {
                ZStack {
                    Circle().fill(.red).frame(width: 60, height: 60).offset(x: -15)
                    Circle().fill(.blue).frame(width: 60, height: 60).offset(x: 15)
                }
                .frame(width: 100)
                .opacity(0.5)
                ZStack {
                    Circle().fill(.red.opacity(0.5)).frame(width: 60, height: 60).offset(x: -15)
                    Circle().fill(.blue.opacity(0.5)).frame(width: 60, height: 60).offset(x: 15)
                }
                .frame(width: 100)
            }
            Rectangle()
                .fill(.gray.opacity(0.2))
                .frame(width: 100, height: 40)
                .overlay(Text("Offset").offset(x: 40, y: 20))
            Text("Primary").foregroundStyle(.primary)
            Text("Faded").opacity(0.3)
        }
    }
}
