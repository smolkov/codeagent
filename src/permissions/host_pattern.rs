//! Host patterns of `fetch_url` (see `spec/config.md`, "Host patterns";
//! RFC 0046): `docs.rs`, `*.github.com`, `127.0.0.1`, `[::1]`.

use std::fmt;

/// A host as a URL gives it: lowercase, international names in their
/// ASCII (`xn--`) form, IPv6 in brackets.
#[derive(Debug, Clone)]
pub struct HostPattern {
    text: String,
    /// `*.` before `base`: the subdomains of `base`, not `base` itself.
    wildcard: bool,
    base: String,
}

impl HostPattern {
    pub fn parse(text: &str) -> Result<HostPattern, String> {
        let trimmed = text.trim();
        let (wildcard, rest) = match trimmed.strip_prefix("*.") {
            Some(rest) => (true, rest),
            None => (false, trimmed),
        };
        if rest.is_empty() {
            return Err(format!(
                "host pattern `{text}` is empty; name a host, e.g. docs.rs or *.github.com"
            ));
        }
        if rest.contains(['*', '?', '/', ':', '@']) && !rest.starts_with('[') {
            return Err(format!(
                "host pattern `{text}`: only a host, with `*.` at the start for its subdomains; no scheme, path or port"
            ));
        }
        // The URL parser gives the same form a fetched URL has.
        let base = match url::Host::parse(rest) {
            Ok(url::Host::Domain(d)) => d,
            Ok(url::Host::Ipv4(ip)) if !wildcard => ip.to_string(),
            Ok(url::Host::Ipv6(ip)) if !wildcard => format!("[{ip}]"),
            Ok(_) => {
                return Err(format!(
                    "host pattern `{text}`: `*.` is for names, not addresses"
                ));
            }
            Err(e) => return Err(format!("host pattern `{text}`: {e}")),
        };
        Ok(HostPattern {
            text: trimmed.to_owned(),
            wildcard,
            base,
        })
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    /// `host` as `url::Url::host_str` gives it.
    pub fn matches(&self, host: &str) -> bool {
        let host = host.trim_end_matches('.');
        if self.wildcard {
            host.strip_suffix(self.base.as_str())
                .is_some_and(|front| front.len() > 1 && front.ends_with('.'))
        } else {
            host == self.base
        }
    }

    /// Names exactly this host, without `*.`: such a rule may open a
    /// private address.
    pub fn names(&self, host: &str) -> bool {
        !self.wildcard && self.matches(host)
    }
}

impl fmt::Display for HostPattern {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hosts() {
        let p = HostPattern::parse("docs.rs").unwrap();
        assert!(p.matches("docs.rs"));
        assert!(p.matches("docs.rs."));
        assert!(!p.matches("a.docs.rs"));
        assert!(!p.matches("xdocs.rs"));
        assert!(p.names("docs.rs"));
        let p = HostPattern::parse("*.github.com").unwrap();
        assert!(p.matches("raw.github.com"));
        assert!(p.matches("a.b.github.com"));
        assert!(!p.matches("github.com"));
        assert!(!p.matches("evilgithub.com"));
        assert!(!p.names("raw.github.com"));
        // Case and international names as a URL gives them.
        let p = HostPattern::parse("Docs.RS").unwrap();
        assert!(p.matches("docs.rs"));
        let p = HostPattern::parse("bücher.example").unwrap();
        assert!(p.matches("xn--bcher-kva.example"));
        let p = HostPattern::parse("[::1]").unwrap();
        assert!(p.names("[::1]"));
        assert!(HostPattern::parse("127.0.0.1").unwrap().names("127.0.0.1"));
    }

    #[test]
    fn errors() {
        for bad in [
            "",
            "*.",
            "https://docs.rs",
            "docs.rs/x",
            "docs.rs:443",
            "a*b.com",
            "*.10.0.0.1",
        ] {
            assert!(HostPattern::parse(bad).is_err(), "{bad}");
        }
    }
}
