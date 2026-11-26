//! `fetch_url` (see `spec/tools-web.md`, "fetch_url"; RFC 0046).
//!
//! The guards, from the review of RFC 0046 (`spec/security.md`,
//! "Findings"): no proxy, so the address check is the real one; every
//! address a name resolves to is checked by the resolver the connection
//! uses (no DNS rebinding); addresses in the URL are checked here;
//! redirects are followed by hand and checked like the first URL; the
//! body is read up to a limit, without decompression; HTML is converted in
//! linear time.

use std::error::Error as _;
use std::fmt;
use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

use reqwest::header::{ACCEPT, ACCEPT_ENCODING, CONTENT_TYPE, LOCATION};
use serde::Deserialize;
use tokio_util::sync::CancellationToken;
use url::Url;

use crate::config::{Action, Tool};

use super::output::{ToolOutput, group};
use super::question::Details;
use super::{Call, Env, Failure, Op as AnyOp};

/// The whole call, redirects included.
const TIMEOUT: Duration = Duration::from_secs(10);
/// Bytes of a body read.
const MAX_BODY: usize = 5 << 20;
const MAX_URL: usize = 2000;
const MAX_REDIRECTS: usize = 5;
const DEFAULT_CHARS: u64 = 20_000;
/// The model gets at most this much of any result (`output::MODEL_CHARS`).
const MAX_CHARS: u64 = 30_000;
/// Characters of the body of an error status kept.
const ERROR_CHARS: usize = 2000;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Args {
    url: String,
    max_chars: Option<u64>,
}

#[derive(Debug)]
pub struct Op {
    pub url: Url,
    pub host: String,
    max_chars: usize,
}

/// Whether the session's commands have no network (`[sandbox] network =
/// false`); then `fetch_url` is not offered.
pub fn no_network(env: &Env) -> bool {
    env.workspace
        .children()
        .sandbox
        .as_ref()
        .is_some_and(|s| !s.network)
}

pub(super) fn prepare(env: &Env, args: Result<Args, Failure>) -> Result<Call, Failure> {
    let args = args?;
    if no_network(env) {
        return Err("fetch_url is not available: [sandbox] network = false"
            .to_owned()
            .into());
    }
    let url = check_url(&args.url)?;
    let host = url.host_str().unwrap_or_default().to_owned();
    let checker = env.checker();
    let decision = checker.check_host(Tool::FetchUrl, &host);
    if decision.action == Action::Deny {
        return Err(Failure::Denied(decision.denial()));
    }
    let private = checker.names_host(Tool::FetchUrl, &host);
    if let Some(ip) = literal(&url)
        && !public(ip)
        && !private
    {
        return Err(Failure::Denied(private_denial(&host, ip)));
    }
    let max_chars = args.max_chars.unwrap_or(DEFAULT_CHARS);
    if !(1..=MAX_CHARS).contains(&max_chars) {
        return Err(format!(
            "max_chars must be 1–{}, not {max_chars}",
            group(MAX_CHARS as usize)
        )
        .into());
    }
    let shown = url.to_string();
    Ok(Call {
        summary: crate::text::cut(&shown, 200, true),
        details: Details::FetchUrl {
            url: shown,
            host: host.clone(),
            private,
        },
        proposals: vec![vec![format!("fetch_url({host})")]],
        decision,
        denial: None,
        op: AnyOp::Fetch(Op {
            url,
            host,
            max_chars: usize::try_from(max_chars).unwrap_or(usize::MAX),
        }),
    })
}

/// A URL `fetch_url` may ask for: `http` or `https`, a host, no user or
/// password, at most [`MAX_URL`] characters.
fn check_url(text: &str) -> Result<Url, Failure> {
    let text = text.trim();
    if text.chars().count() > MAX_URL {
        return Err(format!("the URL has more than {MAX_URL} characters").into());
    }
    let url = Url::parse(text).map_err(|e| Failure::Error(format!("invalid URL: {e}")))?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err(format!("fetch_url reads http and https URLs, not {}:", url.scheme()).into());
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err("a URL with a user name or password is not fetched"
            .to_owned()
            .into());
    }
    if url.host_str().is_none_or(str::is_empty) {
        return Err("the URL has no host".to_owned().into());
    }
    Ok(url)
}

/// The address in a URL's host, if it is one.
fn literal(url: &Url) -> Option<IpAddr> {
    match url.host()? {
        url::Host::Ipv4(ip) => Some(IpAddr::V4(ip)),
        url::Host::Ipv6(ip) => Some(IpAddr::V6(ip)),
        url::Host::Domain(_) => None,
    }
}

