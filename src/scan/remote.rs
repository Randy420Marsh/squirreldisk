//! Remote scanning over SSH (agent / GNU find / du) and cloud storage via rclone.

use super::pathtree::PathTreeBuilder;
use super::{Progress, ScanHandle, SharedTree};
use crate::tree::{Kind, Source, Tree, F_DENIED, F_DONE, NONE};
use std::io::{BufRead, BufReader, Read};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::Ordering;
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};

pub const AGENT_DIR: &str = "~/.cache/squirreldisk";

pub fn agent_path() -> String {
    format!("{AGENT_DIR}/agent-{}", env!("CARGO_PKG_VERSION"))
}

/// Quotes a string for a POSIX shell.
pub fn sh_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

/// Env var through which the app hands a passphrase/password to itself when
/// ssh runs it as `SSH_ASKPASS` helper (see `main.rs`).
pub const ASKPASS_ENV: &str = "SQUIRRELDISK_ASKPASS_SECRET";

fn secrets() -> &'static std::sync::Mutex<std::collections::HashMap<String, String>> {
    static S: std::sync::OnceLock<std::sync::Mutex<std::collections::HashMap<String, String>>> = std::sync::OnceLock::new();
    S.get_or_init(Default::default)
}

/// Remembers (in memory only) the key passphrase or password for a host.
pub fn set_secret(host: &str, secret: String) {
    secrets().lock().unwrap().insert(host.to_string(), secret);
}

/// Android: set (to anything) when the app's SSH client should add the
/// phone's key to the host's authorized_keys after a password sign-in.
#[cfg(target_os = "android")]
pub const INSTALL_KEY_ENV: &str = "SQUIRRELDISK_SSH_INSTALL_KEY";

fn install_key_hosts() -> &'static std::sync::Mutex<std::collections::HashSet<String>> {
    static S: std::sync::OnceLock<std::sync::Mutex<std::collections::HashSet<String>>> = std::sync::OnceLock::new();
    S.get_or_init(Default::default)
}

/// Android: the user asked for the phone's key to be added to `host`.
pub fn install_key_on(host: &str) {
    install_key_hosts().lock().unwrap().insert(host.to_string());
}

/// What the user typed as the server, as ssh takes it: `user@host`, or with
/// a port (`-p 222`, `-p222`, `user@host:222`, a leading `ssh` copied from a
/// terminal) `ssh://user@host:222`.
pub fn destination(typed: &str) -> String {
    let mut words = typed.split_whitespace().peekable();
    if words.peek() == Some(&"ssh") {
        words.next();
    }
    let (mut dest, mut port) = (None, None);
    while let Some(w) = words.next() {
        match w.strip_prefix("-p") {
            Some("") => port = words.next(),
            Some(p) => port = Some(p),
            None if dest.is_none() => dest = Some(w),
            None => {}
        }
    }
    let Some(dest) = dest else { return typed.trim().to_string() };
    let dest = dest.strip_prefix("ssh://").unwrap_or(dest);
    // user@host:port (but not a bare IPv6 address, all colons)
    let (dest, port) = match (port, dest.rsplit_once(':')) {
        (None, Some((d, p))) if !d.contains(':') || d.ends_with(']') => (d, Some(p)),
        _ => (dest, port),
    };
    match port {
        Some(p) if p != "22" => format!("ssh://{dest}:{p}"),
        _ => dest.to_string(),
    }
}

/// Does this ssh error mean we need a passphrase/password from the user?
pub fn is_auth_error(e: &str) -> bool {
    let e = e.to_lowercase();
    e.contains("permission denied") || e.contains("passphrase") || e.contains("too many authentication failures")
}

