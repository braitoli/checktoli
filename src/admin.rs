//! The administrator password for install and uninstall runs. It lives only in memory: it is never
//! written to disk or a log and never appears in a command line or environment variable. `sudo`
//! gets it through an askpass helper that reads it from a private socket served by this process.
use crate::sys;
use std::io::{self, BufRead, Read, Write};
use std::net::Shutdown;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
use std::os::unix::io::AsRawFd;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// How long a verified password stays reusable in memory for retries in the same session.
pub const ADMIN_TTL: Duration = Duration::from_secs(15 * 60);
/// Maximum wrong attempts per password dialog before stopping further `sudo` calls (avoids PAM lockout).
pub const MAX_WRONG_ATTEMPTS: u32 = 3;

static ACTIVE_DIRS: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

/// Wiped from memory when dropped.
pub struct Secret(Vec<u8>);

impl Secret {
    pub fn new(text: String) -> Secret {
        // Clipboard paste can include a trailing newline, whereas macOS passwords never contain
        // CR/LF (and sudo -S/-A delimit on LF). Spaces at either end are valid and preserved.
        let clean = text.trim_end_matches(['\r', '\n']).as_bytes().to_vec();
        let mut raw = text.into_bytes();
        for b in raw.iter_mut() {
            unsafe { std::ptr::write_volatile(b, 0) };
        }
        Secret(clean)
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Scrubs any accidental occurrence of this secret from captured command output or logs.
    pub fn redact(&self, text: &str) -> String {
        let Ok(s) = std::str::from_utf8(&self.0) else {
            return text.to_string();
        };
        if s.is_empty() || !text.contains(s) {
            return text.to_string();
        }
        text.replace(s, "[REDACTED]")
    }
}

impl Drop for Secret {
    fn drop(&mut self) {
        for b in self.0.iter_mut() {
            unsafe { std::ptr::write_volatile(b, 0) };
        }
    }
}

/// Holds a verified password in memory with TTL, live re-verification on retry, and attempt capping.
#[derive(Default)]
pub struct SessionAdmin {
    held: Option<(Arc<Secret>, Instant)>,
    wrong: u32,
}

impl SessionAdmin {
    pub fn begin_prompt(&mut self) {
        self.wrong = 0;
    }

    pub fn wrong_attempts(&self) -> u32 {
        self.wrong
    }

    pub fn invalidate(&mut self) {
        self.held = None;
        self.wrong = 0;
    }

    /// Verifies and stores a newly entered password. Stops invoking `verify_fn` once capped.
    /// Returns `(ok, wrong_count, locked)`.
    pub fn submit_with(&mut self, secret: Secret, verify_fn: impl FnOnce(&Secret) -> bool) -> (bool, u32, bool) {
        if self.wrong >= MAX_WRONG_ATTEMPTS {
            return (false, self.wrong, true);
        }
        if !secret.is_empty() && verify_fn(&secret) {
            self.held = Some((Arc::new(secret), Instant::now()));
            self.wrong = 0;
            (true, 0, false)
        } else {
            self.wrong += 1;
            (false, self.wrong, self.wrong >= MAX_WRONG_ATTEMPTS)
        }
    }

