# Tools: web

Reading web pages. Part of the [Tools](tools.md) specification; the rules for all tools are in its "Common rules".

## fetch_url

Reads a web page or a raw file over `http` or `https` and returns it as
text (RFC 0046).

```json
{"url": "https://docs.rs/serde/latest/serde/", "max_chars": 20000}
```

| Argument | Required | Meaning |
|----------|----------|---------|
| `url` | yes | An `http` or `https` URL, at most 2 000 characters. |
| `max_chars` | no | Characters of the text returned, 1–30 000. Default 20 000. |

- One `GET`, with `Accept-Encoding: identity`: nothing is decompressed.
  No cookies, no `Authorization`, no `Referer`; the user agent is
  `codeagent/VERSION`. Never through a proxy, also when the environment
  names one: a proxy would resolve the host itself, out of reach of the
  address check below.
- Refused before anything is sent: another scheme (`fetch_url reads http
  and https URLs, not file:`), a URL with a user name or password, a URL
  without a host, a longer one.
- **Limits:** 10 s for the whole call, redirects included; 5 MiB of body
  read, the rest is left (`cut at 5 MiB` in the first line).
- **Content:**
  - `text/html` and `application/xhtml+xml` become Markdown-like text:
    headings as `#`, lists as `-` and `1.`, `pre` as code fences, `code` in
    backticks, table cells with ` | `, images as `[image: ALT]`, links as
    `[text](URL)` with the URL made absolute (only `http` and `https`
    links; others stay plain text). `script`, `style`, `head`, `svg`,
    `template`, `noscript`, `iframe` and the like are left out; whitespace
    is collapsed outside `pre`. The conversion reads the page once, without
    building a tree, so its time grows with the page's size only; lists
    nested deeper than 32 are indented as the 32nd.
  - Other `text/*` types, JSON, XML, YAML, TOML and JavaScript are
    returned as they are.
  - Without a content type, a body with a NUL byte in its first 8 KiB is
    binary, one that starts with `<!doctype html` or `<html` is HTML,
    anything else text.
  - Anything else is an error: `URL: image/png (34 KB) is not text;
    fetch_url returns text only`.
  - Bodies are read as UTF-8; other bytes become `�`. Escape sequences,
    control and bidirectional characters are taken out, as in
    [`command.md`](command.md), "Terminal output".
- **Redirects** are followed by `fetch_url` itself, at most 5 (`more than
  5 redirects`). A target on the same host is followed. A target on
  another host is checked with the rules: `allow` is followed, `deny`
  stops the call with the denial, and `ask` stops it with `URL redirects
  to TARGET, on another host that needs permission; call fetch_url with
  that URL to read it`, so the user is asked on the next call. Each target
  is checked like the first URL (scheme, user name, length, address).
- **Local and private addresses:** loopback, private (`10/8`,
  `172.16/12`, `192.168/16`), link-local (`169.254/16`, `fe80::/10`, which
  holds cloud metadata services), shared (`100.64/10`), unique local
  (`fc00::/7`), documentation, benchmarking, multicast, reserved and
  unspecified addresses, and IPv6 forms that carry such an IPv4 address,
  are refused: `denied: HOST is a private or local address (IP); fetch_url
  reaches one only when a rule names the host, e.g. fetch_url(HOST)`. An
  `allow` or `ask` rule whose pattern is exactly that host, without `*.`,
  lifts this for the host (`fetch_url(localhost)`, `fetch_url(127.0.0.1)`),
  so a local development server can be read. The check applies to an
  address in the URL and to every address a name resolves to; the
  connection uses only the addresses checked, so a name cannot resolve to
  a public address for the check and to a private one for the connection.
- With `[sandbox] enabled = true` and `network = false`, `fetch_url` is
  left out of requests, and a call is an error (see
  [`config.md`](config.md), "Sandbox").
- Secret placeholders in the URL stay placeholders; their values are never
  put into a URL (see [Secrets in results](tools.md#secrets-in-results)).
  Secrets in the page are hidden like in any result.

Result: a first line with the final URL, the status, the type and the
size, then an empty line and the text:

```
https://docs.rs/serde/latest/serde/ (200 OK, text/html, 84 KB)

# Crate serde
…
```

Text longer than `max_chars` is cut with `… cut at 20 000 of 61 234
characters; ask with a larger max_chars (at most 30 000) for more`. A
status other than 2xx is an error result with the first line and the first
2 000 characters of the text. Network errors name the URL.

Shown: `fetch` and the URL; expanded: the URL in full, and a warning when a
rule lets the host be a local address.

The question shows the whole URL, in its ASCII form (international names
as `xn--…`), with hidden characters made visible: a URL can carry data out
(file contents in the query string), so the user should read it before
allowing it. It says so: `The whole URL goes to HOST; check that it carries
nothing private.`

Permission: the host with the `fetch_url` rules (see
[`config.md`](config.md), "Host patterns"); `fetch_url` is in the `web`
group. `a` proposes `fetch_url(HOST)`. The page is data, like any tool
output, and the system prompt says so (see
[`agent-loop.md`](agent-loop.md), "System prompt").
