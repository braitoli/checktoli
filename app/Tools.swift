import SwiftUI

/// Gói công cụ: chọn gói, xem cái nào đã có, cài phần còn thiếu.
struct ToolsView: View {
    @EnvironmentObject var model: Model
    @State private var state: ToolState?
    @State private var chosen: Set<String> = []
    @State private var timer: Timer?
    @State private var autoinstall = ProcessInfo.processInfo.environment["KT_AUTOINSTALL"] == "1"
    @State private var sheet: ToolSheet?
    /// Tests only: opens one tool's checklist ("claude") or the default settings ("defaults").
    @State private var autoopen = ProcessInfo.processInfo.environment["KT_SETUP"]
    /// Re-check after a checklist or settings sheet, but not when the sheet started an install.
    @State private var recheck = false
    /// What the pending password question was asked for.
    @State private var asked: [String] = []

    private var tools: [ToolItem] { state?.tools ?? [] }
    private var busy: Bool { state?.busy ?? false }
    private var pending: [ToolItem] { tools.filter { !$0.complete } }

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            HStack {
                Button { model.screen = model.report.started ? .main : .start } label: { Label(L("Back"), systemImage: "chevron.left") }
                Text(L("Install tool packs")).font(.title2.bold())
                Spacer()
                Button { sheet = .defaults } label: { Label(L("Default settings"), systemImage: "gearshape") }
                if let s = state {
                    Picker(L("Pack"), selection: Binding(get: { s.pack }, set: { load($0, fresh: true) })) {
                        ForEach(s.packs) { Text($0.name).tag($0.id) }
                    }
                    .frame(width: 300).disabled(busy)
                }
            }
            if let s = state {
                HStack {
                    Button(L("Install the whole pack")) { install([]) }.buttonStyle(BigButton()).disabled(busy || pending.isEmpty)
                    Button(L("Install selected ({0})", chosen.count)) { install(Array(chosen)) }.disabled(busy || chosen.isEmpty)
                    Button(L("Select all missing")) { chosen = Set(pending.map { $0.id }) }.disabled(busy)
                    Button(L("Clear selection")) { chosen = [] }.disabled(busy)
                    Spacer()
                    if busy {
                        ProgressView().controlSize(.small)
                        Button(L("Stop")) { send("install_cancel") }
                    } else {
                        Button { load(s.pack, fresh: true) } label: { Label(L("Check again"), systemImage: "arrow.clockwise") }
                    }
                }
                Text(summary).foregroundColor(.secondary)
                if s.appStore != "yes" && tools.contains(where: { $0.appStore && $0.state != "installed" }) {
                    Label(s.appStore == "no" ? L("Sign in to the App Store with an Apple ID to install App Store items. The others can be installed now.")
                          : L("macOS does not let the app see whether you are signed in to the App Store. For App Store items, sign in there first."), systemImage: "person.crop.circle.badge.exclamationmark")
                        .foregroundColor(.orange)
                }
                Text(L("Install log: {0}", "~/Library/Logs/Checktoli/install.log")).font(.caption).foregroundColor(.secondary).textSelection(.enabled)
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
                HStack { ProgressView().controlSize(.small); Text(L("Checking the tools on this Mac…")) }
                Spacer()
            }
        }
        .padding(20)
        .onAppear { load("", fresh: true) }
        .onChange(of: model.lang) { _ in send("tools") }
        .onDisappear { timer?.invalidate() }
        .sheet(item: $sheet, onDismiss: { if recheck, let s = state, !s.busy { load(s.pack, fresh: true) }; recheck = false }) { which in
            switch which {
            case .tool(let id):
                ToolSetupSheet(pack: state?.pack ?? "", id: id, install: { recheck = false; sheet = nil; install([id]) }).environmentObject(model)
                    .onAppear { recheck = true }
            case .defaults:
                DefaultsSheet().environmentObject(model).onAppear { recheck = true }
            case .password(let need):
                PasswordSheet(need: need, done: { skip in sheet = nil; install(asked, skipAdmin: skip) }).environmentObject(model)
            }
        }
    }

    private var summary: String {
        let have = tools.filter { $0.state == "installed" }.count
        let broken = tools.filter { $0.state == "broken" }.count
        let failed = tools.filter { $0.phase == "failed" }.count
        return [L("Installed {0}/{1}", have, tools.count), broken > 0 ? L("Broken: {0}", broken) : "", failed > 0 ? L("Could not install: {0}", failed) : ""]
            .filter { !$0.isEmpty }.joined(separator: " · ")
    }

    private func row(_ t: ToolItem) -> some View {
        let installed = t.state == "installed"
        let failed = t.phase == "failed" || t.state == "broken" || (installed && !t.onPath)
        return HStack(alignment: .top, spacing: 12) {
            Toggle("", isOn: Binding(get: { chosen.contains(t.id) }, set: { on in
                if on { chosen.insert(t.id) } else { chosen.remove(t.id) }
            }))
            .labelsHidden().disabled(t.complete || busy)
            Image(systemName: t.complete && t.left > 0 ? "exclamationmark.circle.fill" : t.complete ? "checkmark.circle.fill" : failed ? "xmark.octagon.fill" : t.phase == "running" ? "arrow.down.circle" : "circle.dashed")
                .foregroundColor(t.complete && t.left > 0 ? .orange : t.complete ? .green : failed ? .red : .secondary)
            VStack(alignment: .leading, spacing: 2) {
                Text(t.name + (t.appStore ? " · App Store" : "")).fontWeight(.medium)
                Text(installed ? L("Installed {0}", t.version) : t.state == "broken" ? L("Broken install: {0}", t.detail) : L("Not installed"))
                    .font(.callout).foregroundColor(.secondary)
                if t.complete && t.left > 0 {
                    Text(L("Not ready yet: {0} left", t.left)).font(.callout).foregroundColor(.orange)
                } else if t.complete {
                    Text(L("Ready to use")).font(.callout).foregroundColor(.green)
                }
                if installed && !t.onPath {
                    Text(L("A new Terminal window cannot run its command yet. Press \"{0}\".", L("Set up"))).font(.callout).foregroundColor(.red)
                }
                if installed, t.message == nil, let n = t.note { Text(n).font(.callout).foregroundColor(.secondary) }
                if let m = t.message { Text(m).font(.callout).foregroundColor(failed ? .red : .secondary).textSelection(.enabled) }
            }
            .fixedSize(horizontal: false, vertical: true)
            .frame(maxWidth: .infinity, alignment: .leading)
            if !installed {
                if t.appStore {
                    Button(L("Open App Store")) { send("app_store", ["id": t.id]) }
                } else {
                    Button(L("Install")) { install([t.id]) }.disabled(busy)
                }
            }
            Button { sheet = .tool(t.id) } label: { Label(L("Set up"), systemImage: "checklist") }
        }
        .padding(.horizontal, 12).padding(.vertical, 8)
    }

    private func install(_ ids: [String], skipAdmin: Bool = false) {
        asked = ids
        send("install", ["ids": ids, "adminMode": skipAdmin ? "skip" : ""])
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
            chosen = Set($0.tools.filter { !$0.complete }.map { $0.id })
            apply($0)
            if let want = autoopen {
                autoopen = nil
                sheet = want == "defaults" ? .defaults : .tool(want)
            }
            if autoinstall {
                autoinstall = false
                install([])
            }
        }
    }

    private func apply(_ s: ToolState) {
        state = s
        if let need = s.needAdmin { sheet = .password(need) }
        chosen.subtract(s.tools.filter { $0.complete }.map { $0.id })
        timer?.invalidate()
        if s.busy {
            timer = Timer.scheduledTimer(withTimeInterval: 0.8, repeats: false) { _ in send("tools") }
        }
    }
}
