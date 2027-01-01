import SwiftUI

enum ToolSheet: Identifiable {
    case tool(String), defaults, password(NeedAdmin), uninstall(UninstallInfo)

    var id: String {
        switch self {
        case .tool(let id): return "tool-\(id)"
        case .defaults: return "defaults"
        case .password: return "password"
        case .uninstall(let info): return "uninstall-\(info.id)"
        }
    }
}

/// What one tool still needs before it is usable, with numbered steps and buttons that go there.
struct ToolSetupSheet: View {
    @Environment(\.dismiss) private var dismiss
    let pack: String
    let id: String
    let install: () -> Void
    @State private var report: ReadyReport?
    @State private var checking = false

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            if let r = report {
                Text(r.name).font(.title2.bold())
                Label(r.summary, systemImage: r.ready ? "checkmark.seal.fill" : "exclamationmark.circle.fill")
                    .font(.headline).foregroundColor(r.ready ? .green : .orange)
                ScrollView {
                    VStack(alignment: .leading, spacing: 14) {
                        ForEach(r.items) { item($0) }
                    }
                    .frame(maxWidth: .infinity, alignment: .leading)
                }
            } else {
                HStack { ProgressView().controlSize(.small); Text(L("Checking…")) }
                Spacer()
            }
            HStack {
                Button { act("", "") } label: { Label(L("Check again"), systemImage: "arrow.clockwise") }.disabled(checking)
                if checking && report != nil { ProgressView().controlSize(.small) }
                Spacer()
                Button(L("Close")) { dismiss() }.keyboardShortcut(.cancelAction)
            }
        }
        .padding(20)
        .frame(width: 620, height: 560)
        .onAppear { act("", "") }
        // Coming back from System Settings or the app: check again by itself.
        .onReceive(NotificationCenter.default.publisher(for: NSApplication.didBecomeActiveNotification)) { _ in act("", "") }
    }

    private func item(_ i: ReadyItem) -> some View {
        let done = i.status == "ok" || i.status == "confirmed"
        return HStack(alignment: .top, spacing: 10) {
            Image(systemName: done ? "checkmark.circle.fill" : i.status == "missing" ? "xmark.octagon.fill" : "hand.raised.fill")
                .foregroundColor(done ? .green : i.status == "missing" ? .red : .orange)
            VStack(alignment: .leading, spacing: 4) {
                Text(i.title).fontWeight(.medium)
                Text(i.label).font(.callout).foregroundColor(.secondary)
                ForEach(Array(i.steps.enumerated()), id: \.offset) { n, step in
                    Text("\(n + 1). \(step)").font(.callout)
                }
                HStack {
                    ForEach(i.actions) { a in
                        Button(a.label) {
                            if a.id == "install" { install() } else { act(a.id, i.key) }
                        }
                    }
                }
            }
            .fixedSize(horizontal: false, vertical: true)
        }
    }

    private func act(_ action: String, _ key: String) {
        checking = true
        let path = action.isEmpty ? "ready" : "ready_act"
        Core.call(ReadyReport.self, path, ["pack": pack, "id": id, "action": action, "key": key]) {
            report = $0
            checking = false
            // Tests only: press Install from inside the sheet.
            if action.isEmpty && ProcessInfo.processInfo.environment["KT_PRESS"] == "install" && !$0.ready { install() }
        }
    }
}

/// Tap to click, Dock layout, and explicit Rollback / Restore for Dock, trackpad, and Checktoli PATH entries.
struct DefaultsSheet: View {
    @Environment(\.dismiss) private var dismiss
    @State private var state: SetupState?
    @State private var working = false
    @State private var autoAction = ProcessInfo.processInfo.environment["KT_SETUP_ACTION"]

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            Text(L("Default settings")).font(.title2.bold())
            if let s = state {
                let locked = working || s.busy
                ScrollView {
                    VStack(alignment: .leading, spacing: 12) {
                        if s.laptop {
                            Label(L("Trackpad: tap to click"), systemImage: s.tapOn ? "checkmark.circle.fill" : "circle.dashed")
                        }
                        Text(L("Dock: removes the icons of Safari, Messages, Messenger, Mail, Maps, FaceTime, Phone, Contacts, Calendar, TV, Music and Games. The apps stay on the Mac."))
                        if !s.add.isEmpty { Text(L("Dock: adds {0}", s.add)) }
                        Text(L("The current Dock is saved first.")).foregroundColor(.secondary)
                        Button(L("Apply these settings")) { run("apply") }.buttonStyle(BigButton()).disabled(locked)

                        Divider()
                        Text(L("Rollback changes")).font(.headline)

                        HStack {
                            VStack(alignment: .leading, spacing: 2) {
                                Text(L("Dock")).fontWeight(.medium)
                                Text(s.dockBackup ? L("Saved Dock backup is available.") : L("No saved Dock backup to restore."))
                                    .font(.callout).foregroundColor(.secondary)
                            }
                            Spacer()
                            Button(L("Restore previous Dock")) { run("restore_dock") }.disabled(locked || !s.dockBackup)
                        }

                        if s.laptop || s.trackpadBackup {
                            HStack {
                                VStack(alignment: .leading, spacing: 2) {
                                    Text(L("Trackpad")).fontWeight(.medium)
                                    Text(s.trackpadBackup ? L("Previous trackpad setting is saved.") : L("No saved trackpad change to revert."))
                                        .font(.callout).foregroundColor(.secondary)
                                }
                                Spacer()
                                Button(L("Revert trackpad setting")) { run("revert_trackpad") }.disabled(locked || !s.trackpadBackup)
                            }
                        }

                        HStack {
                            VStack(alignment: .leading, spacing: 2) {
                                Text(L("Shell PATH")).fontWeight(.medium)
                                Text(s.managedPath ? L("Checktoli PATH entries are present in your shell profile.") : L("No Checktoli PATH entries in your shell profile."))
                                    .font(.callout).foregroundColor(.secondary)
                            }
                            Spacer()
                            Button(L("Remove Checktoli PATH entries")) { run("revoke_path") }.disabled(locked || !s.managedPath)
                        }

                        if !s.log.isEmpty {
                            Divider()
                            ForEach(s.log, id: \.self) { Text($0).font(.callout).textSelection(.enabled) }
                        }
                    }
                    .frame(maxWidth: .infinity, alignment: .leading)
                }
            } else {
                ProgressView().controlSize(.small)
                Spacer()
            }
            HStack {
                if working { ProgressView().controlSize(.small) }
                Spacer()
                Button(L("Close")) { dismiss() }.keyboardShortcut(.cancelAction)
            }
        }
        .padding(20)
        .frame(width: 600, height: 520)
        .onAppear { run("") }
    }

    private func run(_ action: String) {
        working = true
        Core.call(SetupState.self, "setup", ["action": action]) {
            state = $0
            working = false
            if action.isEmpty, let auto = autoAction, !auto.isEmpty {
                autoAction = nil
                run(auto)
            }
        }
    }
}

