use super::*;
use crate::construct::{Database, PersistenceMode};
use crate::interface::QueryInterface;
use crate::server::{ServerConfig, router_with_config};
use crate::terrain::TERRAIN_VERSION;
use crate::traqula::TRAQULA_VERSION;
use axum::Router;
use serde_json::{Value, json};
use std::io::Read;
use std::sync::Arc;
use tower::ServiceExt;

const READ: &str = "search [{(*, value)}, ?v, *] return ?v;";
const WRITE: &str = "add posit [{(+x, value)}, 42, '2024'];";

fn app(config: ServerConfig, seed: &str) -> Router {
    let db = Arc::new(Database::new(PersistenceMode::InMemory).unwrap());
    crate::Engine::new(&db)
        .execute(&format!("add role value; {seed}"))
        .unwrap();
    router_with_config(Arc::new(QueryInterface::new(db)), config).unwrap()
}

fn query(script: &str, stream: bool) -> Value {
    json!({"traqula_version": TRAQULA_VERSION, "script": script, "stream": stream})
}

async fn post(app: &Router, path: &str, payload: Value, accept: &str) -> Response {
    let request = Request::post(path)
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::ACCEPT_ENCODING, accept)
        .body(Body::from(payload.to_string()))
        .unwrap();
    let response = app.clone().oneshot(request).await.unwrap();
    let vary = response
        .headers()
        .get_all(header::VARY)
        .iter()
        .flat_map(|v| v.to_str().unwrap().split(','))
        .map(str::trim)
        .collect::<Vec<_>>();
    for name in ["accept-encoding", "origin"] {
        assert!(
            vary.iter().any(|v| v.eq_ignore_ascii_case(name)),
            "{vary:?}"
        );
    }
    response
}

async fn decode(response: Response, encoding: Option<&str>) -> Vec<u8> {
    let headers = response.headers();
    assert_eq!(
        headers
            .get(header::CONTENT_ENCODING)
            .map(|h| h.to_str().unwrap()),
        encoding
    );
    let len = headers
        .get(header::CONTENT_LENGTH)
        .map(|h| h.to_str().unwrap().parse::<usize>().unwrap());
    let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    if let Some(len) = len {
        assert_eq!(len, bytes.len());
    }
    let mut decoded = Vec::new();
    match encoding {
        Some("gzip") => flate2::read::GzDecoder::new(&bytes[..])
            .read_to_end(&mut decoded)
            .unwrap(),
        Some("zstd") => zstd::stream::read::Decoder::with_buffer(&bytes[..])
            .unwrap()
            .single_frame()
            .read_to_end(&mut decoded)
            .unwrap(),
        None => return bytes.to_vec(),
        _ => unreachable!(),
    };
    decoded
}

async fn json_body(response: Response, encoding: Option<&str>) -> Value {
    assert_eq!(response.headers()[header::CONTENT_TYPE], "application/json");
    serde_json::from_slice(&decode(response, encoding).await).unwrap()
}

#[test]
fn respects_quality_wildcards_repeated_headers_and_identity() {
    use Encoding::*;
    for (fields, encoding, identity_allowed) in [
        (vec![], None, true),
        (vec![""], None, true),
        (vec!["br, deflate"], None, true),
        (vec!["gzip, zstd"], Some(Zstd), true),
        (vec!["ZSTD; q=0.25", "GZip;Q=0.300"], Some(Gzip), true),
        (vec!["gzip;q=0.001"], Some(Gzip), true),
        (vec!["gzip;q=0.75, identity;q=1.000"], None, true),
        (vec!["zstd;q=0, *"], Some(Gzip), true),
        (vec!["*;q=0, gzip"], Some(Gzip), false),
        (vec!["*;q=0, identity;q=0.2"], None, true),
        (vec!["gzip, identity;q=0, zstd;q=0"], Some(Gzip), false),
        (vec!["gzip;q=0, zstd;q=0"], None, true),
    ] {
        let mut headers = HeaderMap::new();
        for field in &fields {
            headers.append(header::ACCEPT_ENCODING, HeaderValue::from_static(field));
        }
        let choice = Negotiated::select(&headers, true).unwrap();
        assert_eq!(
            choice,
            Negotiated {
                encoding,
                identity_allowed
            },
            "{fields:?}"
        );
    }
}

