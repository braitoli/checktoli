//! Whether a command works in a new Terminal window, and the shell profile lines that make it so.
//! "The file exists" is not enough: the check runs the user's own login + interactive shell.
//! Every line Checktoli writes is enclosed in `# >>> checktoli >>>` ... `# <<< checktoli <<<`
//! markers so retries never duplicate lines and rollback never touches user-authored lines.
use crate::sys;
use std::collections::HashSet;
use std::fs;
use std::io::{Read, Write};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::time::{Duration, Instant};

const MARK: &str = "CHECKTOLI_OK:";
pub const START_MARK: &str = "# >>> checktoli >>>";
pub const END_MARK: &str = "# <<< checktoli <<<";

/// Terminal uses the login shell; anything that is not bash is treated as zsh (the macOS default).
fn login_shell() -> &'static str {
    if std::env::var("SHELL").is_ok_and(|s| s.ends_with("/bash")) { "/bin/bash" } else { "/bin/zsh" }
}

/// A command name that is safe to put into a shell script.
fn plain(name: &str) -> bool {
    !name.is_empty() && !name.starts_with('-') && name.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c))
}

/// Which of `names` a new Terminal window can run (programs, aliases and functions all count).
pub fn reachable(home: &Path, names: &[&str]) -> HashSet<String> {
    let script: String = names.iter().filter(|n| plain(n))
        .map(|n| format!("command -v {n} >/dev/null 2>&1 && printf '\\n{MARK}{n}\\n'\n")).collect();
    if script.is_empty() {
        return HashSet::new();
    }
    let shell = login_shell();
    let user = sys::stdout("/usr/bin/id", &["-un"], 10).unwrap_or_default().trim().to_string();
    let mut c = Command::new(shell);
    // A clean environment like the one Terminal starts from: our own PATH must not leak in.
    c.args(["-l", "-i", "-c", &script]).env_clear()
        .env("HOME", home).env("USER", &user).env("LOGNAME", &user).env("SHELL", shell).env("TERM", "dumb")
        .env("PATH", "/usr/bin:/bin:/usr/sbin:/sbin")
        .current_dir("/").stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null());
    // Its own session, so an interactive shell cannot grab a terminal and stop.
    unsafe { c.pre_exec(|| { libc::setsid(); Ok(()) }) };
    let Ok(mut child) = c.spawn() else { return HashSet::new() };
    let pipe = child.stdout.take();
    let (send, receive) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut out = Vec::new();
        if let Some(mut p) = pipe {
            let _ = p.read_to_end(&mut out);
        }
        let _ = send.send(out);
    });
    let end = Instant::now() + Duration::from_secs(30);
    while matches!(child.try_wait(), Ok(None)) && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(30));
    }
    // Also ends anything a profile left running, which would hold the output open.
    unsafe { libc::killpg(child.id() as i32, libc::SIGKILL) };
    let _ = child.wait();
    let out = receive.recv_timeout(Duration::from_secs(5)).unwrap_or_default();
    String::from_utf8_lossy(&out).lines().filter_map(|l| l.strip_prefix(MARK)).map(String::from).collect()
}

fn atomic_write(file: &Path, content: &str) -> std::io::Result<()> {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    if let Some(parent) = file.parent() {
        fs::create_dir_all(parent)?;
    }
    let perms = fs::metadata(file).ok().map(|m| m.permissions());
    let name = file.file_name().unwrap_or_default().to_string_lossy();
    let tmp = file.with_file_name(format!(".{name}.checktoli-{}-{}", std::process::id(), NEXT.fetch_add(1, Relaxed)));
    {
        let mut f = fs::File::create(&tmp)?;
        f.write_all(content.as_bytes())?;
        f.sync_all()?;
    }
    if let Some(p) = perms {
        let _ = fs::set_permissions(&tmp, p);
    }
    match fs::rename(&tmp, file) {
        Ok(()) => Ok(()),
        Err(e) => {
            let _ = fs::remove_file(&tmp);
            Err(e)
        }
    }
}

