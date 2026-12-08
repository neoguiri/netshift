//! Exécution de commandes sans fenêtre console, et session PowerShell persistante.

use std::io::{BufRead, BufReader, Read, Write};
use std::os::windows::process::CommandExt;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use crate::tr;

pub const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Décode la sortie d'une commande Windows : UTF-8, sinon page de code OEM (cp850 en France).
pub fn decode(raw: &[u8]) -> String {
    if let Ok(s) = std::str::from_utf8(raw) {
        return s.to_string();
    }
    use windows_sys::Win32::Globalization::{MultiByteToWideChar, CP_OEMCP};
    unsafe {
        let n = MultiByteToWideChar(CP_OEMCP, 0, raw.as_ptr(), raw.len() as i32, std::ptr::null_mut(), 0);
        if n > 0 {
            let mut buf = vec![0u16; n as usize];
            MultiByteToWideChar(CP_OEMCP, 0, raw.as_ptr(), raw.len() as i32, buf.as_mut_ptr(), n);
            return String::from_utf16_lossy(&buf);
        }
    }
    String::from_utf8_lossy(raw).into_owned()
}

fn command(cmd: &[String]) -> Command {
    let mut c = Command::new(&cmd[0]);
    c.args(&cmd[1..]).creation_flags(CREATE_NO_WINDOW);
    c
}

/// Lance une commande sans fenêtre console, renvoie (code, sortie stdout+stderr).
pub fn run(cmd: &[String], timeout_s: u64) -> (i32, String) {
    let (reader, writer) = match std::io::pipe() {
        Ok(p) => p,
        Err(e) => return (1, e.to_string()),
    };
    let writer2 = match writer.try_clone() {
        Ok(w) => w,
        Err(e) => return (1, e.to_string()),
    };
    let mut c = command(cmd);
    c.stdin(Stdio::null()).stdout(writer).stderr(writer2);
    let mut child = match c.spawn() {
        Ok(ch) => ch,
        Err(e) => return (1, format!("{}: {e}", cmd[0])),
    };
    drop(c); // ferme nos copies de l'extrémité d'écriture
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut r = reader;
        let mut buf = Vec::new();
        let _ = r.read_to_end(&mut buf);
        let _ = tx.send(buf);
    });
    let deadline = Instant::now() + Duration::from_secs(timeout_s);
    let code = loop {
        match child.try_wait() {
            Ok(Some(st)) => break st.code().unwrap_or(1),
            Ok(None) => {
                if Instant::now() > deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    return (1, tr!("Délai dépassé ({0}s) : {1}", timeout_s, cmd.join(" ")));
                }
                std::thread::sleep(Duration::from_millis(15));
            }
            Err(e) => return (1, e.to_string()),
        }
    };
    let out = rx.recv_timeout(Duration::from_secs(5)).unwrap_or_default();
    (code, decode(&out).trim().to_string())
}

pub fn run_args(args: &[&str], timeout_s: u64) -> (i32, String) {
    let v: Vec<String> = args.iter().map(|s| s.to_string()).collect();
    run(&v, timeout_s)
}

/// Lance une commande et transmet sa sortie ligne par ligne (ipconfig, nslookup…). Renvoie le code de sortie.
pub fn stream(cmd: &[String], mut on_line: impl FnMut(String)) -> std::io::Result<i32> {
    let (reader, writer) = std::io::pipe()?;
    let writer2 = writer.try_clone()?;
    let mut c = command(cmd);
    c.stdin(Stdio::null()).stdout(writer).stderr(writer2);
    let mut child = c.spawn()?;
    drop(c);
    let mut br = BufReader::new(reader);
    let mut line = Vec::new();
    loop {
        line.clear();
        match br.read_until(b'\n', &mut line) {
            Ok(0) | Err(_) => break,
            Ok(_) => {
                let s = decode(&line);
                on_line(s.trim_end_matches(['\r', '\n']).to_string());
            }
        }
    }
    Ok(child.wait().map(|s| s.code().unwrap_or(1)).unwrap_or(1))
}

