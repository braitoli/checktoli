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
            case .accessories: AccessoriesView()
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .sheet(item: $model.test) { TestSheet(item: $0).environmentObject(model) }
    }
}

struct LanguagePicker: View {
    @EnvironmentObject var model: Model
    var body: some View {
        Picker(selection: Binding(get: { model.lang }, set: { model.setLanguage($0) })) {
            ForEach(model.languages) { Text($0.name).tag($0.code) }
        } label: {
            Image(systemName: "globe")
        }
    }
}

struct StartView: View {
    @EnvironmentObject var model: Model
    var body: some View {
        ScrollView {
            VStack(spacing: 18) {
                Image(nsImage: NSApp.applicationIconImage).resizable().frame(width: 76, height: 76)
                Text("Checktoli").font(.largeTitle.bold())
                Text(L("Checking is read-only, needs no network and sends nothing anywhere.")).foregroundColor(.secondary)
                Card {
                    if let d = model.detected {
                        HStack(spacing: 16) {
                            Image(systemName: machineSymbol(d.family)).font(.system(size: 40)).foregroundColor(.accentColor).frame(width: 60)
                            VStack(alignment: .leading, spacing: 3) {
                                Text(d.generation.isEmpty ? (d.family.isEmpty ? L("Unrecognized Mac") : d.family) : d.generation)
                                    .font(.title2.bold()).fixedSize(horizontal: false, vertical: true)
                                Text([d.chip, d.ram.isEmpty ? "" : "RAM \(d.ram)", d.diskGb.map { L("{0} GB drive", $0) } ?? ""].filter { !$0.isEmpty }.joined(separator: " · "))
                                Text(L("macOS {0} · model {1}", d.os, d.model)).foregroundColor(.secondary)
                                Text(L("Serial {0}", model.masked(d.serial))).foregroundColor(.secondary).textSelection(.enabled)
                            }
                            Spacer()
                        }
                        if d.generation.isEmpty {
                            Label(L("This model is not recognized. It can still be checked; some model-specific comparisons will say CANNOT BE DETERMINED."), systemImage: "questionmark.circle")
                                .foregroundColor(.orange).fixedSize(horizontal: false, vertical: true)
                        } else {
                            Label(L("Identified the Mac this is running on"), systemImage: "checkmark.seal").foregroundColor(.green)
                        }
                        if !Core.fixture.isEmpty {
                            Label(L("SIMULATED DATA, not a real Mac"), systemImage: "testtube.2").foregroundColor(.orange)
                        }
                    } else {
                        HStack { ProgressView().controlSize(.small); Text(L("Identifying the Mac…")) }
                    }
                }
                Card {
                    Text(L("Compare with the listing (optional)")).font(.headline)
                    if model.detected?.saved.values.contains(where: { !$0.isEmpty }) == true {
                        Text(L("Filled in from the last check of this Mac. Edit or clear if wrong.")).font(.caption).foregroundColor(.secondary)
                    }
                    field(L("Serial on the box or bottom"), L("e.g. {0}", "C02XXXXXXXXX"), $model.serial)
                    field("Chip", L("e.g. {0}", "M2 Pro, i5"), $model.chip)
                    field("RAM (GB)", L("e.g. {0}", "16"), $model.ram)
                    field(L("Storage (GB)"), L("e.g. {0}", "512, 1TB"), $model.ssd)
                    field(L("Manufacture month"), "MM/YYYY", $model.made)
                    Toggle(L("Newly bought Mac (warn if it has already been used)"), isOn: $model.newMac)
                }
                Button(L("Start checking")) { model.start() }.buttonStyle(BigButton()).keyboardShortcut(.defaultAction)
                    .disabled(model.detected == nil)
                HStack(spacing: 12) {
                    Button { model.screen = .accessories } label: { Label(L("Check accessories"), systemImage: "headphones") }
                    Button { model.screen = .tools } label: { Label(L("Install tool packs (needs network)"), systemImage: "square.and.arrow.down.on.square") }
                }
            }
            .frame(maxWidth: 560)
            .overlay(LanguagePicker().frame(width: 190), alignment: .topTrailing)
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
    static var steps: [String] { [L("Identifying the Mac"), L("Storage"), L("Battery and power"), L("Locks and security"), L("Error and install history"), L("Wi-Fi and Bluetooth")] }
    var body: some View {
        let at = ScanningView.steps.firstIndex(of: model.step) ?? 0
        VStack(spacing: 18) {
            Text(L("Checking this Mac")).font(.title.bold())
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
            Button(L("Cancel")) { model.cancelScan() }.keyboardShortcut(.cancelAction)
        }
        .frame(maxWidth: 440)
    }
}

struct MainView: View {
    @EnvironmentObject var model: Model
    var body: some View {
        NavigationView {
            List(selection: $model.section) {
                Section(header: Text(L("Results"))) {
                    Label(L("Overview"), systemImage: "gauge").tag("overview")
                    Label(L("PDF report"), systemImage: "doc.richtext").tag("report")
                }
                Section(header: Text(L("Setup"))) {
                    Button { model.screen = .accessories } label: { Label(L("Check accessories"), systemImage: "headphones") }.buttonStyle(.plain)
                    Button { model.screen = .tools } label: { Label(L("Tool packs"), systemImage: "square.and.arrow.down.on.square") }.buttonStyle(.plain)
                    LanguagePicker()
                }
                Section(header: Text(L("Categories"))) {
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
                    Text(L("Serial {0} · checked at {1}", model.masked(model.report.serial ?? ""), model.report.checkedAt ?? "")).foregroundColor(.secondary)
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

                if let advice = model.report.advisory {
                    HStack(alignment: .top, spacing: 10) {
                        Image(systemName: "exclamationmark.triangle.fill").foregroundColor(.orange)
                        Text(advice).fixedSize(horizontal: false, vertical: true)
                        Spacer()
                    }
                    .padding(14)
                    .background(Color.orange.opacity(0.1))
                    .cornerRadius(12)
                    .overlay(RoundedRectangle(cornerRadius: 12).stroke(Color.orange.opacity(0.5), lineWidth: 1.5))
                }

                HStack(spacing: 12) {
                    tile("pass", L("Passed"))
                    tile("warn", L("Warnings"))
                    tile("fail", L("Failed"))
                    tile("not_checked", L("Not checked"))
                    tile("na", L("Not applicable"))
                }
                categories
                LoadCard()
                Card {
                    Text(L("Next steps")).font(.headline)
                    HStack {
                        Button { model.rescan() } label: { Label(L("Scan again"), systemImage: "arrow.clockwise") }.disabled(model.busy)
                        Button { model.screen = .start } label: { Label(L("Edit listing details"), systemImage: "pencil") }.disabled(model.busy)
                        Button { model.send("admin") } label: { Label(L("Advanced check (admin password)"), systemImage: "key") }
                        Button { model.section = "report" } label: { Label(L("Export report"), systemImage: "square.and.arrow.up") }
                    }
                    if !model.message.isEmpty { Text(R(model.message)).foregroundColor(.secondary) }
                }
                Text(L("\"Not checked\" does not mean passed.") + " " + L("Software cannot detect: replaced parts that Apple has calibrated, liquid damage that has not failed yet, fraudulently obtained Macs that are not locked, and faults that only appear after many hours."))
                    .font(.caption).foregroundColor(.secondary)
            }
            .padding(20)
        }
    }

    /// Một dòng mỗi hạng mục, bấm để mở.
    private var categories: some View {
        VStack(alignment: .leading, spacing: 8) {
            Text(L("Details by category")).font(.headline)
            VStack(spacing: 0) {
                ForEach(model.groups, id: \.self) { g in
                    let f = model.count("fail", in: g), w = model.count("warn", in: g), n = model.count("not_checked", in: g)
                    // Chỉ có số tham khảo thì không được gọi là L("Pass").
                    let status = f > 0 ? "fail" : w > 0 ? "warn" : n > 0 ? "not_checked" : model.count("pass", in: g) > 0 ? "pass" : model.count("info", in: g) > 0 ? "info" : "na"
                    let summary = [f > 0 ? L("Failed: {0}", f) : "", w > 0 ? L("Warnings: {0}", w) : "", n > 0 ? L("Not checked: {0}", n) : ""].filter { !$0.isEmpty }.joined(separator: " · ")
                    Button { model.section = g } label: {
                        HStack(spacing: 10) {
                            Image(systemName: Look.of(status).symbol).foregroundColor(Look.of(status).color).frame(width: 18)
                            Text(Model.groupName(g))
                            Spacer()
                            Text(!summary.isEmpty ? summary : status == "na" ? L("Not applicable") : status == "info" ? L("Reference only") : L("Passed")).foregroundColor(.secondary)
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
            Text(L("Stress test: CPU, GPU, memory, drive speed")).font(.headline)
            Text(L("Plug in the charger first. The Mac will get hot and fans (if any) will be loud.")).foregroundColor(.secondary)
            HStack {
                Picker(L("Duration"), selection: $minutes) {
                    ForEach([1, 5, 10, 20], id: \.self) { Text(L("{0} min", $0)).tag($0) }
                }
                .pickerStyle(.segmented).frame(width: 340)
                Spacer()
                if model.busy {
                    Button { model.send("cancel") } label: { Label(L("Stop"), systemImage: "stop.fill") }
                } else {
                    Button { model.send("load", ["minutes": minutes]) } label: { Label(L("Run test"), systemImage: "play.fill") }
                }
            }
            if model.busy { ProgressView().progressViewStyle(.linear) }
            if !model.log.isEmpty { Text(R(model.log)).font(.callout.monospacedDigit()) }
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
                Text(L("* Required item: while one is not checked, the result cannot be \"{0}\". \"Not checked\" does not mean passed.", model.report.newMac == true ? L("ACCEPT THE MAC") : L("OK TO BUY"))).font(.caption).foregroundColor(.secondary)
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
                    Button(L("Test")) { model.test = item }
                }
                if let what = ["coverage": "coverage", "parts": "about", "icloud": "account", "erase": "erase", "touchid": "touchid"][item.id] {
                    Button(L("Open")) { model.send("open", ["what": what]) }
                }
                if item.manual {
                    Menu(L("Rate")) {
                        Button(L("Pass")) { model.mark(item.id, "pass") }
                        Button(L("Warning")) { model.mark(item.id, "warn") }
                        Button(L("Fail")) { model.mark(item.id, "fail") }
                        if !item.critical && item.id != "erase" {
                            Button(L("This Mac does not have it")) { model.mark(item.id, "na") }
                        }
                        Button(L("Clear rating")) { model.mark(item.id, "not_checked") }
                    }
                    .frame(width: 84)
                }
            }
        } else if item.status == "na" && item.byHand {
            Button(L("Clear rating")) { model.mark(item.id, "not_checked") }
        }
    }
}
