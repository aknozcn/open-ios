import Foundation

/// One camera frame as tightly packed BGRA bytes.
public struct ScenarioFrame: Sendable {
    public let width: Int
    public let height: Int
    public var bgra: [UInt8]
}

extension OpenIOSScenario {
    /// Frame `index` of the scenario camera: colour bars with a moving marker,
    /// or the scenario's BMP, with the word SIMULATED burnt into the picture
    /// either way. Nil when the scenario has no camera section.
    public static func cameraFrame(index: Int) -> ScenarioFrame? {
        guard let camera = scenario.camera else { return nil }
        switch camera.source {
        case .testPattern:
            return CameraPattern.bars(width: camera.width, height: camera.height, index: index)
        case .image(let path):
            guard var frame = CameraPattern.cachedImage(path: path) else {
                // The reason was reported when the image was read.
                return CameraPattern.bars(width: camera.width, height: camera.height, index: index)
            }
            CameraPattern.burnLabel(&frame)
            return frame
        }
    }

    /// Size of the frames `cameraFrame` returns.
    public static var cameraSize: (width: Int, height: Int)? {
        guard let camera = scenario.camera else { return nil }
        if case .image(let path) = camera.source, let image = CameraPattern.cachedImage(path: path) {
            return (image.width, image.height)
        }
        return (camera.width, camera.height)
    }
}

enum CameraPattern {
    private static let lock = NSLock()
    nonisolated(unsafe) private static var images: [String: ScenarioFrame?] = [:]

    /// EBU-style bars: white, yellow, cyan, green, magenta, red, blue, black.
    private static let bars: [(r: UInt8, g: UInt8, b: UInt8)] = [
        (255, 255, 255), (255, 255, 0), (0, 255, 255), (0, 255, 0),
        (255, 0, 255), (255, 0, 0), (0, 0, 255), (0, 0, 0),
    ]

    static func bars(width: Int, height: Int, index: Int) -> ScenarioFrame {
        var pixels = [UInt8](repeating: 255, count: width * height * 4)
        for y in 0..<height {
            for x in 0..<width {
                let c = bars[min(bars.count - 1, x * bars.count / width)]
                let o = (y * width + x) * 4
                pixels[o] = c.b; pixels[o + 1] = c.g; pixels[o + 2] = c.r
            }
        }
        // A grey marker that moves one step per frame, so two frames differ.
        let size = max(4, height / 12)
        let left = (index * max(1, width / 16)) % max(1, width - size)
        let top = height / 2 - size / 2
        for y in top..<min(height, top + size) {
            for x in left..<min(width, left + size) {
                let o = (y * width + x) * 4
                pixels[o] = 128; pixels[o + 1] = 128; pixels[o + 2] = 128
            }
        }
        var frame = ScenarioFrame(width: width, height: height, bgra: pixels)
        burnLabel(&frame)
        return frame
    }

    // MARK: label

    /// 5x7 glyphs for the letters of SIMULATED.
    private static let glyphs: [Character: [String]] = [
        "S": [".####", "#....", "#....", ".###.", "....#", "....#", "####."],
        "I": ["#####", "..#..", "..#..", "..#..", "..#..", "..#..", "#####"],
        "M": ["#...#", "##.##", "#.#.#", "#.#.#", "#...#", "#...#", "#...#"],
        "U": ["#...#", "#...#", "#...#", "#...#", "#...#", "#...#", ".###."],
        "L": ["#....", "#....", "#....", "#....", "#....", "#....", "#####"],
        "A": [".###.", "#...#", "#...#", "#####", "#...#", "#...#", "#...#"],
        "T": ["#####", "..#..", "..#..", "..#..", "..#..", "..#..", "..#.."],
        "E": ["#####", "#....", "#....", "####.", "#....", "#....", "#####"],
        "D": ["####.", "#...#", "#...#", "#...#", "#...#", "#...#", "####."],
    ]

