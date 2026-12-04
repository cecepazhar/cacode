//! `web_fetch`: read a documentation page / API response as text.
//! Domains outside the allowlist need approval (ApproveAlways = whole domain
//! for the session). Only http/https, ≤ 5 MB, 20 s timeout, ≤ 5 redirects.

use super::{Approval, ToolContext};
use crate::events::ApprovalRequest;
use crate::permission::ActionKind;
use anyhow::{anyhow, Result};
use std::time::Duration;

pub const DEFAULT_WEB_ALLOWLIST: &[&str] = &[
    "docs.rs", "crates.io", "doc.rust-lang.org", "github.com", "raw.githubusercontent.com", "gist.githubusercontent.com",
    "pkg.go.dev", "go.dev", "developer.mozilla.org", "docs.python.org", "pypi.org", "www.npmjs.com", "learn.microsoft.com",
    "docs.anthropic.com", "docs.claude.com", "platform.openai.com", "htmx.org", "tailwindcss.com", "echo.labstack.com", "templ.guide",
];
const MAX_BYTES: usize = 5 * 1024 * 1024;

pub async fn web_search(ctx: &ToolContext, args: &serde_json::Value) -> Result<String> {
    let query = args.get("query").and_then(|v| v.as_str()).ok_or_else(|| anyhow!("Missing query"))?;
    let limit = args.get("limit").and_then(|v| v.as_u64()).unwrap_or(5).clamp(1, 20) as usize;
    let base = std::env::var("CACODE_WEBSEARCH_BASE_URL")
        .or_else(|_| std::env::var("CACODE_WEB_SEARCH_URL"))
        .unwrap_or_default();
    if base.trim().is_empty() {
        return Err(anyhow!("web_search is not configured: set CACODE_WEBSEARCH_BASE_URL (optional CACODE_WEBSEARCH_API_KEY)"));
    }
    let key = std::env::var("CACODE_WEBSEARCH_API_KEY")
        .or_else(|_| std::env::var("CACODE_WEB_SEARCH_KEY"))
        .ok()
        .filter(|s| !s.is_empty());
    let encoded = url::form_urlencoded::byte_serialize(query.as_bytes()).collect::<String>();
    let url = format!("{}?q={}&limit={}", base.trim_end_matches('/'), encoded, limit);
    let client = reqwest::Client::builder().timeout(Duration::from_secs(20)).build()?;
    let mut req = client.get(&url);
    if let Some(k) = &key {
        req = req.bearer_auth(k);
    }
    let resp = tokio::select! {
        r = req.send() => r.map_err(|e| anyhow!("search failed: {}", e))?,
        _ = ctx.cancel.cancelled() => return Err(anyhow!("Cancelled by user")),
    };
    let status = resp.status();
    let body: serde_json::Value = resp.json().await.map_err(|e| anyhow!("invalid search response: {}", e))?;
    let items = body.get("results").and_then(|v| v.as_array())
        .or_else(|| body.as_array())
        .cloned()
        .unwrap_or_default();
    if items.is_empty() {
        return Ok(format!("[web_search {}] no results", query));
    }
    let mut out = format!("[web_search {} · {} result(s)]\n", query, items.len().min(limit));
    for (i, r) in items.iter().take(limit).enumerate() {
        let title = r.get("title").and_then(|v| v.as_str()).unwrap_or("(untitled)");
        let url = r.get("url").or_else(|| r.get("link")).and_then(|v| v.as_str()).unwrap_or("");
        let snippet = r.get("snippet").or_else(|| r.get("content")).or_else(|| r.get("description")).and_then(|v| v.as_str()).unwrap_or("");
        out.push_str(&format!("{}. {} — {}\n   {}\n", i + 1, title, url, snippet));
    }
    let _ = status;
    Ok(crate::text::clamp_output(&out, 24_000, 600))
}

pub fn domain_allowed(host: &str, allow: &[String]) -> bool {
    let h = host.trim_start_matches("www.").to_lowercase();
    allow.iter().any(|d| {
        let d = d.trim_start_matches("www.").to_lowercase();
        h == d || h.ends_with(&format!(".{}", d))
    })
}

pub fn html_to_text(html: &[u8]) -> String {
    html2text::from_read(html, 100).unwrap_or_else(|_| String::from_utf8_lossy(html).to_string())
}

