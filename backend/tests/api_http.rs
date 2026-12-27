use axum::{body::Body, http::{header, Method, Request, StatusCode}, response::Response, Router};
use pantheon_api::{router, run_with_shutdown, serve, AppState, Backend};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tower::ServiceExt;

const TOKEN: &str = "0123456789abcdef01234567";
const ORIGIN: &str = "http://localhost:3000";

fn app(path: &Path) -> Router {
    router(AppState { backend: Backend::detect(path).unwrap(), api_token: TOKEN.into() }, ORIGIN)
}
fn fixtures() -> PathBuf { Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/pithos") }
fn sqlite() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("test.db");
    rusqlite::Connection::open(&path).unwrap().execute_batch("CREATE TABLE users(id INTEGER PRIMARY KEY,name TEXT);INSERT INTO users VALUES(1,'Ada');").unwrap();
    (dir, path)
}
async fn body(response: Response) -> Value {
    serde_json::from_slice(&axum::body::to_bytes(response.into_body(), usize::MAX).await.unwrap()).unwrap()
}
async fn schema(path: &Path, authorization: Option<&str>) -> Response {
    let mut request = Request::get("/api/schema");
    if let Some(value) = authorization { request = request.header(header::AUTHORIZATION, value); }
    app(path).oneshot(request.body(Body::empty()).unwrap()).await.unwrap()
}
async fn post(path: &Path, content_type: Option<&str>, text: String) -> Response {
    let mut request = Request::post("/api/query").header(header::AUTHORIZATION, format!("Bearer {TOKEN}"));
    if let Some(value) = content_type { request = request.header(header::CONTENT_TYPE, value); }
    app(path).oneshot(request.body(Body::from(text)).unwrap()).await.unwrap()
}
async fn query(path: &Path, sql: &str) -> (StatusCode, Value) {
    let response = post(path, Some("application/json"), json!({ "sql": sql }).to_string()).await;
    (response.status(), body(response).await)
}

