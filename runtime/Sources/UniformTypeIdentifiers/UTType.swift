@_exported import FoundationCompat
import Foundation

/// Uniform type identifier with a small built-in hierarchy (the text, image
/// and movie types an app typically asks for). Unknown identifiers still work
/// as opaque values that only conform to themselves.
public struct UTType: Hashable, Sendable {
    public let identifier: String

    public init(_ identifier: String) { self.identifier = identifier }

    /// Types known by file extension. Returns nil for extensions not in the table.
    public init?(filenameExtension: String, conformingTo supertype: UTType = .data) {
        guard let id = Self.byExtension[filenameExtension.lowercased()] else { return nil }
        let type = UTType(id)
        guard type.conforms(to: supertype) else { return nil }
        self = type
    }

    public var preferredFilenameExtension: String? {
        Self.byExtension.first { $0.value == identifier }?.key
    }

    public func conforms(to other: UTType) -> Bool {
        if self == other { return true }
        return (Self.parents[identifier] ?? []).contains { UTType($0).conforms(to: other) }
    }

    public var isDynamic: Bool { false }

    // MARK: Built-in types

    public static let item = UTType("public.item")
    public static let content = UTType("public.content")
    public static let data = UTType("public.data")
    public static let text = UTType("public.text")
    public static let plainText = UTType("public.plain-text")
    public static let utf8PlainText = UTType("public.utf8-plain-text")
    public static let utf16PlainText = UTType("public.utf16-plain-text")
    public static let rtf = UTType("public.rtf")
    public static let markdown = UTType("net.daringfireball.markdown")
    public static let html = UTType("public.html")
    public static let json = UTType("public.json")
    public static let pdf = UTType("com.adobe.pdf")
    public static let image = UTType("public.image")
    public static let png = UTType("public.png")
    public static let jpeg = UTType("public.jpeg")
    public static let movie = UTType("public.movie")
    public static let quickTimeMovie = UTType("com.apple.quicktime-movie")
    public static let mpeg4Movie = UTType("public.mpeg-4")
    public static let audio = UTType("public.audio")
    public static let url = UTType("public.url")
    public static let fileURL = UTType("public.file-url")
    public static let folder = UTType("public.folder")

    static let parents: [String: [String]] = [
        "public.content": ["public.item"],
        "public.data": ["public.item"],
        "public.text": ["public.data", "public.content"],
        "public.plain-text": ["public.text"],
        "public.utf8-plain-text": ["public.plain-text"],
        "public.utf16-plain-text": ["public.plain-text"],
        "net.daringfireball.markdown": ["public.plain-text"],
        "public.rtf": ["public.text"],
        "public.html": ["public.text"],
        "public.json": ["public.text"],
        "com.adobe.pdf": ["public.data", "public.content"],
        "public.image": ["public.data", "public.content"],
        "public.png": ["public.image"],
        "public.jpeg": ["public.image"],
        "public.movie": ["public.data", "public.content"],
        "com.apple.quicktime-movie": ["public.movie"],
        "public.mpeg-4": ["public.movie"],
        "public.audio": ["public.data", "public.content"],
        "public.url": ["public.data"],
        "public.file-url": ["public.url"],
        "public.folder": ["public.item"],
    ]

    static let byExtension: [String: String] = [
        "txt": "public.plain-text",
        "text": "public.plain-text",
        "md": "net.daringfireball.markdown",
        "rtf": "public.rtf",
        "html": "public.html",
        "json": "public.json",
        "pdf": "com.adobe.pdf",
        "png": "public.png",
        "jpg": "public.jpeg",
        "jpeg": "public.jpeg",
        "mov": "com.apple.quicktime-movie",
        "mp4": "public.mpeg-4",
    ]
}
