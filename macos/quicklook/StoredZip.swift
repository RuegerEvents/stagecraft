// Reads one entry of a `.stagecraft` file (a ZIP) that was written uncompressed: StageCraft
// stores `preview.pdf` and `thumbnail.png` so, and this is all the extensions need.
import Foundation

enum StoredZip {
    /// The bytes of entry `name`, if it exists and is stored without compression.
    static func entry(_ name: String, in url: URL) -> Data? {
        guard let data = try? Data(contentsOf: url, options: .alwaysMapped) else { return nil }
        return entry(name, in: data)
    }

    static func entry(_ name: String, in d: Data) -> Data? {
        func u16(_ at: Int) -> Int? {
            guard at >= 0, at + 2 <= d.count else { return nil }
            return Int(d[d.startIndex + at]) | Int(d[d.startIndex + at + 1]) << 8
        }
        func u32(_ at: Int) -> Int? {
            guard let lo = u16(at), let hi = u16(at + 2) else { return nil }
            return lo | hi << 16
        }
        // End of central directory: the last 22 bytes, or earlier by a comment of ≤ 64 KiB.
        var eocd = -1
        var i = d.count - 22
        while i >= max(0, d.count - 22 - 65_535) {
            if u32(i) == 0x0605_4b50 { eocd = i; break }
            i -= 1
        }
        guard eocd >= 0, let count = u16(eocd + 10), var at = u32(eocd + 16) else { return nil }
        let want = Array(name.utf8)
        for _ in 0..<count {
            guard u32(at) == 0x0201_4b50,
                  let method = u16(at + 10), let size = u32(at + 20),
                  let nameLen = u16(at + 28), let extraLen = u16(at + 30), let commentLen = u16(at + 32),
                  let local = u32(at + 42),
                  at + 46 + nameLen <= d.count
            else { return nil }
            let entryName = Array(d[(d.startIndex + at + 46)..<(d.startIndex + at + 46 + nameLen)])
            if entryName == want {
                // Stored only, and no ZIP64 (the preview is far below 4 GiB).
                guard method == 0, size != 0xFFFF_FFFF, local != 0xFFFF_FFFF,
                      u32(local) == 0x0403_4b50,
                      let lName = u16(local + 26), let lExtra = u16(local + 28)
                else { return nil }
                let start = local + 30 + lName + lExtra
                guard start + size <= d.count else { return nil }
                return d.subdata(in: (d.startIndex + start)..<(d.startIndex + start + size))
            }
            at += 46 + nameLen + extraLen + commentLen
        }
        return nil
    }
}
