// Quick Look preview of a `.stagecraft`: the PDF StageCraft saved into the file (page 1 the
// plan, page 2 the 3D view). Quick Look pages through it.
import Foundation
import QuickLookUI
import UniformTypeIdentifiers

final class PreviewProvider: QLPreviewProvider, QLPreviewingController {
    func providePreview(for request: QLFilePreviewRequest) async throws -> QLPreviewReply {
        guard let pdf = StoredZip.entry("preview.pdf", in: request.fileURL) else {
            throw CocoaError(.fileReadCorruptFile, userInfo: [
                NSLocalizedDescriptionKey: "No preview in this file. Save it again with a current StageCraft.",
            ])
        }
        let size = CGPDFDocument(CGDataProvider(data: pdf as CFData)!)?.page(at: 1)?.getBoxRect(.mediaBox).size
            ?? CGSize(width: 800, height: 600)
        return QLPreviewReply(dataOfContentType: .pdf, contentSize: size) { _ in pdf }
    }
}
