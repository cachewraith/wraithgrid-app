//! One request to a tracker and what can go wrong with it, said so the user knows what to do.
//! Redirects are never followed: the token goes to the address the user gave and nowhere else.

use std::sync::{Arc, OnceLock};
use std::time::Duration;
use wraithgrid_i18n::{t, tn};

use wraithgrid_core::task_link::TaskSource;

const TIMEOUT: Duration = Duration::from_secs(25);

/// No `Debug`: a header holds the token.
pub struct Request<'a> {
    pub url: &'a str,
    /// The whole `Authorization` header.
    pub auth: &'a str,
    /// JSON to POST; None: a GET.
    pub body: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub struct Response {
    pub status: u16,
    pub body: String,
    /// `Retry-After`, in seconds.
    pub retry_after: Option<u64>,
    /// `Location` of a redirect.
    pub location: Option<String>,
    /// `X-Seraph-LoginReason: AUTHENTICATION_DENIED`: Jira wants a CAPTCHA in the browser first.
    pub captcha: bool,
}

/// No response at all.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoAnswer {
    Unreachable,
    Slow,
    Certificate,
}

/// The network, given to each client; tests answer from memory.
pub type Http = Arc<dyn Fn(&Request) -> Result<Response, NoAnswer> + Send + Sync>;

/// Why a tracker gave nothing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Fail {
    /// The token is wrong, expired or was deleted.
    Token,
    /// The token is fine but may not do this.
    Permission,
    /// No such issue, or one the token can't see.
    NotFound,
    /// Jira asks for a CAPTCHA after failed sign-ins.
    Captcha,
    Network(NoAnswer),
    /// Try again after that many seconds, when it said.
    Busy(Option<u64>),
    /// The address sends us on to another one.
    Moved(String),
    /// It answered, but not like this tracker's API.
    NotIt,
    Server(u16),
    /// The tracker's own words.
    Said(String),
}

impl Fail {
    /// One or two sentences: what happened and what to do about it.
    pub fn say(&self, source: TaskSource) -> String {
        let name = source.label();
        let token = match source {
            TaskSource::Linear => t!("API key"),
            TaskSource::JiraServer => t!("personal access token"),
            _ => t!("API token"),
        };
        match self {
            Fail::Token => t!("{name} didn\u{2019}t accept the {token}: it has expired, was deleted, or is wrong. Make a new one and connect again in Settings \u{2192} Integrations.", name = name, token = token),
            Fail::Permission => match source {
                TaskSource::Linear => t!("Your Linear API key isn\u{2019}t allowed to do this. Make one with Read and Write access to that team, then connect again in Settings \u{2192} Integrations.").into(),
                _ => t!("Your {name} account isn\u{2019}t allowed to do this. Ask the project\u{2019}s admin for permission, or connect another account in Settings \u{2192} Integrations.", name = name),
            },
            Fail::NotFound => t!("{name} has no such issue, or your account may not see it. Ask for access to its project if you should.", name = name),
            Fail::Captcha => t!("{name} wants a CAPTCHA first, after failed sign-ins. Sign in there once in your browser, then try again.", name = name),
            Fail::Network(NoAnswer::Unreachable) if source == TaskSource::JiraServer => t!(
                "{name} can\u{2019}t be reached. Check your internet connection (and VPN) and the address in Settings \u{2192} Integrations, then Refresh.",
                name = name
            ),
            Fail::Network(NoAnswer::Unreachable) => t!(
                "{name} can\u{2019}t be reached. Check your internet connection, then Refresh.",
                name = name
            ),
            Fail::Network(NoAnswer::Slow) => {
                t!("{name} took too long to answer. Check your internet connection, then Refresh.", name = name)
            }
            Fail::Network(NoAnswer::Certificate) => t!("{name}\u{2019}s certificate isn\u{2019}t trusted by this computer. Add your company\u{2019}s certificate authority to the system, then Refresh.", name = name),
            Fail::Busy(after) => t!("{name} has had too many requests from you. Wait {time}, then Refresh.", name = name, time = match after {
                    Some(s) if *s < 90 => tn!((*s).max(1), "{n} second", "{n} seconds"),
                    Some(s) => tn!(s.div_ceil(60), "{n} minute", "{n} minutes"),
                    None => tn!(1, "{n} minute", "{n} minutes"),
                }),
            Fail::Moved(to) => t!("{name}\u{2019}s address sends you on to {to}. If that is your Jira, connect again with that address in Settings \u{2192} Integrations; if it is a sign-in page, the token isn\u{2019}t accepted there.", name = name, to = to),
            Fail::NotIt => t!("That address answered, but not as {name} does. Check it in Settings \u{2192} Integrations.", name = name),
            Fail::Server(status) => {
                t!("{name} has a problem of its own (error {status}). Try again later.", name = name, status = status)
            }
            Fail::Said(what) => format!("{name}: {what}"),
        }
    }
}

