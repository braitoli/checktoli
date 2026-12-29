import SwiftUI

struct Look {
    let symbol: String
    let color: Color
    static func of(_ status: String) -> Look {
        switch status {
        case "pass": return Look(symbol: "checkmark.circle.fill", color: .green)
        case "warn": return Look(symbol: "exclamationmark.triangle.fill", color: .orange)
        case "fail": return Look(symbol: "xmark.octagon.fill", color: .red)
        case "info": return Look(symbol: "info.circle.fill", color: .blue)
        case "na": return Look(symbol: "minus.circle", color: .secondary)
        default: return Look(symbol: "questionmark.circle.fill", color: .gray)
        }
    }
}

func verdictStatus(_ key: String?) -> String {
    switch key {
    case "Buy": return "pass"
    case "DoNotBuy": return "fail"
    case "Negotiate": return "warn"
    default: return "not_checked"
    }
}

func machineSymbol(_ family: String) -> String {
    if family.hasPrefix("MacBook") { return "laptopcomputer" }
    if family.hasPrefix("iMac") { return "desktopcomputer" }
    if family == "Mac Pro" { return "macpro.gen3" }
    return "macmini"
}

struct Card<Content: View>: View {
    @ViewBuilder var content: Content
    var body: some View {
        VStack(alignment: .leading, spacing: 10) { content }
            .padding(16)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(Color(NSColor.controlBackgroundColor))
            .cornerRadius(10)
            .overlay(RoundedRectangle(cornerRadius: 10).stroke(Color.primary.opacity(0.08)))
    }
}

struct BigButton: ButtonStyle {
    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .font(.headline)
            .padding(.horizontal, 28).padding(.vertical, 10)
            .background(Color.accentColor.opacity(configuration.isPressed ? 0.75 : 1))
            .foregroundColor(.white)
            .cornerRadius(8)
    }
}

