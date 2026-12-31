//! Whether a command works in a new Terminal window, and the shell profile lines that make it so.
//! "The file exists" is not enough: the check runs the user's own login + interactive shell.
use crate::sys;
use std::collections::HashSet;
use std::fs;
use std::io::Read;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const MARK: &str = "CHECKTOLI_OK:";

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

/// Appends `line` unless an active line already says it; the rest of the file is kept.
pub fn add_line(file: &Path, line: &str) -> std::io::Result<()> {
    let old = match fs::read(file) {
        Ok(b) => String::from_utf8_lossy(&b).into_owned(),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(e),
    };
    if old.lines().any(|l| l.trim() == line) {
        return Ok(());
    }
    let gap = if old.is_empty() || old.ends_with('\n') { "" } else { "\n" };
    let mut f = fs::OpenOptions::new().create(true).append(true).open(file)?;
    std::io::Write::write_all(&mut f, format!("{gap}{line}\n").as_bytes())
}

/// The profile line that puts `dir` on PATH.
fn path_line(home: &Path, dir: &Path) -> String {
    if dir == Path::new("/opt/homebrew/bin") {
        return "eval \"$(/opt/homebrew/bin/brew shellenv)\"".into();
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
    for file in profiles(home) {
        add_line(&file, &path_line(home, dir))?;
        if found() {
            return Ok(true);
        }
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
        assert!(!ensure(&home, "kt-nowhere", &bin).unwrap());
        fs::remove_dir_all(home).unwrap();
    }

    #[test]
    fn lines_are_added_once_and_nothing_is_lost() {
        let file = std::env::temp_dir().join(format!("kt-line-{}", std::process::id()));
        fs::write(&file, "export A=1").unwrap();
        for _ in 0..2 {
            add_line(&file, "export B=2").unwrap();
        }
        assert_eq!(fs::read_to_string(&file).unwrap(), "export A=1\nexport B=2\n");
        fs::remove_file(file).unwrap();
        assert!(!plain("a;rm") && !plain("-x") && plain("ego-browser"));
    }
}