/// Where ssh keeps the socket of a shared connection: a folder only this user
/// can write to, never /tmp, where someone else could put a socket of their
/// own under that name first. `None`: no suitable folder, so no sharing.
#[cfg(unix)]
fn control_path() -> Option<String> {
    use std::os::unix::fs::{DirBuilderExt, MetadataExt};
    let uid = unsafe { libc::getuid() };
    let private = |d: &std::path::Path| std::fs::metadata(d).is_ok_and(|m| m.is_dir() && m.uid() == uid && m.mode() & 0o022 == 0);
    let runtime = std::env::var_os("XDG_RUNTIME_DIR").map(std::path::PathBuf::from).filter(|d| d.is_absolute());
    let ssh_dir = crate::settings::home_dir().map(|h| h.join(".ssh"));
    if let Some(d) = &ssh_dir {
        let _ = std::fs::DirBuilder::new().mode(0o700).create(d);
    }
    [runtime, ssh_dir].into_iter().flatten().filter(|d| private(d)).find_map(|d| control_path_in(d.to_str()?))
}

/// The socket path in `dir`, if ssh can take it: %C becomes 40 characters, ssh
/// adds 17 while connecting, and a socket path holds 103 on macOS.
#[cfg(unix)]
fn control_path_in(dir: &str) -> Option<String> {
    let plain = !dir.chars().any(|c| c.is_whitespace() || matches!(c, '%' | '"' | '\'' | '\\' | '$'));
    (plain && dir.len() + "/sqd-".len() + 40 + 17 <= 103).then(|| format!("{dir}/sqd-%C"))
}

/// Common options for ssh/scp: connection sharing (authenticate once, reuse for
/// every later command) and, when the user gave us a secret, askpass.
pub fn apply_ssh_options(c: &mut Command, host: &str) {
    c.args(["-o", "ConnectTimeout=12", "-o", "StrictHostKeyChecking=accept-new"]);
    #[cfg(unix)]
    if let Some(path) = control_path() {
        c.args(["-o", "ControlMaster=auto", "-o", &format!("ControlPath={path}"), "-o", "ControlPersist=600"]);
    }
    let secret = secrets().lock().unwrap().get(host).cloned();
    match secret {
        Some(secret) => {
            c.args(["-o", "BatchMode=no", "-o", "NumberOfPasswordPrompts=1"]);
            if let Ok(exe) = std::env::current_exe() {
                c.env("SSH_ASKPASS", exe);
            }
            c.env("SSH_ASKPASS_REQUIRE", "force");
            c.env("DISPLAY", std::env::var("DISPLAY").unwrap_or_else(|_| ":0".into()));
            c.env(ASKPASS_ENV, secret);
        }
        None => {
            c.args(["-o", "BatchMode=yes"]);
        }
    }
    hide_console(c);
}

#[cfg(not(target_os = "android"))]
pub fn ssh_command(host: &str) -> Command {
    let mut c = Command::new("ssh");
    apply_ssh_options(&mut c, host);
    c.args(["-C", host]);
    c
}

/// Android: the app's own SSH client (src/sshc.rs), a copy of its headless
/// build that the APK carries as a library, the only place apps may run
/// programs from (SQUIRRELDISK_SSH, set at start).
#[cfg(target_os = "android")]
pub fn ssh_command(host: &str) -> Command {
    let mut c = Command::new(std::env::var_os("SQUIRRELDISK_SSH").unwrap_or_else(|| "ssh".into()));
    c.args(["--ssh", host]);
    if let Some(secret) = secrets().lock().unwrap().get(host) {
        c.env(ASKPASS_ENV, secret);
    }
    if install_key_hosts().lock().unwrap().contains(host) {
        c.env(INSTALL_KEY_ENV, "1");
    }
    c
}

#[allow(unused_variables)]
pub fn hide_console(c: &mut Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
}

