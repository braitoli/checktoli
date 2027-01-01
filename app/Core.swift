import Foundation

struct Item: Decodable, Identifiable {
    let id, group, title, status, label, value, note, hint: String
    let critical, manual, byHand: Bool
}

struct Caps: Decodable {
    let family, model_id: String
    let apple_silicon, t1, t2, laptop, touchbar, builtin_display: Bool
}

struct Report: Decodable {
    let started: Bool
    var machine: String?
    var serial: String?
    var checkedAt: String?
    var caps: Caps?
    var items: [Item]?
    var verdict: String?
    var verdictKey: String?
    var newMac: Bool?
    var reasons: [String]?
    var advisory: String?
    var busy: Bool?
    var log: String?
    var dir: String?
}

struct Detected: Decodable {
    let family, generation, model, chip, ram, serial, os: String
    let diskGb: Int?
    let saved: [String: String]
}

struct PackRef: Decodable, Identifiable {
    let id, name: String
}

struct ToolItem: Decodable, Identifiable {
    let id, name, state, version, detail: String
    let appStore, onPath: Bool
    /// Checklist items still open.
    let left: Int
    let phase, message, note: String?

    /// Installed, callable from Terminal if it has a command, and not in a failed run state.
    var complete: Bool { state == "installed" && onPath && phase != "failed" }
    /// Eligible for single-tool or batch Retry.
    var retryable: Bool { !appStore && (phase == "failed" || phase == "cancelled" || state == "broken" || (state == "installed" && !onPath)) }
}

struct ToolState: Decodable {
    let packs: [PackRef]
    let pack: String
    let tools: [ToolItem]
    let appStore: String
    let busy: Bool
    let cancelling: Bool?
    let needAdmin: NeedAdmin?
}

/// Prompt metadata when an install or uninstall requires administrator privileges.
struct NeedAdmin: Decodable {
    let mode: String
    let tools: String
    let isAdmin: Bool
    let canSkip: Bool
}

struct AdminReply: Decodable {
    let ok: Bool
    let wrong: Int
    let locked: Bool
}

struct UninstallInfo: Decodable, Identifiable {
    let id, name, detail: String
    let alreadyMissing, running, needsAdmin: Bool
    let dependents: [String]
    let extraWarning: String?
    let externalError: String?
}

struct ReadyAction: Decodable, Identifiable {
    let id, label: String
}

struct ReadyItem: Decodable, Identifiable {
    let key, title, status, label: String
    let steps: [String]
    let actions: [ReadyAction]
    var id: String { key }
}

/// The checklist of one tool.
struct ReadyReport: Decodable {
    let id, name, summary: String
    let ready: Bool
    let items: [ReadyItem]
}

struct SetupState: Decodable {
    let laptop, tapOn: Bool
    let add: String
    let dockBackup, trackpadBackup, managedPath, busy: Bool
    let log: [String]
}

struct Language: Decodable, Identifiable {
    let code, name: String
    var id: String { code }
}

struct LanguageState: Decodable {
    let lang: String
    let languages: [Language]
}

/// A plugged-in device; `kind` drives the port test, `args` fill the label.
struct PortDevice: Decodable {
    let kind: String
    let args: [String]
}

/// Language-neutral text (see src/i18n.rs): the English source is the key, `{0}` the arguments.
func K(_ key: String, _ args: Any...) -> String { token(key, args) }
/// The same, translated into the current language.
func L(_ key: String, _ args: Any...) -> String { Core.render(token(key, args)) }
/// Translates tokens, leaving other text alone.
func R(_ text: String) -> String { Core.render(text) }

private func token(_ key: String, _ args: [Any]) -> String {
    "\u{1}" + key + args.map { "\u{2}\($0)" }.joined() + "\u{3}"
}

struct Progress: Decodable {
    let step, log: String
    let busy: Bool
}

/// Bridge to the Rust core; all machine checks run off the main UI thread.
enum Core {
    /// Simulated data mode (testing and screenshots only).
    static let fixture = ProcessInfo.processInfo.environment["KT_FIXTURE"] ?? ""

    static func raw(_ path: String, _ body: [String: Any] = [:]) -> Data {
        var body = body
        if !fixture.isEmpty { body["fixture"] = fixture }
        let json = (try? JSONSerialization.data(withJSONObject: body)).flatMap { String(data: $0, encoding: .utf8) } ?? "{}"
        guard let out = kt_call(path, json) else { return Data() }
        defer { kt_free(out) }
        return Data(String(cString: out).utf8)
    }

    private static let rendered = NSCache<NSString, NSString>()

    static func render(_ text: String) -> String {
        if !text.contains("\u{1}") { return text }
        if let hit = rendered.object(forKey: text as NSString) { return hit as String }
        let reply = (try? JSONSerialization.jsonObject(with: raw("render", ["text": text]))) as? [String: String]
        let out = reply?["text"] ?? ""
        rendered.setObject(out as NSString, forKey: text as NSString)
        return out
    }

    /// The current language and the choices; `set` switches and remembers it.
    static func language(set code: String = "") -> LanguageState? {
        let state = try? JSONDecoder().decode(LanguageState.self, from: raw("lang", ["set": code]))
        rendered.removeAllObjects()
        return state
    }

    static func call<T: Decodable>(_ type: T.Type, _ path: String, _ body: [String: Any] = [:], then: @escaping (T) -> Void) {
        DispatchQueue.global(qos: .userInitiated).async {
            guard let value = try? JSONDecoder().decode(T.self, from: raw(path, body)) else { return }
            DispatchQueue.main.async { then(value) }
        }
    }
}