#[tokio::test] async fn health_is_public() {
    let (_dir, path) = sqlite();
    let response = app(&path).oneshot(Request::get("/health").body(Body::empty()).unwrap()).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let json = body(response).await;
    assert_eq!((&json["status"], &json["product"]), (&json!("ok"), &json!("PANTHEON")));
    assert!(json["version"].is_string());
}
#[tokio::test] async fn schema_requires_exact_bearer_token() {
    let (_dir, path) = sqlite();
    let lower = format!("bearer {TOKEN}");
    for header in [None, Some("Bearer wrong"), Some("Bearer "), Some(TOKEN), Some(lower.as_str())] {
        assert_eq!(schema(&path, header).await.status(), StatusCode::UNAUTHORIZED, "{header:?}");
    }
    let response = schema(&path, Some(&format!("Bearer {TOKEN}"))).await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(body(response).await["tables"][0]["name"], "users");
}
#[tokio::test] async fn sqlite_query_endpoint_behaviour() {
    let (_dir, path) = sqlite();
    assert_eq!(query(&path, "SELECT * FROM users").await, (StatusCode::OK, json!({"columns": ["id", "name"], "rows": [[1, "Ada"]], "truncated": false})));
    assert_eq!(query(&path, "DELETE FROM users").await, (StatusCode::FORBIDDEN, json!({"error": "Only a single SELECT, WITH or EXPLAIN statement is permitted"})));
    assert!(post(&path, Some("application/json"), "{".into()).await.status().is_client_error());
    assert_eq!(post(&path, None, "{}".into()).await.status(), StatusCode::UNSUPPORTED_MEDIA_TYPE);
}
#[tokio::test] async fn pithos_schema_over_http() {
    let response = schema(&fixtures(), Some(&format!("Bearer {TOKEN}"))).await;
    assert_eq!(response.status(), StatusCode::OK);
    let columns = json!([
        {"name": "key", "data_type": "TEXT", "not_null": true, "primary_key": true},
        {"name": "value", "data_type": "BLOB", "not_null": true, "primary_key": false},
    ]);
    let table = |name: &str| json!({"name": name, "columns": columns, "foreign_keys": []});
    assert_eq!(body(response).await, json!({"database": "PITHOS · pithos", "tables": [table("document/app"), table("kv/app"), table("kv/demo")]}));
}
#[tokio::test] async fn pithos_query_over_http() {
    let path = fixtures();
    assert_eq!(query(&path, "SELECT * FROM \"kv/app\"").await, (StatusCode::OK, json!({"columns": ["key", "value"], "rows": [["user:1", "Ada Lovelace"], ["user:2", "日本語"]], "truncated": false})));
    assert_eq!(query(&path, "SELECT value FROM \"kv/demo\" WHERE key = 'hello'").await, (StatusCode::OK, json!({"columns": ["value"], "rows": [["world"]], "truncated": false})));
    let (status, json) = query(&path, "DELETE FROM \"kv/app\"").await;
    assert!(status == StatusCode::BAD_REQUEST && json["error"].as_str().unwrap().contains("Supported: SELECT"), "{json}");
    let (status, json) = query(&path, "SELECT * FROM \"kv/none\"").await;
    assert!(status == StatusCode::BAD_REQUEST && json["error"].as_str().unwrap().contains("\"document/app\", \"kv/app\", \"kv/demo\""), "{json}");
}
#[tokio::test] async fn pithos_corruption_is_reported_over_http() {
    let dir = tempfile::tempdir().unwrap();
    let bytes = std::fs::read(fixtures().join("kv.wal")).unwrap();
    std::fs::write(dir.path().join("kv.wal"), &bytes[..bytes.len() - 1]).unwrap();
    let response = schema(dir.path(), Some(&format!("Bearer {TOKEN}"))).await;
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    let json = body(response).await;
    assert!(json["error"].as_str().unwrap().contains("kv.wal"), "{json}");
}
#[tokio::test] async fn cors_allows_only_configured_origin() {
    let (_dir, path) = sqlite();
    for origin in [ORIGIN, "http://evil.example"] {
        let request = Request::builder().method(Method::OPTIONS).uri("/api/query").header(header::ORIGIN, origin).header(header::ACCESS_CONTROL_REQUEST_METHOD, "POST").body(Body::empty()).unwrap();
        let response = app(&path).oneshot(request).await.unwrap();
        assert_eq!(response.headers()[header::ACCESS_CONTROL_ALLOW_ORIGIN], ORIGIN);
    }
}
#[tokio::test] async fn serve_answers_over_tcp_and_shuts_down() {
    let (_dir, path) = sqlite();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
    let state = AppState { backend: Backend::detect(&path).unwrap(), api_token: TOKEN.into() };
    let server = tokio::spawn(async move { serve(listener, state, ORIGIN, async { let _ = stopped.await; }).await });
    let mut stream = tokio::net::TcpStream::connect(address).await.unwrap();
    stream.write_all(b"GET /health HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n").await.unwrap();
    let mut text = String::new();
    stream.read_to_string(&mut text).await.unwrap();
    assert!(text.starts_with("HTTP/1.1 200") && text.contains("PANTHEON"), "{text}");
    stop.send(()).unwrap();
    server.await.unwrap().unwrap();
}
fn settings(path: &Path, bind: &str) -> impl Fn(&str) -> Option<String> {
    let (path, bind) = (path.to_string_lossy().into_owned(), bind.to_string());
    move |name| match name {
        "PANTHEON_DB_PATH" => Some(path.clone()),
        "PANTHEON_API_TOKEN" => Some(TOKEN.into()),
        "PANTHEON_API_BIND" => Some(bind.clone()),
        _ => None,
    }
}
#[tokio::test] async fn run_with_shutdown_starts_and_stops() {
    assert_eq!(run_with_shutdown(settings(&fixtures(), "127.0.0.1:0"), async {}).await, Ok(()));
}
#[tokio::test] async fn run_with_shutdown_reports_errors() {
    assert!(run_with_shutdown(|_| None, async {}).await.unwrap_err().contains("PANTHEON_DB_PATH"));
    let busy = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let error = run_with_shutdown(settings(&fixtures(), &busy.local_addr().unwrap().to_string()), async {}).await.unwrap_err();
    assert!(error.contains("cannot bind"), "{error}");
}
async fn pithos_call(path: &Path, token: &str, tool: &str, request: Option<Value>) -> (StatusCode, Value) {
    let uri = format!("/api/pithos/{tool}");
    let builder = Request::builder().uri(uri).header(header::AUTHORIZATION, format!("Bearer {token}")).header(header::CONTENT_TYPE, "application/json");
    let request = match request { Some(json) => builder.method(Method::POST).body(Body::from(json.to_string())), None => builder.body(Body::empty()) };
    let response = app(path).oneshot(request.unwrap()).await.unwrap();
    (response.status(), body(response).await)
}
#[tokio::test] async fn pithos_tools_over_http() {
    let path = fixtures();
    let (status, overview) = pithos_call(&path, TOKEN, "overview", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!((&overview["stores"][0]["model"], &overview["stores"][1]["model"]), (&json!("document"), &json!("kv")));
    assert_eq!(overview["stores"][1]["damage"], Value::Null);
    let (status, page) = pithos_call(&path, TOKEN, "entries", Some(json!({"store": "kv", "namespace": "app"}))).await;
    assert_eq!((status, &page["total"]), (StatusCode::OK, &json!(2)));
    assert_eq!((&page["entries"][0]["key"], &page["entries"][0]["preview"]), (&json!("user:1"), &json!("Ada Lovelace")));
    let (_, entry) = pithos_call(&path, TOKEN, "entry", Some(json!({"store": "kv", "namespace": "app", "key": "user:1"}))).await;
    assert_eq!(entry["value"]["text"], "Ada Lovelace");
    assert_eq!(entry["versions"][0]["op"], "put");
    let (_, log) = pithos_call(&path, TOKEN, "log", Some(json!({"store": "kv", "limit": 1}))).await;
    assert_eq!(log["records"].as_array().unwrap().len(), 1);
    let (status, error) = pithos_call(&path, TOKEN, "log", Some(json!({"store": "../kv"}))).await;
    assert!(status == StatusCode::BAD_REQUEST && error["error"].as_str().unwrap().contains("Unknown PITHOS store"), "{error}");
}
#[tokio::test] async fn pithos_tools_check_token_and_backend() {
    let (_dir, sqlite) = sqlite();
    let calls = [("overview", None), ("entries", Some(json!({"store": "kv", "namespace": "n"}))), ("entry", Some(json!({"store": "kv", "namespace": "n", "key": "k"}))), ("log", Some(json!({"store": "kv"})))];
    for (tool, request) in calls {
        assert_eq!(pithos_call(&fixtures(), "wrong", tool, request.clone()).await.0, StatusCode::UNAUTHORIZED, "{tool}");
        let expected = if request.is_some() { StatusCode::BAD_REQUEST } else { StatusCode::OK };
        let (status, json) = pithos_call(&sqlite, TOKEN, tool, request).await;
        assert_eq!(status, expected, "{tool}");
        assert!(json.is_null() || json["error"].as_str().unwrap().contains("PITHOS"), "{json}");
    }
}
