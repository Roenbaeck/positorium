//! Negotiate before a script can mutate the database. Only the JSON size
//! threshold can be decided later, and only when identity is acceptable.

use super::{CancelOnDrop, CancellationToken};
use axum::body::{Body, Bytes, HttpBody, to_bytes};
use axum::extract::{Request, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use futures_util::{StreamExt, stream};
use std::io::{self, Write};
use tokio::sync::mpsc::Receiver;
use tokio::time::{Duration, Instant, timeout_at};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Encoding {
    Gzip,
    Zstd,
}

impl Encoding {
    fn header(self) -> HeaderValue {
        match self {
            Self::Gzip => HeaderValue::from_static("gzip"),
            Self::Zstd => HeaderValue::from_static("zstd"),
        }
    }

    fn encoder(self) -> io::Result<Encoder> {
        Ok(match self {
            Self::Gzip => Encoder::Gzip(flate2::write::GzEncoder::new(
                Vec::new(),
                flate2::Compression::fast(),
            )),
            Self::Zstd => Encoder::Zstd(zstd::stream::write::Encoder::new(Vec::new(), 1)?),
        })
    }
}

/// A missing encoding means the client will receive the original bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Negotiated {
    encoding: Option<Encoding>,
    identity_allowed: bool,
}

impl Negotiated {
    pub(super) const IDENTITY: Self = Self {
        encoding: None,
        identity_allowed: true,
    };

    fn select(headers: &HeaderMap, enabled: bool) -> Result<Self, StatusCode> {
        let (mut gzip, mut zstd, mut identity, mut wildcard) = (None, None, None, None);
        for value in headers.get_all(header::ACCEPT_ENCODING) {
            let list = value.to_str().map_err(|_| StatusCode::BAD_REQUEST)?;
            for item in list.split(',').map(str::trim).filter(|s| !s.is_empty()) {
                let (name, weight) = match item.split_once(';') {
                    None => (item, 1000),
                    Some((name, param)) => {
                        (name.trim(), quality(param).ok_or(StatusCode::BAD_REQUEST)?)
                    }
                };
                if name.eq_ignore_ascii_case("gzip") || name.eq_ignore_ascii_case("x-gzip") {
                    gzip = Some(weight);
                } else if name.eq_ignore_ascii_case("zstd") {
                    zstd = Some(weight);
                } else if name.eq_ignore_ascii_case("identity") {
                    identity = Some(weight);
                } else if name == "*" {
                    wildcard = Some(weight);
                }
            }
        }

        // An implicit identity is a fallback. Only an explicit weight for it
        // competes with the client's requested codings (RFC 9110 §12.5.3).
        let identity_allowed = identity.map_or(wildcard != Some(0), |q| q > 0);
        let gzip = gzip.or(wildcard).unwrap_or(0);
        let zstd = zstd.or(wildcard).unwrap_or(0);
        let best = gzip.max(zstd);
        if !enabled || best == 0 || identity.unwrap_or(0) > best {
            return identity_allowed
                .then_some(Self::IDENTITY)
                .ok_or(StatusCode::NOT_ACCEPTABLE);
        }
        let encoding = if zstd >= gzip {
            Encoding::Zstd
        } else {
            Encoding::Gzip
        };
        Ok(Self {
            encoding: Some(encoding),
            identity_allowed,
        })
    }

    fn for_json(self, response: &Response, min_bytes: usize) -> Option<Encoding> {
        // Axum's Json has already serialized the complete body in one buffer.
        if response.headers().get(header::CONTENT_TYPE)? != "application/json"
            || (self.identity_allowed && response.body().size_hint().lower() < min_bytes as u64)
        {
            return None;
        }
        self.encoding
    }

    pub(super) fn for_stream(self, enabled: bool) -> Result<Option<Encoding>, StatusCode> {
        if enabled {
            Ok(self.encoding)
        } else if self.identity_allowed {
            Ok(None)
        } else {
            Err(StatusCode::NOT_ACCEPTABLE)
        }
    }
}

// Parse qvalues in thousandths, including q=0 and q=1.000, without rounding.
fn quality(param: &str) -> Option<u16> {
    let (key, value) = param.split_once('=')?;
    if !key.trim().eq_ignore_ascii_case("q") {
        return None;
    }
    let value = value.trim();
    let (whole, digits) = value.split_once('.').unwrap_or((value, ""));
    if digits.len() > 3 || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    match whole {
        "0" => Some(
            digits
                .bytes()
                .zip([100, 10, 1])
                .map(|(b, n)| u16::from(b - b'0') * n)
                .sum(),
        ),
        "1" if digits.bytes().all(|b| b == b'0') => Some(1000),
        _ => None,
    }
}

pub(super) async fn negotiate(
    State((enabled, min_bytes)): State<(bool, usize)>,
    mut request: Request,
    next: Next,
) -> Response {
    let mut response = match Negotiated::select(request.headers(), enabled) {
        // Keep Terrain non-cacheable even when negotiation ends the request.
        Err(status) => (status, [(header::CACHE_CONTROL, "no-store")]).into_response(),
        Ok(negotiated) => {
            request.extensions_mut().insert(negotiated);
            let response = next.run(request).await;
            match negotiated.for_json(&response, min_bytes) {
                Some(encoding) => compress_json(response, encoding)
                    .await
                    .unwrap_or_else(|error| {
                        tracing::warn!(%error, "could not compress HTTP response");
                        StatusCode::INTERNAL_SERVER_ERROR.into_response()
                    }),
                None => response,
            }
        }
    };
    response
        .headers_mut()
        .append(header::VARY, HeaderValue::from_static("Accept-Encoding"));
    response
}