/// An address on the public internet: not loopback, private, link-local,
/// shared, documentation, multicast or reserved; IPv6 forms that carry an
/// IPv4 address are judged by it.
pub fn public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            let [a, b, ..] = v4.octets();
            !(v4.is_loopback()
                || v4.is_private()
                || v4.is_link_local()
                || v4.is_broadcast()
                || v4.is_documentation()
                || v4.is_unspecified()
                || v4.is_multicast()
                || a == 0
                || a >= 240
                || (a == 100 && (64..128).contains(&b))
                || (a == 198 && (b == 18 || b == 19))
                || (a == 192 && b == 0 && v4.octets().get(2) == Some(&0)))
        }
        IpAddr::V6(v6) => {
            if let Some(v4) = v6.to_ipv4_mapped() {
                return public(IpAddr::V4(v4));
            }
            let s = v6.segments();
            let first = s.first().copied().unwrap_or(0);
            // NAT64 (64:ff9b::/96) and 6to4 (2002::/16) carry an IPv4 address.
            if first == 0x64 && s.get(1) == Some(&0xff9b) {
                let o = v6.octets();
                let v4 = std::net::Ipv4Addr::new(
                    o.get(12).copied().unwrap_or(0),
                    o.get(13).copied().unwrap_or(0),
                    o.get(14).copied().unwrap_or(0),
                    o.get(15).copied().unwrap_or(0),
                );
                return public(IpAddr::V4(v4));
            }
            if first == 0x2002 {
                let o = v6.octets();
                let v4 = std::net::Ipv4Addr::new(
                    o.get(2).copied().unwrap_or(0),
                    o.get(3).copied().unwrap_or(0),
                    o.get(4).copied().unwrap_or(0),
                    o.get(5).copied().unwrap_or(0),
                );
                return public(IpAddr::V4(v4));
            }
            !(v6.is_loopback()
                || v6.is_unspecified()
                || v6.is_multicast()
                || v6.is_unique_local()
                || v6.is_unicast_link_local()
                || (first & 0xffc0) == 0xfec0
                || (first == 0x2001 && s.get(1) == Some(&0x0db8))
                || s.iter().take(6).all(|&x| x == 0))
        }
    }
}

fn private_denial(host: &str, ip: IpAddr) -> String {
    format!(
        "denied: {host} is a private or local address ({ip}); fetch_url reaches one only when a rule names the host, e.g. fetch_url({host})"
    )
}

/// A name that resolved to an address [`public`] refuses.
#[derive(Debug)]
struct PrivateAddress {
    host: String,
    ip: IpAddr,
}

impl fmt::Display for PrivateAddress {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&private_denial(&self.host, self.ip))
    }
}

impl std::error::Error for PrivateAddress {}

/// Resolves names for the connection and refuses private addresses,
/// unless a rule names the host. The connection uses only the addresses
/// returned here, so a second lookup cannot answer differently.
struct Guard {
    env: Env,
}

impl reqwest::dns::Resolve for Guard {
    fn resolve(&self, name: reqwest::dns::Name) -> reqwest::dns::Resolving {
        let host = name.as_str().to_owned();
        let private_ok = self.env.checker().names_host(Tool::FetchUrl, &host);
        Box::pin(async move {
            let addrs: Vec<SocketAddr> =
                tokio::net::lookup_host((host.as_str(), 0)).await?.collect();
            if !private_ok && let Some(bad) = addrs.iter().find(|a| !public(a.ip())) {
                return Err(Box::new(PrivateAddress { host, ip: bad.ip() })
                    as Box<dyn std::error::Error + Send + Sync>);
            }
            Ok(Box::new(addrs.into_iter()) as reqwest::dns::Addrs)
        })
    }
}

/// A failure that ends the call: its text is the result.
struct Stop(String);

impl Op {
    pub(super) fn recheck(&self, env: &Env) -> Action {
        env.checker().check_host(Tool::FetchUrl, &self.host).action
    }

    pub async fn run(self, env: &Env, cancel: CancellationToken) -> ToolOutput {
        let work = self.fetch(env);
        tokio::select! {
            () = cancel.cancelled() => ToolOutput::error("cancelled by the user"),
            result = tokio::time::timeout(TIMEOUT, work) => match result {
                Ok(Ok(output)) => output,
                Ok(Err(Stop(text))) => ToolOutput::error(text),
                Err(_) => ToolOutput::error(format!("{}: no complete answer within {} s", self.url, TIMEOUT.as_secs())),
            },
        }
    }

