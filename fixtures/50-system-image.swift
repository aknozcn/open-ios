import SwiftUI

struct ContentView: View {
    var body: some View {
        VStack(spacing: 18) {
            HStack(spacing: 16) {
                Image(systemName: "house")
                Image(systemName: "house.fill")
                Image(systemName: "heart")
                Image(systemName: "heart.fill")
                Image(systemName: "star.fill")
                Image(systemName: "gear")
            }
            HStack(spacing: 16) {
                Image(systemName: "bell.fill")
                    .foregroundStyle(.red)
                Image(systemName: "bolt.fill")
                    .foregroundStyle(.orange)
                Image(systemName: "leaf.fill")
                    .foregroundStyle(.green)
                Image(systemName: "drop.fill")
                    .foregroundStyle(.blue)
                Image(systemName: "moon.fill")
                    .foregroundStyle(.purple)
            }
            HStack(spacing: 16) {
                Image(systemName: "star").font(.caption)
                Image(systemName: "star").font(.title)
                Image(systemName: "star").font(.system(size: 44))
                Image(systemName: "star").font(.system(size: 44, weight: .bold))
            }
            Image(systemName: "heart.fill")
                .resizable()
                .foregroundStyle(.pink)
                .frame(width: 120, height: 120)
            Image(systemName: "definitely.not.a.symbol")
            Text("The icons are look-alikes, not SF Symbols")
                .font(.footnote)
                .foregroundStyle(.secondary)
        }
        .padding()
    }
}
