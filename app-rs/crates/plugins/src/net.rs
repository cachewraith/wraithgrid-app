//! `net.fetch` (ADR 0007, section 4): https to the exact hosts the user agreed to. We look the
//! name up ourselves, refuse private addresses and connect to the address that was checked, so
//! a name that points at this computer or the home network leads nowhere. No cookies, no
//! redirects followed, no proxy from the environment.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, ToSocketAddrs as _};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use serde::Deserialize;
use ureq::http::{self, Uri};
use ureq::unversioned::resolver::{ResolvedSocketAddrs, Resolver};
use ureq::unversioned::transport::{DefaultConnector, NextTimeout};
use url::Url;

pub const BODY_MAX: usize = 1024 * 1024;
pub const WAIT: Duration = Duration::from_secs(10);
const HEADERS_MAX: usize = 30;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Request {
    pub url: String,
    #[serde(default)]
    pub method: String,
    #[serde(default)]
    pub headers: Vec<(String, String)>,
    #[serde(default)]
    pub body: String,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Reply {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

/// The host a plugin's address names, when it is one the network rules take at all.
pub fn host_of(url: &str) -> Option<String> {
    let u = Url::parse(url).ok()?;
    let host = u.host_str()?;
    let plain = u.scheme() == "https"
        && u.port().is_none()
        && u.username().is_empty()
        && u.password().is_none();
    (plain && crate::permission::is_host(host)).then(|| host.to_string())
}

/// An address on the public internet. Everything else is this computer, its network, or
/// something that stands for one of them.
pub fn is_public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(a) => public_v4(a),
        IpAddr::V6(a) => {
            let s = a.segments();
            // Only 2000::/3 is given out, and parts of it carry an IPv4 address or a tunnel.
            let global = s[0] & 0xe000 == 0x2000;
            let six_to_four = s[0] == 0x2002;
            let special = s[0] == 0x2001 && (s[1] < 0x0200 || s[1] == 0x0db8);
            let doc = s[0] == 0x3fff && s[1] < 0x1000;
            match nat64(a) {
                Some(v4) => public_v4(v4),
                None => global && !six_to_four && !special && !doc,
            }
        }
    }
}

/// `64:ff9b::/96`: how a network without IPv4 reaches it.
fn nat64(a: Ipv6Addr) -> Option<Ipv4Addr> {
    let s = a.segments();
    let o = a.octets();
    (s[..6] == [0x64, 0xff9b, 0, 0, 0, 0]).then(|| Ipv4Addr::new(o[12], o[13], o[14], o[15]))
}

fn public_v4(a: Ipv4Addr) -> bool {
    let [x, y, z, _] = a.octets();
    !(a.is_private()
        || a.is_loopback()
        || a.is_link_local()
        || a.is_multicast()
        || a.is_broadcast()
        || a.is_documentation()
        || x == 0
        || x >= 240
        || (x == 100 && (64..128).contains(&y))
        || (x == 192 && y == 0 && z == 0)
        || (x == 192 && y == 88 && z == 99)
        || (x == 198 && (y == 18 || y == 19)))
}

/// Gives back addresses that were looked up and checked before the connection.
#[derive(Debug)]
struct Fixed(Vec<SocketAddr>);

impl Resolver for Fixed {
    fn resolve(
        &self,
        _: &Uri,
        _: &ureq::config::Config,
        _: NextTimeout,
    ) -> Result<ResolvedSocketAddrs, ureq::Error> {
        let mut out = self.empty();
        for a in self.0.iter().take(16) {
            out.push(*a);
        }
        Ok(out)
    }
}

fn look_up(host: &str) -> Result<Vec<SocketAddr>, String> {
    let (tx, rx) = mpsc::sync_channel(1);
    let name = (host.to_string(), 443);
    std::thread::spawn(move || {
        let _ = tx.send(name.to_socket_addrs().map(|a| a.collect::<Vec<_>>()));
    });
    let found = rx
        .recv_timeout(WAIT)
        .map_err(|_| "looking up the host took too long".to_string())?
        .map_err(|_| "the host was not found".to_string())?;
    checked(found)
}

/// One private address among them is enough to refuse: a name that has both is a trick.
fn checked(found: Vec<SocketAddr>) -> Result<Vec<SocketAddr>, String> {
    if found.is_empty() {
        return Err("the host was not found".into());
    }
    if !found.iter().all(|a| is_public(a.ip())) {
        return Err("the host leads to a private address".into());
    }
    Ok(found)
}

fn header_fits(name: &str, value: &str) -> bool {
    let n = name.to_ascii_lowercase();
    let ours = [
        "host",
        "cookie",
        "connection",
        "content-length",
        "transfer-encoding",
        "upgrade",
        "te",
        "trailer",
        "expect",
        "user-agent",
    ];
    !n.is_empty()
        && n.len() <= 100
        && value.len() <= 4096
        && n.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        && value.bytes().all(|b| (0x20..0x7f).contains(&b))
        && !ours.contains(&n.as_str())
        && !n.starts_with("proxy-")
}