fn active_line_matches(existing: &str, target: &str) -> bool {
    let trimmed = existing.trim();
    if trimmed.starts_with('#') {
        return false;
    }
    if trimmed == target.trim() {
        return true;
    }
    // Also recognize custom or legacy `brew shellenv` lines (single or double quoted) for the same prefix.
    if let Some(shellenv) = target.strip_prefix("eval \"$(").and_then(|s| s.strip_suffix(")\"")) {
        if shellenv.ends_with("/bin/brew shellenv") && trimmed.contains(shellenv) {
            return true;
        }
    }
    false
}

/// Inserts `line` into Checktoli's managed block unless an active line already provides it.
/// Returns `Ok(true)` when the file was modified, `Ok(false)` when already present.
pub fn add_line(file: &Path, line: &str) -> std::io::Result<bool> {
    let old = match fs::read(file) {
        Ok(b) => String::from_utf8_lossy(&b).into_owned(),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(e),
    };
    if old.lines().any(|l| active_line_matches(l, line)) {
        return Ok(false);
    }
    let mut lines: Vec<String> = old.lines().map(String::from).collect();
    let block_end = lines.iter().position(|l| l.trim() == START_MARK).and_then(|s| {
        lines[s + 1..].iter().position(|l| l.trim() == END_MARK).map(|e| s + 1 + e)
    });
    let new_text = if let Some(end) = block_end {
        lines.insert(end, line.to_string());
        lines.join("\n") + "\n"
    } else {
        let gap = if old.is_empty() || old.ends_with('\n') { "" } else { "\n" };
        format!("{old}{gap}{START_MARK}\n{line}\n{END_MARK}\n")
    };
    atomic_write(file, &new_text)?;
    Ok(true)
}

/// Removes `line` from inside Checktoli's `# >>> checktoli >>>` ... `# <<< checktoli <<<` block only.
/// User lines outside the block are never touched. Empty marker blocks are cleaned up automatically.
pub fn remove_managed_line(file: &Path, line: &str) -> std::io::Result<bool> {
    let old = match fs::read(file) {
        Ok(b) => String::from_utf8_lossy(&b).into_owned(),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(e),
    };
    let src: Vec<&str> = old.lines().collect();
    let mut out: Vec<&str> = Vec::with_capacity(src.len());
    let mut changed = false;
    let mut i = 0;
    while i < src.len() {
        if src[i].trim() == START_MARK {
            if let Some(rel_end) = src[i + 1..].iter().position(|l| l.trim() == END_MARK) {
                let end = i + 1 + rel_end;
                let mut kept: Vec<&str> = Vec::new();
                for inner in &src[i + 1..end] {
                    if active_line_matches(inner, line) {
                        changed = true;
                    } else if !inner.trim().is_empty() {
                        kept.push(inner);
                    }
                }
                if !kept.is_empty() {
                    out.push(src[i]);
                    out.extend(kept);
                    out.push(src[end]);
                } else {
                    changed = true;
                }
                i = end + 1;
                continue;
            }
        }
        out.push(src[i]);
        i += 1;
    }
    if !changed {
        return Ok(false);
    }
    let new_text = if out.is_empty() {
        String::new()
    } else if old.ends_with('\n') {
        out.join("\n") + "\n"
    } else {
        out.join("\n")
    };
    atomic_write(file, &new_text)?;
    Ok(true)
}