pub fn run_ssh(host: &str, script: &str) -> Result<String, String> {
    let out = ssh_command(host).arg(script).stdin(Stdio::null()).output().map_err(|e| format!("cannot run ssh: {e}"))?;
    if !out.status.success() && out.stdout.is_empty() {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        return Err(if err.is_empty() { "ssh failed".into() } else { err });
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Maps `uname -sm` to a Rust target triple used for release assets.
pub fn target_for_uname(uname: &str) -> Option<&'static str> {
    let u = uname.to_lowercase();
    let arm = u.contains("arm64") || u.contains("aarch64");
    let x64 = u.contains("x86_64") || u.contains("amd64");
    if u.starts_with("linux") {
        if arm {
            return Some("aarch64-unknown-linux-musl");
        }
        if x64 {
            return Some("x86_64-unknown-linux-musl");
        }
    } else if u.starts_with("darwin") {
        if arm {
            return Some("aarch64-apple-darwin");
        }
        if x64 {
            return Some("x86_64-apple-darwin");
        }
    }
    None
}

fn local_matches(target: &str) -> bool {
    let os_ok = (cfg!(target_os = "macos") && target.contains("apple"))
        || (cfg!(target_os = "linux") && target.contains("linux"));
    let arch_ok = (cfg!(target_arch = "aarch64") && target.starts_with("aarch64"))
        || (cfg!(target_arch = "x86_64") && target.starts_with("x86_64"));
    os_ok && arch_ok
}

pub(crate) enum Method {
    Agent,
    GnuFind,
    Du,
}

/// Prepares the remote host: installs the agent if possible, else picks a fallback.
pub(crate) fn prepare_ssh(host: &str, progress: &Progress) -> Result<Method, String> {
    progress.set_status("Connecting");
    let agent = agent_path();
    let probe = format!(
        "uname -sm; if [ -x {agent} ]; then echo HAVE_AGENT; fi; if find --version >/dev/null 2>&1; then echo HAVE_GNUFIND; fi"
    );
    let out = run_ssh(host, &probe)?;
    let mut lines = out.lines();
    let uname = lines.next().unwrap_or("").to_string();
    let flags: Vec<&str> = lines.collect();
    if flags.contains(&"HAVE_AGENT") {
        return Ok(Method::Agent);
    }
    if let Some(target) = target_for_uname(&uname) {
        // No-network build: the remote host never downloads anything; the
        // agent is only uploaded from this machine over SSH.
        // same platform: upload ourselves
        if local_matches(target) {
            progress.set_status("Uploading agent");
            if upload_self(host).is_ok() {
                return Ok(Method::Agent);
            }
        }
    }
    if flags.contains(&"HAVE_GNUFIND") {
        Ok(Method::GnuFind)
    } else {
        Ok(Method::Du)
    }
}

fn upload_self(host: &str) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let agent = agent_path();
    let script = format!(
        "mkdir -p {AGENT_DIR} && cat > {agent}.tmp && chmod +x {agent}.tmp && {agent}.tmp --agent version >/dev/null && mv {agent}.tmp {agent} && echo OK"
    );
    let mut child = ssh_command(host)
        .arg(script)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| e.to_string())?;
    {
        let mut stdin = child.stdin.take().unwrap();
        let mut f = std::fs::File::open(exe).map_err(|e| e.to_string())?;
        std::io::copy(&mut f, &mut stdin).map_err(|e| e.to_string())?;
    }
    let out = child.wait_with_output().map_err(|e| e.to_string())?;
    if String::from_utf8_lossy(&out.stdout).contains("OK") {
        Ok(())
    } else {
        Err("upload failed".into())
    }
}

/// Reads a child's stdout record by record (split at `delim`), applying `f`
/// in batches under the tree lock.
fn pump_lines(
    mut child: Child,
    delim: u8,
    tree: &SharedTree,
    progress: &Progress,
    mut f: impl FnMut(&mut Tree, &str, &Progress),
) -> Result<(), String> {
    let stdout = child.stdout.take().unwrap();
    let mut stderr = child.stderr.take();
    let err_thread = std::thread::spawn(move || {
        let mut s = String::new();
        if let Some(e) = stderr.as_mut() {
            let _ = e.read_to_string(&mut s);
        }
        s
    });
    let reader = BufReader::with_capacity(256 * 1024, stdout);
    let mut batch: Vec<String> = Vec::with_capacity(4096);
    let mut last = Instant::now();
    let flush = |batch: &mut Vec<String>, f: &mut dyn FnMut(&mut Tree, &str, &Progress)| {
        let mut t = tree.write().unwrap();
        for l in batch.drain(..) {
            f(&mut t, &l, progress);
        }
    };
    for line in reader.split(delim) {
        if progress.cancelled() {
            let _ = child.kill();
            return Err("cancelled".into());
        }
        let Ok(line) = line else { break };
        batch.push(String::from_utf8_lossy(&line).into_owned());
        if batch.len() >= 4096 || last.elapsed() > Duration::from_millis(120) {
            flush(&mut batch, &mut f);
            last = Instant::now();
        }
    }
    flush(&mut batch, &mut f);
    let status = child.wait().map_err(|e| e.to_string())?;
    let err = err_thread.join().unwrap_or_default();
    let has_data = tree.read().unwrap().get(0).size > 0;
    if !status.success() && !has_data {
        return Err(if err.trim().is_empty() { format!("remote command failed ({status})") } else { err.trim().to_string() });
    }
    Ok(())
}