#[tokio::test]
async fn json_obeys_the_size_threshold_and_preserves_terrain_headers() {
    let large = format!(
        "add posit [{{(+x, value)}}, \"{}\", '2024'];",
        "data".repeat(512)
    );
    let app = app(ServerConfig::default(), &large);
    for encoding in ["gzip", "zstd"] {
        let response = post(&app, "/v1/query", query(READ, false), encoding).await;
        assert_eq!(response.status(), StatusCode::OK);
        let body = json_body(response, Some(encoding)).await;
        assert_eq!(
            body["rows"][0][0]["text"],
            format!("\"{}\"", "data".repeat(512))
        );
    }
    let response = post(&app, "/v1/query", query(READ, false), "br").await;
    assert_eq!(json_body(response, None).await["row_count"], 1);

    // With no result set, stream=true uses the JSON encoding policy.
    let response = post(&app, "/v1/query", query(WRITE, true), "gzip").await;
    assert_eq!(json_body(response, None).await["status"], "ok");
    let force = "gzip, identity;q=0";
    let response = post(&app, "/v1/query", query(WRITE, true), force).await;
    assert_eq!(json_body(response, Some("gzip")).await["status"], "ok");
    let response = post(
        &app,
        "/v1/terrain",
        json!({"terrain_version": TERRAIN_VERSION}),
        force,
    )
    .await;
    assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    assert_eq!(json_body(response, Some("gzip")).await["status"], "ok");
    let response = post(&app, "/v1/query", query("invalid script", false), force).await;
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    assert_eq!(json_body(response, Some("gzip")).await["status"], "error");
    let response = post(
        &app,
        "/v1/terrain",
        json!({"terrain_version": TERRAIN_VERSION}),
        "*;q=0",
    )
    .await;
    assert_eq!(response.status(), StatusCode::NOT_ACCEPTABLE);
    assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
}

