//! robots.txt, following RFC 9309: longest match wins, allow wins a tie, `*` and `$` work.

#[derive(Debug, Clone, Default)]
pub struct Robots {
    rules: Vec<(bool, String)>,
    pub delay: Option<f32>,
    pub sitemaps: Vec<String>,
}

impl Robots {
    /// Pick the group for `agent` (a product token such as "colchis"), else the `*` group.
    pub fn parse(text: &str, agent: &str) -> Robots {
        let agent = agent.to_ascii_lowercase();
        let (mut mine, mut star) = (Robots::default(), Robots::default());
        let (mut found, mut sitemaps) = (false, vec![]);
        let (mut in_mine, mut in_star, mut in_header) = (false, false, false);
        for line in text.trim_start_matches('\u{feff}').lines() {
            let line = line.split('#').next().unwrap_or("").trim();
            let Some((key, value)) = line.split_once(':') else { continue };
            let (key, value) = (key.trim().to_ascii_lowercase(), value.trim());
            match key.as_str() {
                "user-agent" => {
                    if !in_header {
                        (in_mine, in_star) = (false, false);
                    }
                    in_header = true;
                    let v = value.to_ascii_lowercase();
                    let token = v.split(['/', ' ']).next().unwrap_or("");
                    if token == "*" {
                        in_star = true;
                    } else if token == agent {
                        (in_mine, found) = (true, true);
                    }
                }
                "sitemap" => sitemaps.push(value.to_string()),
                "allow" | "disallow" | "crawl-delay" => {
                    in_header = false;
                    for (on, group) in [(in_mine, &mut mine), (in_star, &mut star)] {
                        if !on {
                            continue;
                        }
                        if key == "crawl-delay" {
                            group.delay = value.parse().ok().filter(|d: &f32| d.is_finite() && *d >= 0.0);
                        } else if !value.is_empty() {
                            group.rules.push((key == "allow", value.to_string()));
                        }
                    }
                }
                _ => {}
            }
        }
        let mut chosen = if found { mine } else { star };
        chosen.sitemaps = sitemaps;
        chosen
    }

    pub fn allowed(&self, path: &str) -> bool {
        let mut best: Option<(usize, bool)> = None;
        for (allow, pattern) in &self.rules {
            if matches(pattern, path) {
                let n = pattern.len();
                if best.is_none_or(|(b, a)| n > b || (n == b && *allow && !a)) {
                    best = Some((n, *allow));
                }
            }
        }
        best.is_none_or(|(_, allow)| allow)
    }
}

fn matches(pattern: &str, path: &str) -> bool {
    let (pattern, anchored) = match pattern.strip_suffix('$') {
        Some(p) => (p, true),
        None => (pattern, false),
    };
    let mut parts = pattern.split('*');
    let first = parts.next().unwrap_or("");
    if !path.starts_with(first) {
        return false;
    }
    let mut at = first.len();
    let rest: Vec<&str> = parts.collect();
    for (i, part) in rest.iter().enumerate() {
        if anchored && i + 1 == rest.len() {
            return path.len() >= at + part.len() && path.ends_with(part);
        }
        match path[at..].find(part) {
            Some(p) => at += p + part.len(),
            None => return false,
        }
    }
    !anchored || at == path.len()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn groups_and_precedence() {
        let t = "User-agent: other\nDisallow: /\n\nUser-agent: *\nDisallow: /private\nAllow: /private/ok\nCrawl-delay: 2\nSitemap: https://a/s.xml";
        let r = Robots::parse(t, "colchis");
        assert!(r.allowed("/x") && !r.allowed("/private/x") && r.allowed("/private/ok/1"));
        assert_eq!((r.delay, r.sitemaps.len()), (Some(2.0), 1));
        let r = Robots::parse("User-agent: a\nUser-agent: Colchis\nDisallow: /\nUser-agent: *\nAllow: /", "colchis");
        assert!(!r.allowed("/"));
    }
    #[test]
    fn wildcards() {
        assert!(matches("/*.pdf$", "/a/b.pdf") && !matches("/*.pdf$", "/a/b.pdf?x"));
        assert!(matches("/a*c", "/abbbcd") && !matches("/a*c", "/abd"));
        assert!(matches("/a$", "/a") && !matches("/a$", "/ab"));
        assert!(matches("/*a*a$", "/aa") && !matches("/a*a$", "/a"));
    }
}