/// The part of a `du` output path below the scanned root `prefix` (which has
/// no trailing slash), or `None` if the path isn't under it.
fn du_rel<'a>(full: &'a str, prefix: &str) -> Option<&'a str> {
    if prefix.is_empty() {
        // the root folder itself
        return full.strip_prefix('/').map(|_| full);
    }
    let rest = full.strip_prefix(prefix)?;
    (rest.is_empty() || rest.starts_with('/')).then_some(rest)
}

/// Stack entry for a node that was skipped, so its children are skipped too.
const SKIPPED: u32 = u32::MAX;

/// Parses one line of the agent protocol (see `agent.rs`).
pub struct AgentParser {
    stack: Vec<u32>,
}

impl AgentParser {
    pub fn new() -> Self {
        AgentParser { stack: Vec::new() }
    }
    pub fn line(&mut self, t: &mut Tree, line: &str, p: &Progress) {
        let mut it = line.split('\t');
        match it.next() {
            Some("P") => {
                let files = it.next().and_then(|s| s.parse().ok()).unwrap_or(0);
                let bytes = it.next().and_then(|s| s.parse().ok()).unwrap_or(0);
                p.files.store(files, Ordering::Relaxed);
                p.bytes.store(bytes, Ordering::Relaxed);
                if let Some(e) = it.next().and_then(|s| s.parse().ok()) {
                    p.expected.store(e, Ordering::Relaxed);
                }
            }
            Some("N") => {
                let depth: usize = it.next().and_then(|s| s.parse().ok()).unwrap_or(0);
                let kind = match it.next().unwrap_or("d") {
                    "f" => Kind::File,
                    "s" => Kind::SmallFiles,
                    "m" => Kind::Mount,
                    "h" => Kind::Hidden,
                    _ => Kind::Dir,
                };
                let size: u64 = it.next().and_then(|s| s.parse().ok()).unwrap_or(0);
                let files: u32 = it.next().and_then(|s| s.parse().ok()).unwrap_or(0);
                let flags: u8 = it.next().and_then(|s| s.parse().ok()).unwrap_or(0);
                let name = unescape(it.next().unwrap_or(""));
                if depth == 0 {
                    let r = t.root;
                    let n = t.get_mut(r);
                    n.size = size;
                    n.files = files;
                    n.flags = flags;
                    self.stack = vec![r];
                    t.version += 1;
                    return;
                }
                self.stack.truncate(depth);
                let parent = *self.stack.last().unwrap_or(&t.root);
                // A name must be one path component, or the tree (and a
                // delete) would point somewhere else. Skip it with its children.
                let bad = name.is_empty() || name == "." || name == ".." || name.contains(['/', '\0']);
                if parent == SKIPPED || bad {
                    self.stack.push(SKIPPED);
                    return;
                }
                let id = t.add_child(parent, &name, kind, size, files);
                t.get_mut(id).flags = flags & !crate::tree::F_EXPANDABLE;
                self.stack.push(id);
            }
            _ => {}
        }
    }
}

pub fn escape(s: &str) -> String {
    s.replace('\\', "\\\\").replace('\t', "\\t").replace('\n', "\\n")
}

