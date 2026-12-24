//! Installed-app authorization code + PKCE, loopback callback. The native
//! client exchanges the one-time code and verifies only channel metadata.
use std::{
    io::{ErrorKind, Read, Write},
    net::{Ipv4Addr, SocketAddrV4, TcpListener, TcpStream},
    os::windows::process::CommandExt,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::{Duration, Instant},
};

use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use reqwest::{Client, Url};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use uuid::Uuid;
use zeroize::Zeroizing;

use super::{AuthError, Channel};

const AUTHORIZE: &str = "https://accounts.google.com/o/oauth2/v2/auth";
const TOKEN: &str = "https://oauth2.googleapis.com/token";
const CHANNELS: &str = "https://www.googleapis.com/youtube/v3/channels";
const SCOPE: &str = "https://www.googleapis.com/auth/youtube.readonly";
const CALLBACK: &str = "/";
const TIMEOUT: Duration = Duration::from_secs(300);

pub(super) struct Config {
    id: String,
    secret: Zeroizing<String>,
}

impl Config {
    pub(super) fn read() -> Option<Self> {
        let id = std::env::var("MEOWWAVE_YOUTUBE_OAUTH_CLIENT_ID").ok()?;
        let secret = Zeroizing::new(std::env::var("MEOWWAVE_YOUTUBE_OAUTH_CLIENT_SECRET").ok()?);
        (id.ends_with(".apps.googleusercontent.com")
            && id.len() <= 256
            && id
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'-'))
            && !secret.is_empty()
            && secret.len() <= 512
            && !secret.chars().any(char::is_control))
        .then_some(Self { id, secret })
    }
}

fn verifier() -> Zeroizing<String> {
    Zeroizing::new(format!(
        "{}{}",
        Uuid::new_v4().simple(),
        Uuid::new_v4().simple()
    ))
}

fn authorization(
    config: &Config,
    redirect: &str,
    state: &str,
    verifier: &str,
) -> Result<Url, AuthError> {
    let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
    let mut url = Url::parse(AUTHORIZE).map_err(|_| AuthError::ValidationFailed)?;
    url.query_pairs_mut()
        .append_pair("client_id", &config.id)
        .append_pair("redirect_uri", redirect)
        .append_pair("response_type", "code")
        .append_pair("scope", SCOPE)
        .append_pair("state", state)
        .append_pair("code_challenge", &challenge)
        .append_pair("code_challenge_method", "S256")
        .append_pair("access_type", "online")
        .append_pair("prompt", "select_account");
    Ok(url)
}

// Only the internally constructed Google authorization URL is opened; a
// value supplied by WebView can never become an arbitrary browser command.
fn open(url: &Url) -> Result<(), AuthError> {
    if url.scheme() != "https"
        || url.host_str() != Some("accounts.google.com")
        || url.path() != "/o/oauth2/v2/auth"
    {
        return Err(AuthError::ValidationFailed);
    }
    std::process::Command::new("rundll32.exe")
        .args(["url.dll,FileProtocolHandler", url.as_str()])
        .creation_flags(0x08000000)
        .spawn()
        .map_err(|_| AuthError::ServiceUnavailable)?;
    Ok(())
}

#[derive(PartialEq, Eq, Debug)]
enum Callback {
    Accepted(String),
    Denied,
    Ignore,
}

fn parse_callback(line: &str, expected_state: &str, redirect: &Url) -> Callback {
    let mut parts = line.split_whitespace();
    let (Some("GET"), Some(target), Some(version), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return Callback::Ignore;
    };
    if !matches!(version, "HTTP/1.0" | "HTTP/1.1") || !target.starts_with("/?") {
        return Callback::Ignore;
    }
    let Ok(url) = redirect.join(target) else {
        return Callback::Ignore;
    };
    if url.origin() != redirect.origin() || url.path() != CALLBACK || url.fragment().is_some() {
        return Callback::Ignore;
    }
    let mut states = Vec::new();
    let mut codes = Vec::new();
    let mut errors = Vec::new();
    for (key, value) in url.query_pairs() {
        match key.as_ref() {
            "state" => states.push(value.into_owned()),
            "code" => codes.push(value.into_owned()),
            "error" => errors.push(value.into_owned()),
            _ => {}
        }
    }
    if states.len() != 1 || states[0] != expected_state {
        return Callback::Ignore;
    }
    if codes.is_empty() && errors.len() == 1 {
        return Callback::Denied;
    }
    if errors.is_empty()
        && codes.len() == 1
        && !codes[0].is_empty()
        && codes[0].len() <= 4096
        && !codes[0]
            .chars()
            .any(|c| c.is_control() || c.is_whitespace())
    {
        return Callback::Accepted(codes.pop().unwrap_or_default());
    }
    Callback::Ignore
}

