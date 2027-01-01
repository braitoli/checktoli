import AppKit
import Combine
import SwiftUI

final class AppDelegate: NSObject, NSApplicationDelegate, NSWindowDelegate {
    let model = Model()
    var window: NSWindow!
    private var languageWatch: AnyCancellable?

    func applicationDidFinishLaunching(_ note: Notification) {
        let env = ProcessInfo.processInfo.environment
        if let a = env["KT_APPEARANCE"] { NSApp.appearance = NSAppearance(named: a == "dark" ? .darkAqua : .aqua) }
        // Draws the menu now and again whenever the language changes.
        languageWatch = model.$lang.sink { [weak self] _ in DispatchQueue.main.async { self?.menu() } }
        window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 1080, height: 740),
                          styleMask: [.titled, .closable, .miniaturizable, .resizable, .fullSizeContentView],
                          backing: .buffered, defer: false)
        window.title = "Checktoli"
        window.contentView = NSHostingView(rootView: RootView().environmentObject(model))
        window.contentMinSize = NSSize(width: 900, height: 620)
        window.isReleasedWhenClosed = false
        window.delegate = self
        window.center()
        if env["KT_BACKGROUND"] == "1" {
            // Kiểm thử tự động: không giành bàn phím, không che cửa sổ của người đang dùng máy.
            window.orderBack(nil)
        } else {
            window.makeKeyAndOrderFront(nil)
            NSApp.activate(ignoringOtherApps: true)
        }
        model.autostart = env["KT_AUTOSTART"] == "1"
        model.detect()
        // Automated test hooks: open tools or accessories screen directly.
        if env["KT_SCREEN"] == "tools" { model.screen = .tools }
        if env["KT_SCREEN"] == "accessories" { model.screen = .accessories }
        // Test only: switch languages the way the picker does, one every 12 seconds ("vi,ja").
        for (i, code) in (env["KT_SET_LANG"] ?? "").split(separator: ",").enumerated() {
            DispatchQueue.main.asyncAfter(deadline: .now() + 12 * Double(i + 1)) { [weak self] in self?.model.setLanguage(String(code)) }
        }
        // Kiểm thử từ xa (không có quyền ghi màn hình): app tự vẽ cửa sổ của nó ra file PNG mỗi 3 giây.
        if let path = env["KT_SNAPSHOT"] {
            window.setContentSize(NSSize(width: 1080, height: Double(env["KT_HEIGHT"] ?? "") ?? 740))
            Timer.scheduledTimer(withTimeInterval: 3, repeats: true) { [weak self] _ in
                guard let view = (self?.window.attachedSheet ?? self?.window)?.contentView, let image = view.bitmapImageRepForCachingDisplay(in: view.bounds) else { return }
                view.cacheDisplay(in: view.bounds, to: image)
                try? image.representation(using: .png, properties: [:])?.write(to: URL(fileURLWithPath: path))
            }
        }
    }

    /// Không có menu Sửa thì ⌘V không dán được vào ô nhập.
    private func menu() {
        let main = NSMenu()
        func add(_ title: String, _ items: [(String, Selector, String)]) {
            let top = NSMenuItem()
            let sub = NSMenu(title: title)
            for (t, a, k) in items { sub.addItem(withTitle: t, action: a, keyEquivalent: k) }
            top.submenu = sub
            main.addItem(top)
        }
        add("Checktoli", [(L("Quit Checktoli"), #selector(NSApplication.terminate(_:)), "q")])
        add(L("Edit"), [(L("Cut"), #selector(NSText.cut(_:)), "x"), (L("Copy"), #selector(NSText.copy(_:)), "c"),
                        (L("Paste"), #selector(NSText.paste(_:)), "v"), (L("Select All"), #selector(NSText.selectAll(_:)), "a")])
        add(L("Window"), [(L("Minimize"), #selector(NSWindow.miniaturize(_:)), "m"), (L("Close"), #selector(NSWindow.performClose(_:)), "w")])
        add(L("Language"), model.languages.map { ($0.name, #selector(AppDelegate.pickLanguage(_:)), "") })
        for (item, language) in zip(main.items.last?.submenu?.items ?? [], model.languages) {
            item.target = self
            item.representedObject = language.code
            item.state = language.code == model.lang ? .on : .off
        }
        NSApp.mainMenu = main
    }

    @objc func pickLanguage(_ sender: NSMenuItem) {
        if let code = sender.representedObject as? String { model.setLanguage(code) }
    }

    func applicationShouldTerminateAfterLastWindowClosed(_ app: NSApplication) -> Bool { true }

    /// Lưu trạng thái và xóa dữ liệu app đã tạo trên máy người bán.
    func applicationWillTerminate(_ note: Notification) {
        _ = Core.raw("quit")
    }
}

@main
enum Main {
    static func main() {
        let app = NSApplication.shared
        let delegate = AppDelegate()
        app.delegate = delegate
        app.setActivationPolicy(.regular)
        app.run()
    }
}
