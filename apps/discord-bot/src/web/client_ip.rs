//! The real client address behind the TLS reverse proxy.
//!
//! `X-Forwarded-For` is believed only when the TCP peer is a configured proxy, and then
//! only as far left as the chain stays inside trusted proxies: a client can prepend any
//! value it likes, so the right-most untrusted hop is the client.

use std::net::{IpAddr, Ipv4Addr, SocketAddr};

use axum::extract::{ConnectInfo, Request, State};
use axum::http::HeaderMap;
use axum::middleware::Next;
use axum::response::Response;

use super::WebState;

/// Client address for rate limits and audit entries, inserted as a request extension.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ClientIp(pub IpAddr);

pub fn resolve(peer: IpAddr, headers: &HeaderMap, trusted: &[IpAddr]) -> IpAddr {
    let mut client = peer.to_canonical();
    if !trusted.contains(&client) {
        return client;
    }
    let mut values = Vec::new();
    for value in headers.get_all("x-forwarded-for") {
        match value.to_str() {
            Ok(text) => values.push(text),
            // Undecodable header: believe nothing it says.
            Err(_) => return client,
        }
    }
    let hops = values.iter().flat_map(|v| v.split(',')).map(str::trim);
    for hop in hops.rev() {
        let Ok(ip) = hop.parse::<IpAddr>().map(|ip| ip.to_canonical()) else {
            break;
        };
        client = ip;
        if !trusted.contains(&ip) {
            break;
        }
    }
    client
}

pub async fn layer(State(state): State<WebState>, mut req: Request, next: Next) -> Response {
    let peer = req
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .map_or(IpAddr::V4(Ipv4Addr::LOCALHOST), |c| c.0.ip());
    let client = resolve(peer, req.headers(), &state.trusted_proxies);
    req.extensions_mut().insert(ClientIp(client));
    next.run(req).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::HeaderValue;

    const PROXY: &str = "192.0.2.5";

    fn ip(s: &str) -> IpAddr {
        s.parse().unwrap()
    }

    fn xff(values: &[&str]) -> HeaderMap {
        let mut headers = HeaderMap::new();
        for v in values {
            headers.append("x-forwarded-for", HeaderValue::from_str(v).unwrap());
        }
        headers
    }

    #[test]
    fn untrusted_peer_header_is_ignored() {
        let got = resolve(ip("198.51.100.7"), &xff(&["203.0.113.9"]), &[ip(PROXY)]);
        assert_eq!(got, ip("198.51.100.7"));
        // No proxies configured: never trust the header.
        assert_eq!(resolve(ip(PROXY), &xff(&["203.0.113.9"]), &[]), ip(PROXY));
    }

    #[test]
    fn trusted_proxy_gives_rightmost_untrusted_hop() {
        let trusted = [ip(PROXY)];
        assert_eq!(
            resolve(ip(PROXY), &xff(&["203.0.113.9"]), &trusted),
            ip("203.0.113.9")
        );
        // A client-supplied prefix cannot override the hop the proxy appended.
        assert_eq!(
            resolve(ip(PROXY), &xff(&["198.51.100.9, 203.0.113.9"]), &trusted),
            ip("203.0.113.9")
        );
        // Several headers concatenate in order.
        assert_eq!(
            resolve(ip(PROXY), &xff(&["198.51.100.9", "203.0.113.9"]), &trusted),
            ip("203.0.113.9")
        );
    }

    #[test]
    fn chained_trusted_proxies_are_skipped() {
        let trusted = [ip(PROXY), ip("192.0.2.6")];
        let headers = xff(&["203.0.113.9, 192.0.2.6"]);
        assert_eq!(resolve(ip(PROXY), &headers, &trusted), ip("203.0.113.9"));
        // Every hop trusted: the left-most proxy is the best we know.
        assert_eq!(
            resolve(ip(PROXY), &xff(&["192.0.2.6"]), &trusted),
            ip("192.0.2.6")
        );
    }

    #[test]
    fn missing_or_malformed_headers_fall_back_to_the_proxy() {
        let trusted = [ip(PROXY)];
        assert_eq!(resolve(ip(PROXY), &HeaderMap::new(), &trusted), ip(PROXY));
        assert_eq!(resolve(ip(PROXY), &xff(&["unknown"]), &trusted), ip(PROXY));
        assert_eq!(resolve(ip(PROXY), &xff(&[""]), &trusted), ip(PROXY));
        // Garbage to the right stops the walk before the spoofable left part.
        assert_eq!(
            resolve(ip(PROXY), &xff(&["203.0.113.9, bogus"]), &trusted),
            ip(PROXY)
        );
        let mut binary = HeaderMap::new();
        binary.insert(
            "x-forwarded-for",
            HeaderValue::from_bytes(b"203.0.113.9\xff").unwrap(),
        );
        assert_eq!(resolve(ip(PROXY), &binary, &trusted), ip(PROXY));
    }

    #[test]
    fn mapped_ipv6_matches_ipv4_proxy_and_v6_clients_work() {
        let trusted = [ip(PROXY)];
        assert_eq!(
            resolve(ip("::ffff:192.0.2.5"), &xff(&["2001:db8::7"]), &trusted),
            ip("2001:db8::7")
        );
        assert_eq!(
            resolve(ip(PROXY), &xff(&["::ffff:203.0.113.9"]), &trusted),
            ip("203.0.113.9")
        );
    }
}