/// Lance un programme détaché (Wireshark, mstsc, rasphone…).
pub fn spawn_detached(cmd: &[String]) -> std::io::Result<()> {
    let mut c = Command::new(&cmd[0]);
    c.args(&cmd[1..]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    c.spawn().map(|_| ())
}

// --------------------------------------------------------------------------- //
//  PowerShell
// --------------------------------------------------------------------------- //
const PS_PREFIX: &str = "[Console]::OutputEncoding=[Text.Encoding]::UTF8;$ProgressPreference='SilentlyContinue';";

pub fn run_ps_oneshot(script: &str, timeout_s: u64) -> (i32, String) {
    run_args(
        &["powershell.exe", "-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-Command", &format!("{PS_PREFIX}{script}")],
        timeout_s,
    )
}

/// Processus PowerShell persistant : évite ~3 s de démarrage à chaque requête.
struct PsSession {
    child: Option<Child>,
    stdin: Option<ChildStdin>,
    lines: Option<Receiver<Option<String>>>,
}

static PS: Mutex<PsSession> = Mutex::new(PsSession { child: None, stdin: None, lines: None });

impl PsSession {
    fn alive(&mut self) -> bool {
        match self.child.as_mut() {
            Some(c) => matches!(c.try_wait(), Ok(None)),
            None => false,
        }
    }

    fn start(&mut self) -> std::io::Result<()> {
        let (reader, writer) = std::io::pipe()?;
        let writer2 = writer.try_clone()?;
        let mut c = Command::new("powershell.exe");
        c.args(["-NoProfile", "-NoLogo", "-ExecutionPolicy", "Bypass", "-Command", "-"])
            .creation_flags(CREATE_NO_WINDOW)
            .stdin(Stdio::piped())
            .stdout(writer)
            .stderr(writer2);
        let mut child = c.spawn()?;
        drop(c);
        let stdin = child.stdin.take();
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let mut br = BufReader::new(reader);
            let mut buf = Vec::new();
            loop {
                buf.clear();
                match br.read_until(b'\n', &mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(_) => {
                        let s = String::from_utf8_lossy(&buf).trim_end_matches(['\r', '\n']).to_string();
                        if tx.send(Some(s)).is_err() {
                            return;
                        }
                    }
                }
            }
            let _ = tx.send(None);
        });
        self.child = Some(child);
        self.stdin = stdin;
        self.lines = Some(rx);
        self.send(PS_PREFIX)
    }

    fn send(&mut self, line: &str) -> std::io::Result<()> {
        let stdin = self.stdin.as_mut().ok_or_else(|| std::io::Error::other("stdin"))?;
        stdin.write_all(format!("{line}\n").as_bytes())?;
        stdin.flush()
    }

    fn close(&mut self) {
        if let Some(mut c) = self.child.take() {
            let _ = c.kill();
            let _ = c.wait();
        }
        self.stdin = None;
        self.lines = None;
    }

    fn run(&mut self, script: &str, timeout_s: u64) -> std::io::Result<(i32, String)> {
        if !self.alive() {
            self.close();
            self.start()?;
        }
        let marker = format!("__END_{}__", crate::store::random_hex(32));
        let b64 = base64(script.as_bytes());
        self.send(&format!(
            "$__ok=$true; $ErrorActionPreference='Stop'; try {{ iex ([Text.Encoding]::UTF8.GetString([Convert]::FromBase64String('{b64}'))) 2>&1 | Out-String -Width 4096 -Stream }} catch {{ $__ok=$false; $_ | Out-String -Stream }}; if(-not $?){{$__ok=$false}}; '{marker}' + [int](-not $__ok)"
        ))?;
        let deadline = Instant::now() + Duration::from_secs(timeout_s);
        let mut out: Vec<String> = Vec::new();
        loop {
            let wait = deadline.saturating_duration_since(Instant::now()).max(Duration::from_millis(100));
            let rx = self.lines.as_ref().ok_or_else(|| std::io::Error::other("session"))?;
            match rx.recv_timeout(wait) {
                Err(RecvTimeoutError::Timeout) => {
                    self.close();
                    return Ok((1, tr!("Délai PowerShell dépassé ({0}s)", timeout_s)));
                }
                Err(RecvTimeoutError::Disconnected) | Ok(None) => {
                    self.close();
                    return Ok((1, out.join("\n")));
                }
                Ok(Some(line)) => {
                    if let Some(rest) = line.strip_prefix(&marker) {
                        let code = rest.trim().parse::<i32>().unwrap_or(0);
                        return Ok((code, out.join("\n").trim().to_string()));
                    }
                    if line.starts_with("PS ") && line.trim_end().ends_with('>') {
                        continue;
                    }
                    out.push(line);
                }
            }
        }
    }
}