fn read_callback(stream: &mut TcpStream, state: &str, redirect: &Url) -> Callback {
    if stream.set_nonblocking(true).is_err() {
        return Callback::Ignore;
    }
    let mut buffer = Zeroizing::new([0u8; 8192]);
    let mut length = 0;
    let deadline = Instant::now() + Duration::from_secs(2);
    // Bound the entire request, not just each read, even for an untrusted
    // loopback peer that slowly sends individual header bytes.
    let mut complete = false;
    while length < buffer.len() && Instant::now() < deadline {
        match stream.read(&mut buffer[length..]) {
            Ok(0) => break,
            Ok(n) => {
                length += n;
                if buffer[..length].windows(4).any(|w| w == b"\r\n\r\n") {
                    complete = true;
                    break;
                }
            }
            Err(error) if error.kind() == ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(10))
            }
            Err(_) => break,
        }
    }
    let callback = if complete {
        let first = buffer[..length]
            .split(|&b| b == b'\n')
            .next()
            .unwrap_or_default();
        std::str::from_utf8(first).map_or(Callback::Ignore, |line| {
            parse_callback(line, state, redirect)
        })
    } else {
        Callback::Ignore
    };
    let _ = stream.set_nonblocking(false);
    let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));
    let (status, body) = match &callback {
        Callback::Accepted(_) => ("200 OK", "Authorization received. Return to MeowWave."),
        Callback::Denied => ("200 OK", "Authorization cancelled. Return to MeowWave."),
        Callback::Ignore => (
            "400 Bad Request",
            "This request is not an active MeowWave authorization.",
        ),
    };
    let _ = write!(stream, "HTTP/1.1 {status}\r\nContent-Type: text/plain; charset=utf-8\r\nCache-Control: no-store\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}", body.len());
    callback
}

fn wait_for_code(
    listener: TcpListener,
    redirect: Url,
    state: String,
    cancel: Arc<AtomicBool>,
) -> Result<Zeroizing<String>, AuthError> {
    let deadline = Instant::now() + TIMEOUT;
    listener
        .set_nonblocking(true)
        .map_err(|_| AuthError::ServiceUnavailable)?;
    while Instant::now() < deadline && !cancel.load(Ordering::Relaxed) {
        match listener.accept() {
            Ok((mut stream, _)) => match read_callback(&mut stream, &state, &redirect) {
                Callback::Accepted(code) => return Ok(Zeroizing::new(code)),
                Callback::Denied => return Err(AuthError::AuthForbidden),
                Callback::Ignore => {}
            },
            Err(error) if error.kind() == ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(100))
            }
            Err(_) => return Err(AuthError::ServiceUnavailable),
        }
    }
    Err(AuthError::ValidationFailed)
}

#[derive(Deserialize)]
struct Token {
    access_token: Zeroizing<String>,
}

#[derive(Deserialize)]
struct ChannelList {
    items: Vec<ChannelItem>,
}
#[derive(Deserialize)]
struct ChannelItem {
    id: String,
    snippet: ChannelSnippet,
}
#[derive(Deserialize)]
struct ChannelSnippet {
    title: String,
}

async fn channel(
    client: &Client,
    config: Config,
    redirect: &str,
    code: &str,
    verifier: &str,
) -> Result<Channel, AuthError> {
    let encoded = {
        let mut serializer = url::form_urlencoded::Serializer::new(String::new());
        serializer.extend_pairs([
            ("client_id", config.id.as_str()),
            ("client_secret", config.secret.as_str()),
            ("code", code),
            ("code_verifier", verifier),
            ("redirect_uri", redirect),
            ("grant_type", "authorization_code"),
        ]);
        Zeroizing::new(serializer.finish())
    };
    let token: Token = crate::auth::api::send_json_bounded(
        client
            .post(TOKEN)
            .header("Content-Type", "application/x-www-form-urlencoded")
            .body(encoded.to_string()),
        16 * 1024,
    )
    .await?;
    // Token exists only in this function; no refresh token is retained or
    // provided to the renderer or any audio adapter.
    let mut url = Url::parse(CHANNELS).map_err(|_| AuthError::ValidationFailed)?;
    url.query_pairs_mut().extend_pairs([
        ("part", "snippet"),
        ("mine", "true"),
        ("maxResults", "2"),
    ]);
    let data: ChannelList = crate::auth::api::send_json_bounded(
        client.get(url).bearer_auth(token.access_token.as_str()),
        128 * 1024,
    )
    .await?;
    let [single] = data.items.as_slice() else {
        return Err(AuthError::UnexpectedResponse);
    };
    let channel = Channel {
        id: single.id.clone(),
        title: single.snippet.title.clone(),
    };
    if !channel.valid() {
        return Err(AuthError::UnexpectedResponse);
    }
    Ok(channel)
}