    async fn fetch(&self, env: &Env) -> Result<ToolOutput, Stop> {
        let client = client(env)?;
        let mut url = self.url.clone();
        let mut hops = 0;
        let response = loop {
            let host = url.host_str().unwrap_or_default().to_owned();
            if let Some(ip) = literal(&url)
                && !public(ip)
                && !env.checker().names_host(Tool::FetchUrl, &host)
            {
                return Err(Stop(private_denial(&host, ip)));
            }
            let response = client
                .get(url.clone())
                .header(
                    ACCEPT,
                    "text/html, text/*;q=0.9, application/json;q=0.8, */*;q=0.1",
                )
                .header(ACCEPT_ENCODING, "identity")
                .send()
                .await
                .map_err(|e| Stop(network_error(&url, &e)))?;
            if !response.status().is_redirection() {
                break response;
            }
            let Some(location) = response
                .headers()
                .get(LOCATION)
                .and_then(|v| v.to_str().ok())
            else {
                break response;
            };
            hops += 1;
            if hops > MAX_REDIRECTS {
                return Err(Stop(format!(
                    "{}: more than {MAX_REDIRECTS} redirects",
                    self.url
                )));
            }
            let next = url
                .join(location)
                .map_err(|e| Stop(format!("{url} redirects to an invalid URL: {e}")))
                .and_then(|next| check_url(next.as_str()).map_err(|e| Stop(failure_text(e))))?;
            let next_host = next.host_str().unwrap_or_default();
            if next_host != self.host {
                let decision = env.checker().check_host(Tool::FetchUrl, next_host);
                match decision.action {
                    Action::Allow => {}
                    Action::Deny => {
                        return Err(Stop(format!(
                            "{url} redirects to {next}: {}",
                            decision.denial()
                        )));
                    }
                    Action::Ask => {
                        return Err(Stop(format!(
                            "{url} redirects to {next}, on another host that needs permission; call fetch_url with that URL to read it"
                        )));
                    }
                }
            }
            url = next;
        };
        self.read(response, &url).await
    }

