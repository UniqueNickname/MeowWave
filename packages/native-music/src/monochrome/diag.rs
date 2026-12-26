//! Safe categorical diagnostics; never serialize request/response data or error strings.
use crate::{search_trace, MusicError};
use serde_json::json;

pub(super) fn error(phase: &'static str, reason: &'static str, error: MusicError) -> MusicError {
    search_trace::event("monochrome_failure", || {
        json!({
            "phase": phase, "reason": reason, "error": error,
        })
    });
    error
}

pub(super) fn failure(phase: &'static str, reason: &'static str) -> MusicError {
    error(phase, reason, MusicError::ProviderFailed)
}

pub(super) fn http(phase: &'static str, status: reqwest::StatusCode) {
    search_trace::event("monochrome_http_response", || {
        json!({
            "phase": phase, "status": status.as_u16(),
        })
    });
}

pub(super) fn transport(phase: &'static str, problem: &reqwest::Error) -> MusicError {
    let reason = if problem.is_timeout() {
        "timeout"
    } else if problem.is_connect() {
        "connect_failed"
    } else if problem.is_redirect() {
        "redirect_rejected"
    } else if problem.is_decode() {
        "decode_failed"
    } else if problem.is_body() {
        "body_read_failed"
    } else {
        "transport_failed"
    };
    failure(phase, reason)
}

pub(super) fn io(phase: &'static str, problem: &std::io::Error) -> MusicError {
    search_trace::event("monochrome_local_io_failure", || {
        json!({
            "phase": phase, "kind": format!("{:?}", problem.kind()),
        })
    });
    MusicError::ProviderFailed
}

pub(super) fn attempt(attempt: u32, phase: &'static str, error: Option<MusicError>) {
    search_trace::event("monochrome_attempt_finished", || {
        json!({
            "attempt": attempt, "phase": phase, "error": error,
        })
    });
}

// Only a public-looking domain suffix is useful here. Do not retain opaque
// subdomains, IP literals, internal names, authority credentials, or any
// path/query/fragment. The suffix is not an authorization decision.
fn domain_suffix(host: &str) -> Option<String> {
    let host = host.strip_suffix('.').unwrap_or(host);
    if host
        .trim_matches(['[', ']'])
        .parse::<std::net::IpAddr>()
        .is_ok()
    {
        return None;
    }
    let mut labels = host.rsplit('.');
    let tld = labels.next()?;
    let domain = labels.next()?;
    if !tld.bytes().all(|byte| byte.is_ascii_alphabetic())
        || !(2..=24).contains(&tld.len())
        || matches!(
            tld,
            "local"
                | "localhost"
                | "internal"
                | "lan"
                | "home"
                | "corp"
                | "intranet"
                | "test"
                | "invalid"
                | "example"
                | "onion"
                | "arpa"
        )
        || !(1..=32).contains(&domain.len())
        || domain.starts_with('-')
        || domain.ends_with('-')
        || !domain
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
    {
        return None;
    }
    Some(format!("{domain}.{tld}"))
}

pub(super) fn media_location_rejected(
    phase: &'static str,
    reason: &'static str,
    url: &reqwest::Url,
) {
    search_trace::event("monochrome_media_location_rejected", || {
        let host = url.host_str();
        let scheme = match url.scheme() {
            "https" => "https",
            "http" => "http",
            _ => "other",
        };
        let suffix = host.and_then(domain_suffix);
        let host_kind = match host {
            None => "missing",
            Some(host)
                if host
                    .trim_matches(['[', ']'])
                    .parse::<std::net::IpAddr>()
                    .is_ok() =>
            {
                "ip_literal"
            }
            Some(_) if suffix.is_some() => "dns",
            Some(_) => "redacted",
        };
        json!({
            "phase": phase, "reason": reason, "scheme": scheme,
            "domain_suffix": suffix,
            "host_kind": host_kind,
            "username_present": !url.username().is_empty(),
            "password_present": url.password().is_some(),
            "non_default_port_present": url.port().is_some(),
            "fragment_present": url.fragment().is_some(),
            "query_present": url.query().is_some(),
        })
    });
}
