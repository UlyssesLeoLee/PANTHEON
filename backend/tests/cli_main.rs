use std::{io::{BufRead, BufReader, Read, Write}, net::{TcpListener, TcpStream}, path::{Path, PathBuf}, process::{Child, Command, Stdio}};

const TOKEN: &str = "0123456789abcdef01234567";

fn command(variables: &[(&str, &str)]) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_pantheon-api"));
    for name in ["PANTHEON_DB_PATH", "PANTHEON_API_TOKEN", "PANTHEON_UI_ORIGIN", "PANTHEON_API_BIND"] { command.env_remove(name); }
    command.envs(variables.iter().copied()).stdout(Stdio::piped()).stderr(Stdio::piped());
    command
}
fn failure(variables: &[(&str, &str)]) -> String {
    let output = command(variables).output().unwrap();
    assert_eq!(output.status.code(), Some(1));
    assert!(output.stdout.is_empty());
    String::from_utf8(output.stderr).unwrap()
}
fn fixtures() -> PathBuf { Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/pithos") }

struct Server { child: Child, address: String, banner: String }
impl Drop for Server { fn drop(&mut self) { let _ = self.child.kill(); let _ = self.child.wait(); } }
impl Server {
    fn start(path: &Path) -> Self {
        let mut child = command(&[("PANTHEON_DB_PATH", path.to_str().unwrap()), ("PANTHEON_API_TOKEN", TOKEN), ("PANTHEON_API_BIND", "127.0.0.1:0")]).spawn().unwrap();
        let mut banner = String::new();
        BufReader::new(child.stdout.take().unwrap()).read_line(&mut banner).unwrap();
        let address = banner.split("http://").nth(1).unwrap_or_default().split(' ').next().unwrap().to_string();
        Self { child, address, banner }
    }
    fn send(&self, method: &str, path: &str, body: &str) -> String {
        let mut stream = TcpStream::connect(&self.address).unwrap();
        write!(stream, "{method} {path} HTTP/1.1\r\nHost: x\r\nConnection: close\r\nAuthorization: Bearer {TOKEN}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}", body.len()).unwrap();
        let mut response = String::new();
        stream.read_to_string(&mut response).unwrap();
        assert!(response.starts_with("HTTP/1.1 200"), "{response}");
        response
    }
}

#[test] fn fails_without_database_path() { assert!(failure(&[]).contains("PANTHEON_DB_PATH")); }
#[test] fn fails_for_missing_database_path() {
    assert!(failure(&[("PANTHEON_DB_PATH", "no-such-database"), ("PANTHEON_API_TOKEN", TOKEN)]).contains("no-such-database"));
}
#[test] fn fails_for_short_token() {
    assert!(failure(&[("PANTHEON_DB_PATH", fixtures().to_str().unwrap()), ("PANTHEON_API_TOKEN", &TOKEN[..23])]).contains("PANTHEON_API_TOKEN"));
}
#[test] fn fails_when_port_is_in_use() {
    let busy = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = busy.local_addr().unwrap().to_string();
    assert!(failure(&[("PANTHEON_DB_PATH", fixtures().to_str().unwrap()), ("PANTHEON_API_TOKEN", TOKEN), ("PANTHEON_API_BIND", &address)]).contains("cannot bind"));
}
#[test] fn starts_with_pithos_directory() {
    let server = Server::start(&fixtures());
    assert!(server.banner.contains("backend: pithos"), "{}", server.banner);
    server.send("GET", "/health", "");
    let schema = server.send("GET", "/api/schema", "");
    for table in ["document/app", "kv/app", "kv/demo"] { assert!(schema.contains(table), "{schema}"); }
}
#[test] fn starts_with_sqlite_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("test.db");
    rusqlite::Connection::open(&path).unwrap().execute_batch("CREATE TABLE users(name TEXT);INSERT INTO users VALUES('Ada');").unwrap();
    let server = Server::start(&path);
    assert!(server.banner.contains("backend: sqlite"), "{}", server.banner);
    server.send("GET", "/health", "");
    assert!(server.send("POST", "/api/query", r#"{"sql":"SELECT name FROM users"}"#).contains("[[\"Ada\"]]"));
}