    /// Returns the held password if still within `ttl` and still accepted by `verify_fn`.
    /// Skips re-spawning `sudo` when verified within the last 5 seconds (immediate post-sheet start).
    pub fn usable_with(&mut self, ttl: Duration, verify_fn: impl FnOnce(&Secret) -> bool) -> Option<Arc<Secret>> {
        let (secret, at) = self.held.as_ref()?;
        let age = at.elapsed();
        if age >= ttl {
            self.held = None;
            return None;
        }
        if age >= Duration::from_secs(5) && !verify_fn(secret) {
            self.held = None;
            return None;
        }
        Some(secret.clone())
    }
}

/// True when `pid` still exists in the kernel process table.
pub fn pid_alive(pid: u32) -> bool {
    if pid == 0 {
        return true;
    }
    let r = unsafe { libc::kill(pid as i32, 0) };
    r == 0 || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
}

/// Immediately removes every askpass socket and directory created by this process.
pub fn cleanup_all() {
    if let Ok(mut list) = ACTIVE_DIRS.lock() {
        for dir in list.drain(..) {
            let _ = std::fs::remove_dir_all(dir);
        }
    }
}

/// Cleans leftover `kt-ask-<dead_pid>-*` folders owned by this user after a previous hard crash.
pub fn sweep_stale() {
    let uid = unsafe { libc::geteuid() };
    let me = std::process::id();
    for base in [std::env::temp_dir(), PathBuf::from("/tmp")] {
        for entry in std::fs::read_dir(&base).into_iter().flatten().flatten() {
            let name = entry.file_name();
            let Some(rest) = name.to_str().and_then(|s| s.strip_prefix("kt-ask-")) else {
                continue;
            };
            let Some(pid) = rest.split('-').next().and_then(|p| p.parse::<u32>().ok()) else {
                continue;
            };
            if pid == me || pid_alive(pid) {
                continue;
            }
            if entry.path().symlink_metadata().is_ok_and(|m| m.uid() == uid && m.is_dir()) {
                let _ = std::fs::remove_dir_all(entry.path());
            }
        }
    }
}

/// Only members of the admin group can use sudo at all.
pub fn is_admin() -> bool {
    sys::stdout("/usr/bin/id", &["-Gn"], 10).is_some_and(|g| g.split_whitespace().any(|x| x == "admin"))
}

/// Asks sudo itself, over stdin. `-k` ignores any remembered approval, so a wrong password fails.
pub fn verify(secret: &Secret) -> bool {
    if secret.is_empty() {
        return false;
    }
    let Ok(mut child) = Command::new("/usr/bin/sudo")
        .args(["-k", "-S", "-p", "", "-v"])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
    else {
        return false;
    };
    if let Some(mut pipe) = child.stdin.take() {
        let _ = pipe.write_all(&secret.0).and_then(|()| pipe.write_all(b"\n")).and_then(|()| pipe.flush());
    }
    let end = Instant::now() + Duration::from_secs(30);
    loop {
        match child.try_wait() {
            Ok(Some(s)) => return s.success(),
            Ok(None) if Instant::now() < end => std::thread::sleep(Duration::from_millis(30)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return false;
            }
        }
    }
}

fn socket_base(preferred: &Path) -> PathBuf {
    // Unix domain sockets on macOS must fit in 104 bytes (`sun_path`). Fall back to `/tmp` if `$TMPDIR` is too deep.
    let probe = preferred.join("kt-ask-9999999-9999/s");
    if preferred.is_dir() && probe.as_os_str().len() <= 96 {
        preferred.to_path_buf()
    } else {
        PathBuf::from("/tmp")
    }
}

fn shell_single_quote(path: &Path) -> String {
    format!("'{}'", path.display().to_string().replace('\'', "'\\''"))
}

/// Serves the password to the helper for as long as it is alive.
pub struct Askpass {
    dir: PathBuf,
    stop: Arc<AtomicBool>,
}

impl Askpass {
    pub fn start(secret: Arc<Secret>) -> std::io::Result<Askpass> {
        Self::start_in(secret, &std::env::temp_dir())
    }

    pub fn start_in(secret: Arc<Secret>, preferred_base: &Path) -> std::io::Result<Askpass> {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let base = socket_base(preferred_base);
        let dir = loop {
            let candidate = base.join(format!("kt-ask-{}-{}", std::process::id(), NEXT.fetch_add(1, Relaxed)));
            match std::fs::DirBuilder::new().mode(0o700).create(&candidate) {
                Ok(()) => break candidate,
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e),
            }
        };
        let socket = dir.join("s");
        let listener = match UnixListener::bind(&socket) {
            Ok(l) => l,
            Err(e) => {
                let _ = std::fs::remove_dir_all(&dir);
                return Err(e);
            }
        };
        let _ = std::fs::set_permissions(&socket, std::fs::Permissions::from_mode(0o600));
        let script = dir.join("askpass");
        let body = format!("#!/bin/sh\nexec /usr/bin/nc -U {} </dev/null\n", shell_single_quote(&socket));
        if let Err(e) = std::fs::write(&script, body)
            .and_then(|()| std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o700)))
        {
            let _ = std::fs::remove_dir_all(&dir);
            return Err(e);
        }
        if let Ok(mut list) = ACTIVE_DIRS.lock() {
            list.push(dir.clone());
        }
        let stop = Arc::new(AtomicBool::new(false));
        let stopped = stop.clone();
        std::thread::spawn(move || {
            for connection in listener.incoming() {
                if stopped.load(Relaxed) {
                    break;
                }
                if let Ok(mut c) = connection {
                    let _ = c.write_all(&secret.0).and_then(|()| c.write_all(b"\n")).and_then(|()| c.flush());
                    let _ = c.shutdown(Shutdown::Write);
                }
            }
        });
        Ok(Askpass { dir, stop })
    }

    /// The program to name in SUDO_ASKPASS.
    pub fn program(&self) -> PathBuf {
        self.dir.join("askpass")
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }
}

