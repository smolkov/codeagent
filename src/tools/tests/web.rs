//! `fetch_url` against a server on this machine (RFC 0046).

use serde_json::json;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

use super::Fixture;
use crate::config::Action;

/// A server that answers each path with fixed bytes; returns its port.
async fn server() -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        loop {
            let Ok((mut socket, _)) = listener.accept().await else {
                return;
            };
            tokio::spawn(async move {
                let mut head = Vec::new();
                let mut buf = [0u8; 1024];
                while !head.windows(4).any(|w| w == b"\r\n\r\n") {
                    let Ok(n) = socket.read(&mut buf).await else {
                        return;
                    };
                    if n == 0 {
                        return;
                    }
                    head.extend_from_slice(&buf[..n]);
                }
                let head = String::from_utf8_lossy(&head).into_owned();
                let path = head.split_whitespace().nth(1).unwrap_or("/").to_owned();
                let _ = socket.write_all(&answer(&path, port)).await;
                let _ = socket.shutdown().await;
            });
        }
    });
    port
}

fn response(status: &str, headers: &[(&str, &str)], body: &[u8]) -> Vec<u8> {
    let mut out = format!(
        "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n",
        body.len()
    );
    for (name, value) in headers {
        out.push_str(&format!("{name}: {value}\r\n"));
    }
    out.push_str("\r\n");
    let mut out = out.into_bytes();
    out.extend_from_slice(body);
    out
}

fn answer(path: &str, port: u16) -> Vec<u8> {
    let html = [("Content-Type", "text/html; charset=utf-8")];
    match path {
        "/page" => response(
            "200 OK",
            &html,
            b"<h1>Docs</h1><p>Read <a href=\"/api\">the API</a>.</p><script>evil()</script>",
        ),
        "/text" => response(
            "200 OK",
            &[("Content-Type", "text/plain")],
            "a\u{1b}[2Jb\n".as_bytes(),
        ),
        "/png" => response("200 OK", &[("Content-Type", "image/png")], b"\x89PNG\0\0"),
        "/missing" => response("404 Not Found", &html, b"<p>no such page</p>"),
        "/big" => response(
            "200 OK",
            &[("Content-Type", "text/plain")],
            &vec![b'x'; 6 << 20],
        ),
        "/same" => response("302 Found", &[("Location", "/page")], b""),
        "/loop" => response("302 Found", &[("Location", "/loop")], b""),
        "/away" => {
            let target = format!("http://localhost:{port}/page");
            response("302 Found", &[("Location", target.as_str())], b"")
        }
        "/private" => response("302 Found", &[("Location", "http://10.0.0.1/")], b""),
        _ => response("500 Internal Server Error", &[], b""),
    }
}

/// `fetch_url` allowed for this machine's address, which a rule names.
fn allowed() -> Fixture {
    Fixture::with("[permissions.allow]\nfetch_url = [\"127.0.0.1\"]\n")
}

#[tokio::test]
async fn a_page_as_text() {
    let port = server().await;
    let f = allowed();
    let text = f
        .ok(
            "fetch_url",
            json!({"url": format!("http://127.0.0.1:{port}/page")}),
        )
        .await;
    assert_eq!(
        text,
        format!(
            "http://127.0.0.1:{port}/page (200 OK, text/html, 75 B)\n\n# Docs\n\nRead [the API](http://127.0.0.1:{port}/api)."
        )
    );
    // Escape sequences of a text body are taken out.
    let text = f
        .ok(
            "fetch_url",
            json!({"url": format!("http://127.0.0.1:{port}/text")}),
        )
        .await;
    assert!(text.ends_with("\n\nab\n"), "{text:?}");
}

#[tokio::test]
async fn errors_and_limits() {
    let port = server().await;
    let f = allowed();
    let url = |p: &str| json!({"url": format!("http://127.0.0.1:{port}{p}")});
    let out = f.run("fetch_url", url("/png")).await;
    assert!(out.is_error);
    assert!(
        out.text
            .ends_with("image/png (6 B) is not text; fetch_url returns text only"),
        "{}",
        out.text
    );
    let out = f.run("fetch_url", url("/missing")).await;
    assert!(out.is_error);
    assert!(
        out.text
            .contains("(404 Not Found, text/html, 19 B)\n\nno such page"),
        "{}",
        out.text
    );
    let text = f
        .ok(
            "fetch_url",
            json!({"url": format!("http://127.0.0.1:{port}/big"), "max_chars": 10}),
        )
        .await;
    assert!(
        text.contains("(200 OK, text/plain, 5.0 MB, cut at 5 MiB)"),
        "{text}"
    );
    assert!(
        text.ends_with("xxxxxxxxxx\n… cut at 10 of 5 242 880 characters; ask with a larger max_chars (at most 30 000) for more"),
        "{}",
        text.lines().last().unwrap_or_default()
    );
    let e = f.failed(
        "fetch_url",
        json!({"url": "http://127.0.0.1/", "max_chars": 0}),
    );
    assert_eq!(e, "max_chars must be 1–30 000, not 0");
}

