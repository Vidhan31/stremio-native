use crate::state::AppState;
use axum::{
    Router,
    body::Body,
    extract::{Path, Query, State},
    http::{HeaderMap, HeaderName, StatusCode, header},
    response::{IntoResponse, Response},
    routing::any,
};
use m3u8_rs::{Playlist, SessionDataField};
use reqwest::Method;
use std::collections::HashMap;
use url::Url;

static ALLOWED_REQUEST_HEADERS: &[HeaderName] = &[
    header::ACCEPT,
    header::ACCEPT_ENCODING,
    header::ACCEPT_LANGUAGE,
    header::RANGE,
    header::IF_RANGE,
    header::USER_AGENT,
];

static ALLOWED_RESPONSE_HEADERS: &[HeaderName] = &[
    header::ACCEPT_RANGES,
    header::CONTENT_TYPE,
    header::CONTENT_LENGTH,
    header::CONTENT_RANGE,
    header::LAST_MODIFIED,
    header::ETAG,
    header::SERVER,
    header::DATE,
];

#[derive(Debug, Clone)]
pub(crate) struct ProxyTarget {
    pub url: Url,
    pub custom_headers: HashMap<String, String>,
    pub custom_response_headers: HashMap<String, String>,
}

impl ProxyTarget {
    pub(crate) fn parse(
        rest: &str,
        raw_query: Option<&str>,
        params: &HashMap<String, String>,
    ) -> Result<Self, &'static str> {
        let mut target_url_str = String::new();
        let mut custom_headers = HashMap::new();
        let mut custom_response_headers = HashMap::new();
        let mut is_path_format = false;

        if let Some(d) = params.get("d") {
            target_url_str.clone_from(d);
        } else {
            is_path_format = true;
            let (query_seg, path_seg) = match rest.split_once('/') {
                Some((q, p)) => (q, p),
                None => (rest, ""),
            };

            for (key, val) in url::form_urlencoded::parse(query_seg.as_bytes()) {
                match key.as_ref() {
                    "d" => target_url_str = val.into_owned(),
                    "h" => {
                        if let Some((name, value)) = val.split_once(':') {
                            custom_headers
                                .insert(name.trim().to_string(), value.trim().to_string());
                        }
                    }
                    "r" => {
                        if let Some((name, value)) = val.split_once(':') {
                            custom_response_headers
                                .insert(name.trim().to_string(), value.trim().to_string());
                        }
                    }
                    _ => {}
                }
            }

            if target_url_str.is_empty() {
                target_url_str = rest.to_string();
            } else if !path_seg.is_empty() {
                if !target_url_str.ends_with('/') {
                    target_url_str.push('/');
                }
                target_url_str.push_str(path_seg);
            }
        }

        let mut url = Url::parse(&target_url_str).map_err(|_| "Invalid target URL")?;

        if is_path_format && let Some(q) = raw_query {
            url.set_query(Some(q));
        }

        Ok(Self {
            url,
            custom_headers,
            custom_response_headers,
        })
    }
}

pub(crate) fn router() -> Router<AppState> {
    Router::new().route("/{*rest}", any(proxy_handler))
}

pub(crate) async fn proxy_handler(
    State(state): State<AppState>,
    Path(rest): Path<String>,
    axum::extract::RawQuery(raw_query): axum::extract::RawQuery,
    Query(params): Query<HashMap<String, String>>,
    headers: HeaderMap,
    method: Method,
) -> impl IntoResponse {
    let target = match ProxyTarget::parse(&rest, raw_query.as_deref(), &params) {
        Ok(t) => t,
        Err(err) => return (StatusCode::BAD_REQUEST, err).into_response(),
    };

    let mut req_builder = state
        .proxy_http_client
        .request(method.clone(), target.url.clone());

    for header_name in ALLOWED_REQUEST_HEADERS {
        if let Some(value) = headers.get(header_name) {
            req_builder = req_builder.header(header_name.clone(), value);
        }
    }

    for (name, value) in &target.custom_headers {
        req_builder = req_builder.header(name, value);
    }

    let upstream_response = match req_builder.send().await {
        Ok(reply) => reply,
        Err(e) => return (StatusCode::BAD_GATEWAY, format!("Proxy error: {e}")).into_response(),
    };

    proxy_response(upstream_response, method, &target).await
}

