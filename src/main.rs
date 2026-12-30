use colchis::{App, Settings, mcp, mcp::Form, outside, read::ReadOpts, search::SearchOpts};
use std::io::IsTerminal;
use std::process::ExitCode;

const HELP: &str = "\
colchis: web search, page reading and typed data sources for agents

  colchis <address>                          read a page or PDF
  colchis '<question>'                       search

  colchis search <question> [--sites HOST/PATH,...] [--limit N] [--tokens N] [--since DATE] [--class NAME]... [--render]
  colchis read <url>... [--find WORDS] [--tokens N] [--offset N] [--whole] [--fresh] [--render]
  colchis map <site> [words] [--limit N]
  colchis crawl <url> [--limit N] [--depth N] [--wide]
  colchis extract <url> name=css ...         name=css@attr for an attribute, name=css* for a list
  colchis verify <file|url|->                check the sources of a draft, a paper or a reference list
  colchis library [words]                    list data providers, or show the ones that match
  colchis get <provider.operation> [value] [key=value]... [--limit N]
  colchis papers|code|law <question>         search one kind of source
  colchis mcp                                serve the same tools over stdio (Model Context Protocol)
  colchis doctor                             check the setup
  colchis cache [clear]

Add --json to any command for structured output.
Settings: COLCHIS_DATA, COLCHIS_CACHE_MB (512), COLCHIS_CONTACT, COLCHIS_COMMERCIAL, HTTPS_PROXY,
SSL_CERT_FILE, and optional provider keys listed by 'colchis doctor'.";

const COMMANDS: &[&str] = &["search", "read", "map", "crawl", "extract", "verify", "library", "get", "papers", "code", "law", "mcp", "doctor", "cache", "check", "help", "version"];