#[tokio::test]
async fn local_addresses_need_a_rule_naming_the_host() {
    let port = server().await;
    // Allowed for every host, but no rule names this one.
    let f = Fixture::with("[permissions]\nfetch_url = \"allow\"\n");
    let e = f.denied(
        "fetch_url",
        json!({"url": format!("http://127.0.0.1:{port}/page")}),
    );
    assert!(
        e.starts_with("denied: 127.0.0.1 is a private or local address (127.0.0.1)"),
        "{e}"
    );
    // A name is checked where it resolves, by the resolver the connection uses.
    let out = f
        .run(
            "fetch_url",
            json!({"url": format!("http://localhost:{port}/page")}),
        )
        .await;
    assert!(out.is_error);
    assert!(
        out.text
            .starts_with("denied: localhost is a private or local address"),
        "{}",
        out.text
    );
    // A wildcard does not name it.
    let g = Fixture::with("[permissions.allow]\nfetch_url = [\"*.localhost\"]\n");
    let out = g
        .run(
            "fetch_url",
            json!({"url": format!("http://a.localhost:{port}/page")}),
        )
        .await;
    assert!(out.is_error, "{}", out.text);
    // An exact rule does.
    let h = Fixture::with("[permissions.allow]\nfetch_url = [\"localhost\"]\n");
    let text = h
        .ok(
            "fetch_url",
            json!({"url": format!("http://localhost:{port}/page")}),
        )
        .await;
    assert!(text.contains("# Docs"), "{text}");
}

#[tokio::test]
async fn redirects_are_checked_again() {
    let port = server().await;
    let f = Fixture::with(
        "[permissions]\nfetch_url = \"allow\"\n\n[permissions.allow]\nfetch_url = [\"127.0.0.1\"]\n",
    );
    let url = |p: &str| json!({"url": format!("http://127.0.0.1:{port}{p}")});
    let text = f.ok("fetch_url", url("/same")).await;
    assert!(
        text.starts_with(&format!("http://127.0.0.1:{port}/page (200 OK")),
        "{text}"
    );
    let out = f.run("fetch_url", url("/loop")).await;
    assert!(out.text.ends_with("more than 5 redirects"), "{}", out.text);
    // Into the local network, which no rule names.
    let out = f.run("fetch_url", url("/private")).await;
    assert!(out.is_error);
    assert!(
        out.text
            .starts_with("denied: 10.0.0.1 is a private or local address"),
        "{}",
        out.text
    );
    // To a host that asks: the call stops and names the target.
    let g = allowed();
    let out = g
        .run(
            "fetch_url",
            json!({"url": format!("http://127.0.0.1:{port}/away")}),
        )
        .await;
    assert!(out.is_error);
    assert!(
        out.text.ends_with(&format!(
            "redirects to http://localhost:{port}/page, on another host that needs permission; call fetch_url with that URL to read it"
        )),
        "{}",
        out.text
    );
}

#[test]
fn rules_and_questions() {
    let f = Fixture::new();
    let call = f.ready("fetch_url", json!({"url": "https://Docs.RS/serde?q=1"}));
    assert_eq!(call.action(), Action::Ask);
    assert_eq!(call.summary, "https://docs.rs/serde?q=1");
    assert_eq!(call.proposals, [vec!["fetch_url(docs.rs)".to_owned()]]);
    assert!(call.accept_rules(&f.env, &call.proposals[0]).is_ok());
    let g = Fixture::with("[permissions.deny]\nweb = [\"*.evil.example\"]\n");
    let e = g.denied("fetch_url", json!({"url": "https://a.evil.example/"}));
    assert!(
        e.starts_with("denied by permission rule: deny web(*.evil.example)"),
        "{e}"
    );
    let e = f.failed("fetch_url", json!({"url": "ftp://example.com/"}));
    assert_eq!(e, "fetch_url reads http and https URLs, not ftp:");
}
