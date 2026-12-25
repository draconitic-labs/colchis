//! Programs Colchis may start: pdftotext for PDFs, and Chromium for pages built by JavaScript.
//! pdftotext runs with memory and time limits and, where bubblewrap is installed, without network
//! or access to your files. Chromium runs in its own sandbox behind a filtering proxy.
use std::io::{Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream, ToSocketAddrs};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

pub fn which(name: &str) -> Option<PathBuf> {
    std::env::split_paths(&std::env::var_os("PATH")?).map(|d| d.join(name)).find(|p| p.is_file())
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

/// Text of a PDF with one heading per page.
pub fn pdf(bytes: Vec<u8>, limit: Duration) -> Result<String, String> {
    let tool = which("pdftotext").ok_or("This is a PDF, and pdftotext (package poppler-utils) is not installed.")?;
    let args = ["-q", "-enc", "UTF-8", "-", "-"];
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
            "--",
        ]);
        c.arg(inner.get_program()).args(inner.get_args());
        Some(c)
    };
    let mut probe = Command::new(&tool);
    probe.arg("-v");
    let works = boxed(&probe).and_then(|mut c| c.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status().ok()).is_some_and(|s| s.success());
    let job = if works { boxed(&plain()).unwrap_or_else(plain) } else { plain() };
    let out = run(job, bytes, limit, 40_000_000).filter(|o| !o.is_empty()).ok_or("The PDF could not be read; it may be damaged or encrypted.")?;
    let text = String::from_utf8_lossy(&out);
    let mut md = String::new();
    for (i, page) in text.split('\u{c}').enumerate() {
        let page = page.trim();
        if !page.is_empty() {
            md += &format!("## Page {}\n\n{page}\n\n", i + 1);
        }
    }
    if md.trim().is_empty() {
        return Err("The PDF holds no text; it is probably a scan.".into());
    }
    Ok(md.chars().filter(|c| !crate::html::invisible(*c)).collect())
}

pub fn chromium() -> Option<PathBuf> {
    ["chromium-browser", "chromium", "google-chrome", "google-chrome-stable"].iter().find_map(|n| which(n))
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
    fn a_broken_pdf_is_an_error() {
        if which("pdftotext").is_some() {
            assert!(pdf(b"%PDF-1.4 not really".to_vec(), Duration::from_secs(5)).is_err());
        }
    }
}
