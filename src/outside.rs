//! Programs Colchis may start: a reader for PDFs, and Chromium for pages built by JavaScript.
//! The PDF reader is pdftotext where it is installed and a second Colchis process where it is
//! not. Either way it runs with memory and time limits and, where bubblewrap is installed,
//! without network or access to your files. Chromium runs in its own sandbox behind a filtering
//! proxy.
use crate::text;
use regex::Regex;
use std::io::{Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream, ToSocketAddrs};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock};
use std::time::{Duration, Instant};

pub fn which(name: &str) -> Option<PathBuf> {
    let name = format!("{name}{}", std::env::consts::EXE_SUFFIX);
    std::env::split_paths(&std::env::var_os("PATH")?).map(|d| d.join(&name)).find(|p| p.is_file())
}

fn wait(mut child: Child, limit: Duration) -> bool {
    let end = Instant::now() + limit;
    loop {
        match child.try_wait() {
            Ok(Some(s)) => return s.success(),
            Ok(None) if Instant::now() < end => std::thread::sleep(Duration::from_millis(15)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return false;
            }
        }
    }
}

fn run(mut cmd: Command, input: Vec<u8>, limit: Duration, max: u64) -> Option<Vec<u8>> {
    let mut child = cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().ok()?;
    let (mut stdin, stdout) = (child.stdin.take()?, child.stdout.take()?);
    let writer = std::thread::spawn(move || {
        let _ = stdin.write_all(&input);
    });
    let reader = std::thread::spawn(move || {
        let mut out = vec![];
        let _ = stdout.take(max).read_to_end(&mut out);
        out
    });
    let ok = wait(child, limit);
    let _ = writer.join();
    let out = reader.join().ok()?;
    (ok || !out.is_empty()).then_some(out)
}

/// First line of what our own reader prints, so nothing else is taken for the text of a PDF.
const OURS: &str = "colchis pdf\n";

/// The process behind `colchis __pdf`: a PDF on standard input, its text on standard output with
/// a form feed after each page. A damaged file can only bring down this process.
pub fn pdf_child() -> std::process::ExitCode {
    std::panic::set_hook(Box::new(|_| {}));
    let mut bytes = vec![];
    let read = std::io::stdin().lock().read_to_end(&mut bytes).is_ok();
    let pages = std::panic::catch_unwind(|| pdf_extract::extract_text_from_mem_by_pages(&bytes)).ok().and_then(Result::ok);
    match pages.filter(|_| read) {
        Some(p) if std::io::stdout().lock().write_all(format!("{OURS}{}", p.join("\u{c}")).as_bytes()).is_ok() => std::process::ExitCode::SUCCESS,
        _ => std::process::ExitCode::FAILURE,
    }
}

/// Text of a PDF with one heading per page.
pub fn pdf(bytes: Vec<u8>, limit: Duration) -> Result<String, String> {
    // Git for Windows brings another pdftotext, which cannot read from standard input. When the
    // installed one gives nothing, the reader inside Colchis gets its turn.
    let found = which("pdftotext").and_then(|t| pdf_with(t, &["-q", "-enc", "UTF-8", "-", "-"], bytes.clone(), limit));
    // Narrow columns get mixed up. The order in which the file was written is the better one then.
    let found = match found {
        Some(t) if mixed(&t) > 2 => which("pdftotext").and_then(|p| pdf_with(p, &["-q", "-raw", "-enc", "UTF-8", "-", "-"], bytes.clone(), limit)).filter(|r| mixed(r) * 4 < mixed(&t)).or(Some(t)),
        other => other,
    };
    let own = || pdf_with(std::env::current_exe().ok()?, &["__pdf"], bytes, limit);
    let out = found.or_else(own).ok_or("The PDF could not be read; it may be damaged or encrypted.")?;
    let text = String::from_utf8_lossy(&out);
    let mut md = String::new();
    for (i, page) in text.split('\u{c}').enumerate() {
        let page = text::even(page);
        if !page.is_empty() {
            md += &format!("## Page {}\n\n{page}\n\n", i + 1);
        }
    }
    if md.trim().is_empty() {
        return Err("The PDF holds no text; it is probably a scan.".into());
    }
    Ok(md.chars().filter(|c| !crate::html::invisible(*c)).collect())
}