const MCP_HINT: &str = "\
colchis mcp is started by an agent, which talks to it over standard input. To add it:

  Claude Code   claude mcp add -s user colchis -- colchis mcp
  Codex         codex mcp add colchis -- colchis mcp
  Gemini CLI    gemini mcp add -s user colchis colchis mcp
  Others        { \"mcpServers\": { \"colchis\": { \"command\": \"colchis\", \"args\": [\"mcp\"] } } }

Waiting for an agent. Press Ctrl-C to stop.";

struct Args {
    words: Vec<String>,
    flags: Vec<(String, String)>,
}
impl Args {
    fn parse(raw: impl Iterator<Item = String>) -> Result<Args, String> {
        let mut a = Args { words: vec![], flags: vec![] };
        let mut raw = raw.peekable();
        while let Some(w) = raw.next() {
            match w.strip_prefix("--") {
                Some(f) if ["json", "whole", "fresh", "render", "wide"].contains(&f) => a.flags.push((f.into(), "1".into())),
                Some(f) => {
                    let (k, v) = match f.split_once('=') {
                        Some((k, v)) => (k.to_string(), v.to_string()),
                        None => (f.to_string(), raw.next().unwrap_or_default()),
                    };
                    // A misspelt option must not be dropped in silence.
                    let k = match k.as_str() {
                        "site" => "sites",
                        "classes" => "class",
                        "max-tokens" => "tokens",
                        k if ["sites", "class", "limit", "tokens", "since", "find", "offset", "depth"].contains(&k) => k,
                        _ => return Err(format!("unknown option --{k}; see colchis help")),
                    };
                    a.flags.push((k.into(), v));
                }
                None => a.words.push(w),
            }
        }
        Ok(a)
    }
    fn all(&self, k: &str) -> Vec<String> {
        self.flags.iter().filter(|f| f.0 == k).map(|f| f.1.clone()).collect()
    }
    fn list(&self, k: &str) -> Vec<String> {
        self.all(k).iter().flat_map(|v| v.split(',')).map(|v| v.trim().to_string()).filter(|v| !v.is_empty()).collect()
    }
    fn num(&self, k: &str, d: usize) -> usize {
        self.all(k).last().and_then(|v| v.parse().ok()).unwrap_or(d)
    }
    fn has(&self, k: &str) -> bool {
        self.flags.iter().any(|f| f.0 == k)
    }
}

fn main() -> ExitCode {
    let mut raw: Vec<String> = std::env::args().skip(1).collect();
    // An address or a question on its own needs no command word.
    if let Some(w) = raw.first().filter(|w| !w.starts_with('-') && !COMMANDS.contains(&w.as_str())) {
        if w.contains("://") || (w.contains('.') && !w.contains(char::is_whitespace)) {
            raw.insert(0, "read".into());
        } else if w.trim().contains(char::is_whitespace) {
            raw.insert(0, "search".into());
        }
    }
    let mut raw = raw.into_iter();
    let cmd = raw.next().unwrap_or_default();
    if cmd == "__pdf" {
        return outside::pdf_child();
    }
    let a = match Args::parse(raw) {
        Ok(a) => a,
        Err(e) => return fail(&e),
    };
    if matches!(cmd.as_str(), "" | "help" | "--help" | "-h") {
        say(HELP);
        return ExitCode::SUCCESS;
    }
    if matches!(cmd.as_str(), "--version" | "-V" | "version") {
        say(&format!("colchis {}", env!("CARGO_PKG_VERSION")));
        return ExitCode::SUCCESS;
    }
    let app = match App::new(Settings::from_env()) {
        Ok(a) => a,
        Err(e) => return fail(&e),
    };
    if cmd == "mcp" {
        if std::io::stdin().is_terminal() {
            eprintln!("{MCP_HINT}");
        }
        mcp::serve(app);
        return ExitCode::SUCCESS;
    }
    let mut args = serde_json::Map::new();
    let mut set = |k: &str, v: serde_json::Value| {
        args.insert(k.into(), v);
    };
    let joined = a.words.join(" ");
    let first = a.words.first().cloned().unwrap_or_default();
    let rest = a.words.get(1..).unwrap_or_default();
    let d = SearchOpts::default();
    let tool = match cmd.as_str() {
        "search" | "papers" | "code" | "law" => {
            set("question", joined.into());
            set("sites", a.list("sites").into());
            let mut classes = a.list("class");
            classes.extend(match cmd.as_str() {
                "papers" => Some("paper".to_string()),
                "search" => None,
                c => Some(c.to_string()),
            });
            set("classes", classes.into());
            set("limit", a.num("limit", d.limit).into());
            set("max_tokens", a.num("tokens", d.max_tokens).into());
            if let Some(s) = a.all("since").pop() {
                set("since", s.into());
            }
            set("render", a.has("render").into());
            "search"
        }
        "read" => {
            set("urls", a.words.clone().into());
            set("max_tokens", a.num("tokens", 100_000).into());
            set("offset", a.num("offset", 0).into());
            set("whole", a.has("whole").into());
            set("fresh", a.has("fresh").into());
            set("render", a.has("render").into());
            if let Some(s) = a.all("find").pop() {
                set("find", s.into());
            }
            "read"
        }
        "map" => {
            set("site", first.into());
            set("filter", rest.join(" ").into());
            set("limit", a.num("limit", 100).into());
            "map"
        }
        "crawl" => {
            set("url", first.into());
            set("limit", a.num("limit", 20).into());
            set("depth", a.num("depth", 2).into());
            set("wide", a.has("wide").into());
            "crawl"
        }
        "extract" => {
            set("url", first.into());
            let f: serde_json::Map<String, serde_json::Value> = rest.iter().filter_map(|w| w.split_once('=')).map(|(k, v)| (k.into(), v.into())).collect();
            set("fields", f.into());
            "extract"
        }
        "verify" => {
            if first.contains("://") {
                set("url", first.into());
            } else {
                match colchis::verify::file_text(if first.is_empty() { "-" } else { &first }) {
                    Ok(t) => set("text", t.into()),
                    Err(e) => return fail(&e),
                }
            }
            set("seconds", 900.into());
            "verify"
        }
        "library" => {
            set("find", joined.into());
            "library"
        }
        "get" => {
            let known = app.library.op(&first).map(|(_, o)| o);
            let mut f = serde_json::Map::new();
            let mut bare = vec![];
            for w in rest {
                match w.split_once('=').filter(|(k, _)| known.is_none_or(|o| o.params.contains_key(*k))) {
                    Some((k, v)) => _ = f.insert(k.into(), v.into()),
                    None => bare.push(w.as_str()),
                }
            }
            // `get pypi.package numpy`: a value without a name is the one the operation is about.
            if let (false, Some(o)) = (bare.is_empty(), known) {
                match o.main_param() {
                    Some(k) => _ = f.insert(k.into(), bare.join(" ").into()),
                    None => return fail(&format!("{first} takes {}; write name=value", o.params.keys().cloned().collect::<Vec<_>>().join(", "))),
                }
            }
            set("operation", first.into());
            set("params", f.into());
            set("limit", a.num("limit", 10).into());
            "get"
        }
        "doctor" => {
            say(&mcp::doctor(&app));
            return ExitCode::SUCCESS;
        }
        "check" => {
            return if mcp::live_check(&app, &a.words) { ExitCode::SUCCESS } else { ExitCode::FAILURE };
        }
        "cache" => {
            if first == "clear" {
                app.net.store.clear();
            }
            let (p, r, b) = app.net.store.stats();
            say(&format!("{p} pages, {r} API answers, {:.1} MB in {}", b as f64 / 1e6, app.settings.data.display()));
            return ExitCode::SUCCESS;
        }
        "__read_bench" => {
            for u in &a.words {
                match app.read(u, &ReadOpts::new(40)) {
                    Ok(p) => println!("{}", p.text),
                    Err(e) => println!("REFUSED {e}"),
                }
            }
            return ExitCode::SUCCESS;
        }
        c => {
            let near = COMMANDS.iter().find(|k| colchis::text::near(c, k)).map(|k| format!("Did you mean '{k}'? ")).unwrap_or_default();
            return fail(&format!("unknown command '{c}'. {near}See: colchis help"));
        }
    };
    let form = if a.has("json") {
        Form::Json
    } else if std::io::stdout().is_terminal() {
        Form::Person
    } else {
        Form::Agent
    };
    match mcp::call(&app, tool, &args.into(), form) {
        Ok(t) => {
            say(&t);
            ExitCode::SUCCESS
        }
        Err(e) => fail(&e),
    }
}

fn fail(e: &str) -> ExitCode {
    eprintln!("colchis: {e}");
    ExitCode::FAILURE
}

/// Print, and stop quietly when the reader (such as `head`) has seen enough.
fn say(text: &str) {
    use std::io::Write;
    if writeln!(std::io::stdout().lock(), "{text}").is_err() {
        std::process::exit(0);
    }
}

#[cfg(test)]
mod tests {
    use colchis::text::near;
    #[test]
    fn slips() {
        for w in ["serch", "saerch", "seaarch", "searhc", "seorch"] {
            assert!(near(w, "search"), "{w}");
        }
        assert!(!near("fetch", "search"));
    }
}
