import SwiftUI

struct ContentView: View {
    var body: some View {
        VStack(spacing: 20) {
            Text("Text wraps at word boundaries when the proposed width is too small for one line.")
            Text("Centered multiline text keeps every line in the middle of the widest one.")
                .multilineTextAlignment(.center)
                .frame(width: 240)
                .background(.yellow.opacity(0.3))
            Text("Trailing alignment\nwith explicit\nline breaks")
                .multilineTextAlignment(.trailing)
                .background(.mint.opacity(0.3))
            Text("A line limit of two cuts this long paragraph and ends the second line with an ellipsis, whatever follows it.")
                .lineLimit(2)
                .frame(width: 280, alignment: .leading)
                .background(.gray.opacity(0.2))
            Text("One line only, truncated at the tail of the sentence")
                .lineLimit(1)
                .frame(width: 220)
            Text("Supercalifragilisticexpialidociousunbreakablewordthatgoesonandon")
                .frame(width: 180)
                .background(.pink.opacity(0.2))
            HStack {
                Text("Label")
                Spacer()
                Text("A value long enough to wrap onto a second line")
                    .multilineTextAlignment(.trailing)
                    .foregroundStyle(.secondary)
            }
        }
        .padding()
    }
}
