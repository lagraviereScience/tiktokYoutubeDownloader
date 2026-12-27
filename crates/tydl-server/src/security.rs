//! Security helpers: trusted-proxy IP extraction, bounded rate limiter,
//! constant-time tokens, strict SSRF IP validation, and safe path containment.

use std::collections::{HashMap, VecDeque};
use std::net::{IpAddr, SocketAddr, ToSocketAddrs};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use axum::http::HeaderMap;
use rand::RngCore;
use url::{Host, Url};

use crate::config::IpCidr;

const MAX_RATE_LIMITER_KEYS: usize = 10_000;
const ALLOWED_DIRECT_CDN_SUFFIXES: &[&str] = &[
    ".googlevideo.com",
    ".tiktokcdn.com",
    ".tiktokcdn-us.com",
    ".tiktokcdn-eu.com",
    ".tiktokv.com",
    ".byteoversea.com",
    ".ibytedtos.com",
    ".muscdn.com",
];

/// Generate an unguessable 256-bit hex download/control token.
#[must_use]
pub fn generate_token() -> String {
    let mut bytes = [0u8; 32];
    rand::thread_rng().fill_bytes(&mut bytes);
    let mut out = String::with_capacity(64);
    for b in bytes {
        use std::fmt::Write;
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

/// Constant-time token comparison that avoids early return on length mismatches.
#[must_use]
pub fn tokens_match(expected: &str, provided: &str) -> bool {
    let a = expected.as_bytes();
    let b = provided.as_bytes();
    let max_len = a.len().max(b.len());
    let mut diff = (a.len() ^ b.len()) as u8;
    for i in 0..max_len {
        let xa = a.get(i).copied().unwrap_or(0);
        let xb = b.get(i).copied().unwrap_or(0);
        diff |= xa ^ xb;
    }
    diff == 0
}

/// Extract client IP safely:
/// - Ignore forwarding headers unless `peer.ip()` matches `trusted_proxies`.
/// - When trusted, parse `X-Forwarded-For` from the RIGHT, returning the first
///   non-trusted hop (never trusting client-spoofed leftmost entries or `X-Real-IP`).
#[must_use]
pub fn extract_client_ip(
    headers: &HeaderMap,
    peer: SocketAddr,
    trusted_proxies: &[IpCidr],
) -> IpAddr {
    let peer_ip = peer.ip();
    if !is_trusted_proxy(peer_ip, trusted_proxies) {
        return peer_ip;
    }

    if let Some(xff) = headers.get("x-forwarded-for").and_then(|v| v.to_str().ok()) {
        for hop in xff.rsplit(',') {
            if let Ok(ip) = hop.trim().parse::<IpAddr>() {
                if !is_trusted_proxy(ip, trusted_proxies) {
                    return ip;
                }
            }
        }
    }

    peer_ip
}

fn is_trusted_proxy(ip: IpAddr, trusted: &[IpCidr]) -> bool {
    trusted.iter().any(|cidr| cidr.contains(ip))
}

/// Sliding-window per-IP rate limiter with hard key cap & throttled pruning.
pub struct RateLimiter {
    max_per_window: u32,
    window: Duration,
    state: Mutex<(HashMap<IpAddr, VecDeque<Instant>>, Instant)>,
}

impl RateLimiter {
    /// Create a new per-minute sliding-window limiter.
    #[must_use]
    pub fn per_minute(max_per_minute: u32) -> Self {
        Self {
            max_per_window: max_per_minute,
            window: Duration::from_secs(60),
            state: Mutex::new((HashMap::new(), Instant::now())),
        }
    }

    /// Return `true` if the request is allowed, `false` if rate-limited.
    pub fn check_and_record(&self, ip: IpAddr) -> bool {
        let now = Instant::now();
        let mut guard = match self.state.lock() {
            Ok(g) => g,
            Err(poisoned) => {
                tracing::error!("rate limiter mutex poisoned; recovering");
                poisoned.into_inner()
            }
        };

        let (map, last_prune) = &mut *guard;
        if map.len() >= MAX_RATE_LIMITER_KEYS
            || now.duration_since(*last_prune) >= Duration::from_secs(30)
        {
            let window = self.window;
            map.retain(|_, times| {
                while let Some(&front) = times.front() {
                    if now.duration_since(front) > window {
                        times.pop_front();
                    } else {
                        break;
                    }
                }
                !times.is_empty()
            });
            *last_prune = now;
        }

        // Hard cap against memory exhaustion from distributed/spoofed IPs.
        if !map.contains_key(&ip) && map.len() >= MAX_RATE_LIMITER_KEYS {
            return false;
        }

        let bucket = map.entry(ip).or_default();
        while let Some(&front) = bucket.front() {
            if now.duration_since(front) > self.window {
                bucket.pop_front();
            } else {
                break;
            }
        }

        if bucket.len() >= self.max_per_window as usize {
            return false;
        }
        bucket.push_back(now);
        true
    }
}

/// Verify that an IP address is safe for outbound public fetches.
#[must_use]
pub fn is_public_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            let octets = v4.octets();
            !(v4.is_private()
                || v4.is_loopback()
                || v4.is_link_local()
                || v4.is_broadcast()
                || v4.is_documentation()
                || v4.is_multicast()
                || v4.is_unspecified()
                || octets[0] == 0
                // CGNAT 100.64.0.0/10
                || (octets[0] == 100 && (64..=127).contains(&octets[1]))
                // IETF Protocol Assignments 192.0.0.0/24
                || (octets[0] == 192 && octets[1] == 0 && octets[2] == 0)
                // Benchmarking 198.18.0.0/15
                || (octets[0] == 198 && (18..=19).contains(&octets[1]))
                // Reserved 240.0.0.0/4
                || octets[0] >= 240)
        }
        IpAddr::V6(v6) => {
            if let Some(mapped) = v6.to_ipv4_mapped() {
                return is_public_ip(IpAddr::V4(mapped));
            }
            let segments = v6.segments();
            let is_ula = (segments[0] & 0xfe00) == 0xfc00;
            let is_link_local = (segments[0] & 0xffc0) == 0xfe80;
            let is_doc = segments[0] == 0x2001 && segments[1] == 0x0db8;
            let is_nat64 = segments[0] == 0x0064 && segments[1] == 0xff9b;
            let is_6to4 = segments[0] == 0x2002;
            let is_teredo = segments[0] == 0x2001 && segments[1] == 0x0000;
            !(v6.is_loopback()
                || v6.is_multicast()
                || v6.is_unspecified()
                || is_ula
                || is_link_local
                || is_doc
                || is_nat64
                || is_6to4
                || is_teredo)
        }
    }
}