    static func burnLabel(_ frame: inout ScenarioFrame) {
        let text = Array("SIMULATED")
        let cellW = 6, cellH = 8
        let textW = text.count * cellW
        // Largest whole scale that leaves a margin; below scale 1 the frame is too small.
        let scale = min((frame.width - 4) / textW, (frame.height - 4) / cellH)
        guard scale >= 1 else { return }
        let boxX = 2, boxY = frame.height - cellH * scale - 2
        // Dark box first, then white glyph pixels.
        for y in boxY - 1..<min(frame.height, boxY + cellH * scale + 1) {
            for x in boxX - 1..<min(frame.width, boxX + textW * scale + 1) where x >= 0 && y >= 0 {
                set(&frame, x, y, 0, 0, 0)
            }
        }
        for (i, ch) in text.enumerated() {
            guard let rows = glyphs[ch] else { continue }
            for (gy, row) in rows.enumerated() {
                for (gx, cell) in row.enumerated() where cell == "#" {
                    for dy in 0..<scale {
                        for dx in 0..<scale {
                            set(&frame, boxX + (i * cellW + gx) * scale + dx, boxY + gy * scale + dy, 255, 255, 255)
                        }
                    }
                }
            }
        }
    }

    private static func set(_ frame: inout ScenarioFrame, _ x: Int, _ y: Int, _ r: UInt8, _ g: UInt8, _ b: UInt8) {
        guard x >= 0, y >= 0, x < frame.width, y < frame.height else { return }
        let o = (y * frame.width + x) * 4
        frame.bgra[o] = b; frame.bgra[o + 1] = g; frame.bgra[o + 2] = r; frame.bgra[o + 3] = 255
    }

    // MARK: image file

    static func cachedImage(path: String) -> ScenarioFrame? {
        lock.lock()
        if let known = images[path] { lock.unlock(); return known }
        lock.unlock()
        let loaded = loadBMP(path: path)
        lock.lock()
        images[path] = .some(loaded)
        lock.unlock()
        return loaded
    }

    /// Uncompressed 24-bit or 32-bit BMP. The runtime has no PNG or JPEG
    /// decoder, so those get a diagnostic that says how to convert.
    private static func loadBMP(path: String) -> ScenarioFrame? {
        func fail(_ message: String) -> ScenarioFrame? {
            OpenIOSScenario.reportProblem("scenario camera image \(path): \(message); the test pattern is used instead")
            return nil
        }
        guard let data = FileManager.default.contents(atPath: path) else { return fail("the file cannot be read") }
        let b = Array(data)
        if b.starts(with: [0x89, 0x50, 0x4E, 0x47]) { return fail("PNG is not supported, save it as an uncompressed 24-bit BMP") }
        if b.starts(with: [0xFF, 0xD8]) { return fail("JPEG is not supported, save it as an uncompressed 24-bit BMP") }
        guard b.count >= 54, b[0] == 0x42, b[1] == 0x4D else { return fail("not a BMP file") }
        func u16(_ o: Int) -> Int { Int(b[o]) | Int(b[o + 1]) << 8 }
        func u32(_ o: Int) -> Int { u16(o) | u16(o + 2) << 16 }
        let offset = u32(10)
        let width = Int(Int32(truncatingIfNeeded: u32(18)))
        let rawHeight = Int(Int32(truncatingIfNeeded: u32(22)))
        let bits = u16(28)
        let compression = u32(30)
        guard compression == 0 else { return fail("compressed BMP is not supported") }
        guard bits == 24 || bits == 32 else { return fail("\(bits)-bit BMP is not supported, use 24 or 32 bits") }
        let height = abs(rawHeight)
        guard width > 0, height > 0, width <= 8192, height <= 8192 else { return fail("the size is not usable") }
        let rowBytes = (width * bits / 8 + 3) / 4 * 4
        guard offset + rowBytes * height <= b.count else { return fail("the file is shorter than its header says") }
        var pixels = [UInt8](repeating: 255, count: width * height * 4)
        for y in 0..<height {
            let source = rawHeight > 0 ? height - 1 - y : y  // bottom-up unless the height is negative
            for x in 0..<width {
                let i = offset + source * rowBytes + x * bits / 8
                let o = (y * width + x) * 4
                pixels[o] = b[i]; pixels[o + 1] = b[i + 1]; pixels[o + 2] = b[i + 2]
            }
        }
        return ScenarioFrame(width: width, height: height, bgra: pixels)
    }
}

extension OpenIOSScenario {
    /// Reports a problem found while using the scenario (an unreadable image,
    /// say) the same way a file problem is reported: stderr and on screen.
    static func reportProblem(_ message: String) {
        addDiagnostic(message)
    }
}