/// Reads a single-line secret from any buffered reader without leaving trailing CR/LF.
pub fn read_secret_from_reader<R: BufRead>(reader: &mut R) -> io::Result<Secret> {
    let mut line = String::new();
    reader.read_line(&mut line)?;
    Ok(Secret::new(line))
}

/// Reads a single-line secret from an open file descriptor (e.g. `--sudo-pass-fd 3`) without closing it.
pub fn read_secret_from_fd(fd: i32) -> io::Result<Secret> {
    if fd < 0 || unsafe { libc::fcntl(fd, libc::F_GETFD) } == -1 {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, format!("invalid file descriptor: {fd}")));
    }
    let mut buf = Vec::with_capacity(64);
    let mut byte = [0u8; 1];
    while buf.len() < 4096 {
        let n = unsafe { libc::read(fd, byte.as_mut_ptr() as *mut libc::c_void, 1) };
        if n < 0 {
            let err = io::Error::last_os_error();
            if err.kind() == io::ErrorKind::Interrupted {
                continue;
            }
            for b in &mut buf {
                unsafe { std::ptr::write_volatile(b, 0) };
            }
            return Err(err);
        }
        if n == 0 || byte[0] == b'\n' {
            break;
        }
        buf.push(byte[0]);
    }
    let text = String::from_utf8(buf).map_err(|e| {
        let mut raw = e.into_bytes();
        for b in &mut raw {
            unsafe { std::ptr::write_volatile(b, 0) };
        }
        io::Error::new(io::ErrorKind::InvalidData, "password is not valid UTF-8")
    })?;
    Ok(Secret::new(text))
}

/// Reads a single-line secret from a file path (e.g. `CHECKTOLI_ADMIN_PASS_FILE`).
pub fn read_secret_from_file(path: &Path) -> io::Result<Secret> {
    let f = std::fs::File::open(path)?;
    let mut reader = io::BufReader::new(f);
    read_secret_from_reader(&mut reader)
}

struct TermiosGuard {
    fd: i32,
    saved: libc::termios,
}

impl Drop for TermiosGuard {
    fn drop(&mut self) {
        unsafe { libc::tcsetattr(self.fd, libc::TCSANOW, &self.saved) };
    }
}

/// Prompts for a password on `/dev/tty` with terminal echo disabled, restoring echo unconditionally on exit.
pub fn prompt_secret_tty(prompt: &str) -> io::Result<Secret> {
    let tty = std::fs::OpenOptions::new().read(true).write(true).open("/dev/tty")?;
    let fd = tty.as_raw_fd();
    let mut saved: libc::termios = unsafe { std::mem::zeroed() };
    if unsafe { libc::tcgetattr(fd, &mut saved) } != 0 {
        return Err(io::Error::last_os_error());
    }
    let mut no_echo = saved;
    no_echo.c_lflag &= !libc::ECHO;
    if unsafe { libc::tcsetattr(fd, libc::TCSANOW, &no_echo) } != 0 {
        return Err(io::Error::last_os_error());
    }
    let _guard = TermiosGuard { fd, saved };
    let mut writer = tty.try_clone()?;
    writer.write_all(prompt.as_bytes())?;
    writer.flush()?;
    let mut reader = io::BufReader::new(tty);
    let res = read_secret_from_reader(&mut reader);
    let _ = writer.write_all(b"\n");
    let _ = writer.flush();
    res
}

/// Runs a bounded read-only command via `sudo -A` using Checktoli's private Askpass socket.
pub fn run_sudo_capture(secret: &Arc<Secret>, prog: &str, args: &[&str], secs: u64) -> Option<sys::Out> {
    let askpass = Askpass::start(secret.clone()).ok()?;
    let mut child = Command::new("/usr/bin/sudo")
        .arg("-A")
        .arg(prog)
        .args(args)
        .env("SUDO_ASKPASS", askpass.program())
        .env("LC_ALL", "C")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let pipe = child.stdout.take();
    let reader = std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(mut r) = pipe {
            let _ = r.read_to_end(&mut buf);
        }
        String::from_utf8_lossy(&buf).into_owned()
    });
    let end = Instant::now() + Duration::from_secs(secs);
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break s,
            Ok(None) if Instant::now() < end => std::thread::sleep(Duration::from_millis(30)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    };
    let stdout = secret.redact(&reader.join().unwrap_or_default());
    Some(sys::Out { ok: status.success(), stdout })
}

