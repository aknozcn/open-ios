import SwiftUI

struct ContentView: View {
    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            Text("Large Title").font(.largeTitle)
            Text("Title").font(.title)
            Text("Title 2").font(.title2)
            Text("Title 3").font(.title3)
            Text("Headline").font(.headline)
            Text("Body").font(.body)
            Text("Callout").font(.callout)
            Text("Subheadline").font(.subheadline)
            Text("Footnote").font(.footnote)
            Text("Caption").font(.caption)
            Text("Caption 2").font(.caption2)
            Divider()
            Text("System 24 medium").font(.system(size: 24, weight: .medium))
            Text("Semibold body").fontWeight(.semibold)
            Text("Bold title").font(.title).bold()
            VStack(alignment: .leading) {
                Text("Inherited footnote, blue")
                Text("Overridden headline").font(.headline)
            }
            .font(.footnote)
            .foregroundStyle(.blue)
            Text("Secondary").foregroundStyle(.secondary)
        }
        .padding()
    }
}