pub fn unescape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some('t') => out.push('\t'),
                Some('n') => out.push('\n'),
                Some(o) => out.push(o),
                None => {}
            }
        } else {
            out.push(c);
        }
    }
    out
}

pub fn start_ssh(host: String, path: String) -> ScanHandle {
    let progress = Arc::new(Progress::default());
    let display = format!("{}:{path}", host.strip_prefix("ssh://").unwrap_or(&host));
    let tree = Arc::new(RwLock::new(Tree::new(&path, &display, Source::Ssh { host: host.clone() })));
    let (t, p) = (tree.clone(), progress.clone());
    std::thread::spawn(move || {
        let res = (|| -> Result<(), String> {
            let method = prepare_ssh(&host, &p)?;
            p.set_status("Scanning");
            let q = sh_quote(&path);
            match method {
                Method::Agent => {
                    let child = ssh_command(&host)
                        .arg(format!("{} --agent scan {q}", agent_path()))
                        .stdout(Stdio::piped())
                        .stderr(Stdio::piped())
                        .stdin(Stdio::null())
                        .spawn()
                        .map_err(|e| e.to_string())?;
                    let mut parser = AgentParser::new();
                    pump_lines(child, b'\n', &t, &p, |tr, l, pr| parser.line(tr, l, pr))
                }
                Method::GnuFind => {
                    // NUL ends each record: a file name can hold a newline,
                    // and with '\n' it could fake whole entries
                    let child = ssh_command(&host)
                        .arg(format!("find {q} -xdev \\( -type f -o -type d \\) -printf '%y\\t%b\\t%n\\t%i\\t%P\\0' 2>/dev/null"))
                        .stdout(Stdio::piped())
                        .stderr(Stdio::piped())
                        .stdin(Stdio::null())
                        .spawn()
                        .map_err(|e| e.to_string())?;
                    let mut b = PathTreeBuilder::new(0, 256 * 1024);
                    let mut seen = std::collections::HashSet::new();
                    pump_lines(child, 0, &t, &p, |tr, l, pr| {
                        let mut it = l.splitn(5, '\t');
                        let (Some(ty), Some(blocks), Some(nlink), Some(ino), Some(rel)) =
                            (it.next(), it.next(), it.next(), it.next(), it.next())
                        else {
                            return;
                        };
                        let mut size = blocks.parse::<u64>().unwrap_or(0) * 512;
                        if ty == "d" {
                            if !rel.is_empty() {
                                b.ensure_dir(tr, rel);
                            }
                            pr.dirs.fetch_add(1, Ordering::Relaxed);
                            return;
                        }
                        if nlink != "1" && !seen.insert(ino.to_string()) {
                            size = 0;
                        }
                        pr.files.fetch_add(1, Ordering::Relaxed);
                        pr.bytes.fetch_add(size, Ordering::Relaxed);
                        b.add_file(tr, rel, size);
                    })
                }
                Method::Du => {
                    let child = ssh_command(&host)
                        .arg(format!("du -xk {q} 2>/dev/null"))
                        .stdout(Stdio::piped())
                        .stderr(Stdio::piped())
                        .stdin(Stdio::null())
                        .spawn()
                        .map_err(|e| e.to_string())?;
                    let mut b = PathTreeBuilder::new(0, u64::MAX);
                    let prefix = path.trim_end_matches('/').to_string();
                    pump_lines(child, b'\n', &t, &p, |tr, l, pr| {
                        let Some((kb, full)) = l.split_once('\t') else { return };
                        let size = kb.trim().parse::<u64>().unwrap_or(0) * 1024;
                        // du can't mark where a name ends, so a newline in one
                        // splits it; drop pieces that aren't under the root
                        let Some(rel) = du_rel(full, &prefix) else { return };
                        b.add_du_dir(tr, rel, size);
                        pr.dirs.fetch_add(1, Ordering::Relaxed);
                        pr.bytes.store(tr.get(0).size, Ordering::Relaxed);
                    })
                }
            }
        })();
        if let Err(e) = res {
            p.fail(e);
        } else {
            let mut tr = t.write().unwrap();
            let r = tr.root;
            tr.get_mut(r).flags |= F_DONE;
            p.bytes.store(tr.get(r).size, Ordering::Relaxed);
            p.set_status("Done");
            p.done.store(true, Ordering::Relaxed);
        }
    });
    ScanHandle { tree, progress }
}