/// How often an entry of a list of references starts in the middle of a line.
fn mixed(text: &[u8]) -> usize {
    static AT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\S ?\[\d{1,3}\] \p{Lu}(?:\.|\p{L}+ )").expect("built-in pattern"));
    let text = String::from_utf8_lossy(text);
    text.rfind("References").map_or(0, |i| AT.find_iter(&text[i..]).count())
}

/// Run one reader on a PDF, in the sandbox where there is one.
fn pdf_with(tool: PathBuf, args: &[&str], bytes: Vec<u8>, limit: Duration) -> Option<Vec<u8>> {
    let own = args == ["__pdf"];
    let plain = || {
        let mut c = match which("prlimit") {
            Some(p) => {
                let mut c = Command::new(p);
                c.args(["--as=1500000000", "--cpu=30", "--fsize=0", "--"]).arg(&tool);
                c
            }
            None => Command::new(&tool),
        };
        c.args(args);
        c
    };
    // The sandbox is tried on nothing first. If it works here, the PDF is only ever read inside
    // it: a file that breaks the reader must not earn a second try outside.
    let boxed = |inner: &Command| {
        let mut c = Command::new(which("bwrap")?);
        c.args([
            "--ro-bind",
            "/usr",
            "/usr",
            "--ro-bind-try",
            "/lib",
            "/lib",
            "--ro-bind-try",
            "/lib64",
            "/lib64",
            "--ro-bind-try",
            "/etc/fonts",
            "/etc/fonts",
            "--ro-bind-try",
            "/etc/ld.so.cache",
            "/etc/ld.so.cache",
            "--unshare-all",
            "--die-with-parent",
            "--clearenv",
        ]);
        if own {
            c.arg("--ro-bind").arg(&tool).arg(&tool);
        }
        c.arg("--");
        c.arg(inner.get_program()).args(inner.get_args());
        Some(c)
    };
    let mut probe = Command::new(&tool);
    probe.arg(if own { "--version" } else { "-v" });
    let works = boxed(&probe).and_then(|mut c| c.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status().ok()).is_some_and(|s| s.success());
    let job = if works { boxed(&plain()).unwrap_or_else(plain) } else { plain() };
    let out = run(job, bytes, limit, 40_000_000).filter(|o| !o.is_empty())?;
    if own { out.strip_prefix(OURS.as_bytes()).map(<[u8]>::to_vec) } else { Some(out) }
}

pub fn chromium() -> Option<PathBuf> {
    // On macOS and Windows a browser is installed as an application, not on the PATH.
    let app = |root: Option<std::ffi::OsString>, list: &[&str]| root.and_then(|r| list.iter().map(|p| PathBuf::from(&r).join(p)).find(|p| p.is_file()));
    let mac = ["Applications/Google Chrome.app/Contents/MacOS/Google Chrome", "Applications/Chromium.app/Contents/MacOS/Chromium", "Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge"];
    let win = ["Google\\Chrome\\Application\\chrome.exe", "Microsoft\\Edge\\Application\\msedge.exe"];
    ["chromium-browser", "chromium", "google-chrome", "google-chrome-stable"]
        .iter()
        .find_map(|n| which(n))
        .or_else(|| cfg!(target_os = "macos").then(|| app(Some("/".into()), &mac).or_else(|| app(std::env::var_os("HOME"), &mac))).flatten())
        .or_else(|| cfg!(windows).then(|| ["ProgramFiles", "ProgramFiles(x86)", "LOCALAPPDATA"].iter().find_map(|v| app(std::env::var_os(v), &win))).flatten())
}

