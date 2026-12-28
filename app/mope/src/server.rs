//! HTTP and WebSocket on 127.0.0.1 only. Static pages hold no secrets; `/ws` and `/export` need the
//! token, and `/ws` also needs an exact Origin. Any website can try to reach localhost, so both checks stay.

use crate::app::App;
use crate::export;
use crate::protocol::Role;
use axum::{
    Router,
    extract::{
        Query, State, WebSocketUpgrade,
        ws::{Message, WebSocket},
    },
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
    routing::get,
};
use futures_util::{SinkExt, StreamExt};
use serde::Deserialize;
use std::sync::Arc;
use tokio::sync::broadcast::error::RecvError;

pub const PORT: u16 = 4747;
const ORIGINS: [&str; 2] = ["http://127.0.0.1:4747", "http://localhost:4747"];
const MAX_MESSAGE_BYTES: usize = 16 * 1024;

const OVERLAY_HTML: &str = include_str!("../../../overlay/index.html");
const PANEL_HTML: &str = include_str!("../../../overlay/panel.html");
const OPTIONS_JS: &str = include_str!("../../../overlay/options.js");
const THREE_JS: &str = include_str!("../../../overlay/vendor/three.min.js");

pub fn router(app: Arc<App>) -> Router {
    Router::new()
        .route("/", get(overlay_page))
        .route("/index.html", get(overlay_page))
        .route("/panel", get(panel_page))
        .route("/options.js", get(options_js))
        .route("/vendor/three.min.js", get(three_js))
        .route("/export", get(export_file))
        .route("/ws", get(websocket))
        .with_state(app)
}

fn html(body: &'static str) -> Response {
    ([(header::CONTENT_TYPE, "text/html; charset=utf-8")], body).into_response()
}

fn script(body: &'static str) -> Response {
    (
        [(header::CONTENT_TYPE, "text/javascript; charset=utf-8")],
        body,
    )
        .into_response()
}

async fn overlay_page() -> Response {
    html(OVERLAY_HTML)
}

async fn panel_page() -> Response {
    html(PANEL_HTML)
}

async fn options_js() -> Response {
    script(OPTIONS_JS)
}

async fn three_js() -> Response {
    script(THREE_JS)
}

#[derive(Deserialize)]
struct TokenQuery {
    token: Option<String>,
}

async fn export_file(State(app): State<Arc<App>>, Query(q): Query<TokenQuery>) -> Response {
    if !token_matches(&app, q.token.as_deref()) {
        return StatusCode::FORBIDDEN.into_response();
    }
    match export::build(OVERLAY_HTML, OPTIONS_JS, THREE_JS, &app.config()) {
        Ok(file) => (
            [
                (header::CONTENT_TYPE, "text/html; charset=utf-8"),
                (
                    header::CONTENT_DISPOSITION,
                    "attachment; filename=\"mope.html\"",
                ),
            ],
            file,
        )
            .into_response(),
        Err(message) => {
            eprintln!("export failed: {message}");
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                "could not build the export",
            )
                .into_response()
        }
    }
}

#[derive(Deserialize)]
struct WsQuery {
    token: Option<String>,
    role: Option<String>,
}

async fn websocket(
    State(app): State<Arc<App>>,
    Query(q): Query<WsQuery>,
    headers: HeaderMap,
    upgrade: WebSocketUpgrade,
) -> Response {
    let role = match q.role.as_deref() {
        None => Role::Overlay,
        Some("panel") => Role::Panel,
        Some(_) => return StatusCode::BAD_REQUEST.into_response(),
    };
    if !token_matches(&app, q.token.as_deref()) || !origin_allowed(&headers) {
        return StatusCode::FORBIDDEN.into_response();
    }
    upgrade
        .max_message_size(MAX_MESSAGE_BYTES)
        .on_upgrade(move |socket| run_socket(app, role, socket))
}

fn origin_allowed(headers: &HeaderMap) -> bool {
    headers
        .get(header::ORIGIN)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|origin| ORIGINS.contains(&origin))
}

