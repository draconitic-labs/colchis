//! Colchis: web search, page reading and typed data sources for agents, on your own machine.
pub mod cite;
pub mod finder;
pub mod html;
pub mod library;
pub mod mcp;
pub mod net;
pub mod outside;
pub mod read;
pub mod robots;
pub mod search;
pub mod site;
pub mod store;
pub mod text;
pub mod verify;
pub mod wikitext;
pub mod word;

use library::Library;
use net::Net;
use std::path::PathBuf;
use std::sync::Arc;

/// Settings come from the environment, so there is no file to manage.
#[derive(Debug, Clone)]
pub struct Settings {
    pub data: PathBuf,
    pub connectors: PathBuf,
    pub cache_mb: u64,
    pub contact: Option<String>,
    pub commercial: bool,
}

impl Settings {
    pub fn from_env() -> Settings {
        let var = |k: &str| std::env::var(k).ok().filter(|v| !v.is_empty());
        let home = PathBuf::from(var("HOME").or_else(|| var("USERPROFILE")).unwrap_or_else(|| ".".into()));
        let dir = |k: &str, d: &str| var(k).map(PathBuf::from).unwrap_or_else(|| home.join(d)).join("colchis");
        Settings {
            data: var("COLCHIS_DATA").map(PathBuf::from).unwrap_or_else(|| dir("XDG_CACHE_HOME", ".cache")),
            connectors: dir("XDG_CONFIG_HOME", ".config").join("connectors"),
            cache_mb: var("COLCHIS_CACHE_MB").and_then(|v| v.parse().ok()).unwrap_or(512),
            contact: var("COLCHIS_CONTACT"),
            commercial: var("COLCHIS_COMMERCIAL").is_some_and(|v| v != "0"),
        }
    }
}

pub struct App {
    pub net: Net,
    pub library: Library,
    pub atlas: site::Atlas,
    pub settings: Settings,
}

impl App {
    pub fn new(settings: Settings) -> Result<Arc<App>, String> {
        let file = settings.data.join("colchis.db");
        let store = store::Store::open(&file, settings.cache_mb).map_err(|e| format!("cannot open {}: {e}", file.display()))?;
        #[cfg(unix)]
        {
            // What you read is private to your account.
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&settings.data, std::fs::Permissions::from_mode(0o700));
        }
        let net = Net::new(Arc::new(store), settings.contact.as_deref());
        let library = Library::load(Some(&settings.connectors), settings.commercial);
        Ok(Arc::new(App { net, library, atlas: site::Atlas::load(), settings }))
    }
    #[doc(hidden)]
    pub fn for_tests() -> Arc<App> {
        let settings = Settings { data: PathBuf::new(), connectors: PathBuf::new(), cache_mb: 64, contact: None, commercial: false };
        let net = Net::local_for_tests(Arc::new(store::Store::memory()));
        Arc::new(App { net, library: Library::load(None, false), atlas: site::Atlas::load(), settings })
    }
}
