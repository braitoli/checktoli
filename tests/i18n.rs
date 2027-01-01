//! Every user-facing text must exist in all ten languages.
use checktoli::i18n::{self, LANGUAGES, PSEUDO};
use checktoli::{collect::Expect, fixtures, session::Session, tools};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

/// Source files with their comments and Rust test modules removed.
fn sources(dir: &str, ext: &str) -> Vec<(String, String)> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join(dir);
    let mut out: Vec<(String, String)> = std::fs::read_dir(root).unwrap().flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == ext))
        .map(|e| {
            let text = std::fs::read_to_string(e.path()).unwrap();
            let text = if ext == "rs" { text.split("\n#[cfg(test)]").next().unwrap().to_string() } else { text };
            (e.file_name().to_string_lossy().into_owned(), text.lines().map(uncomment).collect::<Vec<_>>().join("\n"))
        })
        .collect();
    out.sort();
    out
}

fn uncomment(line: &str) -> &str {
    let (mut quoted, mut escaped, mut slash) = (false, false, None);
    for (i, c) in line.char_indices() {
        match c {
            _ if escaped => escaped = false,
            '\\' => escaped = true,
            '"' => quoted = !quoted,
            '/' if !quoted && slash == Some(i.wrapping_sub(1)) => return &line[..i - 1],
            '/' => slash = Some(i),
            _ => {}
        }
    }
    line
}

/// The string literal starting `text`, unescaped.
fn literal(text: &str) -> Option<String> {
    let mut chars = text.trim_start().strip_prefix('"')?.chars();
    let mut out = String::new();
    loop {
        match chars.next()? {
            '"' => return Some(out),
            '\\' => out.push(match chars.next()? {
                'n' => '\n',
                '(' => '\u{4}',
                c => c,
            }),
            c => out.push(c),
        }
    }
}

/// Literals passed to any of `calls`, e.g. `t(` but not `split(`.
fn arguments(text: &str, calls: &[&str]) -> Vec<String> {
    let mut out = Vec::new();
    for call in calls {
        for (at, _) in text.match_indices(call) {
            if !text[..at].chars().next_back().is_some_and(|c| c.is_alphanumeric() || c == '_') {
                out.extend(literal(&text[at + call.len()..]));
            }
        }
    }
    out
}

/// Drops Swift `\(...)` parts, including nested parentheses.
fn without_interpolations(s: &str) -> String {
    let (mut out, mut depth, chars) = (String::new(), 0, s.chars());
    for c in chars {
        match c {
            '(' if depth > 0 => depth += 1,
            ')' if depth > 0 => depth -= 1,
            _ if depth > 0 => {}
            // `literal` marks `\(` with this character.
            '\u{4}' => depth = 1,
            c => out.push(c),
        }
    }
    out
}

fn source_keys() -> BTreeSet<String> {
    let mut keys = BTreeSet::new();
    for (_, text) in sources("src", "rs") {
        keys.extend(arguments(&text, &["t(", "tr!(", "k!("]));
    }
    for (_, text) in sources("app", "swift") {
        keys.extend(arguments(&text, &["L(", "K("]));
    }
    keys.extend(tools::packs().into_iter().flat_map(|p| p.tools).filter_map(|t| t.note));
    keys
}

fn placeholders(s: &str) -> BTreeSet<&str> {
    s.split('{').skip(1).filter_map(|p| p.split_once('}')).map(|(n, _)| n).filter(|n| n.parse::<usize>().is_ok()).collect()
}

#[test]
fn every_language_has_exactly_the_keys_the_code_uses() {
    let keys = source_keys();
    assert!(keys.len() > 300, "the scanner found only {} keys", keys.len());
    let mut problems = Vec::new();
    for (lang, _) in LANGUAGES.iter().skip(1) {
        let catalog = i18n::catalog(lang).unwrap();
        problems.extend(keys.iter().filter(|k| !catalog.contains_key(*k)).map(|k| format!("{lang} missing: {k}")));
        for (key, value) in catalog {
            if !keys.contains(key) {
                problems.push(format!("{lang} unused: {key}"));
            } else if value.trim().is_empty() || placeholders(key) != placeholders(value) {
                problems.push(format!("{lang} empty or wrong placeholders: {key} => {value}"));
            }
        }
    }
    assert!(problems.is_empty(), "{} problems\n{}", problems.len(), problems.join("\n"));
}

/// Words some languages share with English.
const SAME: &[&str] = &[
    "Brazil", "Camera", "Canada", "Ethernet (LAN)", "Europe", "France", "India", "Indonesia", "Mexico", "Philippines", "Singapore",
    "Micro", "Microphone", "SSD", "Serial", "Trackpad", "Wi-Fi and Bluetooth", "OK TO BUY", "USB-A port",
    "Force click", "Test", "Pack", "Fan", "Status", "Stop", "Language", "Result", "Installation", "Installer", "Setup", "Code", "Usage", "Hong Kong / Macao",
];