// ---------------------------------------------------------------------------
// rclone (S3, Google Drive, FTP, SFTP, Dropbox, OneDrive, ...)

#[derive(serde::Deserialize)]
struct LsEntry {
    #[serde(rename = "Path")]
    path: String,
    #[serde(rename = "Size", default)]
    size: i64,
}

pub fn start_rclone(remote_path: String) -> ScanHandle {
    let progress = Arc::new(Progress::default());
    let tree = Arc::new(RwLock::new(Tree::new(&remote_path, &remote_path, Source::Rclone { remote: remote_path.clone() })));
    let (t, p) = (tree.clone(), progress.clone());
    std::thread::spawn(move || {
        p.set_status("Listing");
        let mut c = crate::rclone::command();
        let child = c
            .args(["lsjson", "-R", "--files-only", "--fast-list", "--no-mimetype", "--no-modtime", &remote_path])
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .stdin(Stdio::null())
            .spawn();
        let res = match child {
            Err(e) => Err(format!("cannot run rclone: {e}")),
            Ok(child) => {
                let mut b = PathTreeBuilder::new(0, 256 * 1024);
                pump_lines(child, b'\n', &t, &p, |tr, l, pr| {
                    let l = l.trim().trim_end_matches(',');
                    if !l.starts_with('{') {
                        return;
                    }
                    if let Ok(e) = serde_json::from_str::<LsEntry>(l) {
                        let size = e.size.max(0) as u64;
                        b.add_file(tr, &e.path, size);
                        pr.files.fetch_add(1, Ordering::Relaxed);
                        pr.bytes.fetch_add(size, Ordering::Relaxed);
                    }
                })
            }
        };
        match res {
            Err(e) => p.fail(e),
            Ok(()) => {
                t.write().unwrap().get_mut(0).flags |= F_DONE;
                p.set_status("Done");
                p.done.store(true, Ordering::Relaxed);
            }
        }
    });
    let _ = NONE;
    ScanHandle { tree, progress }
}

// ---------------------------------------------------------------------------
// SMB file shares (src/smb)

/// Folders listed at once, each on its own connection.
const SMB_WORKERS: usize = 4;

/// The share and folder of an SMB tree: its `Source::Smb` URL names the
/// share, and its root path is the folder from the top of it.
pub fn smb_spec(url: &str, path: &str) -> Option<crate::smb::Spec> {
    crate::smb::Spec::parse(url).map(|s| s.at(path))
}