async fn compress_json(response: Response, encoding: Encoding) -> io::Result<Response> {
    let (mut parts, body) = response.into_parts();
    let data = to_bytes(body, usize::MAX).await.map_err(io::Error::other)?;
    let bytes = tokio::task::spawn_blocking(move || {
        let mut encoder = encoding.encoder()?;
        encoder.write_all(&data)?;
        encoder.finish()
    })
    .await??;
    parts.headers.remove(header::CONTENT_LENGTH);
    parts
        .headers
        .insert(header::CONTENT_ENCODING, encoding.header());
    Ok(Response::from_parts(parts, Body::from(bytes)))
}

enum Encoder {
    Gzip(flate2::write::GzEncoder<Vec<u8>>),
    Zstd(zstd::stream::write::Encoder<'static, Vec<u8>>),
}

impl Encoder {
    fn write_all(&mut self, data: &[u8]) -> io::Result<()> {
        match self {
            Self::Gzip(e) => e.write_all(data),
            Self::Zstd(e) => e.write_all(data),
        }
    }

    // Drain the output but retain compression history across SSE batches.
    fn flush_chunk(&mut self) -> io::Result<Bytes> {
        let buffer = match self {
            Self::Gzip(e) => {
                e.flush()?;
                e.get_mut()
            }
            Self::Zstd(e) => {
                e.flush()?;
                e.get_mut()
            }
        };
        Ok(Bytes::from(std::mem::take(buffer)))
    }

    fn finish(self) -> io::Result<Vec<u8>> {
        match self {
            Self::Gzip(e) => e.finish(),
            Self::Zstd(e) => e.finish(),
        }
    }
}

pub(super) struct SseEvent {
    bytes: Bytes,
    row: bool,
}

impl SseEvent {
    pub(super) fn new(event: serde_json::Value) -> Self {
        Self {
            row: event["event"] == "row",
            bytes: Bytes::from(format!("data: {event}\n\n")),
        }
    }
}

const FLUSH_BYTES: usize = 16 * 1024;
const FLUSH_INTERVAL: Duration = Duration::from_millis(10);

pub(super) fn stream_response(
    receiver: Receiver<SseEvent>,
    encoding: Option<Encoding>,
    cancellation: CancellationToken,
) -> io::Result<Response> {
    let guard = CancelOnDrop(cancellation);
    let mut response = Response::builder()
        .header(header::CONTENT_TYPE, "text/event-stream")
        .header(header::CACHE_CONTROL, "no-cache")
        .header(header::CONNECTION, "keep-alive");
    let body = if let Some(encoding) = encoding {
        response = response.header(header::CONTENT_ENCODING, encoding.header());
        let writer = StreamWriter {
            receiver,
            _cancel: guard,
            encoder: encoding.encoder()?,
            previous_row: false,
            remaining: Bytes::new(),
            flush_after: false,
        };
        Body::from_stream(stream::try_unfold(Some(writer), |state| async move {
            let Some(mut writer) = state else {
                return Ok::<_, io::Error>(None);
            };
            match writer.next_chunk().await? {
                Some(chunk) => Ok(Some((chunk, Some(writer)))),
                None => Ok(Some((Bytes::from(writer.encoder.finish()?), None))),
            }
        }))
    } else {
        Body::from_stream(
            tokio_stream::wrappers::ReceiverStream::new(receiver).map(move |event| {
                // Keep the guard alive until the client drops the body.
                let _guard = &guard;
                Ok::<_, io::Error>(event.bytes)
            }),
        )
    };
    response.body(body).map_err(io::Error::other)
}

/// Pull from the existing bounded queue only as the HTTP client reads.
struct StreamWriter {
    receiver: Receiver<SseEvent>,
    _cancel: CancelOnDrop,
    encoder: Encoder,
    previous_row: bool,
    remaining: Bytes,
    flush_after: bool,
}

impl StreamWriter {
    async fn next_chunk(&mut self) -> io::Result<Option<Bytes>> {
        let mut written = 0;
        let mut deadline = None;
        loop {
            if self.remaining.is_empty() {
                let event = match deadline {
                    None => self.receiver.recv().await,
                    Some(at) if Instant::now() >= at => break,
                    Some(at) => match timeout_at(at, self.receiver.recv()).await {
                        Ok(event) => event,
                        Err(_) => break,
                    },
                };
                let Some(event) = event else { return Ok(None) };
                // Flush control events and the first row in each result set.
                self.flush_after = !event.row || !self.previous_row;
                self.previous_row = event.row;
                self.remaining = event.bytes;
            }
            deadline.get_or_insert_with(|| Instant::now() + FLUSH_INTERVAL);
            let n = self.remaining.len().min(FLUSH_BYTES - written);
            self.encoder.write_all(&self.remaining.split_to(n))?;
            written += n;
            if written == FLUSH_BYTES || self.flush_after {
                break;
            }
        }
        self.encoder.flush_chunk().map(Some)
    }
}

#[cfg(test)]
mod tests;
