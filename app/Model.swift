import AppKit
import LocalAuthentication
import SwiftUI

enum Screen { case start, scanning, main, tools, accessories }

/// Mục đang chọn ở thanh bên: "overview", "report", "load" hoặc tên nhóm kiểm.
final class Model: ObservableObject {
    @Published var screen = Screen.start
    @Published var detected: Detected?
    @Published var report = Report(started: false)
    @Published var section: String? = "overview"
    @Published var step = ""
    @Published var log = ""
    @Published var test: Item?
    @Published var serial = ""
    @Published var chip = ""
    @Published var ram = ""
    @Published var ssd = ""
    @Published var made = ""
    @Published var newMac = false
    @Published var message = ""
    @Published var lang = "en"
    private(set) var languages: [Language] = []
    var autostart = false
    private var timer: Timer?
    private var scanId = 0

    init() {
        if let s = Core.language() { (lang, languages) = (s.lang, s.languages) }
    }

    /// Switches every screen and re-issues saved reports; nothing in progress is lost.
    func setLanguage(_ code: String) {
        guard code != lang, let s = Core.language(set: code) else { return }
        lang = s.lang
        if report.started { send("state") }
    }

    /// Có cảm biến Touch ID (kể cả chưa đăng ký vân tay).
    static var hasTouchID: Bool {
        let c = LAContext()
        _ = c.canEvaluatePolicy(.deviceOwnerAuthenticationWithBiometrics, error: nil)
        return c.biometryType == .touchID
    }

    static let redact = ProcessInfo.processInfo.environment["KT_REDACT"] == "1"
    func masked(_ serial: String) -> String { Model.redact ? "••••••••••" : serial }

    var items: [Item] { report.items ?? [] }
    var busy: Bool { report.busy ?? false }

    /// Tên nhóm theo thứ tự xuất hiện.
    var groups: [String] {
        var seen: [String] = []
        for i in items where !seen.contains(i.group) { seen.append(i.group) }
        return seen
    }

    /// Tên ngắn cho thanh bên.
    static func groupName(_ g: String) -> String {
        let short = ["3": L("Security & parts"), "5": L("Storage"), "6b": L("Resets & swaps")]
        return short[String(g.prefix { $0 != "." })] ?? g.range(of: ". ").map { String(g[$0.upperBound...]) } ?? g
    }

    var reasons: [String] {
        (report.reasons ?? []).map { Model.redact ? $0.replacingOccurrences(of: report.serial ?? "-", with: "••••") : $0 }
    }

    func count(_ status: String, in group: String? = nil) -> Int {
        items.filter { $0.status == status && (group == nil || $0.group == group) }.count
    }

    func detect() {
        Core.call(Detected.self, "detect") { d in
            self.serial = d.saved["serial"] ?? ""
            self.chip = d.saved["chip"] ?? ""
            self.ram = d.saved["ram"] ?? ""
            self.ssd = d.saved["ssd"] ?? ""
            self.made = d.saved["made"] ?? ""
            self.newMac = d.saved["new_mac"] == "1"
            self.detected = d
            if self.autostart { self.autostart = false; self.start() }
        }
    }

    func start() {
        screen = .scanning
        step = ""
        scanId += 1
        let id = scanId
        poll()
        Core.call(Report.self, "start", ["serial": serial, "chip": chip, "ram": ram, "ssd": ssd, "made": made, "new_mac": newMac ? "1" : "", "touchid": Model.hasTouchID]) { r in
            guard id == self.scanId else { return }
            self.apply(r)
            self.screen = .main
            self.section = ProcessInfo.processInfo.environment["KT_SECTION"].flatMap { want in
                self.groups.first { $0.hasPrefix(want + ".") } ?? want
            } ?? "overview"
            if let t = ProcessInfo.processInfo.environment["KT_TEST"] { self.test = self.items.first { $0.id == t } }
        }
    }

    func cancelScan() {
        scanId += 1
        screen = .start
    }

    func apply(_ r: Report) {
        report = r
        log = r.log ?? ""
        if r.busy == true { poll() }
    }

    func send(_ path: String, _ body: [String: Any] = [:]) {
        Core.call(Report.self, path, body) { self.apply($0) }
    }

    func mark(_ id: String, _ status: String, _ value: String? = nil) {
        var body: [String: Any] = ["id": id, "status": status]
        if let value = value { body["value"] = value }
        send("mark", body)
    }

    func rescan() {
        message = K("Scanning again…")
        Core.call(Report.self, "rescan") {
            self.apply($0)
            self.message = K("Scanned again.")
        }
    }

    private func poll() {
        timer?.invalidate()
        timer = Timer.scheduledTimer(withTimeInterval: 0.4, repeats: true) { [weak self] t in
            Core.call(Progress.self, "progress") { p in
                guard let self = self else { return }
                if self.screen == .scanning {
                    if !p.step.isEmpty { self.step = p.step }
                } else {
                    self.log = p.log
                    t.invalidate()
                    if p.busy {
                        DispatchQueue.main.asyncAfter(deadline: .now() + 1) { self.send("state") }
                    } else {
                        self.send("state")
                    }
                }
                if self.screen == .main && !p.busy { t.invalidate() }
            }
        }
    }
}