/// The certificates the system trusts; Mozilla's list where it has none.
fn roots() -> ureq::tls::RootCerts {
    static ROOTS: OnceLock<ureq::tls::RootCerts> = OnceLock::new();
    ROOTS
        .get_or_init(|| {
            let found: Vec<ureq::tls::Certificate<'static>> =
                rustls_native_certs::load_native_certs()
                    .certs
                    .iter()
                    .map(|c| ureq::tls::Certificate::from_der(c).to_owned())
                    .collect();
            if found.is_empty() {
                ureq::tls::RootCerts::WebPki
            } else {
                found.into()
            }
        })
        .clone()
}

fn no_answer(e: &ureq::Error) -> NoAnswer {
    match e {
        ureq::Error::Timeout(_) => NoAnswer::Slow,
        ureq::Error::Tls(_) | ureq::Error::Rustls(_) => NoAnswer::Certificate,
        // A refused certificate also comes wrapped in an I/O error.
        ureq::Error::Io(e) if e.to_string().contains("certificate") => NoAnswer::Certificate,
        _ => NoAnswer::Unreachable,
    }
}

/// The real network: any status comes back, a redirect too.
pub fn ureq_http(req: &Request) -> Result<Response, NoAnswer> {
    let local = crate::connect::on_this_computer(req.url);
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(TIMEOUT))
        .http_status_as_error(false)
        .max_redirects(0)
        // http is for a Jira on this computer only, also when a caller got it wrong.
        .https_only(!local)
        // This computer is never reached through a proxy, which would see the token.
        .proxy(if local {
            None
        } else {
            ureq::Proxy::try_from_env()
        })
        .tls_config(ureq::tls::TlsConfig::builder().root_certs(roots()).build())
        .user_agent("Wraithgrid")
        .build()
        .into();
    let sent = match &req.body {
        Some(body) => agent
            .post(req.url)
            .header("authorization", req.auth)
            .header("accept", "application/json")
            .header("content-type", "application/json")
            .send(body.as_str()),
        None => agent
            .get(req.url)
            .header("authorization", req.auth)
            .header("accept", "application/json")
            .call(),
    };
    let mut res = sent.map_err(|e| no_answer(&e))?;
    let header = |k: &str| {
        res.headers()
            .get(k)
            .and_then(|v| v.to_str().ok())
            .map(str::to_string)
    };
    let (retry_after, location) = (
        header("retry-after").and_then(|v| v.trim().parse().ok()),
        header("location"),
    );
    let captcha =
        header("x-seraph-loginreason").is_some_and(|v| v.contains("AUTHENTICATION_DENIED"));
    let status = res.status().as_u16();
    let body = res.body_mut().read_to_string().map_err(|e| no_answer(&e))?;
    Ok(Response {
        status,
        body,
        retry_after,
        location,
        captcha,
    })
}

/// The statuses every tracker means the same by; None when the body has more to say.
pub(crate) fn common(r: &Response) -> Option<Fail> {
    Some(match r.status {
        300..=399 => Fail::Moved(
            r.location
                .as_deref()
                .and_then(|l| url::Url::parse(l).ok())
                .and_then(|u| u.host_str().map(str::to_string))
                .map_or_else(|| "another page".into(), |h| crate::line(&h, 200)),
        ),
        _ if r.captcha => Fail::Captcha,
        401 => Fail::Token,
        403 => Fail::Permission,
        429 => Fail::Busy(r.retry_after),
        500..=599 => Fail::Server(r.status),
        _ => return None,
    })
}

