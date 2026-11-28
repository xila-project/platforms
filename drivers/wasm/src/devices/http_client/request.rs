//! Translation of the guest's raw HTTP/1.1 request into the parts `fetch` accepts.
//!
//! The guest speaks the same protocol as the native `http_client` and
//! `https_client` devices: one write holding the request line, headers and
//! optional body. Browsers own the connection, so only what `fetch` can express
//! survives the translation.
use alloc::{format, string::String, vec::Vec};
use drivers_shared::devices::http_request::parse_device_request;
use io_error::{Kind, Result};
use xila_http::{EMPTY_HEADER, MAX_HEADERS};

pub(super) struct PreparedRequest<'a> {
    pub method: &'a str,
    pub url: String,
    /// Only headers a page may send without asking the server's permission first.
    pub headers: Vec<(&'a str, &'a str)>,
    pub body: Option<&'a [u8]>,
}

/// Whether `fetch` may carry this header.
///
/// Dropped headers are either forbidden to pages (the browser sets them), or
/// not CORS-safelisted, so an engine that honours them has to send a preflight
/// `OPTIONS` request that many public JSON APIs do not answer (Open-Meteo's
/// geocoding endpoint replies 404). `User-Agent` is in the second group: guests
/// send one on every native request, the browser owns that identity, and
/// engines differ in whether a page may set it (Chromium 156 accepts it without a
/// preflight; the specification does not safelist it). `Content-Type` and
/// `Authorization` are forwarded because the guest asked for them explicitly:
/// dropping either would change the request's meaning.
pub(super) fn is_forwardable(name: &str) -> bool {
    const DROPPED: &[&str] = &[
        "accept-charset",
        "accept-encoding",
        "connection",
        "content-length",
        "cookie",
        "cookie2",
        "date",
        "dnt",
        "expect",
        "host",
        "keep-alive",
        "origin",
        "referer",
        "set-cookie",
        "te",
        "trailer",
        "transfer-encoding",
        "upgrade",
        "user-agent",
        "via",
    ];
    const DROPPED_PREFIXES: &[&str] = &["proxy-", "sec-", "access-control-request-"];
    let starts_with = |prefix: &str| {
        name.len() >= prefix.len()
            && name.as_bytes()[..prefix.len()].eq_ignore_ascii_case(prefix.as_bytes())
    };
    !DROPPED
        .iter()
        .any(|dropped| name.eq_ignore_ascii_case(dropped))
        && !DROPPED_PREFIXES.iter().any(|prefix| starts_with(prefix))
}

fn is_host(value: &str) -> bool {
    if value.is_empty() || value.len() > 255 {
        return false;
    }
    let port = if let Some(rest) = value.strip_prefix('[') {
        let Some((ipv6, suffix)) = rest.split_once(']') else {
            return false;
        };
        if ipv6.is_empty()
            || !ipv6
                .bytes()
                .all(|byte| byte.is_ascii_hexdigit() || byte == b':' || byte == b'.')
        {
            return false;
        }
        match suffix {
            "" => None,
            _ => match suffix.strip_prefix(':') {
                Some(port) => Some(port),
                None => return false,
            },
        }
    } else {
        let (host, port) = match value.rsplit_once(':') {
            Some((host, port)) => (host, Some(port)),
            None => (value, None),
        };
        if host.is_empty()
            || !host
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b".-_".contains(&byte))
        {
            return false;
        }
        port
    };
    port.is_none_or(|port| {
        !port.is_empty()
            && port.bytes().all(|byte| byte.is_ascii_digit())
            && port.parse::<u16>().is_ok()
    })
}

pub(super) fn prepare<'a>(scheme: &str, buffer: &'a [u8]) -> Result<PreparedRequest<'a>> {
    let mut headers = [EMPTY_HEADER; MAX_HEADERS];
    let request = parse_device_request(buffer, &mut headers)?;
    let method = request.head.method;
    let path = request.head.path;
    if ["CONNECT", "TRACE", "TRACK"]
        .iter()
        .any(|forbidden| method.eq_ignore_ascii_case(forbidden))
    {
        return Err(Kind::InvalidArgument);
    }
    // Origin-form only: the URL's authority comes from the Host header, as on
    // the native devices, and cannot be redirected by an absolute-form target.
    if !path.starts_with('/')
        || path
            .bytes()
            .any(|byte| byte.is_ascii_control() || byte == b' ')
    {
        return Err(Kind::InvalidArgument);
    }
    let host = request
        .header_text()
        .find(|(name, _)| name.eq_ignore_ascii_case("Host"))
        .map(|(_, value)| value)
        .filter(|host| is_host(host))
        .ok_or(Kind::InvalidArgument)?;
    let headers = request
        .header_text()
        .filter(|(name, _)| is_forwardable(name))
        .collect();
    let body = request.body();
    let body = (!body.is_empty()).then_some(body);
    if body.is_some() && (method.eq_ignore_ascii_case("GET") || method.eq_ignore_ascii_case("HEAD"))
    {
        return Err(Kind::InvalidArgument);
    }
    Ok(PreparedRequest {
        method,
        url: format!("{scheme}://{host}{path}"),
        headers,
        body,
    })
}