/// Validate an extracted direct media URL and return the normalized URL together with
/// its verified public socket addresses (so callers can pin DNS in `reqwest` to eliminate
/// DNS-rebinding TOCTOU between validation and the preflight `HEAD` request).
pub fn resolve_and_validate_direct_media_url(raw_url: &str) -> Result<(Url, Vec<SocketAddr>), String> {
    if !is_allowed_direct_cdn_url(raw_url) {
        return Err("Direct media URL failed scheme or CDN allowlist check.".to_owned());
    }
    let parsed = Url::parse(raw_url).map_err(|_| "Direct media URL is invalid.".to_owned())?;
    let port = parsed.port_or_known_default().unwrap_or(443);
    let addrs = match parsed.host() {
        Some(Host::Domain(domain)) => {
            let mut resolved = Vec::new();
            let iter = (domain, port)
                .to_socket_addrs()
                .map_err(|_| "Could not resolve direct media host.".to_owned())?;
            for sock in iter {
                if !is_public_ip(sock.ip()) {
                    return Err("Resolved direct media host address is not permitted.".to_owned());
                }
                resolved.push(sock);
            }
            if resolved.is_empty() {
                return Err("Direct media host resolved to no addresses.".to_owned());
            }
            resolved
        }
        _ => return Err("Direct media URL must use an allowlisted domain name.".to_owned()),
    };
    Ok((parsed, addrs))
}

/// Check only syntax + scheme + allowlist (no DNS lookup) for fast unit-testable validation.
#[must_use]
pub fn is_allowed_direct_cdn_url(raw_url: &str) -> bool {
    if raw_url.len() > 8_192 {
        return false;
    }
    let Ok(parsed) = Url::parse(raw_url) else {
        return false;
    };
    if parsed.scheme() != "https"
        || !parsed.username().is_empty()
        || parsed.password().is_some()
        || parsed.port().is_some_and(|p| p != 443)
    {
        return false;
    }
    let Some(host) = parsed.host_str() else {
        return false;
    };
    let lower = host.to_ascii_lowercase();
    ALLOWED_DIRECT_CDN_SUFFIXES
        .iter()
        .any(|suffix| lower.ends_with(suffix) && lower.len() > suffix.len())
}

/// Defense-in-depth DNS check: ensure URL host resolves only to public IPs.
/// (Does not replace network-level egress filtering for redirects/rebinding.)
pub fn verify_url_resolves_public(raw_url: &str) -> Result<(), String> {
    let parsed = Url::parse(raw_url).map_err(|_| "Invalid URL".to_owned())?;
    let port = parsed.port_or_known_default().unwrap_or(443);
    match parsed.host() {
        Some(Host::Domain(domain)) => {
            let addrs = (domain, port)
                .to_socket_addrs()
                .map_err(|_| "Could not resolve video host".to_owned())?;
            let mut found = false;
            for sock in addrs {
                found = true;
                if !is_public_ip(sock.ip()) {
                    return Err("Resolved host address is not permitted".to_owned());
                }
            }
            if !found {
                return Err("Video host resolved to no addresses".to_owned());
            }
            Ok(())
        }
        Some(Host::Ipv4(ip)) => {
            if is_public_ip(IpAddr::V4(ip)) {
                Ok(())
            } else {
                Err("Target IP address is not permitted".to_owned())
            }
        }
        Some(Host::Ipv6(ip)) => {
            if is_public_ip(IpAddr::V6(ip)) {
                Ok(())
            } else {
                Err("Target IP address is not permitted".to_owned())
            }
        }
        None => Err("URL is missing a host".to_owned()),
    }
}