/// Compares in constant time so the token cannot be guessed from response timing.
fn token_matches(app: &App, given: Option<&str>) -> bool {
    let expected = app.token();
    let Some(given) = given else { return false };
    let (a, b) = (expected.as_bytes(), given.as_bytes());
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

async fn run_socket(app: Arc<App>, role: Role, socket: WebSocket) {
    let (mut tx, mut rx) = socket.split();
    // subscribe before the snapshot, so no change falls between the two
    let mut events = app.subscribe();
    for frame in app.snapshot(role) {
        if tx.send(Message::Text(frame.into())).await.is_err() {
            return;
        }
    }
    loop {
        tokio::select! {
            incoming = rx.next() => match incoming {
                Some(Ok(Message::Text(text))) => {
                    if let Some(error) = app.handle(role, text.as_str())
                        && tx.send(Message::Text(error.into())).await.is_err()
                    {
                        return;
                    }
                }
                Some(Ok(Message::Close(_))) | Some(Err(_)) | None => return,
                Some(Ok(_)) => {}
            },
            event = events.recv() => match event {
                Ok(event) => {
                    if !event.audience.reaches(role) {
                        continue;
                    }
                    if tx.send(Message::Text(event.text.to_string().into())).await.is_err() {
                        return;
                    }
                }
                // too far behind to replay: send the current state instead
                Err(RecvError::Lagged(_)) => {
                    for frame in app.snapshot(role) {
                        if tx.send(Message::Text(frame.into())).await.is_err() {
                            return;
                        }
                    }
                }
                Err(RecvError::Closed) => return,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::Settings;
    use axum::body::Body;
    use axum::http::Request;
    use std::path::PathBuf;
    use tower::ServiceExt;

    fn app() -> Arc<App> {
        let dir: PathBuf = std::env::temp_dir().join(format!("mope-server-{}", std::process::id()));
        Arc::new(App::new(
            Settings::fresh(),
            dir.join("settings.json"),
            PathBuf::from("/nonexistent/mope-input"),
        ))
    }

    async fn get_status(app: Arc<App>, uri: &str) -> (StatusCode, Vec<u8>) {
        let res = router(app)
            .oneshot(Request::get(uri).body(Body::empty()).unwrap())
            .await
            .unwrap();
        let status = res.status();
        let body = axum::body::to_bytes(res.into_body(), usize::MAX)
            .await
            .unwrap()
            .to_vec();
        (status, body)
    }

    #[tokio::test]
    async fn static_pages_are_served_without_a_token() {
        let app = app();
        assert_eq!(get_status(app.clone(), "/").await.0, StatusCode::OK);
        assert_eq!(get_status(app.clone(), "/panel").await.0, StatusCode::OK);
        assert_eq!(get_status(app, "/options.js").await.0, StatusCode::OK);
    }

    #[tokio::test]
    async fn export_needs_the_token() {
        let app = app();
        assert_eq!(
            get_status(app.clone(), "/export").await.0,
            StatusCode::FORBIDDEN
        );
        assert_eq!(
            get_status(app.clone(), "/export?token=nope").await.0,
            StatusCode::FORBIDDEN
        );
        let token = app.token();
        let (status, body) = get_status(app, &format!("/export?token={token}")).await;
        assert_eq!(status, StatusCode::OK);
        let text = String::from_utf8(body).unwrap();
        assert!(text.contains("window.MOPE_EXPORT="));
        assert!(!text.contains("<script src="));
    }

    #[test]
    fn origin_must_match_exactly() {
        let mut h = HeaderMap::new();
        assert!(!origin_allowed(&h));
        h.insert(header::ORIGIN, "http://127.0.0.1:4747".parse().unwrap());
        assert!(origin_allowed(&h));
        h.insert(header::ORIGIN, "http://localhost:4747".parse().unwrap());
        assert!(origin_allowed(&h));
        for bad in [
            "https://127.0.0.1:4747",
            "http://127.0.0.1:4748",
            "http://evil.example",
            "null",
        ] {
            h.insert(header::ORIGIN, bad.parse().unwrap());
            assert!(!origin_allowed(&h), "{bad}");
        }
    }

    #[test]
    fn token_comparison() {
        let app = app();
        let token = app.token();
        assert!(token_matches(&app, Some(&token)));
        assert!(!token_matches(&app, None));
        assert!(!token_matches(&app, Some("")));
        assert!(!token_matches(&app, Some(&token[1..])));
        assert!(!token_matches(&app, Some(&format!("{token}0"))));
    }
}