#[test]
fn translations_are_not_left_in_english() {
    let mut copies: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for (lang, _) in LANGUAGES.iter().skip(1) {
        for (key, value) in i18n::catalog(lang).unwrap() {
            // Two words or more of prose should never be identical.
            if key == value && !SAME.contains(&key.as_str()) && key.chars().any(char::is_alphabetic) {
                copies.entry(key).or_default().push(lang);
            }
        }
    }
    let prose: Vec<_> = copies.iter().filter(|(k, _)| k.split_whitespace().filter(|w| w.len() > 3 && w.chars().all(char::is_alphabetic)).count() >= 2).collect();
    assert!(prose.is_empty(), "{prose:#?}");
}

#[test]
fn no_vietnamese_is_left_in_the_code() {
    let vietnamese = |c: char| "ăâđêôơưàảãáạằẳẵắặầẩẫấậèẻẽéẹềểễếệìỉĩíịòỏõóọồổỗốộờởỡớợùủũúụừửữứựỳỷỹýỵ".contains(c.to_lowercase().next().unwrap());
    let mut found = Vec::new();
    for (name, text) in sources("src", "rs").into_iter().chain(sources("app", "swift")) {
        // l10n.rs reads localized macOS output and old reports; i18n.rs names each language natively.
        if name != "l10n.rs" {
            found.extend(text.lines().filter(|l| l.chars().any(vietnamese) && !(name == "i18n.rs" && (l.contains("Tiếng Việt") || l.contains("Português")))).map(|l| format!("{name}: {}", l.trim())));
        }
    }
    assert!(found.is_empty(), "{found:#?}");
}

#[test]
fn the_interface_has_no_unwrapped_labels() {
    const NAMES: &[&str] = &["Checktoli", "RAM (GB)", "RAM", "Chip", "HDMI", "MM/YYYY", "Touch ID"];
    let mut found = Vec::new();
    for (name, text) in sources("app", "swift") {
        for lit in arguments(&text, &["Text(", "Button(", "Label(", "Toggle(", "Picker(", "Menu(", "help(", "TextField(", "field("]) {
            // Ignore interpolations: only fixed words matter.
            let fixed = without_interpolations(&lit);
            if fixed.chars().filter(|c| c.is_alphabetic()).count() > 1 && !NAMES.contains(&lit.as_str()) {
                found.push(format!("{name}: {lit}"));
            }
        }
    }
    assert!(found.is_empty(), "{found:#?}");
}

/// Renders every report with translatable text removed: any words left over are hardware data.
#[test]
fn reports_contain_no_unmarked_prose() {
    const DATA: &[&str] = &[
        "Mac", "MacBook", "Air", "Pro", "mini", "iMac", "Studio", "Apple", "Intel", "Core", "Quad", "Xeon", "Neo", "Max", "Ultra", "macOS", "RAM", "GB", "GHz",
        "Secure", "Boot", "System", "Integrity", "Protection", "Signed", "Volume", "SMART", "Verified", "Gatekeeper", "Wi", "Fi", "Bluetooth", "Touch", "ID",
        "Kernel", "panic", "GPU", "restart", "Diagnostics", "Activation", "Lock", "Model", "MacMini", "SAMPLE", "DEP", "MDM", "No", "SSD", "HDMI", "Force", "click",
        "Chip", "Good", "Normal", "Full", "Security", "Enabled", "Disabled", "Yes", "amfi", "nvram", "Fusion", "Drive", "unknown", "AIR", "MINI", "STUDIO", "IMAC", "INTEL", "HDD", "UNKNOWN", "Fair", "Service", "Recommended",
        // Model names from the fixtures.
        "Dual", "Early", "Late", "Mid", "inch", "MacBookAir", "MacBookPro", "Thunderbolt", "with", "and",
    ];
    let mut words = BTreeSet::new();
    for name in fixtures::NAMES {
        for new_mac in ["", "1"] {
            let expect = Expect { serial: "1".into(), ram: "1".into(), ssd: "1".into(), chip: "M9".into(), made: "01/2025".into(), new_mac: new_mac.into() };
            let s = Session::from_raw(fixtures::raw(name).unwrap(), expect, Path::new("/nonexistent"));
            let text = s.markdown(PSEUDO);
            for w in text.split(|c: char| !c.is_alphabetic()).filter(|w| w.len() > 1 && !DATA.contains(w)) {
                words.insert(format!("{w} ({name})"));
            }
        }
    }
    assert!(words.is_empty(), "{words:#?}");
}

/// The strings macOS shows in its camera, microphone and Touch ID prompts.
#[test]
fn every_language_has_the_permission_prompts() {
    let plist = std::fs::read_to_string("scripts/Info.plist").unwrap();
    let keys: Vec<&str> = plist.split("<key>").filter_map(|p| p.split("</key>").next()).filter(|k| k.ends_with("UsageDescription")).collect();
    assert_eq!(keys.len(), 4);
    for lang in checktoli::i18n::LANGUAGES {
        let lang = lang.0;
        let text = std::fs::read_to_string(format!("scripts/lproj/{lang}.lproj/InfoPlist.strings")).unwrap();
        for key in &keys {
            assert!(text.contains(&format!("\"{key}\" = \"")), "{lang}: {key}");
        }
    }
}