    async fn read(&self, mut response: reqwest::Response, url: &Url) -> Result<ToolOutput, Stop> {
        let status = response.status();
        let mime = response
            .headers()
            .get(CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .map(|v| {
                v.split(';')
                    .next()
                    .unwrap_or_default()
                    .trim()
                    .to_ascii_lowercase()
            });
        let mut body: Vec<u8> = Vec::new();
        let mut cut = false;
        while let Some(chunk) = response
            .chunk()
            .await
            .map_err(|e| Stop(network_error(url, &e)))?
        {
            let room = MAX_BODY - body.len();
            if chunk.len() > room {
                body.extend_from_slice(chunk.get(..room).unwrap_or_default());
                cut = true;
                break;
            }
            body.extend_from_slice(&chunk);
        }
        let kind = kind_of(mime.as_deref(), &body);
        let shown_type = mime.clone().unwrap_or_else(|| "no content type".to_owned());
        let size = bytes_text(body.len()) + if cut { ", cut at 5 MiB" } else { "" };
        let Some(kind) = kind else {
            return Err(Stop(format!(
                "{url}: {shown_type} ({size}) is not text; fetch_url returns text only"
            )));
        };
        let base = url.clone();
        let text = tokio::task::spawn_blocking(move || {
            let raw = String::from_utf8_lossy(&body);
            let text = match kind {
                Kind::Html => super::html::to_text(&raw, &base),
                Kind::Text => raw.into_owned(),
            };
            // Escape sequences, controls and bidirectional characters out:
            // the text is shown to the user, not only to the model.
            crate::text::safe::terminal(&text).into_owned()
        })
        .await
        .map_err(|e| Stop(format!("{url}: converting the page failed: {e}")))?;
        let status_text = format!(
            "{} {}",
            status.as_u16(),
            status.canonical_reason().unwrap_or_default()
        );
        let head = format!("{url} ({}, {shown_type}, {size})", status_text.trim());
        if !status.is_success() {
            let excerpt: String = text.chars().take(ERROR_CHARS).collect();
            return Ok(ToolOutput::error(format!("{head}\n\n{excerpt}")));
        }
        let total = text.chars().count();
        let body = if total > self.max_chars {
            let kept: String = text.chars().take(self.max_chars).collect();
            format!(
                "{kept}\n… cut at {} of {} characters; ask with a larger max_chars (at most {}) for more",
                group(self.max_chars),
                group(total),
                group(MAX_CHARS as usize)
            )
        } else {
            text
        };
        Ok(ToolOutput::ok(format!("{head}\n\n{body}")))
    }
}

/// The client of one call: no proxy, no redirects of its own, no cookies,
/// the guarded resolver.
fn client(env: &Env) -> Result<reqwest::Client, Stop> {
    let bundled = webpki_root_certs::TLS_SERVER_ROOT_CERTS
        .iter()
        .filter_map(|der| reqwest::Certificate::from_der(der.as_ref()).ok());
    reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .dns_resolver(Arc::new(Guard { env: env.clone() }))
        .connect_timeout(TIMEOUT)
        .tls_certs_merge(bundled)
        .user_agent(concat!("codeagent/", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(|e| Stop(format!("HTTP client: {e}")))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Html,
    Text,
}

/// How a body is shown, or `None` for one that is not text.
fn kind_of(mime: Option<&str>, body: &[u8]) -> Option<Kind> {
    match mime {
        Some("text/html" | "application/xhtml+xml") => Some(Kind::Html),
        Some(m)
            if m.starts_with("text/")
                || m.ends_with("+json")
                || m.ends_with("+xml")
                || matches!(
                    m,
                    "application/json"
                        | "application/xml"
                        | "application/javascript"
                        | "application/x-javascript"
                        | "application/toml"
                        | "application/yaml"
                        | "application/x-yaml"
                ) =>
        {
            Some(Kind::Text)
        }
        Some(_) => None,
        None => {
            let start = body.get(..body.len().min(8192)).unwrap_or_default();
            if start.contains(&0) {
                None
            } else if String::from_utf8_lossy(start)
                .trim_start()
                .to_ascii_lowercase()
                .starts_with("<!doctype html")
                || String::from_utf8_lossy(start)
                    .trim_start()
                    .starts_with("<html")
            {
                Some(Kind::Html)
            } else {
                Some(Kind::Text)
            }
        }
    }
}

fn bytes_text(n: usize) -> String {
    if n < 1024 {
        format!("{n} B")
    } else if n < 1 << 20 {
        format!("{} KB", n / 1024)
    } else {
        format!("{:.1} MB", n as f64 / f64::from(1u32 << 20))
    }
}

fn failure_text(failure: Failure) -> String {
    match failure {
        Failure::Denied(text) | Failure::Error(text) => text,
    }
}

/// The error of a request, with the private-address refusal of the
/// resolver as it is.
fn network_error(url: &Url, e: &reqwest::Error) -> String {
    let mut source = e.source();
    while let Some(err) = source {
        if let Some(private) = err.downcast_ref::<PrivateAddress>() {
            return private.to_string();
        }
        source = err.source();
    }
    if e.is_connect() {
        format!("{url}: could not connect: {e}")
    } else {
        format!("{url}: {e}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn public_addresses() {
        for ip in [
            "127.0.0.1",
            "10.1.2.3",
            "172.16.0.1",
            "192.168.1.1",
            "169.254.169.254",
            "100.64.0.1",
            "0.0.0.0",
            "255.255.255.255",
            "198.18.0.1",
            "::1",
            "::",
            "fc00::1",
            "fd12::1",
            "fe80::1",
            "::ffff:127.0.0.1",
            "::ffff:10.0.0.1",
            "64:ff9b::a00:1",
            "2002:7f00:1::",
            "2001:db8::1",
            "::127.0.0.1",
        ] {
            let ip: IpAddr = ip.parse().unwrap();
            assert!(!public(ip), "{ip}");
        }
        for ip in [
            "93.184.216.34",
            "1.1.1.1",
            "2606:4700::1111",
            "::ffff:1.1.1.1",
        ] {
            let ip: IpAddr = ip.parse().unwrap();
            assert!(public(ip), "{ip}");
        }
    }

    #[test]
    fn urls() {
        let err = |u: &str| match check_url(u) {
            Err(f) => failure_text(f),
            Ok(url) => panic!("{url}"),
        };
        assert_eq!(
            err("file:///etc/passwd"),
            "fetch_url reads http and https URLs, not file:"
        );
        assert_eq!(
            err("https://user:pw@example.com/"),
            "a URL with a user name or password is not fetched"
        );
        assert!(err("not a url").starts_with("invalid URL"));
        let long = format!("https://example.com/{}", "a".repeat(2000));
        assert_eq!(err(&long), "the URL has more than 2000 characters");
        // The host as rules see it: lowercase, ASCII.
        let Ok(url) = check_url("https://Bücher.Example/x") else {
            panic!("not parsed")
        };
        assert_eq!(url.host_str(), Some("xn--bcher-kva.example"));
    }

    #[test]
    fn kinds() {
        assert_eq!(kind_of(Some("text/html"), b""), Some(Kind::Html));
        assert_eq!(
            kind_of(Some("application/vnd.api+json"), b""),
            Some(Kind::Text)
        );
        assert_eq!(kind_of(Some("image/png"), b""), None);
        assert_eq!(kind_of(None, b"\x89PNG\0\0"), None);
        assert_eq!(kind_of(None, b"  <!DOCTYPE html><p>x"), Some(Kind::Html));
        assert_eq!(kind_of(None, b"plain"), Some(Kind::Text));
        assert_eq!(bytes_text(34 * 1024 + 5), "34 KB");
    }
}