/// Pure transformation removing all complete `# >>> checktoli >>>` ... `# <<< checktoli <<<` blocks.
pub fn strip_managed_blocks(content: &str) -> (String, bool) {
    let src: Vec<&str> = content.lines().collect();
    let mut out: Vec<&str> = Vec::with_capacity(src.len());
    let mut changed = false;
    let mut i = 0;
    while i < src.len() {
        if src[i].trim() == START_MARK {
            let next_end = src[i + 1..].iter().position(|l| l.trim() == END_MARK);
            let next_start = src[i + 1..].iter().position(|l| l.trim() == START_MARK);
            if let Some(rel_end) = next_end.filter(|e| next_start.is_none_or(|s| *e < s)) {
                changed = true;
                i = i + 1 + rel_end + 1;
                continue;
            }
        }
        out.push(src[i]);
        i += 1;
    }
    if !changed {
        return (content.to_string(), false);
    }
    let new_text = if out.is_empty() {
        String::new()
    } else if content.ends_with('\n') {
        out.join("\n") + "\n"
    } else {
        out.join("\n")
    };
    (new_text, true)
}

pub fn brew_shellenv_line(prefix: &Path) -> String {
    format!("eval \"$({}/bin/brew shellenv)\"", prefix.display())
}

/// The profile line that puts `dir` on PATH.
pub fn path_line(home: &Path, dir: &Path) -> String {
    if dir == Path::new("/opt/homebrew/bin") {
        return brew_shellenv_line(Path::new("/opt/homebrew"));
    }
    let shown = match dir.strip_prefix(home) {
        Ok(rest) => format!("$HOME/{}", rest.display()),
        Err(_) => dir.display().to_string(),
    };
    format!("export PATH=\"{shown}:$PATH\"")
}

/// Profile files to try, in order: the login file, then the one interactive shells read last.
fn profiles(home: &Path) -> [PathBuf; 2] {
    if login_shell() == "/bin/zsh" {
        return [home.join(".zprofile"), home.join(".zshrc")];
    }
    // Creating .bash_profile would hide an existing .profile.
    let login = [".bash_profile", ".bash_login", ".profile"].iter().map(|f| home.join(f)).find(|p| p.exists()).unwrap_or_else(|| home.join(".bash_profile"));
    [login, home.join(".bashrc")]
}

/// Every standard shell profile Checktoli may inspect when checking or revoking managed PATH entries.
pub fn candidate_profiles(home: &Path) -> [PathBuf; 6] {
    [".zprofile", ".zshrc", ".bash_profile", ".bash_login", ".profile", ".bashrc"].map(|f| home.join(f))
}

pub fn has_managed_entries(home: &Path) -> bool {
    candidate_profiles(home).iter().any(|f| {
        fs::read_to_string(f).is_ok_and(|s| strip_managed_blocks(&s).1)
    })
}

/// Removes all Checktoli-managed PATH blocks across the user's shell profile files.
pub fn revoke_all(home: &Path) -> std::io::Result<Vec<PathBuf>> {
    let mut touched = Vec::new();
    for file in candidate_profiles(home) {
        let Ok(old) = fs::read_to_string(&file) else { continue };
        let (cleaned, changed) = strip_managed_blocks(&old);
        if changed {
            atomic_write(&file, &cleaned)?;
            touched.push(file);
        }
    }
    Ok(touched)
}

/// Removes Checktoli's managed PATH entry for `dir` across all shell profiles.
pub fn remove_dir(home: &Path, dir: &Path) -> std::io::Result<bool> {
    let line = path_line(home, dir);
    let mut any = false;
    for file in candidate_profiles(home) {
        if remove_managed_line(&file, &line)? {
            any = true;
        }
    }
    Ok(any)
}

/// Ensures `brew shellenv` for `prefix` is registered inside Checktoli's managed block in the login profile.
pub fn ensure_brew_shellenv(home: &Path, prefix: &Path) -> std::io::Result<()> {
    if prefix.to_string_lossy().contains(['"', '$', '`', '\\', '\n']) {
        return Ok(());
    }
    add_line(&profiles(home)[0], &brew_shellenv_line(prefix))?;
    Ok(())
}