/// Confirmation dialog before uninstalling one tool, showing running state and reverse-dependency warnings.
struct UninstallSheet: View {
    @Environment(\.dismiss) private var dismiss
    let info: UninstallInfo
    let confirm: () -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            Text(L("Uninstall {0}?", info.name)).font(.title2.bold())
            if !info.detail.isEmpty {
                Text(info.detail).font(.callout).foregroundColor(.secondary).textSelection(.enabled)
            }
            if let ext = info.externalError {
                Label(ext, systemImage: "exclamationmark.triangle.fill").foregroundColor(.orange)
                    .fixedSize(horizontal: false, vertical: true)
            } else {
                if info.running {
                    Label(L("{0} is currently running and will be closed before uninstalling.", info.name), systemImage: "power.circle")
                        .foregroundColor(.orange).fixedSize(horizontal: false, vertical: true)
                }
                if !info.dependents.isEmpty {
                    Label(L("Used by installed tools: {0}. Those tools may stop working if you uninstall {1}.", info.dependents.joined(separator: ", "), info.name),
                          systemImage: "exclamationmark.triangle.fill")
                        .foregroundColor(.orange).fixedSize(horizontal: false, vertical: true)
                }
                if let extra = info.extraWarning {
                    Label(extra, systemImage: "exclamationmark.triangle.fill")
                        .foregroundColor(.orange).fixedSize(horizontal: false, vertical: true)
                }
                if info.needsAdmin {
                    Text(L("An administrator password is required to remove this item.")).font(.callout).foregroundColor(.secondary)
                }
            }
            Spacer()
            HStack {
                Spacer()
                Button(L("Cancel")) { dismiss() }.keyboardShortcut(.cancelAction)
                if info.externalError == nil {
                    Button(L("Uninstall")) { confirm() }.keyboardShortcut(.defaultAction)
                }
            }
        }
        .padding(20)
        .frame(width: 500, height: 300)
    }
}

/// Asked when sudo is required and no valid in-memory password is held yet.
struct PasswordSheet: View {
    @Environment(\.dismiss) private var dismiss
    let need: NeedAdmin
    /// `true` = skip admin tools and install the rest.
    let done: (Bool) -> Void
    @State private var password = ""
    @State private var wrong = 0
    @State private var locked = false
    @State private var checking = false

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            Text(L("Administrator password")).font(.title2.bold())
            Text(need.mode == "uninstall" ? L("Needed to uninstall: {0}", need.tools) : L("Needed to install: {0}", need.tools))
            if need.isAdmin {
                Text(L("Asked once for this session. It is kept in memory only and forgotten when Checktoli quits.")).foregroundColor(.secondary)
                SecureField(L("Password of this Mac"), text: $password).onSubmit { check() }.disabled(checking || locked)
                if wrong > 0 { Text(L("Wrong password ({0})", wrong)).foregroundColor(.red) }
                if locked {
                    Text(L("Too many wrong password attempts. Cancel and try again with the right password.")).foregroundColor(.orange)
                } else if wrong >= 1 && need.canSkip {
                    Text(L("You can install the rest now and add these later."))
                }
            } else {
                Text(L("This account is not an administrator, so these cannot be changed with it.")).foregroundColor(.orange)
            }
            Spacer()
            HStack {
                if need.canSkip {
                    Button(L("Install without these")) { done(true) }.disabled(checking)
                }
                Spacer()
                Button(L("Cancel")) { password = ""; dismiss() }.keyboardShortcut(.cancelAction).disabled(checking)
                if need.isAdmin {
                    Button(L("Continue")) { check() }.keyboardShortcut(.defaultAction).disabled(password.isEmpty || checking || locked)
                }
            }
        }
        .padding(20)
        .frame(width: 480, height: 310)
    }

    private func check() {
        if password.isEmpty || checking || locked { return }
        checking = true
        let typed = password
        password = ""
        Core.call(AdminReply.self, "admin_password", ["password": typed]) {
            checking = false
            wrong = $0.wrong
            locked = $0.locked
            if $0.ok { done(false) }
        }
    }
}