#[tokio::test]
async fn unacceptable_encodings_never_execute_a_write() {
    for enabled in [true, false] {
        let config = ServerConfig {
            compression: enabled,
            compression_sse: !enabled,
            compression_min_bytes: 0,
            ..ServerConfig::default()
        };
        let app = app(config, "");
        let mixed = format!("{WRITE} {READ}");
        for (script, stream, accept, status) in [
            (WRITE, false, "br, identity;q=0", 406),
            (WRITE, true, "*;q=0", 406),
            (WRITE, false, "gzip;q=1.1", 400),
            (mixed.as_str(), true, "gzip, identity;q=0", 406),
            (mixed.as_str(), true, "zstd, *;q=0", 406),
        ] {
            let response = post(&app, "/v1/query", query(script, stream), accept).await;
            assert_eq!(response.status(), status, "{accept}");
            assert!(decode(response, None).await.is_empty());
        }
        let read = post(&app, "/v1/query", query(READ, false), "gzip").await;
        assert_eq!(
            json_body(read, enabled.then_some("gzip")).await["row_count"],
            0
        );
        // Positive control: the same script can publish when identity is allowed.
        let response = post(&app, "/v1/query", query(&mixed, true), "gzip").await;
        assert_eq!(
            response.headers()[header::CONTENT_TYPE],
            "text/event-stream"
        );
        let text = String::from_utf8(decode(response, None).await).unwrap();
        assert!(text.contains(r#""event":"row""#), "{text}");
        let read = post(&app, "/v1/query", query(READ, false), "identity").await;
        assert_eq!(json_body(read, None).await["row_count"], 1);
    }
}

#[tokio::test]
async fn compressed_sse_preserves_single_multi_and_error_events_in_one_frame() {
    let app = app(
        ServerConfig {
            compression_sse: true,
            ..ServerConfig::default()
        },
        WRITE,
    );
    let mut over_budget = query(READ, true);
    over_budget["query_limits"] = json!({"max_work_units": 1});
    for (request, expected) in [
        (query(READ, true), "meta"),
        (query(&format!("{READ} {READ}"), true), "result_set_end"),
        (over_budget, "error"),
    ] {
        let response = post(&app, "/v1/query", request.clone(), "identity").await;
        assert_eq!(response.status(), StatusCode::OK);
        let plain = decode(response, None).await;
        let text = std::str::from_utf8(&plain).unwrap();
        assert!(text.contains(r#""event":"end""#), "{text}");
        assert!(text.contains(&format!(r#""event":"{expected}""#)), "{text}");
        for encoding in ["gzip", "zstd"] {
            let accept = format!("{encoding}, identity;q=0");
            let response = post(&app, "/v1/query", request.clone(), &accept).await;
            assert_eq!(response.headers()[header::CACHE_CONTROL], "no-cache");
            assert_eq!(
                response.headers()[header::CONTENT_TYPE],
                "text/event-stream"
            );
            assert_eq!(decode(response, Some(encoding)).await, plain);
        }
    }
}

#[tokio::test(start_paused = true)]
async fn compressed_sse_flushes_incrementally_while_the_producer_is_idle() {
    check_flushes(
        Encoding::Gzip,
        flate2::write::GzDecoder::new(Vec::new()),
        |d| d.get_ref(),
    )
    .await;
    check_flushes(
        Encoding::Zstd,
        zstd::stream::write::Decoder::new(Vec::new()).unwrap(),
        |d| d.get_ref(),
    )
    .await;
}

async fn check_flushes<D: Write>(encoding: Encoding, mut decoder: D, output: impl Fn(&D) -> &[u8]) {
    let (tx, rx) = tokio::sync::mpsc::channel(8);
    let response = stream_response(rx, Some(encoding), CancellationToken::new()).unwrap();
    let mut body = response.into_body().into_data_stream();
    let mut expected = Vec::new();
    let mut lengths = Vec::new();
    for kind in ["meta", "row", "row", "row"] {
        let event = SseEvent::new(json!({"event":kind}));
        expected.extend_from_slice(&event.bytes);
        lengths.push(expected.len());
        tx.try_send(event).unwrap();
    }
    // Meta and first row arrive separately. Two subsequent rows share a
    // timed flush, even though no more data arrives and the channel stays open.
    let start = Instant::now();
    for (size, delay) in [
        (lengths[0], Duration::ZERO),
        (lengths[1], Duration::ZERO),
        (lengths[3], FLUSH_INTERVAL),
    ] {
        let chunk = tokio::time::timeout(Duration::from_secs(1), body.next())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        assert_eq!(start.elapsed(), delay);
        decoder.write_all(&chunk).unwrap();
        decoder.flush().unwrap();
        assert_eq!(output(&decoder), &expected[..size]);
    }

    // One large row must also respect the uncompressed batch size.
    let large = SseEvent::new(json!({"event":"row", "value":"x".repeat(FLUSH_BYTES + 100)}));
    let end = SseEvent::new(json!({"event":"end"}));
    let boundary = expected.len() + FLUSH_BYTES;
    expected.extend_from_slice(&large.bytes);
    expected.extend_from_slice(&end.bytes);
    tx.try_send(large).unwrap();
    tx.try_send(end).unwrap();
    for size in [boundary, expected.len()] {
        let chunk = tokio::time::timeout(Duration::from_secs(1), body.next())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        decoder.write_all(&chunk).unwrap();
        decoder.flush().unwrap();
        assert_eq!(output(&decoder).len(), size);
        assert_eq!(output(&decoder), &expected[..size]);
    }
}

#[tokio::test]
async fn dropping_a_body_cancels_the_producer_and_closes_the_queue() {
    for encoding in [None, Some(Encoding::Gzip), Some(Encoding::Zstd)] {
        let (tx, rx) = tokio::sync::mpsc::channel(1);
        let token = CancellationToken::new();
        let response = stream_response(rx, encoding, token.clone()).unwrap();
        assert!(!token.is_cancelled());
        drop(response);
        assert!(token.is_cancelled());
        assert!(tx.is_closed());
    }
}