/// Makes `name`, installed in `dir`, work in a new Terminal window. True only after the shell confirms it.
pub fn ensure(home: &Path, name: &str, dir: &Path) -> std::io::Result<bool> {
    let found = || reachable(home, &[name]).contains(name);
    if found() {
        return Ok(true);
    }
    // A folder name with shell syntax in it is never written into a profile.
    if dir.to_string_lossy().contains(['"', '$', '`', '\\', '\n']) {
        return Ok(false);
    }
    let line = path_line(home, dir);
    let mut added_to = Vec::new();
    for file in profiles(home) {
        if add_line(&file, &line)? {
            added_to.push(file);
        }
        if found() {
            return Ok(true);
        }
    }
    // Roll back ineffective profile edits so failed attempts never leave stale PATH entries behind.
    for file in added_to {
        let _ = remove_managed_line(&file, &line);
    }
    Ok(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_command_is_reachable_only_after_its_folder_is_registered() {
        let home = std::env::temp_dir().join(format!("kt-path-{}", std::process::id()));
        let bin = home.join(".local/bin");
        fs::create_dir_all(&bin).unwrap();
        let tool = bin.join("kt-only-here");
        fs::write(&tool, "#!/bin/sh\n").unwrap();
        fs::set_permissions(&tool, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        assert!(!reachable(&home, &["kt-only-here"]).contains("kt-only-here"));
        assert!(ensure(&home, "kt-only-here", &bin).unwrap());
        assert!(ensure(&home, "kt-only-here", &bin).unwrap());
        let written = profiles(&home).iter().map(|f| fs::read_to_string(f).unwrap_or_default()).collect::<String>();
        assert_eq!(written.matches("export PATH=\"$HOME/.local/bin:$PATH\"").count(), 1, "{written}");
        assert!(written.contains(START_MARK) && written.contains(END_MARK));
        assert!(!ensure(&home, "kt-nowhere", &bin).unwrap());
        // Failed ensure for `kt-nowhere` did not pollute the second profile file.
        let second = fs::read_to_string(&profiles(&home)[1]).unwrap_or_default();
        assert!(second.is_empty(), "{second}");
        assert!(has_managed_entries(&home));
        let revoked = revoke_all(&home).unwrap();
        assert_eq!(revoked.len(), 1);
        assert!(!has_managed_entries(&home));
        fs::remove_dir_all(home).unwrap();
    }

    #[test]
    fn lines_are_added_once_inside_markers_and_revocation_preserves_user_lines() {
        let file = std::env::temp_dir().join(format!("kt-line-{}", std::process::id()));
        fs::write(&file, "export A=1\n# user custom comment\nexport USER_PATH=\"/custom:$PATH\"").unwrap();
        for _ in 0..3 {
            add_line(&file, "export B=2").unwrap();
            add_line(&file, "export C=3").unwrap();
            // Already present as a user line: never duplicated inside markers.
            assert!(!add_line(&file, "export A=1").unwrap());
        }
        let with_markers = fs::read_to_string(&file).unwrap();
        assert_eq!(
            with_markers,
            format!("export A=1\n# user custom comment\nexport USER_PATH=\"/custom:$PATH\"\n{START_MARK}\nexport B=2\nexport C=3\n{END_MARK}\n")
        );
        // Removing one managed line keeps the other; removing the last drops the markers cleanly.
        assert!(remove_managed_line(&file, "export B=2").unwrap());
        assert!(!remove_managed_line(&file, "export A=1").unwrap());
        assert!(remove_managed_line(&file, "export C=3").unwrap());
        assert_eq!(
            fs::read_to_string(&file).unwrap(),
            "export A=1\n# user custom comment\nexport USER_PATH=\"/custom:$PATH\"\n"
        );
        fs::remove_file(file).unwrap();
        assert!(!plain("a;rm") && !plain("-x") && plain("ego-browser"));
    }

    #[test]
    fn malformed_unclosed_start_marker_never_eats_user_lines() {
        let content = format!("export BEFORE=1\n{START_MARK}\nexport USER_AFTER=2\n");
        let (cleaned, changed) = strip_managed_blocks(&content);
        assert!(!changed);
        assert_eq!(cleaned, content);
    }
}