async fn proxy_response(
    upstream_response: reqwest::Response,
    method: Method,
    target: &ProxyTarget,
) -> Response {
    let status = upstream_response.status();
    let mut reply_builder = Response::builder().status(status);

    let res_headers = upstream_response.headers().clone();
    let content_type = res_headers
        .get(header::CONTENT_TYPE)
        .and_then(|h| h.to_str().ok())
        .unwrap_or("");
    let url_ext = std::path::Path::new(target.url.path())
        .extension()
        .and_then(|e| e.to_str());
    let is_playlist = url_ext
        .is_some_and(|e| e.eq_ignore_ascii_case("m3u8") || e.eq_ignore_ascii_case("m3u"))
        || content_type.contains("mpegurl");
    let should_rewrite_playlist = is_playlist && status != StatusCode::PARTIAL_CONTENT;

    for header_name in ALLOWED_RESPONSE_HEADERS {
        // Do not forward upstream Content-Length for playlists, as the rewritten playlist body size differs
        if should_rewrite_playlist && header_name == header::CONTENT_LENGTH {
            continue;
        }
        if let Some(value) = res_headers.get(header_name) {
            reply_builder = reply_builder.header(header_name.clone(), value);
        }
    }

    for (name, value) in &target.custom_response_headers {
        reply_builder = reply_builder.header(name, value);
    }

    reply_builder = reply_builder
        .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
        .header(header::ACCESS_CONTROL_ALLOW_METHODS, "GET, POST, OPTIONS")
        .header(header::ACCESS_CONTROL_ALLOW_HEADERS, "*");

    if should_rewrite_playlist && method == Method::HEAD {
        if let Some(headers) = reply_builder.headers_mut() {
            headers.remove(header::CONTENT_LENGTH);
        }
        return reply_builder.body(Body::empty()).map_or_else(
            |e| {
                (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    format!("Failed to build proxy response: {e}"),
                )
                    .into_response()
            },
            IntoResponse::into_response,
        );
    }

    if should_rewrite_playlist {
        let body = match upstream_response.text().await {
            Ok(body) => body,
            Err(e) => {
                return (
                    StatusCode::BAD_GATEWAY,
                    format!("Failed to read upstream playlist: {e}"),
                )
                    .into_response();
            }
        };
        let rewritten = rewrite_playlist(&body, &target.url);
        reply_builder = reply_builder.header(header::CONTENT_LENGTH, rewritten.len());
        return reply_builder.body(Body::from(rewritten)).map_or_else(
            |e| {
                (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    format!("Failed to build proxy response: {e}"),
                )
                    .into_response()
            },
            IntoResponse::into_response,
        );
    }

    let stream = upstream_response.bytes_stream();
    reply_builder.body(Body::from_stream(stream)).map_or_else(
        |e| {
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                format!("Failed to build proxy response: {e}"),
            )
                .into_response()
        },
        IntoResponse::into_response,
    )
}

fn rewrite_uri(uri: &str, base_url: &Url) -> String {
    let absolute_uri = if uri.contains("://") {
        uri.to_string()
    } else {
        base_url
            .join(uri)
            .map_or_else(|_| uri.to_string(), |u| u.to_string())
    };
    format!("/proxy/?d={}", urlencoding::encode(&absolute_uri))
}