pub async fn web_fetch(ctx: &ToolContext, args: &serde_json::Value) -> Result<String> {
    let raw = args.get("url").and_then(|v| v.as_str()).ok_or_else(|| anyhow!("Missing url"))?;
    let mut current = url::Url::parse(raw).map_err(|e| anyhow!("invalid url '{}': {}", raw, e))?;
    if !matches!(current.scheme(), "http" | "https") {
        return Err(anyhow!("only http/https URLs are allowed"));
    }

    // Approval is gated on the initial host (unchanged behaviour).
    let initial_host = current.host_str().ok_or_else(|| anyhow!("url has no host"))?.to_string();
    let allowed = domain_allowed(&initial_host, &ctx.web_allowlist);
    let req = ApprovalRequest { id: 0, tool: "web_fetch".into(), summary: format!("Run: web_fetch {}", initial_host), diff: Some(format!("GET {}", current)) };
    match ctx.authorize(ActionKind::Exec, allowed, req).await? {
        Approval::Granted => {}
        Approval::Denied(r) => return Err(anyhow!("Rejected fetch of {} — {}", initial_host, r)),
    }

    // Hardened fetch: no auto-redirect, validate + resolve every hop, pin the
    // resolved IP to defeat DNS rebinding, and block non-public addresses
    // unless the host is explicitly allowlisted (needed for local dev/tests).
    let mut redirects = 0usize;
    let final_url;
    let ua = concat!("CACode/", env!("CARGO_PKG_VERSION"), " (+https://github.com/cecepazhar/cacode)");
    loop {
        let host = current.host_str().ok_or_else(|| anyhow!("url has no host"))?.to_string();
        let allow_private = domain_allowed(&host, &ctx.web_allowlist);
        let ip = resolve_public_host(&host, allow_private).await?;

        let port = current.port().unwrap_or(if current.scheme() == "https" { 443 } else { 80 });
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(20))
            .redirect(reqwest::redirect::Policy::none())
            .resolve(&host, std::net::SocketAddr::new(ip, port))
            .user_agent(ua)
            .build()?;
        let resp = tokio::select! {
            r = client.get(current.clone()).send() => r.map_err(|e| anyhow!("fetch failed: {}", e))?,
            _ = ctx.cancel.cancelled() => return Err(anyhow!("Cancelled by user")),
        };

        if resp.status().is_redirection() {
            if redirects >= 5 {
                return Err(anyhow!("too many redirects"));
            }
            let loc = resp.headers().get("location").and_then(|v| v.to_str().ok()).ok_or_else(|| anyhow!("redirect without location"))?;
            let next = current.join(loc).map_err(|e| anyhow!("invalid redirect '{}': {}", loc, e))?;
            if !matches!(next.scheme(), "http" | "https") {
                return Err(anyhow!("only http/https URLs are allowed"));
            }
            let next_host = next.host_str().ok_or_else(|| anyhow!("redirect has no host"))?.to_string();
            // Redirects to non-allowlisted hosts are refused to avoid approval bypass.
            if next_host != host && !domain_allowed(&next_host, &ctx.web_allowlist) {
                return Err(anyhow!("redirect to non-allowlisted host {} is not allowed", next_host));
            }
            current = next;
            redirects += 1;
            continue;
        }

        final_url = current.clone();
        let status = resp.status();
        let ctype = resp.headers().get("content-type").and_then(|v| v.to_str().ok()).unwrap_or("").to_lowercase();
        let mut body = Vec::new();
        let mut stream = resp.bytes_stream();
        use futures_util::StreamExt;
        while let Some(chunk) = stream.next().await {
            let chunk = chunk.map_err(|e| anyhow!("read failed: {}", e))?;
            body.extend_from_slice(&chunk);
            if body.len() > MAX_BYTES {
                body.truncate(MAX_BYTES);
                break;
            }
        }
        let text = if ctype.contains("html") || (ctype.is_empty() && body.starts_with(b"<")) {
            html_to_text(&body)
        } else if ctype.starts_with("text/") || ctype.contains("json") || ctype.contains("xml") || ctype.contains("javascript") || ctype.is_empty() {
            if crate::text::looks_binary(&body) {
                return Ok(format!("{} {} — binary content ({} bytes, {}) not shown", status.as_u16(), final_url, body.len(), ctype));
            }
            String::from_utf8_lossy(&body).to_string()
        } else {
            return Ok(format!("{} {} — non-text content ({} bytes, {}) not shown", status.as_u16(), final_url, body.len(), ctype));
        };
        return Ok(format!("[{} {} · {}]\n{}", status.as_u16(), final_url, if ctype.is_empty() { "unknown type" } else { &ctype }, crate::text::clamp_output(&text, 24_000, 600)));
    }
}

fn is_public_ip(ip: std::net::IpAddr) -> bool {
    match ip {
        std::net::IpAddr::V4(v4) => {
            !(v4.is_loopback() || v4.is_private() || v4.is_link_local() || v4.is_multicast() || v4.is_unspecified() || v4.is_broadcast() || v4.is_documentation())
        }
        std::net::IpAddr::V6(v6) => {
            let seg0 = v6.segments()[0];
            let unique_local = (seg0 & 0xfe00) == 0xfc00;
            let link_local = (seg0 & 0xffc0) == 0xfe80;
            !(v6.is_loopback() || v6.is_multicast() || v6.is_unspecified() || unique_local || link_local)
        }
    }
}

async fn resolve_public_host(host: &str, allow_private: bool) -> Result<std::net::IpAddr> {
    if let Ok(ip) = host.parse::<std::net::IpAddr>() {
        if allow_private || is_public_ip(ip) {
            return Ok(ip);
        }
        return Err(anyhow!("refusing to fetch non-public address {}", ip));
    }
    let addrs = tokio::net::lookup_host(format!("{}:80", host)).await.map_err(|e| anyhow!("dns resolve failed for {}: {}", host, e))?;
    for addr in addrs {
        let ip = addr.ip();
        if is_public_ip(ip) {
            return Ok(ip);
        }
    }
    if allow_private {
        // allowlisted DNS host that only resolves to private addresses (local dev): fall back to first resolution
        if let Ok(mut addrs) = tokio::net::lookup_host(format!("{}:80", host)).await {
            if let Some(a) = addrs.next() {
                return Ok(a.ip());
            }
        }
    }
    Err(anyhow!("host {} resolves only to non-public addresses", host))
}