struct RootView: View {
    @EnvironmentObject var model: Model
    var body: some View {
        Group {
            switch model.screen {
            case .start: StartView()
            case .scanning: ScanningView()
            case .main: MainView()
            case .tools: ToolsView()
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .sheet(item: $model.test) { TestSheet(item: $0).environmentObject(model) }
    }
}

struct StartView: View {
    @EnvironmentObject var model: Model
    var body: some View {
        ScrollView {
            VStack(spacing: 18) {
                Image(nsImage: NSApp.applicationIconImage).resizable().frame(width: 76, height: 76)
                Text("Kiểm tra Mac").font(.largeTitle.bold())
                Text("Phần kiểm tra chỉ đọc, không cần mạng, không gửi dữ liệu đi đâu.").foregroundColor(.secondary)
                Card {
                    if let d = model.detected {
                        HStack(spacing: 16) {
                            Image(systemName: machineSymbol(d.family)).font(.system(size: 40)).foregroundColor(.accentColor).frame(width: 60)
                            VStack(alignment: .leading, spacing: 3) {
                                Text(d.generation.isEmpty ? (d.family.isEmpty ? "Không nhận ra máy" : d.family) : d.generation)
                                    .font(.title2.bold()).fixedSize(horizontal: false, vertical: true)
                                Text([d.chip, d.ram.isEmpty ? "" : "RAM \(d.ram)", d.diskGb.map { "ổ \($0) GB" } ?? ""].filter { !$0.isEmpty }.joined(separator: " · "))
                                Text("macOS \(d.os) · mã đời \(d.model)").foregroundColor(.secondary)
                                Text("Serial \(model.masked(d.serial))").foregroundColor(.secondary).textSelection(.enabled)
                            }
                            Spacer()
                        }
                        if d.generation.isEmpty {
                            Label("Không nhận ra đời máy này. Vẫn kiểm được; vài đối chiếu theo đời máy sẽ ghi KHÔNG THỂ XÁC ĐỊNH.", systemImage: "questionmark.circle")
                                .foregroundColor(.orange).fixedSize(horizontal: false, vertical: true)
                        } else {
                            Label("Tự nhận dạng máy đang chạy", systemImage: "checkmark.seal").foregroundColor(.green)
                        }
                        if !Core.fixture.isEmpty {
                            Label("DỮ LIỆU GIẢ LẬP, không phải máy thật", systemImage: "testtube.2").foregroundColor(.orange)
                        }
                    } else {
                        HStack { ProgressView().controlSize(.small); Text("Đang nhận dạng máy…") }
                    }
                }
                Card {
                    Text("So với tin rao (không bắt buộc)").font(.headline)
                    if model.detected?.saved.values.contains(where: { !$0.isEmpty }) == true {
                        Text("Đã điền sẵn từ lần kiểm trước của máy này. Sai thì sửa hoặc xóa.").font(.caption).foregroundColor(.secondary)
                    }
                    field("Serial trên hộp hoặc đáy máy", "vd C02XXXXXXXXX", $model.serial)
                    field("Chip", "vd M2 Pro, i5", $model.chip)
                    field("RAM (GB)", "vd 16", $model.ram)
                    field("Ổ lưu trữ (GB)", "vd 512 hoặc 1TB", $model.ssd)
                    field("Tháng sản xuất", "MM/YYYY", $model.made)
                    Toggle("Nghiệm thu máy mới mua (đã chạy nhiều, đã ghi nhiều thì cảnh báo)", isOn: $model.newMac)
                }
                Button("Bắt đầu kiểm tra") { model.start() }.buttonStyle(BigButton()).keyboardShortcut(.defaultAction)
                    .disabled(model.detected == nil)
                Button { model.screen = .tools } label: { Label("Cài đặt gói công cụ (cần mạng)", systemImage: "square.and.arrow.down.on.square") }
            }
            .frame(maxWidth: 560)
            .padding(32)
            .frame(maxWidth: .infinity)
        }
    }

    private func field(_ title: String, _ hint: String, _ text: Binding<String>) -> some View {
        HStack {
            Text(title).frame(width: 210, alignment: .leading)
            TextField(hint, text: text).textFieldStyle(.roundedBorder)
        }
    }
}

struct ScanningView: View {
    @EnvironmentObject var model: Model
    static let steps = ["Nhận dạng máy", "Ổ lưu trữ", "Pin và nguồn", "Khóa máy và bảo mật", "Lịch sử lỗi và cài đặt", "Wi-Fi và Bluetooth"]
    var body: some View {
        let at = ScanningView.steps.firstIndex(of: model.step) ?? 0
        VStack(spacing: 18) {
            Text("Đang kiểm tra máy").font(.title.bold())
            ProgressView(value: Double(at) + 0.5, total: Double(ScanningView.steps.count))
            Card {
                ForEach(Array(ScanningView.steps.enumerated()), id: \.offset) { n, name in
                    HStack(spacing: 10) {
                        if n < at {
                            Image(systemName: "checkmark.circle.fill").foregroundColor(.green)
                        } else if n == at {
                            ProgressView().controlSize(.small).frame(width: 16, height: 16)
                        } else {
                            Image(systemName: "circle").foregroundColor(.secondary)
                        }
                        Text(name).foregroundColor(n > at ? .secondary : .primary)
                    }.frame(height: 20)
                }
            }
            Button("Hủy") { model.cancelScan() }.keyboardShortcut(.cancelAction)
        }
        .frame(maxWidth: 440)
    }
}

struct MainView: View {
    @EnvironmentObject var model: Model
    var body: some View {
        NavigationView {
            List(selection: $model.section) {
                Section(header: Text("Kết quả")) {
                    Label("Tổng quan", systemImage: "gauge").tag("overview")
                    Label("Báo cáo PDF", systemImage: "doc.richtext").tag("report")
                }
                Section(header: Text("Cài đặt")) {
                    Button { model.screen = .tools } label: { Label("Gói công cụ", systemImage: "square.and.arrow.down.on.square") }.buttonStyle(.plain)
                }
                Section(header: Text("Hạng mục")) {
                    ForEach(model.groups, id: \.self) { g in
                        HStack(spacing: 6) {
                            Label(Model.groupName(g), systemImage: symbol(g)).lineLimit(1)
                            Spacer()
                            badge(g)
                        }.tag(g)
                    }
                }
            }
            .listStyle(.sidebar)
            .frame(minWidth: 250, idealWidth: 260)

            detail.frame(minWidth: 620, maxWidth: .infinity, maxHeight: .infinity)
        }
    }

    @ViewBuilder private var detail: some View {
        switch model.section ?? "overview" {
        case "overview": OverviewView()
        case "report": ReportView()
        case let g: GroupView(group: g)
        }
    }

    private func symbol(_ group: String) -> String {
        switch group.prefix(while: { $0 != "." }) {
        case "1": return "desktopcomputer"
        case "2": return "lock"
        case "3": return "shield"
        case "4": return "battery.75"
        case "5": return "internaldrive"
        case "6": return "clock.arrow.circlepath"
        case "6b": return "arrow.counterclockwise.circle"
        case "7": return "cable.connector"
        case "8": return "flame"
        default: return "hand.tap"
        }
    }

    /// Lỗi/cảnh báo trước, rồi số mục chưa kiểm.
    @ViewBuilder private func badge(_ g: String) -> some View {
        let f = model.count("fail", in: g), w = model.count("warn", in: g), n = model.count("not_checked", in: g)
        if f > 0 { pill("\(f)", "fail") }
        if w > 0 { pill("\(w)", "warn") }
        if n > 0 { pill("\(n)", "not_checked") }
        if f + w + n == 0 {
            let ok = model.count("pass", in: g) > 0
            Image(systemName: ok ? "checkmark" : "info.circle").foregroundColor(ok ? .green : .secondary).font(.caption.bold())
        }
    }

    private func pill(_ text: String, _ status: String) -> some View {
        HStack(spacing: 2) {
            Image(systemName: Look.of(status).symbol)
            Text(text)
        }
        .font(.caption2.bold())
        .foregroundColor(Look.of(status).color)
    }
}

struct OverviewView: View {
    @EnvironmentObject var model: Model
    var body: some View {
        let look = Look.of(verdictStatus(model.report.verdictKey))
        ScrollView {
            VStack(alignment: .leading, spacing: 16) {
                VStack(alignment: .leading, spacing: 2) {
                    Text(model.report.machine ?? "").font(.headline)
                    Text("Serial \(model.masked(model.report.serial ?? "")) · kiểm lúc \(model.report.checkedAt ?? "")").foregroundColor(.secondary)
                }
                HStack(alignment: .top, spacing: 14) {
                    Image(systemName: look.symbol).font(.system(size: 42)).foregroundColor(look.color)
                    VStack(alignment: .leading, spacing: 6) {
                        Text(model.report.verdict ?? "").font(.title.bold()).foregroundColor(look.color)
                        ForEach(Array(model.reasons.enumerated()), id: \.offset) { _, r in
                            Text("• " + r).fixedSize(horizontal: false, vertical: true)
                        }
                    }
                    Spacer()
                }
                .padding(18)
                .background(look.color.opacity(0.1))
                .cornerRadius(12)
                .overlay(RoundedRectangle(cornerRadius: 12).stroke(look.color.opacity(0.5), lineWidth: 1.5))

                HStack(spacing: 12) {
                    tile("pass", "Đạt")
                    tile("warn", "Cảnh báo")
                    tile("fail", "Lỗi")
                    tile("not_checked", "Chưa kiểm")
                    tile("na", "Không áp dụng")
                }
                categories
                LoadCard()
                Card {
                    Text("Việc tiếp theo").font(.headline)
                    HStack {
                        Button { model.rescan() } label: { Label("Quét lại", systemImage: "arrow.clockwise") }.disabled(model.busy)
                        Button { model.screen = .start } label: { Label("Sửa thông tin tin rao", systemImage: "pencil") }.disabled(model.busy)
                        Button { model.send("admin") } label: { Label("Kiểm tra nâng cao (cần mật khẩu admin)", systemImage: "key") }
                        Button { model.section = "report" } label: { Label("Xuất báo cáo", systemImage: "square.and.arrow.up") }
                    }
                    if !model.message.isEmpty { Text(model.message).foregroundColor(.secondary) }
                }
                Text("\"Chưa kiểm\" không có nghĩa là đạt. Phần mềm không phát hiện được: linh kiện thay đã được hiệu chỉnh, nước vào chưa gây lỗi, máy gian lận chưa bị khóa, lỗi chỉ hiện sau nhiều giờ.")
                    .font(.caption).foregroundColor(.secondary)
            }
            .padding(20)
        }
    }

    /// Một dòng mỗi hạng mục, bấm để mở.
    private var categories: some View {
        VStack(alignment: .leading, spacing: 8) {
            Text("Chi tiết theo hạng mục").font(.headline)
            VStack(spacing: 0) {
                ForEach(model.groups, id: \.self) { g in
                    let f = model.count("fail", in: g), w = model.count("warn", in: g), n = model.count("not_checked", in: g)
                    // Chỉ có số tham khảo thì không được gọi là "Đạt".
                    let status = f > 0 ? "fail" : w > 0 ? "warn" : n > 0 ? "not_checked" : model.count("pass", in: g) > 0 ? "pass" : model.count("info", in: g) > 0 ? "info" : "na"
                    let summary = [f > 0 ? "\(f) lỗi" : "", w > 0 ? "\(w) cảnh báo" : "", n > 0 ? "\(n) chưa kiểm" : ""].filter { !$0.isEmpty }.joined(separator: " · ")
                    Button { model.section = g } label: {
                        HStack(spacing: 10) {
                            Image(systemName: Look.of(status).symbol).foregroundColor(Look.of(status).color).frame(width: 18)
                            Text(Model.groupName(g))
                            Spacer()
                            Text(!summary.isEmpty ? summary : status == "na" ? "Không áp dụng" : status == "info" ? "Tham khảo" : "Đạt").foregroundColor(.secondary)
                            Image(systemName: "chevron.right").font(.caption).foregroundColor(.secondary)
                        }
                        .padding(.horizontal, 12).padding(.vertical, 8)
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    Divider()
                }
            }
            .background(Color(NSColor.controlBackgroundColor))
            .cornerRadius(10)
        }
    }

    private func tile(_ status: String, _ title: String) -> some View {
        let l = Look.of(status)
        return Card {
            Label(title, systemImage: l.symbol).foregroundColor(l.color).font(.caption.bold()).lineLimit(1)
            Text("\(model.count(status))").font(.system(size: 28, weight: .semibold, design: .rounded))
        }
    }
}

struct LoadCard: View {
    @EnvironmentObject var model: Model
    @State private var minutes = 10
    var body: some View {
        Card {
            Text("Bài tải nặng: CPU, GPU, RAM, tốc độ ổ").font(.headline)
            Text("Cắm sạc trước khi chạy. Máy sẽ nóng và quạt chạy to (máy có quạt).").foregroundColor(.secondary)
            HStack {
                Picker("Thời gian", selection: $minutes) {
                    ForEach([1, 5, 10, 20], id: \.self) { Text("\($0) phút").tag($0) }
                }
                .pickerStyle(.segmented).frame(width: 340)
                Spacer()
                if model.busy {
                    Button { model.send("cancel") } label: { Label("Dừng", systemImage: "stop.fill") }
                } else {
                    Button { model.send("load", ["minutes": minutes]) } label: { Label("Chạy bài tải", systemImage: "play.fill") }
                }
            }
            if model.busy { ProgressView().progressViewStyle(.linear) }
            if !model.log.isEmpty { Text(model.log).font(.callout.monospacedDigit()) }
        }
    }
}

struct GroupView: View {
    @EnvironmentObject var model: Model
    let group: String
    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 12) {
                Text(Model.groupName(group)).font(.title2.bold())
                if group.hasPrefix("8.") { LoadCard() }
                VStack(spacing: 0) {
                    ForEach(model.items.filter { $0.group == group }) { i in
                        ItemRow(item: i)
                        Divider()
                    }
                }
                .background(Color(NSColor.controlBackgroundColor))
                .cornerRadius(10)
                Text("* Mục bắt buộc: còn chưa kiểm thì không được kết luận \(model.report.newMac == true ? "NHẬN MÁY" : "MUA ĐƯỢC").").font(.caption).foregroundColor(.secondary)
            }
            .padding(20)
        }
    }
}

