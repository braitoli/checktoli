//! Translations. Code never holds finished sentences: `t` / `tr!` return a language-neutral
//! token (the English source text plus arguments) that `render` turns into the chosen language
//! only where text leaves the core (screen, report, CLI). Stored results can therefore be shown
//! in any language at any time. A key missing from a catalog falls back to English.
//!
//! Token: `\x01 key (\x02 argument)* \x03`. Arguments may contain tokens. Swift builds the same
//! tokens (`K(...)`) for the values it sends back.
use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::sync::OnceLock;

/// Code and native name. The first one is the default and the source language.
pub const LANGUAGES: [(&str, &str); 10] = [
    ("en", "English"),
    ("vi", "Tiếng Việt"),
    ("zh-Hans", "简体中文"),
    ("ja", "日本語"),
    ("ko", "한국어"),
    ("es", "Español"),
    ("fr", "Français"),
    ("de", "Deutsch"),
    ("pt-BR", "Português (Brasil)"),
    ("th", "ไทย"),
];

const CATALOGS: [(&str, &str); 9] = [
    ("vi", include_str!("../locales/vi.json")),
    ("zh-Hans", include_str!("../locales/zh-Hans.json")),
    ("ja", include_str!("../locales/ja.json")),
    ("ko", include_str!("../locales/ko.json")),
    ("es", include_str!("../locales/es.json")),
    ("fr", include_str!("../locales/fr.json")),
    ("de", include_str!("../locales/de.json")),
    ("pt-BR", include_str!("../locales/pt-BR.json")),
    ("th", include_str!("../locales/th.json")),
];

/// Test language: drops all translatable text and keeps only the arguments, so whatever
/// words remain were never marked for translation.
pub const PSEUDO: &str = "pseudo";

static CURRENT: AtomicUsize = AtomicUsize::new(0);

pub fn lang() -> &'static str {
    LANGUAGES[CURRENT.load(Relaxed)].0
}

/// Matches "vi", "VI", "vi_VN", "zh-Hans-CN", "pt"... Returns false for an unsupported language.
pub fn set_lang(code: &str) -> bool {
    let code = code.replace('_', "-").to_lowercase();
    let primary = |c: &str| c.split('-').next().unwrap_or_default().to_lowercase();
    let found = LANGUAGES.iter().position(|(c, _)| c.to_lowercase() == code)
        .or_else(|| LANGUAGES.iter().position(|(c, _)| primary(c) == primary(&code)));
    if let Some(i) = found {
        CURRENT.store(i, Relaxed);
    }
    found.is_some()
}

pub fn catalog(lang: &str) -> Option<&'static HashMap<String, String>> {
    static ALL: OnceLock<HashMap<&str, HashMap<String, String>>> = OnceLock::new();
    ALL.get_or_init(|| CATALOGS.iter().map(|(code, json)| (*code, serde_json::from_str(json).unwrap_or_default())).collect()).get(lang)
}

pub fn token(key: &str, args: Vec<String>) -> String {
    let mut s = format!("\x01{key}");
    for a in args {
        s.push('\x02');
        s.push_str(&a);
    }
    s.push('\x03');
    s
}

/// Text with no arguments.
pub fn t(key: &str) -> String {
    token(key, Vec::new())
}

/// Text with arguments, placed by `{0}`, `{1}`... so that translations may reorder them.
#[macro_export]
macro_rules! tr {
    ($key:literal $(, $arg:expr)+ $(,)?) => {
        $crate::i18n::token($key, vec![$($arg.to_string()),+])
    };
}

/// Marks a constant for translation where a function cannot be called; pass it to `t` when used.
#[macro_export]
macro_rules! k {
    ($key:literal) => {
        $key
    };
}

pub fn render(text: &str, lang: &str) -> String {
    if !text.contains('\x01') {
        return text.to_string();
    }
    let mut out = String::new();
    let mut rest = text;
    while let Some(start) = rest.find('\x01') {
        out.push_str(&rest[..start]);
        let body = &rest[start + 1..];
        // Find the matching end, splitting key and arguments at this nesting level only.
        let (mut depth, mut cuts, mut end) = (0, Vec::new(), None);
        for (i, c) in body.char_indices() {
            match c {
                '\x01' => depth += 1,
                '\x02' if depth == 0 => cuts.push(i),
                '\x03' if depth == 0 => {
                    end = Some(i);
                    break;
                }
                '\x03' => depth -= 1,
                _ => {}
            }
        }
        // A token cut short (e.g. truncated log output) is dropped rather than shown raw.
        let Some(end) = end else { return out };
        let key = &body[..cuts.first().copied().unwrap_or(end)];
        let args: Vec<String> = cuts.iter().enumerate()
            .map(|(n, at)| render(&body[at + 1..cuts.get(n + 1).copied().unwrap_or(end)], lang))
            .collect();
        out.push_str(&fill(key, &args, lang));
        rest = &body[end + 1..];
    }
    out.push_str(rest);
    out
}

fn fill(key: &str, args: &[String], lang: &str) -> String {
    if lang == PSEUDO {
        return args.join(" ");
    }
    let template = catalog(lang).and_then(|c| c.get(key)).map_or(key, String::as_str);
    let mut out = String::new();
    let mut rest = template;
    while let Some(open) = rest.find('{') {
        out.push_str(&rest[..open]);
        let after = &rest[open + 1..];
        let arg = after.find('}').and_then(|close| Some((close, args.get(after[..close].parse::<usize>().ok()?)?)));
        match arg {
            Some((close, value)) => {
                out.push_str(value);
                rest = &after[close + 1..];
            }
            None => {
                out.push('{');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

/// Renders every string in a JSON value in place.
pub fn render_json(v: &mut serde_json::Value, lang: &str) {
    match v {
        serde_json::Value::String(s) if s.contains('\x01') => *s = render(s, lang),
        serde_json::Value::Array(a) => a.iter_mut().for_each(|v| render_json(v, lang)),
        serde_json::Value::Object(o) => o.values_mut().for_each(|v| render_json(v, lang)),
        _ => {}
    }
}