pub(super) async fn connect(
    client: &Client,
    config: Config,
    cancel: Arc<AtomicBool>,
) -> Result<Channel, AuthError> {
    let listener = TcpListener::bind(SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0))
        .map_err(|_| AuthError::ServiceUnavailable)?;
    let port = listener
        .local_addr()
        .map_err(|_| AuthError::ServiceUnavailable)?
        .port();
    let redirect_uri = format!("http://127.0.0.1:{port}");
    let redirect = Url::parse(&redirect_uri).map_err(|_| AuthError::ValidationFailed)?;
    let state = Uuid::new_v4().simple().to_string();
    let verifier = verifier();
    let url = authorization(&config, &redirect_uri, &state, verifier.as_str())?;
    open(&url)?;
    let callback_redirect = redirect.clone();
    let callback_cancel = cancel.clone();
    let code = tokio::task::spawn_blocking(move || {
        wait_for_code(listener, callback_redirect, state, callback_cancel)
    })
    .await
    .map_err(|_| AuthError::ServiceUnavailable)??;
    if cancel.load(Ordering::Relaxed) {
        return Err(AuthError::ValidationFailed);
    }
    channel(
        client,
        config,
        &redirect_uri,
        code.as_str(),
        verifier.as_str(),
    )
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pkce_and_callback_only_accept_own_state() {
        let config = Config {
            id: "fixture.apps.googleusercontent.com".into(),
            secret: Zeroizing::new("fixture-secret".into()),
        };
        let redirect = Url::parse("http://127.0.0.1:12345/").unwrap();
        let url = authorization(&config, redirect.as_str(), "mine", "fixture-verifier").unwrap();
        assert_eq!(url.host_str(), Some("accounts.google.com"));
        assert!(url.query_pairs().any(|(k, v)| k == "scope" && v == SCOPE));
        assert!(url
            .query_pairs()
            .any(|(k, v)| k == "code_challenge_method" && v == "S256"));
        assert!(!url.as_str().contains("fixture-secret"));
        assert_eq!(
            parse_callback(
                "GET /?state=mine&code=fixture HTTP/1.1\r\n",
                "mine",
                &redirect
            ),
            Callback::Accepted("fixture".into())
        );
        for target in [
            "/?state=other&code=fixture",
            "/?state=mine&state=mine&code=fixture",
            "/?state=mine&code=first&code=second",
            "/?state=mine&code=%0Asecret",
            "/other?state=mine&code=fixture",
        ] {
            assert_eq!(
                parse_callback(&format!("GET {target} HTTP/1.1\r\n"), "mine", &redirect),
                Callback::Ignore
            );
        }
        assert_eq!(
            parse_callback(
                "GET /?state=mine&error=access_denied HTTP/1.1\r\n",
                "mine",
                &redirect
            ),
            Callback::Denied
        );
    }

    #[test]
    fn loopback_accepts_only_matching_state_and_stops_after_cancel() {
        let listener = TcpListener::bind(SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0)).unwrap();
        let address = listener.local_addr().unwrap();
        let redirect = Url::parse(&format!("http://{address}")).unwrap();
        let cancel = Arc::new(AtomicBool::new(false));
        let worker_cancel = cancel.clone();
        let worker = std::thread::spawn(move || {
            wait_for_code(listener, redirect, "fixture".into(), worker_cancel)
        });
        for (state, status) in [("wrong", "400 Bad Request"), ("fixture", "200 OK")] {
            let mut socket = TcpStream::connect(address).unwrap();
            socket
                .set_read_timeout(Some(Duration::from_secs(3)))
                .unwrap();
            write!(
                socket,
                "GET /?state={state}&code=synthetic HTTP/1.1\r\nHost: {address}\r\n\r\n"
            )
            .unwrap();
            let mut reply = String::new();
            socket.read_to_string(&mut reply).unwrap();
            assert!(reply.contains(status));
            assert!(!reply.contains("synthetic"));
        }
        assert_eq!(worker.join().unwrap().unwrap().as_str(), "synthetic");
        let listener = TcpListener::bind(SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0)).unwrap();
        let redirect = Url::parse(&format!("http://{}", listener.local_addr().unwrap())).unwrap();
        cancel.store(true, Ordering::Relaxed);
        assert!(wait_for_code(listener, redirect, "fixture".into(), cancel).is_err());
    }
}