pub fn start_smb(url: String) -> ScanHandle {
    use crate::smb;
    let progress = Arc::new(Progress::default());
    let Some(spec) = smb::Spec::parse(&url) else {
        let tree = Arc::new(RwLock::new(Tree::new("/", &url, Source::Smb { url: url.clone() })));
        progress.fail(format!("not a share: {url}"));
        return ScanHandle { tree, progress };
    };
    let share = spec.at("").url();
    let tree = Arc::new(RwLock::new(Tree::new(&format!("/{}", spec.path), &spec.display(), Source::Smb { url: share })));
    let (t, p) = (tree.clone(), progress.clone());
    std::thread::spawn(move || {
        p.set_status("Connecting");
        if let Err(e) = smb::check(&spec) {
            return p.fail(e.to_string());
        }
        p.set_status("Scanning");
        let base = spec.path.clone();
        let full = move |rel: &str| match (base.as_str(), rel) {
            (base, "") => base.to_string(),
            ("", rel) => rel.to_string(),
            (base, rel) => format!("{base}/{rel}"),
        };
        let (job_tx, job_rx) = std::sync::mpsc::channel::<String>();
        let job_rx = Arc::new(std::sync::Mutex::new(job_rx));
        let (res_tx, res_rx) = std::sync::mpsc::channel::<(String, Result<Vec<smb::Entry>, smb::Error>)>();
        for w in 0..SMB_WORKERS {
            let (jobs, res, p, spec) = (job_rx.clone(), res_tx.clone(), p.clone(), spec.clone());
            let full = full.clone();
            std::thread::spawn(move || loop {
                let Ok(rel) = jobs.lock().unwrap().recv() else { break };
                if p.cancelled() {
                    let _ = res.send((rel, Ok(Vec::new())));
                    continue;
                }
                let dir = full(&rel);
                p.inflight.lock().unwrap().push((w, format!("/{dir}"), Instant::now()));
                let r = smb::with(&spec, |c| c.list(&dir));
                p.inflight.lock().unwrap().retain(|(i, ..)| *i != w);
                if res.send((rel, r)).is_err() {
                    break;
                }
            });
        }
        drop(res_tx);
        let mut b = PathTreeBuilder::new(0, 256 * 1024);
        let _ = job_tx.send(String::new());
        let mut pending = 1usize;
        while pending > 0 {
            let Ok((rel, r)) = res_rx.recv() else { break };
            pending -= 1;
            let mut tr = t.write().unwrap();
            match r {
                Ok(entries) => {
                    for e in entries {
                        let child = if rel.is_empty() { e.name.clone() } else { format!("{rel}/{}", e.name) };
                        if e.dir {
                            // a link to a folder is never followed
                            if e.link || b.ensure_dir(&mut tr, &child).is_none() {
                                continue;
                            }
                            p.dirs.fetch_add(1, Ordering::Relaxed);
                            if !p.cancelled() && job_tx.send(child).is_ok() {
                                pending += 1;
                            }
                        } else {
                            b.add_file(&mut tr, &child, e.size);
                            p.files.fetch_add(1, Ordering::Relaxed);
                            p.bytes.fetch_add(e.size, Ordering::Relaxed);
                        }
                    }
                }
                Err(e) if rel.is_empty() => {
                    drop(tr);
                    return p.fail(e.to_string());
                }
                Err(_) => {
                    p.errors.fetch_add(1, Ordering::Relaxed);
                    if let Some(id) = b.ensure_dir(&mut tr, &rel) {
                        tr.get_mut(id).flags |= F_DENIED;
                    }
                }
            }
        }
        drop(job_tx);
        if p.cancelled() {
            return p.fail("cancelled");
        }
        t.write().unwrap().get_mut(0).flags |= F_DONE;
        p.set_status("Done");
        p.done.store(true, Ordering::Relaxed);
    });
    ScanHandle { tree, progress }
}