/// Ensure a target file exists, is a regular file (not symlink/dir), and stays strictly inside `base_dir`.
pub fn ensure_file_within_dir(base_dir: &Path, candidate: &Path) -> Result<PathBuf, String> {
    let canon_base = base_dir
        .canonicalize()
        .map_err(|_| "Storage directory unavailable".to_owned())?;
    let meta = std::fs::symlink_metadata(candidate).map_err(|_| "Target file not found".to_owned())?;
    if !meta.file_type().is_file() {
        return Err("Target path is not a regular file".to_owned());
    }
    let canon_target = candidate
        .canonicalize()
        .map_err(|_| "Target file not found".to_owned())?;
    if canon_target == canon_base || !canon_target.starts_with(&canon_base) {
        return Err("Invalid file path".to_owned());
    }
    Ok(canon_target)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn public_ip_guard_blocks_internal_and_mapped_ranges() {
        assert!(!is_public_ip("127.0.0.1".parse().unwrap()));
        assert!(!is_public_ip("0.1.2.3".parse().unwrap()));
        assert!(!is_public_ip("10.0.0.5".parse().unwrap()));
        assert!(!is_public_ip("172.16.0.10".parse().unwrap()));
        assert!(!is_public_ip("192.168.1.1".parse().unwrap()));
        assert!(!is_public_ip("169.254.169.254".parse().unwrap()));
        assert!(!is_public_ip("100.64.0.1".parse().unwrap()));
        assert!(!is_public_ip("198.18.0.1".parse().unwrap()));
        assert!(!is_public_ip("240.0.0.1".parse().unwrap()));
        assert!(!is_public_ip("::1".parse().unwrap()));
        assert!(!is_public_ip("::ffff:127.0.0.1".parse().unwrap()));
        assert!(!is_public_ip("::ffff:169.254.169.254".parse().unwrap()));
        assert!(!is_public_ip("fc00::1".parse().unwrap()));
        assert!(is_public_ip("8.8.8.8".parse().unwrap()));
    }

    #[test]
    fn trusted_proxy_ignores_spoofed_left_xff_and_untrusted_peers() {
        let trusted = vec![IpCidr::parse("172.16.0.0/12").unwrap()];
        let mut headers = HeaderMap::new();
        headers.insert(
            "x-forwarded-for",
            "1.2.3.4, 203.0.113.99, 172.18.0.2".parse().unwrap(),
        );
        // Untrusted peer cannot spoof headers.
        let untrusted_peer: SocketAddr = "198.51.100.7:12345".parse().unwrap();
        assert_eq!(
            extract_client_ip(&headers, untrusted_peer, &trusted),
            "198.51.100.7".parse::<IpAddr>().unwrap()
        );
        // Trusted peer walks from the right, returning first non-trusted hop.
        let trusted_peer: SocketAddr = "172.18.0.5:4321".parse().unwrap();
        assert_eq!(
            extract_client_ip(&headers, trusted_peer, &trusted),
            "203.0.113.99".parse::<IpAddr>().unwrap()
        );
    }

    #[test]
    fn constant_time_token_check() {
        let tok = generate_token();
        assert_eq!(tok.len(), 64);
        assert!(tokens_match(&tok, &tok));
        assert!(!tokens_match(&tok, "different"));
    }

    #[test]
    fn rate_limiter_enforces_limit() {
        let rl = RateLimiter::per_minute(2);
        let ip: IpAddr = "203.0.113.10".parse().unwrap();
        assert!(rl.check_and_record(ip));
        assert!(rl.check_and_record(ip));
        assert!(!rl.check_and_record(ip));
    }

    #[test]
    fn direct_cdn_allowlist_accepts_only_known_https_media_hosts() {
        assert!(is_allowed_direct_cdn_url("https://rr1---sn-ab5l6nzy.googlevideo.com/videoplayback?id=1"));
        assert!(is_allowed_direct_cdn_url("https://v16-webapp-prime.tiktokcdn.com/video/tos/abc"));
        assert!(!is_allowed_direct_cdn_url("http://rr1.googlevideo.com/videoplayback"));
        assert!(!is_allowed_direct_cdn_url("https://evil.example.com/video.mp4"));
        assert!(!is_allowed_direct_cdn_url("https://googlevideo.com/video.mp4"));
        assert!(!is_allowed_direct_cdn_url("https://user:pass@rr1.googlevideo.com/v"));
        assert!(!is_allowed_direct_cdn_url("https://rr1.googlevideo.com:8443/v"));
        assert!(!is_allowed_direct_cdn_url("https://random.akamaized.net/video.mp4"));
        assert!(!is_allowed_direct_cdn_url("https://127.0.0.1/video.mp4"));
    }
}