/// Sends the request to its host, which the caller checked against the grant. Blocks.
pub fn fetch(req: &Request) -> Result<Reply, String> {
    let host = host_of(&req.url).ok_or("only https addresses of a public host work")?;
    let method = match req.method.to_ascii_uppercase().as_str() {
        "" | "GET" => http::Method::GET,
        "POST" => http::Method::POST,
        "PUT" => http::Method::PUT,
        "PATCH" => http::Method::PATCH,
        "DELETE" => http::Method::DELETE,
        "HEAD" => http::Method::HEAD,
        _ => return Err("that method is not allowed".into()),
    };
    if req.headers.len() > HEADERS_MAX || !req.headers.iter().all(|(n, v)| header_fits(n, v)) {
        return Err("a header is not allowed".into());
    }
    if req.body.len() > BODY_MAX {
        return Err("the body is larger than 1 MB".into());
    }
    let start = Instant::now();
    let addresses = look_up(&host)?;
    let left = WAIT
        .saturating_sub(start.elapsed())
        .max(Duration::from_millis(1));
    let config = ureq::Agent::config_builder()
        .timeout_global(Some(left))
        .http_status_as_error(false)
        .https_only(true)
        .max_redirects(0)
        .max_redirects_will_error(false)
        .proxy(None)
        .user_agent("Wraithgrid-Plugin")
        .build();
    let agent = ureq::Agent::with_parts(config, DefaultConnector::new(), Fixed(addresses));
    let mut b = http::Request::builder().method(method).uri(&req.url);
    for (n, v) in &req.headers {
        b = b.header(n, v);
    }
    let request = b
        .body(req.body.as_bytes().to_vec())
        .map_err(|_| "the request is not valid".to_string())?;
    let mut res = agent.run(request).map_err(|e| match e {
        ureq::Error::Timeout(_) => "it took longer than 10 seconds".to_string(),
        _ => "the host could not be reached".to_string(),
    })?;
    let status = res.status().as_u16();
    let headers = (res.headers().iter())
        .filter(|(n, _)| !matches!(n.as_str(), "set-cookie" | "set-cookie2"))
        .take(60)
        .filter_map(|(n, v)| Some((n.to_string(), v.to_str().ok()?.to_string())))
        .collect();
    let body = res
        .body_mut()
        .with_config()
        .limit(BODY_MAX as u64)
        .read_to_vec()
        .map_err(|e| match e {
            ureq::Error::BodyExceedsLimit(_) => "the answer is larger than 1 MB".to_string(),
            _ => "the answer broke off".to_string(),
        })?;
    Ok(Reply {
        status,
        headers,
        body,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn private_addresses_are_refused_however_written() {
        for bad in [
            "127.0.0.1",
            "10.1.2.3",
            "172.16.0.1",
            "192.168.1.1",
            "169.254.169.254",
            "100.64.0.1",
            "0.0.0.0",
            "224.0.0.1",
            "255.255.255.255",
            "198.18.0.1",
            "192.0.0.1",
            "::1",
            "::",
            "fe80::1",
            "fc00::1",
            "ff02::1",
            "::ffff:10.0.0.1",
            "::ffff:8.8.8.8",
            "64:ff9b::a00:1",
            "2002:a00:1::",
            "2001::1",
            "2001:db8::1",
            "::10.0.0.1",
        ] {
            assert!(!is_public(bad.parse().unwrap()), "{bad}");
        }
        for ok in [
            "8.8.8.8",
            "140.82.121.4",
            "2606:4700::1111",
            "64:ff9b::808:808",
        ] {
            assert!(is_public(ok.parse().unwrap()), "{ok}");
        }
        let a = |s: &str| SocketAddr::new(s.parse().unwrap(), 443);
        assert!(checked(vec![a("8.8.8.8"), a("127.0.0.1")]).is_err());
        assert!(checked(vec![]).is_err() && checked(vec![a("8.8.8.8")]).is_ok());
    }

    #[test]
    fn only_plain_https_addresses_have_a_host() {
        assert_eq!(
            host_of("https://api.example.com/a?b").as_deref(),
            Some("api.example.com")
        );
        for bad in [
            "http://api.example.com/",
            "https://api.example.com:8443/",
            "https://1.2.3.4/",
            "https://a@api.example.com/",
            "file:///etc/passwd",
            "https://localhost/",
            "x",
        ] {
            assert_eq!(host_of(bad), None, "{bad}");
        }
    }

    #[test]
    fn headers_that_are_ours_are_refused() {
        assert!(header_fits("Authorization", "Bearer x"));
        for (n, v) in [
            ("Host", "a"),
            ("Cookie", "a"),
            ("X", "a\r\nY: b"),
            ("a b", "c"),
            ("", ""),
        ] {
            assert!(!header_fits(n, v), "{n}");
        }
    }
}