/// A proxy on this machine that lives for one page. The browser can only reach the network
/// through it, and it connects to public addresses only, so a page cannot probe your network.
struct Gate {
    port: u16,
    stop: Arc<AtomicBool>,
}
impl Gate {
    fn open() -> std::io::Result<Gate> {
        let listener = TcpListener::bind("127.0.0.1:0")?;
        let port = listener.local_addr()?.port();
        listener.set_nonblocking(true)?;
        let stop = Arc::new(AtomicBool::new(false));
        let done = stop.clone();
        std::thread::spawn(move || {
            while !done.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((c, _)) => {
                        let _ = std::thread::Builder::new().stack_size(256 << 10).spawn(move || {
                            let _ = relay(c);
                        });
                    }
                    Err(_) => std::thread::sleep(Duration::from_millis(10)),
                }
            }
        });
        Ok(Gate { port, stop })
    }
}
impl Drop for Gate {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

fn relay(mut c: TcpStream) -> std::io::Result<()> {
    c.set_nonblocking(false)?;
    c.set_read_timeout(Some(Duration::from_secs(20)))?;
    let mut head = vec![];
    let mut byte = [0u8];
    while !head.ends_with(b"\r\n\r\n") && head.len() < 32_768 {
        if c.read(&mut byte)? == 0 {
            return Ok(());
        }
        head.push(byte[0]);
    }
    let text = String::from_utf8_lossy(&head).into_owned();
    let mut first = text.lines().next().unwrap_or("").split(' ');
    let (method, target) = (first.next().unwrap_or(""), first.next().unwrap_or(""));
    let tunnel = method == "CONNECT";
    let place = if tunnel { target.to_string() } else { url::Url::parse(target).ok().and_then(|u| Some(format!("{}:{}", u.host_str()?, u.port_or_known_default()?))).unwrap_or_default() };
    let port_ok = place.rsplit(':').next().is_some_and(|p| ["80", "443", "8080", "8443"].contains(&p));
    let to = place.to_socket_addrs().ok().and_then(|mut a| a.find(|a| crate::net::is_public(a.ip()))).filter(|_| port_ok);
    let Some(mut s) = to.and_then(|a| TcpStream::connect_timeout(&a, Duration::from_secs(8)).ok()) else {
        return c.write_all(b"HTTP/1.1 403 Forbidden\r\ncontent-length: 0\r\nconnection: close\r\n\r\n");
    };
    s.set_read_timeout(Some(Duration::from_secs(20)))?;
    if tunnel {
        c.write_all(b"HTTP/1.1 200 OK\r\n\r\n")?;
    } else {
        // Plain HTTP: one request per connection, in origin form.
        let path = url::Url::parse(target).map(|u| u[url::Position::BeforePath..url::Position::AfterQuery].to_string()).unwrap_or_default();
        let rest = text.split_once("\r\n").map_or("", |x| x.1);
        let rest: String =
            rest.lines().filter(|l| !l.is_empty() && !l.to_ascii_lowercase().starts_with("proxy-") && !l.to_ascii_lowercase().starts_with("connection:")).map(|l| format!("{l}\r\n")).collect();
        s.write_all(format!("{method} {path} HTTP/1.1\r\n{rest}connection: close\r\n\r\n").as_bytes())?;
    }
    let (mut c2, mut s2) = (c.try_clone()?, s.try_clone()?);
    let up = std::thread::Builder::new().stack_size(256 << 10).spawn(move || {
        let _ = std::io::copy(&mut c2, &mut s2);
        let _ = s2.shutdown(Shutdown::Write);
    })?;
    let _ = std::io::copy(&mut s, &mut c);
    let _ = c.shutdown(Shutdown::Both);
    let _ = up.join();
    Ok(())
}

/// The page's HTML after its scripts have run.
pub fn rendered(url: &str, agent: &str, limit: Duration) -> Result<String, String> {
    let browser = chromium().ok_or("Rendering needs Chromium or Chrome, and neither was found.")?;
    // One browser at a time: it is by far the largest thing Colchis starts.
    static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _turn = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let gate = Gate::open().map_err(|e| e.to_string())?;
    let profile = std::env::temp_dir().join(format!("colchis-render-{}-{}", std::process::id(), gate.port));
    std::fs::create_dir(&profile).map_err(|e| e.to_string())?;
    let mut c = Command::new(browser);
    c.args([
        "--headless=new",
        "--dump-dom",
        "--virtual-time-budget=9000",
        "--no-first-run",
        "--disable-gpu",
        "--disable-extensions",
        "--disable-sync",
        "--disable-quic",
        "--mute-audio",
        "--disable-background-networking",
        "--disable-component-update",
        "--no-default-browser-check",
        "--password-store=basic",
        "--blink-settings=imagesEnabled=false",
        "--renderer-process-limit=1",
        "--force-webrtc-ip-handling-policy=disable_non_proxied_udp",
        "--proxy-bypass-list=<-loopback>",
    ])
    .arg(format!("--timeout={}", limit.as_millis().min(20_000)))
    .arg(format!("--proxy-server=http://127.0.0.1:{}", gate.port))
    .arg(format!("--user-data-dir={}", profile.display()))
    .arg(format!("--user-agent={agent}"))
    .arg(url)
    .env_remove("DISPLAY")
    .env_remove("WAYLAND_DISPLAY");
    let out = run(c, vec![], limit, 20_000_000);
    let _ = std::fs::remove_dir_all(&profile);
    out.map(|b| String::from_utf8_lossy(&b).into_owned()).filter(|s| s.len() > 60).ok_or("The browser returned nothing in time.".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn columns_mixed_up_in_a_list() {
        let bad = "as [3] Smith says\nReferences\nX. Bouthillier, O. Breuleux, P.[8] R. H. Byrd, G. M. Chin\nO. Firat, I. Goodfellow, [9] C. Chelba, T. Mikolov\n[10] R. Good. A title, 2010.\n";
        assert_eq!([mixed(bad.as_bytes()), mixed(b"[1] A. One\n[2] B. Two"), mixed(b"As [3] Smith says")], [2, 0, 0]);
    }
    /// What the browser gets when a page asks for something on this machine or network.
    #[test]
    fn the_gate_refuses_private_places_and_odd_ports() {
        let secret = TcpListener::bind("127.0.0.1:0").unwrap();
        // One browser at a time: it is by far the largest thing Colchis starts.
        static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let _turn = ONE.lock().unwrap_or_else(|e| e.into_inner());
        let gate = Gate::open().unwrap();
        let here = secret.local_addr().unwrap().port();
        for ask in [
            format!("CONNECT 127.0.0.1:{here} HTTP/1.1\r\n\r\n"),
            "CONNECT localhost:443 HTTP/1.1\r\n\r\n".into(),
            "CONNECT 192.168.1.1:443 HTTP/1.1\r\n\r\n".into(),
            "CONNECT [::1]:443 HTTP/1.1\r\n\r\n".into(),
            "GET http://169.254.169.254/latest/meta-data HTTP/1.1\r\n\r\n".into(),
            "CONNECT 1.1.1.1:22 HTTP/1.1\r\n\r\n".into(),
        ] {
            let mut c = TcpStream::connect(("127.0.0.1", gate.port)).unwrap();
            c.write_all(ask.as_bytes()).unwrap();
            let mut got = String::new();
            c.read_to_string(&mut got).unwrap();
            assert!(got.starts_with("HTTP/1.1 403"), "{ask} -> {got}");
        }
        secret.set_nonblocking(true).unwrap();
        assert!(secret.accept().is_err(), "something reached the private listener");
    }
    #[test]
    fn wide_line_spacing_is_undone() {
        let wide = (0..10).map(|i| format!("line {i} ")).collect::<Vec<_>>().join("\n\n") + "\n\n\nnext";
        assert!(text::even(&wide).starts_with("line 0\nline 1\n") && text::even(&wide).ends_with("line 9\n\nnext"));
        assert_eq!(text::even("\na\nb\n\n\nc\n"), "a\nb\n\nc");
    }
    #[test]
    fn a_broken_pdf_is_an_error() {
        if which("pdftotext").is_some() {
            assert!(pdf(b"%PDF-1.4 not really".to_vec(), Duration::from_secs(5)).is_err());
        }
    }
}
