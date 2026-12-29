import SwiftUI

/// Gói công cụ: chọn gói, xem cái nào đã có, cài phần còn thiếu.
struct ToolsView: View {
    @EnvironmentObject var model: Model
    @State private var state: ToolState?
    @State private var chosen: Set<String> = []
    @State private var timer: Timer?
    @State private var autoinstall = ProcessInfo.processInfo.environment["KT_AUTOINSTALL"] == "1"

    private var tools: [ToolItem] { state?.tools ?? [] }
    private var busy: Bool { state?.busy ?? false }
    private var pending: [ToolItem] { tools.filter { $0.state != "installed" } }

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            HStack {
                Button { model.screen = model.report.started ? .main : .start } label: { Label("Quay lại", systemImage: "chevron.left") }
                Text("Cài đặt gói công cụ").font(.title2.bold())
                Spacer()
                if let s = state {
                    Picker("Gói", selection: Binding(get: { s.pack }, set: { load($0, fresh: true) })) {
                        ForEach(s.packs) { Text($0.name).tag($0.id) }
                    }
                    .frame(width: 300).disabled(busy)
                }
            }
            if let s = state {
                HStack {
                    Button("Cài toàn bộ gói") { install([]) }.buttonStyle(BigButton()).disabled(busy || pending.isEmpty)
                    Button("Cài mục đã chọn (\(chosen.count))") { install(Array(chosen)) }.disabled(busy || chosen.isEmpty)
                    Button("Chọn hết mục thiếu") { chosen = Set(pending.map { $0.id }) }.disabled(busy)
                    Button("Bỏ chọn") { chosen = [] }.disabled(busy)
                    Spacer()
                    if busy {
                        ProgressView().controlSize(.small)
                        Button("Dừng") { send("install_cancel") }
                    } else {
                        Button { load(s.pack, fresh: true) } label: { Label("Kiểm lại", systemImage: "arrow.clockwise") }
                    }
                }
                Text(summary).foregroundColor(.secondary)
                if s.appStore != "yes" && tools.contains(where: { $0.appStore && $0.state != "installed" }) {
                    Label(s.appStore == "no" ? "Cần đăng nhập Apple ID trong App Store để cài các mục App Store. Các mục khác cài được ngay."
                          : "macOS không cho app xem bạn đã đăng nhập App Store chưa. Với mục App Store: đăng nhập Apple ID trong App Store trước.", systemImage: "person.crop.circle.badge.exclamationmark")
                        .foregroundColor(.orange)
                }
                Text("Nhật ký cài đặt: ~/Library/Logs/KiemTraMac/install.log").font(.caption).foregroundColor(.secondary).textSelection(.enabled)
                ScrollView {
                    VStack(spacing: 0) {
                        ForEach(tools) { t in
                            row(t)
                            Divider()
                        }
                    }
                    .background(Color(NSColor.controlBackgroundColor))
                    .cornerRadius(10)
                }
            } else {
                HStack { ProgressView().controlSize(.small); Text("Đang kiểm công cụ trên máy…") }
                Spacer()
            }
        }
        .padding(20)
        .onAppear { load("", fresh: true) }
        .onDisappear { timer?.invalidate() }
    }

    private var summary: String {
        let have = tools.filter { $0.state == "installed" }.count
        let broken = tools.filter { $0.state == "broken" }.count
        let failed = tools.filter { $0.phase == "failed" }.count
        return ["Đã cài \(have)/\(tools.count)", broken > 0 ? "\(broken) bị lỗi" : "", failed > 0 ? "\(failed) cài không được" : ""]
            .filter { !$0.isEmpty }.joined(separator: " · ")
    }

    private func row(_ t: ToolItem) -> some View {
        let installed = t.state == "installed"
        let failed = t.phase == "failed" || t.state == "broken"
        return HStack(alignment: .top, spacing: 12) {
            Toggle("", isOn: Binding(get: { chosen.contains(t.id) }, set: { on in
                if on { chosen.insert(t.id) } else { chosen.remove(t.id) }
            }))
            .labelsHidden().disabled(installed || busy)
            Image(systemName: installed ? "checkmark.circle.fill" : failed ? "xmark.octagon.fill" : t.phase == "running" ? "arrow.down.circle" : "circle.dashed")
                .foregroundColor(installed ? .green : failed ? .red : .secondary)
            VStack(alignment: .leading, spacing: 2) {
                Text(t.name + (t.appStore ? " · App Store" : "")).fontWeight(.medium)
                Text(installed ? "Đã cài \(t.version)" : t.state == "broken" ? "Cài lỗi: \(t.detail)" : "Chưa cài")
                    .font(.callout).foregroundColor(.secondary)
                if installed, t.message == nil, let n = t.note { Text(n).font(.callout).foregroundColor(.secondary) }
                if let m = t.message { Text(m).font(.callout).foregroundColor(failed ? .red : .secondary).textSelection(.enabled) }
            }
            .fixedSize(horizontal: false, vertical: true)
            .frame(maxWidth: .infinity, alignment: .leading)
            if !installed {
                if t.appStore {
                    Button("Mở App Store") { send("app_store", ["id": t.id]) }
                } else {
                    Button("Cài") { install([t.id]) }.disabled(busy)
                }
            }
        }
        .padding(.horizontal, 12).padding(.vertical, 8)
    }

    private func install(_ ids: [String]) {
        send("install", ["ids": ids])
    }

    private func send(_ path: String, _ body: [String: Any] = [:]) {
        var body = body
        body["pack"] = state?.pack ?? ""
        if path == "app_store" {
            DispatchQueue.global().async { _ = Core.raw(path, body) }
            return
        }
        Core.call(ToolState.self, path, body) { apply($0) }
    }

    private func load(_ pack: String, fresh: Bool) {
        Core.call(ToolState.self, "tools", ["pack": pack, "fresh": fresh]) {
            chosen = Set($0.tools.filter { $0.state != "installed" }.map { $0.id })
            apply($0)
            if autoinstall {
                autoinstall = false
                install([])
            }
        }
    }

    private func apply(_ s: ToolState) {
        state = s
        chosen.subtract(s.tools.filter { $0.state == "installed" }.map { $0.id })
        timer?.invalidate()
        if s.busy {
            timer = Timer.scheduledTimer(withTimeInterval: 0.8, repeats: false) { _ in send("tools") }
        }
    }
}