/// Lists `Host` aliases from ~/.ssh/config for convenience.
pub fn ssh_config_hosts() -> Vec<String> {
    let Some(home) = crate::settings::home_dir() else { return Vec::new() };
    let Ok(s) = std::fs::read_to_string(home.join(".ssh").join("config")) else { return Vec::new() };
    let mut v = Vec::new();
    for line in s.lines() {
        let l = line.trim();
        if let Some(rest) = l.strip_prefix("Host ").or_else(|| l.strip_prefix("host ")) {
            for h in rest.split_whitespace() {
                if !h.contains('*') && !h.contains('?') && !v.contains(&h.to_string()) {
                    v.push(h.to_string());
                }
            }
        }
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn ssh_sockets_stay_out_of_tmp() {
        assert_eq!(control_path_in("/run/user/1000").as_deref(), Some("/run/user/1000/sqd-%C"));
        assert_eq!(control_path_in("/home/a b/.ssh"), None);
        assert_eq!(control_path_in(&format!("/home/{}/.ssh", "x".repeat(60))), None);
        assert!(!control_path().is_some_and(|p| p.starts_with("/tmp/sqd")));
    }

    #[test]
    fn destinations_with_a_port() {
        for typed in ["ann@192.0.2.10 -p 222", "ssh ann@192.0.2.10 -p 222", "-p 222 ann@192.0.2.10", " ann@192.0.2.10 -p222 ", "ann@192.0.2.10:222", "ssh://ann@192.0.2.10:222"] {
            assert_eq!(destination(typed), "ssh://ann@192.0.2.10:222", "{typed}");
        }
        assert_eq!(destination("pi@raspberrypi.local"), "pi@raspberrypi.local");
        assert_eq!(destination("ssh pi@raspberrypi.local -p 22"), "pi@raspberrypi.local");
        assert_eq!(destination("me@[fe80::1]:2222"), "ssh://me@[fe80::1]:2222");
        assert_eq!(destination("me@fe80::1"), "me@fe80::1");
        assert_eq!(destination("myserver"), "myserver");
    }

    #[test]
    fn quoting() {
        assert_eq!(sh_quote("a'b"), "'a'\\''b'");
        assert_eq!(unescape(&escape("a\tb\\c\nd")), "a\tb\\c\nd");
    }

    #[test]
    fn agent_protocol_roundtrip() {
        let mut t = Tree::new("/", "/", Source::Ssh { host: "h".into() });
        let p = Progress::default();
        let mut parser = AgentParser::new();
        for l in ["N\t0\td\t300\t2\t1\t/", "N\t1\td\t200\t1\t1\tusr", "N\t2\tf\t200\t1\t0\tbig", "N\t1\tf\t100\t1\t0\tx"] {
            parser.line(&mut t, l, &p);
        }
        assert_eq!(t.get(0).size, 300);
        let (big, ok) = t.find_path("/usr/big");
        assert!(ok);
        assert_eq!(t.get(big).size, 200);
    }

    #[test]
    fn agent_names_stay_inside_the_root() {
        let mut t = Tree::new("/srv", "/srv", Source::Ssh { host: "h".into() });
        let p = Progress::default();
        let mut parser = AgentParser::new();
        let lines = [
            "N\t0\td\t900\t9\t1\t/srv",
            "N\t1\td\t100\t1\t1\t..",
            "N\t2\tf\t100\t1\t0\tetc", // child of a skipped dir
            "N\t1\tf\t100\t1\t0\ta/b",
            "N\t1\tf\t100\t1\t0\t.",
            "N\t1\tf\t100\t1\t0\t",
            "N\t1\td\t100\t1\t1\tok",
            "N\t2\tf\t100\t1\t0\tfine..txt",
        ];
        for l in lines {
            parser.line(&mut t, l, &p);
        }
        assert_eq!(t.child_count(0), 1);
        assert!(t.find_path("/srv/ok/fine..txt").1);
        assert!(!t.find_path("/srv/etc").1);
    }

    #[test]
    fn du_paths_must_be_under_the_root() {
        assert_eq!(du_rel("/srv/data", "/srv/data"), Some(""));
        assert_eq!(du_rel("/srv/data/a/b", "/srv/data"), Some("/a/b"));
        // a sibling that shares the prefix, or a name cut at a newline
        assert_eq!(du_rel("/srv/database", "/srv/data"), None);
        assert_eq!(du_rel("rest of a name", "/srv/data"), None);
        assert_eq!(du_rel("/usr/lib", ""), Some("/usr/lib"));
        assert_eq!(du_rel("junk", ""), None);
    }

    #[cfg(unix)]
    #[test]
    fn find_records_split_at_nul() {
        // a name with a newline that looks like a second record
        let child = Command::new("printf")
            .arg("f\\t8\\t1\\t1\\tevil\\nf\\t99999999\\t1\\t2\\t../x\\000f\\t8\\t1\\t3\\tok\\000")
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let tree: SharedTree = Arc::new(RwLock::new(Tree::new("/", "/", Source::Ssh { host: "h".into() })));
        let mut got = Vec::new();
        pump_lines(child, 0, &tree, &Progress::default(), |_, l, _| got.push(l.to_string())).unwrap();
        assert_eq!(got, ["f\t8\t1\t1\tevil\nf\t99999999\t1\t2\t../x", "f\t8\t1\t3\tok"]);
    }
}
