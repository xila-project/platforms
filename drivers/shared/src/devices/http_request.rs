use alloc::borrow::Cow;
use io_error::{Kind, Result};
use xila_http::{Header, RequestHead, get_body, parse_request_head};

/// Append the blank line when the caller omits it. A complete request borrows
/// the input so that binary body bytes, including trailing zeroes, stay intact.
pub fn complete_request(buffer: &[u8]) -> Cow<'_, [u8]> {
    if get_body(buffer).is_some() {
        return Cow::Borrowed(buffer);
    }
    let buffer = trim_zero_padding(buffer);
    let suffix = if buffer.ends_with(b"\n") {
        b"\r\n".as_slice()
    } else {
        b"\r\n\r\n".as_slice()
    };
    let mut request = alloc::vec::Vec::with_capacity(buffer.len() + suffix.len());
    request.extend_from_slice(buffer);
    request.extend_from_slice(suffix);
    Cow::Owned(request)
}

pub struct DeviceRequest<'headers, 'input> {
    pub head: RequestHead<'headers, 'input>,
    pub payload: &'input [u8],
}

impl<'input> DeviceRequest<'_, 'input> {
    pub fn header_text(&self) -> impl Iterator<Item = (&'input str, &'input str)> + '_ {
        self.head.headers.iter().filter_map(|header| {
            Some((header.name, core::str::from_utf8(header.value).ok()?.trim()))
        })
    }

    pub fn body(&self) -> &'input [u8] {
        &self.payload[self.head.length..]
    }
}

/// Parse the request once. Without a usable Content-Length, discard zero
/// padding that callers can leave at the end of a fixed-size write buffer.
pub fn parse_device_request<'headers, 'input>(
    buffer: &'input [u8],
    headers: &'headers mut [Header<'input>],
) -> Result<DeviceRequest<'headers, 'input>> {
    let head = parse_request_head(buffer, headers)
        .map_err(|_| Kind::InvalidArgument)?
        .ok_or(Kind::InvalidArgument)?;
    let mut request = DeviceRequest {
        head,
        payload: buffer,
    };
    let length = request
        .header_text()
        .find(|(name, _)| name.eq_ignore_ascii_case("Content-Length"))
        .and_then(|(_, value)| value.parse::<usize>().ok());
    let end = match length {
        Some(length) => request
            .head
            .length
            .checked_add(length)
            .ok_or(Kind::InvalidArgument)?,
        None => trim_zero_padding(buffer).len(),
    };
    request.payload = buffer.get(..end).ok_or(Kind::InvalidArgument)?;
    Ok(request)
}

fn trim_zero_padding(buffer: &[u8]) -> &[u8] {
    let end = buffer
        .iter()
        .rposition(|byte| *byte != 0)
        .map_or(0, |position| position + 1);
    &buffer[..end]
}

#[cfg(test)]
mod tests {
    use super::*;
    use xila_http::{EMPTY_HEADER, MAX_HEADERS};

    #[test]
    fn ignores_trailing_zeroes() {
        let request = b"GET / HTTP/1.1\r\nHost: example.com\r\nConnection: close\r\n\r\n";
        let mut buffer = [0; 256];
        buffer[..request.len()].copy_from_slice(request);
        let mut headers = [EMPTY_HEADER; MAX_HEADERS];
        let parsed = parse_device_request(&buffer, &mut headers).unwrap();
        assert_eq!(parsed.payload, request);
    }

    #[test]
    fn accepts_no_header_terminator() {
        for request in [
            b"GET / HTTP/1.1\r\nHost: example.com\r\nConnection: close\r\n".as_slice(),
            b"GET / HTTP/1.1\r\nHost: example.com\r\nConnection: close",
        ] {
            let mut buffer = [0; 256];
            buffer[..request.len()].copy_from_slice(request);
            let complete = complete_request(&buffer);
            let mut headers = [EMPTY_HEADER; MAX_HEADERS];
            let parsed = parse_device_request(&complete, &mut headers).unwrap();
            assert!(parsed.body().is_empty());
            assert_eq!(parsed.head.headers.len(), 2);
            assert_eq!(
                parsed.payload,
                b"GET / HTTP/1.1\r\nHost: example.com\r\nConnection: close\r\n\r\n"
            );
        }
    }

    #[test]
    fn lowercase_length_preserves_binary_zero_tail() {
        let request = b"POST / HTTP/1.1\r\nhost: localhost\r\ncontent-length: 3\r\n\r\na\0\0";
        let mut headers = [EMPTY_HEADER; MAX_HEADERS];
        let parsed = parse_device_request(request, &mut headers).unwrap();
        assert_eq!(parsed.body(), b"a\0\0");
    }

    #[test]
    fn content_length_controls_padding_and_detects_short_buffers() {
        for (value, expected) in [
            ("0", Ok(b"".as_slice())),
            ("2", Ok(b"a\0".as_slice())),
            ("9", Err(Kind::InvalidArgument)),
            ("invalid", Ok(b"a".as_slice())),
            ("999999999999999999999999", Ok(b"a".as_slice())),
        ] {
            let request = alloc::format!(
                "POST / HTTP/1.1\r\nHost: localhost\r\nContent-Length: {value}\r\n\r\na\0\0"
            );
            let mut headers = [EMPTY_HEADER; MAX_HEADERS];
            let body = parse_device_request(request.as_bytes(), &mut headers)
                .map(|request| request.body());
            assert_eq!(body, expected);
        }
    }
}