struct ItemRow: View {
    @EnvironmentObject var model: Model
    let item: Item

    var body: some View {
        let l = Look.of(item.status)
        HStack(alignment: .top, spacing: 12) {
            VStack(spacing: 2) {
                Image(systemName: l.symbol).font(.title3)
                Text(item.label).font(.system(size: 9, weight: .bold)).multilineTextAlignment(.center)
            }
            .foregroundColor(l.color)
            .frame(width: 76)
            VStack(alignment: .leading, spacing: 3) {
                Text(item.title + (item.critical ? " *" : "")).fontWeight(.medium)
                if !item.value.isEmpty { Text(item.id == "serial" ? model.masked(item.value) : item.value).textSelection(.enabled) }
                if !item.note.isEmpty { Text(item.note).font(.callout).foregroundColor(.secondary) }
            }
            .fixedSize(horizontal: false, vertical: true)
            .frame(maxWidth: .infinity, alignment: .leading)
            actions
        }
        .padding(.horizontal, 12).padding(.vertical, 10)
    }

    @ViewBuilder private var actions: some View {
        if item.status != "na" && (item.manual || item.status != "not_checked") {
            HStack(spacing: 6) {
                if TestSheet.tests.contains(item.id) || item.id.hasPrefix("port_") {
                    Button("Thử") { model.test = item }
                }
                if let what = ["coverage": "coverage", "parts": "about", "icloud": "account", "erase": "erase", "touchid": "touchid"][item.id] {
                    Button("Mở") { model.send("open", ["what": what]) }
                }
                if item.manual {
                    Menu("Chấm") {
                        Button("Đạt") { model.mark(item.id, "pass") }
                        Button("Cảnh báo") { model.mark(item.id, "warn") }
                        Button("Lỗi") { model.mark(item.id, "fail") }
                        if !item.critical {
                            Button("Máy không có bộ phận này") { model.mark(item.id, "na") }
                        }
                        Button("Bỏ chấm") { model.mark(item.id, "not_checked") }
                    }
                    .frame(width: 84)
                }
            }
        } else if item.status == "na" && item.value.hasPrefix("người kiểm") {
            Button("Bỏ chấm") { model.mark(item.id, "not_checked") }
        }
    }
}
