import SwiftUI

/// Tool pack screen: inspect installed tools, install/retry missing or broken ones, stop mid-run, or uninstall per tool.
struct ToolsView: View {
    @EnvironmentObject var model: Model
    @State private var state: ToolState?
    @State private var chosen: Set<String> = []
    @State private var timer: Timer?
    @State private var autoinstall = ProcessInfo.processInfo.environment["KT_AUTOINSTALL"] == "1"
    @State private var autoIds = ProcessInfo.processInfo.environment["KT_INSTALL_IDS"]
    @State private var autoUninstall = ProcessInfo.processInfo.environment["KT_UNINSTALL_ID"]
    @State private var autoCancelAfter = ProcessInfo.processInfo.environment["KT_CANCEL_AFTER"].flatMap(Double.init)
    @State private var sheet: ToolSheet?
    /// Tests only: opens one tool's checklist ("claude") or the default settings ("defaults").
    @State private var autoopen = ProcessInfo.processInfo.environment["KT_SETUP"]
    /// Re-check after a checklist or settings sheet, unless the sheet started an operation.
    @State private var recheck = false
    /// Pending install IDs or uninstall ID waiting on the password sheet.
    @State private var askedInstall: [String] = []
    @State private var askedUninstall: String?

    private var tools: [ToolItem] { state?.tools ?? [] }
    private var busy: Bool { state?.busy ?? false }
    private var cancelling: Bool { state?.cancelling == true }
    private var pending: [ToolItem] { tools.filter { !$0.complete } }
    private var retryable: [ToolItem] { tools.filter { $0.retryable } }

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            HStack {
                Button { model.screen = model.report.started ? .main : .start } label: { Label(L("Back"), systemImage: "chevron.left") }
                Text(L("Install tool packs")).font(.title2.bold())
                Spacer()
                Button { sheet = .defaults } label: { Label(L("Default settings"), systemImage: "gearshape") }.disabled(busy)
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
                    if !retryable.isEmpty {
                        Button(L("Retry ({0})", retryable.count)) { install(retryable.map { $0.id }) }.disabled(busy)
                    }
                    Button(L("Select all missing")) { chosen = Set(pending.map { $0.id }) }.disabled(busy)
                    Button(L("Clear selection")) { chosen = [] }.disabled(busy)
                    Spacer()
                    if busy {
                        ProgressView().controlSize(.small)
                        Button(cancelling ? L("Stopping…") : L("Stop")) { send("install_cancel") }.disabled(cancelling)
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
                PasswordSheet(need: need, done: { skip in
                    sheet = nil
                    if let uid = askedUninstall {
                        askedUninstall = nil
                        if !skip { uninstall(uid) }
                    } else {
                        install(askedInstall, skipAdmin: skip)
                    }
                }).environmentObject(model)
            case .uninstall(let info):
                UninstallSheet(info: info, confirm: {
                    recheck = false
                    sheet = nil
                    uninstall(info.id)
                }).environmentObject(model)
            }
        }
    }

    private var summary: String {
        let have = tools.filter { $0.state == "installed" }.count
        let broken = tools.filter { $0.state == "broken" }.count
        let failed = tools.filter { $0.phase == "failed" }.count
        let stopped = tools.filter { $0.phase == "cancelled" }.count
        return [
            L("Installed {0}/{1}", have, tools.count),
            broken > 0 ? L("Broken: {0}", broken) : "",
            failed > 0 ? L("Could not install: {0}", failed) : "",
            stopped > 0 ? L("Stopped: {0}", stopped) : "",
        ].filter { !$0.isEmpty }.joined(separator: " · ")
    }

    private func row(_ t: ToolItem) -> some View {
        let installed = t.state == "installed"
        let broken = t.state == "broken"
        let failed = t.phase == "failed" || broken || (installed && !t.onPath)
        let stopped = t.phase == "cancelled"
        let running = t.phase == "running" && busy
        let icon = running ? "arrow.down.circle"
            : failed ? "xmark.octagon.fill"
            : stopped ? "stop.circle"
            : t.complete && t.left > 0 ? "exclamationmark.circle.fill"
            : t.complete ? "checkmark.circle.fill" : "circle.dashed"
        let color: Color = running ? .accentColor
            : failed ? .red
            : stopped ? .orange
            : t.complete && t.left > 0 ? .orange
            : t.complete ? .green : .secondary
        return HStack(alignment: .top, spacing: 12) {
            Toggle("", isOn: Binding(get: { chosen.contains(t.id) }, set: { on in
                if on { chosen.insert(t.id) } else { chosen.remove(t.id) }
            }))
            .labelsHidden().disabled(t.complete || busy)
            Image(systemName: icon).foregroundColor(color)
            VStack(alignment: .leading, spacing: 2) {
                Text(t.name + (t.appStore ? " · App Store" : "")).fontWeight(.medium)
                Text(installed ? L("Installed {0}", t.version) : broken ? L("Broken install: {0}", t.detail) : L("Not installed"))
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
                if let m = t.message { Text(m).font(.callout).foregroundColor(failed ? .red : stopped ? .orange : .secondary).textSelection(.enabled) }
            }
            .fixedSize(horizontal: false, vertical: true)
            .frame(maxWidth: .infinity, alignment: .leading)
            if running {
                Button(cancelling ? L("Stopping…") : L("Stop")) { send("install_cancel") }.disabled(cancelling)
            } else {
                if !installed {
                    if t.appStore {
                        Button(L("Open App Store")) { send("app_store", ["id": t.id]) }
                    } else {
                        Button(t.retryable ? L("Retry") : L("Install")) { install([t.id]) }.disabled(busy)
                    }
                } else if t.phase == "failed" {
                    Button(L("Retry")) { install([t.id]) }.disabled(busy)
                }
                if installed || broken {
                    Button(L("Uninstall")) { promptUninstall(t.id) }.disabled(busy)
                }
            }
            Button { sheet = .tool(t.id) } label: { Label(L("Set up"), systemImage: "checklist") }.disabled(busy)
        }
        .padding(.horizontal, 12).padding(.vertical, 8)
    }

    private func install(_ ids: [String], skipAdmin: Bool = false) {
        askedInstall = ids
        askedUninstall = nil
        send("install", ["ids": ids, "adminMode": skipAdmin ? "skip" : ""])
    }

    private func promptUninstall(_ id: String) {
        Core.call(UninstallInfo.self, "uninstall_info", ["pack": state?.pack ?? "", "id": id]) { info in
            if info.alreadyMissing {
                load(state?.pack ?? "", fresh: true)
            } else {
                sheet = .uninstall(info)
            }
        }
    }

    private func uninstall(_ id: String) {
        askedUninstall = id
        askedInstall = []
        send("uninstall", ["id": id])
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
            if let raw = autoIds {
                autoIds = nil
                let ids = raw.split(separator: ",").map(String.init).filter { !$0.isEmpty }
                install(ids)
            } else if autoinstall {
                autoinstall = false
                install([])
            } else if let rm = autoUninstall {
                autoUninstall = nil
                uninstall(rm)
            }
            if let delay = autoCancelAfter {
                autoCancelAfter = nil
                DispatchQueue.main.asyncAfter(deadline: .now() + delay) { send("install_cancel") }
            }
        }
    }

    private func apply(_ s: ToolState) {
        state = s
        if let need = s.needAdmin { sheet = .password(need) }
        chosen.subtract(s.tools.filter { $0.complete }.map { $0.id })
        timer?.invalidate()
        if s.busy {
            timer = Timer.scheduledTimer(withTimeInterval: 0.6, repeats: false) { _ in send("tools") }
        }
    }
}