#[cfg(test)]
pub(crate) mod fake {
    //! Canned answers in order, and what was asked.
    use super::*;
    use std::sync::Mutex;

    #[derive(Clone, Default)]
    pub struct Fake {
        answers: Arc<Mutex<Vec<Result<Response, NoAnswer>>>>,
        /// Address, auth, body ('' for a GET).
        pub asked: Arc<Mutex<Vec<(String, String, String)>>>,
    }

    impl Fake {
        pub fn new(answers: &[(u16, &str)]) -> Fake {
            Fake {
                answers: Arc::new(Mutex::new(
                    answers
                        .iter()
                        .rev()
                        .map(|(status, body)| {
                            Ok(Response {
                                status: *status,
                                body: body.to_string(),
                                ..Response::default()
                            })
                        })
                        .collect(),
                )),
                asked: Arc::default(),
            }
        }

        pub fn one(answer: Result<Response, NoAnswer>) -> Fake {
            let f = Fake::default();
            f.answers.lock().unwrap().push(answer);
            f
        }

        pub fn http(&self) -> Http {
            let me = self.clone();
            Arc::new(move |r: &Request| {
                me.asked.lock().unwrap().push((
                    r.url.to_string(),
                    r.auth.to_string(),
                    r.body.clone().unwrap_or_default(),
                ));
                me.answers.lock().unwrap().pop().expect("one more request")
            })
        }

        pub fn asked(&self, i: usize) -> (String, String, String) {
            self.asked.lock().unwrap()[i].clone()
        }

        pub fn body(&self, i: usize) -> serde_json::Value {
            serde_json::from_str(&self.asked(i).2).unwrap()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read as _, Write as _};

    /// A server on this computer that gives `answer` once and hands back what it was sent.
    fn serve(answer: String) -> (String, std::thread::JoinHandle<String>) {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let at = format!("http://{}", l.local_addr().unwrap());
        let got = std::thread::spawn(move || {
            let (mut s, _) = l.accept().unwrap();
            let mut buf = [0; 4096];
            let n = s.read(&mut buf).unwrap();
            s.write_all(answer.as_bytes()).unwrap();
            String::from_utf8_lossy(&buf[..n]).to_lowercase()
        });
        (at, got)
    }

    #[test]
    fn a_redirect_is_an_answer_and_the_token_stays() {
        let elsewhere = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        elsewhere.set_nonblocking(true).unwrap();
        let (at, got) = serve(format!(
            "HTTP/1.1 302 Found\r\nlocation: http://{}/login\r\ncontent-length: 0\r\nconnection: close\r\n\r\n",
            elsewhere.local_addr().unwrap()
        ));
        let r = ureq_http(&Request {
            url: &at,
            auth: "Bearer tok",
            body: None,
        })
        .unwrap();
        assert_eq!(r.status, 302);
        assert!(got.join().unwrap().contains("authorization: bearer tok"));
        assert_eq!(common(&r), Some(Fail::Moved("127.0.0.1".into())));
        assert!(elsewhere.accept().is_err(), "the redirect was followed");
    }

    #[test]
    fn plain_http_to_another_computer_is_refused() {
        // `.invalid` never resolves; https_only refuses it before that.
        let r = ureq_http(&Request {
            url: "http://jira.invalid/x",
            auth: "Bearer tok",
            body: None,
        });
        assert!(r.is_err());
    }

    #[test]
    fn every_failure_says_what_to_do() {
        use TaskSource::*;
        assert!(Fail::Token.say(Linear).contains("Make a new one"));
        assert!(Fail::Network(NoAnswer::Unreachable)
            .say(JiraServer)
            .contains("VPN"));
        assert!(Fail::Permission.say(JiraCloud).contains("admin"));
        assert!(Fail::Permission.say(Linear).contains("Write access"));
        assert!(Fail::Busy(Some(30)).say(Linear).contains("30 seconds"));
        assert!(Fail::Busy(Some(600)).say(Linear).contains("10 minutes"));
    }
}
