import AppKit
import PDFKit
import SwiftUI

/// Vẽ báo cáo A4 nhiều trang bằng AppKit, không cần WebKit.
enum ReportPDF {
    static let page = CGRect(x: 0, y: 0, width: 595, height: 842)
    private static let margin: CGFloat = 40

    private static func color(_ status: String) -> NSColor {
        switch status {
        case "pass": return NSColor(srgbRed: 0.10, green: 0.50, blue: 0.22, alpha: 1)
        case "warn": return NSColor(srgbRed: 0.71, green: 0.28, blue: 0.03, alpha: 1)
        case "fail": return NSColor(srgbRed: 0.71, green: 0.14, blue: 0.09, alpha: 1)
        case "info": return NSColor(srgbRed: 0.04, green: 0.41, blue: 0.85, alpha: 1)
        default: return NSColor(white: 0.38, alpha: 1)
        }
    }

    private static func text(_ s: String, _ size: CGFloat, _ weight: NSFont.Weight = .regular, _ c: NSColor = .black) -> NSAttributedString {
        NSAttributedString(string: s, attributes: [.font: NSFont.systemFont(ofSize: size, weight: weight), .foregroundColor: c])
    }

    static func make(_ r: Report, serial: String) -> Data {
        let data = NSMutableData()
        var box = page
        guard let consumer = CGDataConsumer(data: data), let ctx = CGContext(consumer: consumer, mediaBox: &box, nil) else { return Data() }
        let width = page.width - margin * 2
        var y: CGFloat = 0
        var number = 0
        func begin() {
            number += 1
            ctx.beginPDFPage(nil)
            // Toạ độ từ trên xuống cho dễ xếp dòng.
            ctx.translateBy(x: 0, y: page.height)
            ctx.scaleBy(x: 1, y: -1)
            NSGraphicsContext.saveGraphicsState()
            NSGraphicsContext.current = NSGraphicsContext(cgContext: ctx, flipped: true)
            text(L("{0} · serial {1} · page {2}", r.newMac == true ? L("New Mac acceptance") : L("Used Mac inspection"), serial, number), 8, .regular, .gray).draw(at: CGPoint(x: margin, y: page.height - 26))
            y = margin
        }
        func end() {
            NSGraphicsContext.restoreGraphicsState()
            ctx.endPDFPage()
        }
        func height(_ a: NSAttributedString, _ w: CGFloat) -> CGFloat {
            ceil(a.boundingRect(with: CGSize(width: w, height: 10000), options: [.usesLineFragmentOrigin, .usesFontLeading]).height)
        }
        func room(_ h: CGFloat) {
            if y + h > page.height - margin { end(); begin() }
        }
        func line(_ a: NSAttributedString, x: CGFloat = margin, w: CGFloat? = nil, gap: CGFloat = 4) {
            let w = w ?? width
            let h = height(a, w)
            room(h)
            a.draw(with: CGRect(x: x, y: y, width: w, height: h), options: [.usesLineFragmentOrigin, .usesFontLeading])
            y += h + gap
        }

        begin()
        line(text(r.newMac == true ? L("New Mac acceptance report") : L("Used Mac inspection report"), 20, .bold))
        line(text(r.machine ?? "", 10))
        line(text(L("Serial {0} · checked at {1}", serial, r.checkedAt ?? ""), 10), gap: 12)
        let status = verdictStatus(r.verdictKey)
        line(text(L("RESULT: {0}", r.verdict ?? ""), 16, .bold, color(status)), gap: 6)
        for reason in r.reasons ?? [] { line(text("• " + reason, 9), gap: 2) }
        if let advice = r.advisory { line(text("⚠️ " + advice, 10, .semibold), gap: 6) }
        let items = r.items ?? []
        let count = { (s: String) in items.filter { $0.status == s }.count }
        y += 6
        line(text(L("Passed {0} · Warnings {1} · Failed {2} · Not checked {3}", count("pass"), count("warn"), count("fail"), count("not_checked")) + " · " + L("Not applicable") + " \(count("na"))", 10, .semibold), gap: 10)

        var group = ""
        for i in items {
            let title = text(i.title + (i.critical ? " *" : ""), 9, .medium)
            let detail = NSMutableAttributedString(attributedString: text(i.id == "serial" ? serial : i.value, 9))
            if !i.note.isEmpty { detail.append(text((i.value.isEmpty ? "" : "\n") + i.note, 8, .regular, .darkGray)) }
            let h = max(height(title, 150), height(detail, width - 250))
            if i.group != group {
                group = i.group
                room(h + 30)
                y += 8
                line(text(Model.groupName(group), 11, .bold), gap: 4)
            }
            room(h + 8)
            text(i.label, 8, .bold, color(i.status)).draw(with: CGRect(x: margin, y: y, width: 90, height: h), options: .usesLineFragmentOrigin)
            title.draw(with: CGRect(x: margin + 94, y: y, width: 150, height: h), options: [.usesLineFragmentOrigin, .usesFontLeading])
            detail.draw(with: CGRect(x: margin + 250, y: y, width: width - 250, height: h), options: [.usesLineFragmentOrigin, .usesFontLeading])
            y += h + 4
            NSColor(white: 0.85, alpha: 1).setFill()
            CGRect(x: margin, y: y, width: width, height: 0.5).fill()
            y += 4
        }
        y += 8
        line(text(L("* Required item: while one is not checked, the result cannot be \"{0}\". \"Not checked\" does not mean passed.", r.newMac == true ? L("ACCEPT THE MAC") : L("OK TO BUY"))
            + " " + L("Software cannot detect: replaced parts that Apple has calibrated, liquid damage that has not failed yet, fraudulently obtained Macs that are not locked, and faults that only appear after many hours."), 8, .regular, .darkGray))
        end()
        ctx.closePDF()
        return data as Data
    }
}

