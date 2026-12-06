import SwiftUI

struct ContentView: View {
    var body: some View {
        VStack(alignment: .leading, spacing: 16) {
            Text("Featured")
                .font(.headline)
                .padding(.horizontal, 16)
            ScrollView(.horizontal) {
                HStack(spacing: 12) {
                    RoundedRectangle(cornerRadius: 12).fill(Color.blue).frame(width: 140, height: 90)
                    RoundedRectangle(cornerRadius: 12).fill(Color.red).frame(width: 140, height: 90)
                    RoundedRectangle(cornerRadius: 12).fill(Color.green).frame(width: 140, height: 90)
                    RoundedRectangle(cornerRadius: 12).fill(Color.orange).frame(width: 140, height: 90)
                    RoundedRectangle(cornerRadius: 12).fill(Color.purple).frame(width: 140, height: 90)
                }
                .padding(.horizontal, 16)
            }
            .frame(height: 110)
            Text("No indicator")
                .font(.headline)
                .padding(.horizontal, 16)
            ScrollView(.horizontal, showsIndicators: false) {
                HStack(spacing: 12) {
                    Circle().fill(Color.pink).frame(width: 80, height: 80)
                    Circle().fill(Color.teal).frame(width: 80, height: 80)
                    Circle().fill(Color.mint).frame(width: 80, height: 80)
                    Circle().fill(Color.indigo).frame(width: 80, height: 80)
                    Circle().fill(Color.cyan).frame(width: 80, height: 80)
                }
                .padding(.horizontal, 16)
            }
            .frame(height: 100)
            Spacer()
        }
    }
}
