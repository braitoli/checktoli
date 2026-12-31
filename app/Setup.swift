import SwiftUI

enum ToolSheet: Identifiable {
    case tool(String), defaults, password(NeedAdmin)

    var id: String {
        switch self {
        case .tool(let id): return id
        case .defaults: return "defaults"
        case .password: return "password"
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

/// Tap to click and the Dock, applied only when the button is pressed.
struct DefaultsSheet: View {
    @Environment(\.dismiss) private var dismiss
    @State private var state: SetupState?
    @State private var working = false

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            Text(L("Default settings")).font(.title2.bold())
            if let s = state {
                if s.laptop {
                    Label(L("Trackpad: tap to click"), systemImage: s.tapOn ? "checkmark.circle.fill" : "circle.dashed")
                }
                Text(L("Dock: removes the icons of Safari, Messages, Messenger, Mail, Maps, FaceTime, Phone, Contacts, Calendar, TV, Music and Games. The apps stay on the Mac."))
                if !s.add.isEmpty { Text(L("Dock: adds {0}", s.add)) }
                Text(L("The current Dock is saved first.")).foregroundColor(.secondary)
                ForEach(s.log, id: \.self) { Text($0).textSelection(.enabled) }
            } else {
                ProgressView().controlSize(.small)
            }
            Spacer()
            HStack {
                Button(L("Apply these settings")) { load(apply: true) }.buttonStyle(BigButton()).disabled(working || state == nil)
                if working { ProgressView().controlSize(.small) }
                Spacer()
                Button(L("Close")) { dismiss() }.keyboardShortcut(.cancelAction)
            }
        }
        .fixedSize(horizontal: false, vertical: false)
        .padding(20)
        .frame(width: 560, height: 420)
        .onAppear { load(apply: false) }
    }

    private func load(apply: Bool) {
        working = true
        Core.call(SetupState.self, "setup", ["apply": apply]) {
            state = $0
            working = false
        }
    }
}

/// Asked once, before the run. The text is handed to the core and cleared here.
struct PasswordSheet: View {
    @Environment(\.dismiss) private var dismiss
    let need: NeedAdmin
    /// true = install everything else and skip what needs the password.
    let done: (Bool) -> Void
    @State private var password = ""
    @State private var wrong = 0
    @State private var checking = false

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            Text(L("Administrator password")).font(.title2.bold())
            Text(L("Needed to install: {0}", need.tools))
            if need.isAdmin {
                Text(L("Asked once for this run. It is kept in memory only and forgotten when the run ends.")).foregroundColor(.secondary)
                SecureField(L("Password of this Mac"), text: $password).onSubmit { check() }.disabled(checking)
                if wrong > 0 { Text(L("Wrong password ({0})", wrong)).foregroundColor(.red) }
                if wrong >= 3 { Text(L("You can install the rest now and add these later.")) }
            } else {
                Text(L("This account is not an administrator, so these cannot be installed with it.")).foregroundColor(.orange)
            }
            Spacer()
            HStack {
                if !need.isAdmin || wrong >= 3 {
                    Button(L("Install without these")) { done(true) }
                }
                Spacer()
                Button(L("Cancel")) { password = ""; dismiss() }.keyboardShortcut(.cancelAction).disabled(checking)
                if need.isAdmin {
                    Button(L("Continue")) { check() }.keyboardShortcut(.defaultAction).disabled(password.isEmpty || checking)
                }
            }
        }
        .padding(20)
        .frame(width: 480, height: 300)
    }

    private func check() {
        if password.isEmpty || checking { return }
        checking = true
        let typed = password
        password = ""
        Core.call(AdminReply.self, "admin_password", ["password": typed]) {
            checking = false
            wrong = $0.wrong
            if $0.ok { done(false) }
        }
    }
}