private struct PDFPreview: NSViewRepresentable {
    let data: Data
    func makeNSView(context: Context) -> PDFView {
        let v = PDFView()
        v.autoScales = true
        v.document = PDFDocument(data: data)
        return v
    }
    func updateNSView(_ v: PDFView, context: Context) {
        if v.document?.dataRepresentation()?.count != data.count { v.document = PDFDocument(data: data) }
    }
}

struct ReportView: View {
    @EnvironmentObject var model: Model
    @State private var data = Data()
    @State private var saved = ""

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack {
                Text(L("Report")).font(.title2.bold())
                Spacer()
                Button { save() } label: { Label(L("Save reports (PDF, HTML, Markdown, JSON)"), systemImage: "square.and.arrow.down") }.keyboardShortcut("s")
                Button { PDFDocument(data: data)?.printOperation(for: .shared, scalingMode: .pageScaleDownToFit, autoRotate: true)?.run() } label: {
                    Label(L("Print…"), systemImage: "printer")
                }.keyboardShortcut("p")
            }
            if !saved.isEmpty { Text(R(saved)).font(.callout).foregroundColor(.secondary).textSelection(.enabled) }
            PDFPreview(data: data).cornerRadius(8)
        }
        .padding(20)
        .onAppear { render(); if ProcessInfo.processInfo.environment["KT_AUTOSAVE"] == "1" { save() } }
        .onChange(of: model.report.checkedAt) { _ in render() }
        .onChange(of: model.lang) { _ in render() }
        // The translated report arrives after the language switch.
        .onChange(of: model.report.verdict) { _ in render() }
    }

    private func render() {
        data = ReportPDF.make(model.report, serial: model.masked(model.report.serial ?? ""))
    }

    /// Ghi cạnh báo cáo HTML rồi mở Finder tại đó.
    private func save() {
        render()
        let data = self.data
        DispatchQueue.global().async {
            let reply = (try? JSONSerialization.jsonObject(with: Core.raw("report"))) as? [String: String] ?? [:]
            var message = reply["error"] ?? K("Could not save.")
            var file: URL?
            if let html = reply["path"] {
                let url = URL(fileURLWithPath: html).deletingPathExtension().appendingPathExtension("pdf")
                do {
                    try data.write(to: url)
                    message = K("Saved: {0}", url.path)
                    file = url
                } catch {
                    message = K("Could not write the PDF: {0}", error.localizedDescription)
                }
            }
            DispatchQueue.main.async {
                saved = message
                if let file = file, ProcessInfo.processInfo.environment["KT_AUTOSAVE"] != "1" {
                    NSWorkspace.shared.activateFileViewerSelecting([file])
                }
            }
        }
    }
}
