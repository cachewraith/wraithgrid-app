//! One HTTP request to Telegram or Slack, and what can go wrong with it. Telegram has the bot's
//! token in the address, so no error here carries one: the network's own errors come down to
//! `NoAnswer`, and what a server says is cleaned of the token (`text::scrub`).

use std::sync::Arc;
use std::time::Duration;
use wraithgrid_i18n::t;

pub enum Body<'a> {
    None,
    Json(String),
    /// `application/x-www-form-urlencoded`.
    Form(Vec<(&'a str, String)>),
    Bytes(&'a [u8]),
    /// `multipart/form-data`: fields, then one file.
    File {
        fields: Vec<(&'a str, String)>,
        field: &'a str,
        name: &'a str,
        bytes: &'a [u8],
    },
}

/// No `Debug`: the address or the bearer holds the token.
pub struct Request<'a> {
    pub url: &'a str,
    pub bearer: Option<&'a str>,
    pub body: Body<'a>,
    pub timeout: Duration,
    /// The most bytes taken as the answer.
    pub max: u64,
}

#[derive(Clone, Default)]
pub struct Response {
    pub status: u16,
    pub body: Vec<u8>,
    /// `Retry-After`, in seconds.
    pub retry_after: Option<u64>,
}

/// No answer at all.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoAnswer {
    Unreachable,
    Slow,
    Certificate,
    /// More bytes than asked for.
    TooLarge,
}

/// The network, given to each client; tests give a fake server's.
pub type Http = Arc<dyn Fn(&Request) -> Result<Response, NoAnswer> + Send + Sync>;

/// Why a service gave nothing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Fail {
    /// The token is wrong or was taken back.
    Token,
    Network(NoAnswer),
    /// Again after that many seconds.
    Busy(u64),
    /// Something else reads this bot's messages.
    Taken,
    /// This can never be delivered there (blocked, gone, too large): leave it.
    Undeliverable(String),
    /// The app lacks this permission.
    Scope(String),
    Server(u16),
    /// The service's own words, without the token.
    Said(String),
}

/// Time for a file of `bytes`: also at 32 KB a second.
pub(crate) fn time_for(bytes: u64) -> Duration {
    Duration::from_secs(60 + bytes / (32 * 1024))
}

impl Fail {
    /// Worth sending again later as it is.
    pub fn passes(&self) -> bool {
        !matches!(self, Fail::Undeliverable(_) | Fail::Said(_))
    }

    /// One or two sentences: what happened and what to do.
    pub fn say(&self, service: &str) -> String {
        match self {
            Fail::Token => t!("{service} didn\u{2019}t accept the token: it is wrong, or was taken back. Disconnect, then connect with a new one.", service = service),
            Fail::Network(NoAnswer::Unreachable) => t!("{service} can\u{2019}t be reached. It is tried again by itself; check your internet connection if this stays.", service = service),
            Fail::Network(NoAnswer::Slow) => {
                t!("{service} took too long to answer. It is tried again by itself.", service = service)
            }
            Fail::Network(NoAnswer::Certificate) => t!("{service}\u{2019}s certificate isn\u{2019}t trusted. Something between this computer and {service} may be reading the connection, so nothing is sent.", service = service),
            Fail::Network(NoAnswer::TooLarge) => t!("{service} sent more than expected.", service = service),
            Fail::Busy(s) => {
                t!("{service} asks to wait {s} seconds before the next message.", service = service, s = s)
            }
            Fail::Taken => t!("Another program reads this bot\u{2019}s messages. Stop it there, or make a new bot for this computer.").into(),
            Fail::Undeliverable(e) => {
                t!("{service} couldn\u{2019}t deliver a message: {e}. It was left out.", service = service, e = e)
            }
            Fail::Scope(s) => t!("The {service} app lacks the permission \u{201c}{s}\u{201d}. Add it to the app, install the app again, then connect again.", service = service, s = s),
            Fail::Server(n) => t!("{service} has a problem of its own (error {n}). It is tried again by itself.", service = service, n = n),
            Fail::Said(e) => format!("{service}: {e}"),
        }
    }
}

/// An address on this computer: only tests use one, and only they may go without TLS.
pub(crate) fn local(url: &str) -> bool {
    url::Url::parse(url).is_ok_and(|u| match u.host() {
        Some(url::Host::Ipv4(ip)) => ip.is_loopback(),
        Some(url::Host::Ipv6(ip)) => ip.is_loopback(),
        _ => false,
    })
}

fn no_answer(e: &ureq::Error) -> NoAnswer {
    match e {
        ureq::Error::Timeout(_) => NoAnswer::Slow,
        ureq::Error::BodyExceedsLimit(_) => NoAnswer::TooLarge,
        ureq::Error::Tls(_) | ureq::Error::Rustls(_) => NoAnswer::Certificate,
        ureq::Error::Io(e) if e.to_string().contains("certificate") => NoAnswer::Certificate,
        _ => NoAnswer::Unreachable,
    }
}