impl Drop for Askpass {
    fn drop(&mut self) {
        self.stop.store(true, Relaxed);
        // Wakes the accept loop so it ends and releases the password.
        let _ = UnixStream::connect(self.dir.join("s"));
        if let Ok(mut list) = ACTIVE_DIRS.lock() {
            list.retain(|d| d != &self.dir);
        }
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_helper_hands_over_the_password_every_time_and_leaves_nothing() {
        let ask = Askpass::start(Arc::new(Secret::new("s3cret pass'word".into()))).unwrap();
        for _ in 0..3 {
            let out = Command::new(ask.program()).output().unwrap();
            assert_eq!(String::from_utf8_lossy(&out.stdout), "s3cret pass'word\n");
        }
        for f in std::fs::read_dir(ask.dir()).unwrap().flatten() {
            assert!(!std::fs::read(f.path()).unwrap_or_default().windows(6).any(|w| w == b"s3cret"), "password on disk");
        }
        let dir = ask.dir().to_path_buf();
        drop(ask);
        assert!(!dir.exists());
    }

    #[test]
    fn special_characters_long_tmpdir_and_redaction_stay_exact_and_safe() {
        // Leading dash, spaces at both ends, single/double quotes, backslashes, $, backticks, Unicode, trailing paste newline.
        let tricky = "  -p'a\"s\\s$HOME`id`TiếngViệt🔒  ";
        let secret = Arc::new(Secret::new(format!("{tricky}\r\n")));
        assert_eq!(secret.redact(&format!("err: {tricky} failed")), "err: [REDACTED] failed");

        // Deep base folder with a single quote that exceeds 104 bytes falls back safely; short base with a quote escapes cleanly.
        let deep = std::env::temp_dir().join("a".repeat(120));
        let ask_deep = Askpass::start_in(secret.clone(), &deep).unwrap();
        assert_eq!(ask_deep.dir().parent().unwrap(), Path::new("/tmp"));
        let out = Command::new(ask_deep.program()).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&out.stdout), format!("{tricky}\n"));
        drop(ask_deep);

        let quoted_base = PathBuf::from("/tmp").join(format!("kt'q-{}", std::process::id()));
        std::fs::create_dir_all(&quoted_base).unwrap();
        let ask_q = Askpass::start_in(secret, &quoted_base).unwrap();
        let out_q = Command::new(ask_q.program()).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&out_q.stdout), format!("{tricky}\n"));
        let ask_q_dir = ask_q.dir().to_path_buf();
        drop(ask_q);
        assert!(!ask_q_dir.exists());
        std::fs::remove_dir_all(quoted_base).unwrap();
    }

    #[test]
    fn session_admin_caps_wrong_attempts_and_reuses_until_expired_or_invalidated() {
        let mut session = SessionAdmin::default();
        let mut calls = 0;
        for expected_wrong in 1..=MAX_WRONG_ATTEMPTS {
            let (ok, wrong, locked) = session.submit_with(Secret::new("bad".into()), |_| {
                calls += 1;
                false
            });
            assert!(!ok);
            assert_eq!(wrong, expected_wrong);
            assert_eq!(locked, expected_wrong == MAX_WRONG_ATTEMPTS);
        }
        // Fourth attempt is blocked without calling sudo again.
        let (ok, wrong, locked) = session.submit_with(Secret::new("good".into()), |_| {
            calls += 1;
            true
        });
        assert!((!ok, wrong, locked, calls) == (true, MAX_WRONG_ATTEMPTS, true, 3));

        // Fresh prompt resets the counter; valid password is kept and expires cleanly when TTL elapses.
        session.begin_prompt();
        let (ok, wrong, locked) = session.submit_with(Secret::new("good".into()), |_| true);
        assert!(ok && wrong == 0 && !locked);
        assert!(session.usable_with(Duration::from_secs(60), |_| true).is_some());
        assert!(session.usable_with(Duration::ZERO, |_| true).is_none());
        // Expired password was cleared.
        assert!(session.usable_with(Duration::from_secs(60), |_| true).is_none());
    }
}
