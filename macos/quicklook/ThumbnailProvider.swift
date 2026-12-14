// Finder icon of a `.stagecraft`: the 3D picture StageCraft saved into the file, else the
// first page (the plan) of the saved preview PDF.
import AppKit
import QuickLookThumbnailing

final class ThumbnailProvider: QLThumbnailProvider {
    override func provideThumbnail(
        for request: QLFileThumbnailRequest,
        _ handler: @escaping (QLThumbnailReply?, Error?) -> Void
    ) {
        let url = request.fileURL
        let max = request.maximumSize
        if let png = StoredZip.entry("thumbnail.png", in: url),
           let src = CGImageSourceCreateWithData(png as CFData, nil),
           let image = CGImageSourceCreateImageAtIndex(src, 0, nil) {
            let size = fit(CGSize(width: image.width, height: image.height), in: max)
            handler(QLThumbnailReply(contextSize: size) { ctx in
                ctx.interpolationQuality = .high
                ctx.draw(image, in: CGRect(origin: .zero, size: size))
                return true
            }, nil)
            return
        }
        if let pdf = StoredZip.entry("preview.pdf", in: url),
           let provider = CGDataProvider(data: pdf as CFData),
           let page = CGPDFDocument(provider)?.page(at: 1) {
            let box = page.getBoxRect(.mediaBox)
            let size = fit(box.size, in: max)
            handler(QLThumbnailReply(contextSize: size) { ctx in
                ctx.setFillColor(CGColor(gray: 1, alpha: 1))
                ctx.fill(CGRect(origin: .zero, size: size))
                ctx.scaleBy(x: size.width / box.width, y: size.height / box.height)
                ctx.translateBy(x: -box.minX, y: -box.minY)
                ctx.drawPDFPage(page)
                return true
            }, nil)
            return
        }
        // No preview saved: Finder keeps the document icon.
        handler(nil, CocoaError(.fileReadCorruptFile))
    }

    private func fit(_ s: CGSize, in m: CGSize) -> CGSize {
        let k = min(m.width / max(s.width, 1), m.height / max(s.height, 1))
        return CGSize(width: (s.width * k).rounded(), height: (s.height * k).rounded())
    }
}
