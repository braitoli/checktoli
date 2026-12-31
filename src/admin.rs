//! The administrator password for one install run. It lives only in memory: it is never written
//! to disk or a log and never appears in a command line or environment variable. `sudo` gets it
//! through an askpass helper that reads it from a private socket served by this process.
use crate::sys;
use std::io::Write;
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Wiped from memory when dropped.
pub struct Secret(Vec<u8>);

impl Secret {
    pub fn new(text: String) -> Secret {
        Secret(text.into_bytes())
    }
}

impl Drop for Secret {
    fn drop(&mut self) {
        for b in self.0.iter_mut() {
            unsafe { std::ptr::write_volatile(b, 0) };
        }
    }
}

/// Only members of the admin group can use sudo at all.
pub fn is_admin() -> bool {
    sys::stdout("/usr/bin/id", &["-Gn"], 10).is_some_and(|g| g.split_whitespace().any(|x| x == "admin"))
}

/// Asks sudo itself, over stdin. `-k` ignores any remembered approval, so a wrong password fails.
pub fn verify(secret: &Secret) -> bool {
    let Ok(mut child) = Command::new("/usr/bin/sudo").args(["-k", "-S", "-p", "", "-v"])
        .stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null()).spawn() else { return false };
    if let Some(mut pipe) = child.stdin.take() {
        let _ = pipe.write_all(&secret.0).and_then(|()| pipe.write_all(b"\n"));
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

/// Serves the password to the helper for as long as it is alive.
pub struct Askpass {
    dir: PathBuf,
    stop: Arc<AtomicBool>,
}

impl Askpass {
    pub fn start(secret: Arc<Secret>) -> std::io::Result<Askpass> {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        // The temporary folder is per user; the socket path must stay short (104 bytes).
        let dir = std::env::temp_dir().join(format!("kt-ask-{}-{}", std::process::id(), NEXT.fetch_add(1, Relaxed)));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::DirBuilder::new().mode(0o700).create(&dir)?;
        let socket = dir.join("s");
        let listener = UnixListener::bind(&socket)?;
        let script = dir.join("askpass");
        std::fs::write(&script, format!("#!/bin/sh\nexec /usr/bin/nc -U '{}' </dev/null\n", socket.display()))?;
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o700))?;
        let stop = Arc::new(AtomicBool::new(false));
        let stopped = stop.clone();
        std::thread::spawn(move || {
            for connection in listener.incoming() {
                if stopped.load(Relaxed) {
                    break;
                }
                if let Ok(mut c) = connection {
                    let _ = c.write_all(&secret.0).and_then(|()| c.write_all(b"\n"));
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

impl Drop for Askpass {
    fn drop(&mut self) {
        self.stop.store(true, Relaxed);
        // Wakes the accept loop so it ends and releases the password.
        let _ = UnixStream::connect(self.dir.join("s"));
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
}