fn rewrite_playlist(body: &str, base_url: &Url) -> String {
    let Ok(mut playlist) = m3u8_rs::parse_playlist_res(body.as_bytes()) else {
        tracing::warn!("Failed to parse playlist for URL rewriting, returning original body");
        return body.to_string();
    };

    match &mut playlist {
        Playlist::MasterPlaylist(pl) => {
            for alt in &mut pl.alternatives {
                if let Some(uri) = alt.uri.as_mut() {
                    *uri = rewrite_uri(uri, base_url);
                }
            }
            for var in &mut pl.variants {
                var.uri = rewrite_uri(&var.uri, base_url);
            }
            for sk in &mut pl.session_key {
                if let Some(uri) = sk.0.uri.as_mut() {
                    *uri = rewrite_uri(uri, base_url);
                }
            }
            for sd in &mut pl.session_data {
                if let SessionDataField::Uri(uri) = &mut sd.field {
                    *uri = rewrite_uri(uri, base_url);
                }
            }
        }
        Playlist::MediaPlaylist(pl) => {
            for seg in &mut pl.segments {
                seg.uri = rewrite_uri(&seg.uri, base_url);
                if let Some(key) = &mut seg.key
                    && let Some(uri) = key.uri.as_mut()
                {
                    *uri = rewrite_uri(uri, base_url);
                }
                if let Some(map) = &mut seg.map {
                    map.uri = rewrite_uri(&map.uri, base_url);
                }
            }
        }
    }

    let mut out = Vec::with_capacity(body.len() + 128);
    if playlist.write_to(&mut out).is_err() {
        return body.to_string();
    }
    String::from_utf8(out).unwrap_or_else(|_| body.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::to_bytes;
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::TcpListener,
    };

    fn test_target(path: &str) -> ProxyTarget {
        ProxyTarget {
            url: Url::parse(&format!("http://example.test/{path}")).expect("valid test URL"),
            custom_headers: HashMap::new(),
            custom_response_headers: HashMap::new(),
        }
    }

    async fn upstream_response(method: Method, raw_response: &'static str) -> reqwest::Response {
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind local upstream");
        let address = listener.local_addr().expect("local upstream address");

        tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.expect("accept local request");
            let mut request = [0; 1024];
            let _ = stream.read(&mut request).await;
            stream
                .write_all(raw_response.as_bytes())
                .await
                .expect("write local response");
            stream.shutdown().await.expect("close local response");
        });

        reqwest::Client::new()
            .request(method, format!("http://{address}/playlist.m3u8"))
            .send()
            .await
            .expect("receive local upstream response")
    }

    #[test]
    fn test_proxy_target_parse_standard_query() {
        let mut params = HashMap::new();
        params.insert("d".to_string(), "https://example.com/video.mp4".to_string());
        let target = ProxyTarget::parse("", None, &params).expect("valid target");
        assert_eq!(target.url.as_str(), "https://example.com/video.mp4");
        assert!(target.custom_headers.is_empty());
    }

    #[test]
    fn test_proxy_target_parse_path_format() {
        let params = HashMap::new();
        let target = ProxyTarget::parse(
            "d=https%3A%2F%2Fexample.com&h=Authorization:Bearer%20token/stream.m3u8",
            Some("token=123"),
            &params,
        )
        .expect("valid path target");

        assert_eq!(target.url.path(), "/stream.m3u8");
        assert_eq!(target.url.query(), Some("token=123"));
        assert_eq!(
            target.custom_headers.get("Authorization"),
            Some(&"Bearer token".to_string())
        );
    }

    #[test]
    fn test_rewrite_playlist() {
        let base = Url::parse("https://cdn.example.com/media/playlist.m3u8").unwrap();
        let m3u8 = "#EXTM3U\n#EXT-X-VERSION:3\n#EXT-X-TARGETDURATION:10\n#EXTINF:10.0,\nsegment1.ts\n#EXTINF:10.0,\nsegment2.ts\n";
        let rewritten = rewrite_playlist(m3u8, &base);
        assert!(
            rewritten.contains("/proxy/?d=https%3A%2F%2Fcdn.example.com%2Fmedia%2Fsegment1.ts")
        );
        assert!(
            rewritten.contains("/proxy/?d=https%3A%2F%2Fcdn.example.com%2Fmedia%2Fsegment2.ts")
        );
    }

    #[test]
    fn test_rewrite_master_and_encrypted_playlist() {
        let base = Url::parse("https://cdn.example.com/media/master.m3u8").unwrap();
        let master = "#EXTM3U\n#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"audio\",NAME=\"English\",URI=\"audio/en.m3u8\"\n#EXT-X-STREAM-INF:BANDWIDTH=800000,AUDIO=\"audio\"\nvideo/720p.m3u8\n";
        let rewritten_master = rewrite_playlist(master, &base);
        assert!(
            rewritten_master
                .contains("/proxy/?d=https%3A%2F%2Fcdn.example.com%2Fmedia%2Faudio%2Fen.m3u8")
        );
        assert!(
            rewritten_master
                .contains("/proxy/?d=https%3A%2F%2Fcdn.example.com%2Fmedia%2Fvideo%2F720p.m3u8")
        );

        let media = "#EXTM3U\n#EXT-X-TARGETDURATION:6\n#EXT-X-KEY:METHOD=AES-128,URI=\"keys/key.bin\"\n#EXT-X-MAP:URI=\"init.mp4\"\n#EXTINF:6.0,\nseg0.m4s\n#EXT-X-ENDLIST\n";
        let rewritten_media = rewrite_playlist(media, &base);
        assert!(
            rewritten_media
                .contains("/proxy/?d=https%3A%2F%2Fcdn.example.com%2Fmedia%2Fkeys%2Fkey.bin")
        );
        assert!(
            rewritten_media.contains("/proxy/?d=https%3A%2F%2Fcdn.example.com%2Fmedia%2Finit.mp4")
        );
        assert!(
            rewritten_media.contains("/proxy/?d=https%3A%2F%2Fcdn.example.com%2Fmedia%2Fseg0.m4s")
        );
    }

    #[tokio::test]
    async fn head_playlist_omits_unknown_rewritten_content_length() {
        let upstream = upstream_response(
            Method::HEAD,
            "HTTP/1.1 200 OK\r\nContent-Type: application/vnd.apple.mpegurl\r\nContent-Length: 93\r\nConnection: close\r\n\r\n",
        )
        .await;

        let response = proxy_response(upstream, Method::HEAD, &test_target("playlist.m3u8")).await;

        assert_eq!(response.status(), StatusCode::OK);
        assert!(!response.headers().contains_key(header::CONTENT_LENGTH));
        assert!(
            to_bytes(response.into_body(), usize::MAX)
                .await
                .expect("read response body")
                .is_empty()
        );
    }

    #[tokio::test]
    async fn head_non_playlist_preserves_upstream_content_length() {
        let upstream = upstream_response(
            Method::HEAD,
            "HTTP/1.1 200 OK\r\nContent-Type: video/mp4\r\nContent-Length: 1024\r\nConnection: close\r\n\r\n",
        )
        .await;

        let response = proxy_response(upstream, Method::HEAD, &test_target("video.mp4")).await;

        assert_eq!(
            response.headers().get(header::CONTENT_LENGTH),
            Some(&"1024".parse().expect("valid header value"))
        );
    }

    #[tokio::test]
    async fn partial_playlist_response_preserves_range_headers_and_body() {
        let upstream = upstream_response(
            Method::GET,
            "HTTP/1.1 206 Partial Content\r\nContent-Type: application/vnd.apple.mpegurl\r\nContent-Length: 30\r\nContent-Range: bytes 0-29/100\r\nConnection: close\r\n\r\n#EXTM3U\n#EXTINF:4,\nsegment.ts\n",
        )
        .await;

        let response = proxy_response(upstream, Method::GET, &test_target("playlist.m3u8")).await;

        assert_eq!(response.status(), StatusCode::PARTIAL_CONTENT);
        assert_eq!(
            response.headers().get(header::CONTENT_RANGE),
            Some(&"bytes 0-29/100".parse().expect("valid range header"))
        );
        assert_eq!(
            response.headers().get(header::CONTENT_LENGTH),
            Some(&"30".parse().expect("valid content length"))
        );
        assert_eq!(
            to_bytes(response.into_body(), usize::MAX)
                .await
                .expect("read response body"),
            "#EXTM3U\n#EXTINF:4,\nsegment.ts\n"
        );
    }

    #[tokio::test]
    async fn incomplete_upstream_playlist_returns_gateway_error() {
        let upstream = upstream_response(
            Method::GET,
            "HTTP/1.1 200 OK\r\nContent-Type: application/vnd.apple.mpegurl\r\nContent-Length: 20\r\nConnection: close\r\n\r\n#EXTM3U",
        )
        .await;

        let response = proxy_response(upstream, Method::GET, &test_target("playlist.m3u8")).await;

        assert_eq!(response.status(), StatusCode::BAD_GATEWAY);
    }
}