/// Exécute un script dans la session PowerShell persistante (repli : processus ponctuel).
pub fn run_ps(script: &str, timeout_s: u64) -> (i32, String) {
    let mut s = PS.lock().unwrap_or_else(|e| e.into_inner());
    match s.run(script, timeout_s) {
        Ok(r) => r,
        Err(_) => {
            s.close();
            drop(s);
            run_ps_oneshot(script, timeout_s)
        }
    }
}

pub fn warmup_ps() {
    let _ = run_ps("$null = Get-NetAdapter; $null = Get-NetIPInterface", 60);
}

pub fn close_ps() {
    if let Ok(mut s) = PS.try_lock() {
        s.close();
    }
}

pub fn base64(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let b = [chunk[0], *chunk.get(1).unwrap_or(&0), *chunk.get(2).unwrap_or(&0)];
        let n = ((b[0] as u32) << 16) | ((b[1] as u32) << 8) | b[2] as u32;
        out.push(T[(n >> 18) as usize & 63] as char);
        out.push(T[(n >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 { T[(n >> 6) as usize & 63] as char } else { '=' });
        out.push(if chunk.len() > 2 { T[n as usize & 63] as char } else { '=' });
    }
    out
}

/// Échappe une chaîne pour un littéral PowerShell entre apostrophes.
pub fn ps_quote(s: &str) -> String {
    s.replace('\'', "''")
}

// --------------------------------------------------------------------------- //
//  Système
// --------------------------------------------------------------------------- //
pub fn is_admin() -> bool {
    unsafe { windows_sys::Win32::UI::Shell::IsUserAnAdmin() != 0 }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// ShellExecuteW : ouvre un fichier, une URL, un .cpl, ms-settings:… (équivalent de os.startfile).
pub fn shell_open(target: &str) -> bool {
    shell_execute("open", target, "", None)
}

pub fn shell_execute(verb: &str, file: &str, params: &str, dir: Option<&str>) -> bool {
    use windows_sys::Win32::UI::Shell::ShellExecuteW;
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    let v = wide(verb);
    let f = wide(file);
    let p = wide(params);
    let d = dir.map(wide);
    let r = unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            v.as_ptr(),
            f.as_ptr(),
            if params.is_empty() { std::ptr::null() } else { p.as_ptr() },
            d.as_ref().map(|d| d.as_ptr()).unwrap_or(std::ptr::null()),
            SW_SHOWNORMAL,
        )
    };
    r as isize > 32
}

/// Relance NetShift avec élévation UAC. Vrai si l'utilisateur a accepté.
pub fn relaunch_as_admin() -> bool {
    let exe = std::env::current_exe().map(|p| p.display().to_string()).unwrap_or_default();
    let dir = crate::store::app_dir().display().to_string();
    shell_execute("runas", &exe, "--elevated", Some(&dir))
}

#[cfg(test)]
mod tests {
    #[test]
    fn base64_matches_reference() {
        assert_eq!(super::base64(b""), "");
        assert_eq!(super::base64(b"f"), "Zg==");
        assert_eq!(super::base64(b"fo"), "Zm8=");
        assert_eq!(super::base64(b"foo"), "Zm9v");
        assert_eq!(super::base64("é".as_bytes()), "w6k=");
    }
}
