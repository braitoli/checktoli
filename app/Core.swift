import Foundation

struct Item: Decodable, Identifiable {
    let id, group, title, status, label, value, note: String
    let critical, manual: Bool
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
    var busy: Bool?
    var log: String?
    var dir: String?
}

struct Detected: Decodable {
    let family, generation, model, chip, ram, serial, os: String
    let diskGb: Int?
    /// Thông tin tin rao đã nhập lần trước cho máy này
    let saved: [String: String]
}

struct PackRef: Decodable, Identifiable {
    let id, name: String
}

struct ToolItem: Decodable, Identifiable {
    let id, name, state, version, detail: String
    let appStore: Bool
    let phase, message, note: String?
}

struct ToolState: Decodable {
    let packs: [PackRef]
    let pack: String
    let tools: [ToolItem]
    let appStore: String
    let busy: Bool
}

struct Progress: Decodable {
    let step, log: String
    let busy: Bool
}

/// Gọi lõi Rust. Mọi lệnh đọc máy đều chạy ngoài luồng giao diện.
enum Core {
    /// Chế độ dữ liệu giả lập (chỉ để kiểm thử và chụp màn hình).
    static let fixture = ProcessInfo.processInfo.environment["KT_FIXTURE"] ?? ""

    static func raw(_ path: String, _ body: [String: Any] = [:]) -> Data {
        var body = body
        if !fixture.isEmpty { body["fixture"] = fixture }
        let json = (try? JSONSerialization.data(withJSONObject: body)).flatMap { String(data: $0, encoding: .utf8) } ?? "{}"
        guard let out = kt_call(path, json) else { return Data() }
        defer { kt_free(out) }
        return Data(String(cString: out).utf8)
    }

    static func call<T: Decodable>(_ type: T.Type, _ path: String, _ body: [String: Any] = [:], then: @escaping (T) -> Void) {
        DispatchQueue.global(qos: .userInitiated).async {
            guard let value = try? JSONDecoder().decode(T.self, from: raw(path, body)) else { return }
            DispatchQueue.main.async { then(value) }
        }
    }
}