/// A file name that can stand in a header.
fn header_name(name: &str) -> String {
    name.chars()
        .map(|c| {
            if c.is_control() || matches!(c, '"' | '\\') {
                '_'
            } else {
                c
            }
        })
        .collect()
}

/// The parts of a `multipart/form-data` body and its content type.
fn multipart(
    fields: &[(&str, String)],
    field: &str,
    name: &str,
    bytes: &[u8],
) -> (String, Vec<u8>) {
    let edge = format!("wraithgrid-{}", crate::text::random_id());
    let mut out = Vec::with_capacity(bytes.len() + 512);
    for (k, v) in fields {
        out.extend_from_slice(
            format!("--{edge}\r\ncontent-disposition: form-data; name=\"{k}\"\r\n\r\n{v}\r\n")
                .as_bytes(),
        );
    }
    out.extend_from_slice(
        format!(
            "--{edge}\r\ncontent-disposition: form-data; name=\"{field}\"; filename=\"{}\"\r\ncontent-type: application/octet-stream\r\n\r\n",
            header_name(name)
        )
        .as_bytes(),
    );
    out.extend_from_slice(bytes);
    out.extend_from_slice(format!("\r\n--{edge}--\r\n").as_bytes());
    (format!("multipart/form-data; boundary={edge}"), out)
}

/// The real network. Any status comes back; a redirect is never followed, as it would take the
/// token along.
pub fn ureq_http(req: &Request) -> Result<Response, NoAnswer> {
    let here = local(req.url);
    let mut config = ureq::Agent::config_builder()
        .timeout_global(Some(req.timeout))
        .http_status_as_error(false)
        .max_redirects(0)
        .https_only(!here)
        .user_agent("Wraithgrid");
    if here {
        config = config.proxy(None);
    }
    let agent: ureq::Agent = config.build().into();
    let bearer = req.bearer.map(|b| format!("Bearer {b}"));
    let post = |kind: &str, body: &[u8]| {
        let mut r = agent.post(req.url).header("content-type", kind);
        if let Some(b) = &bearer {
            r = r.header("authorization", b);
        }
        r.send(body)
    };
    let sent = match &req.body {
        Body::None => {
            let mut r = agent.get(req.url);
            if let Some(b) = &bearer {
                r = r.header("authorization", b);
            }
            r.call()
        }
        Body::Json(text) => post("application/json; charset=utf-8", text.as_bytes()),
        Body::Form(fields) => {
            let mut form = url::form_urlencoded::Serializer::new(String::new());
            for (k, v) in fields {
                form.append_pair(k, v);
            }
            post(
                "application/x-www-form-urlencoded",
                form.finish().as_bytes(),
            )
        }
        Body::Bytes(b) => post("application/octet-stream", b),
        Body::File {
            fields,
            field,
            name,
            bytes,
        } => {
            let (kind, body) = multipart(fields, field, name, bytes);
            post(&kind, &body)
        }
    };
    let mut res = sent.map_err(|e| no_answer(&e))?;
    let retry_after = res
        .headers()
        .get("retry-after")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.trim().parse().ok());
    Ok(Response {
        status: res.status().as_u16(),
        retry_after,
        body: res
            .body_mut()
            .with_config()
            .limit(req.max)
            .read_to_vec()
            .map_err(|e| no_answer(&e))?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failed_request_never_shows_its_address() {
        // Nothing listens there.
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/bot123:SECRET/getMe", l.local_addr().unwrap());
        drop(l);
        let e = ureq_http(&Request {
            url: &url,
            bearer: Some("xoxb-SECRET"),
            body: Body::None,
            timeout: Duration::from_secs(5),
            max: 100,
        })
        .err()
        .unwrap();
        let fail = Fail::Network(e);
        assert_eq!(fail, Fail::Network(NoAnswer::Unreachable));
        assert!(!format!("{fail:?} {}", fail.say("Telegram")).contains("SECRET"));
    }

    #[test]
    fn plain_http_to_another_computer_is_refused() {
        let r = ureq_http(&Request {
            url: "http://api.telegram.invalid/bot1:x/getMe",
            bearer: None,
            body: Body::None,
            timeout: Duration::from_secs(5),
            max: 100,
        });
        assert!(r.is_err());
        assert!(local("http://127.0.0.1:80/x") && !local("http://127.0.0.1.evil.example/"));
    }

    #[test]
    fn a_file_name_cannot_break_out_of_its_header() {
        let (_, body) = multipart(
            &[("chat_id", "5".into())],
            "document",
            "a\"\r\nX: y.txt",
            b"hi",
        );
        let text = String::from_utf8(body).unwrap();
        assert!(text.contains("filename=\"a___X: y.txt\""));
        assert!(text.contains("\r\n\r\nhi\r\n--"));
    }
}
