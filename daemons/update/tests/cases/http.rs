//! Loopback TLS only: no vendor/network dependency or production TLS override.
use rustls::{
    ServerConfig, ServerConnection, StreamOwned,
    pki_types::{CertificateDer, PrivateKeyDer, pem::PemObject},
};
use std::{
    io::{Read, Write},
    net::TcpListener,
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
use update_worker::{
    process::Runner,
    vendor::discovery::{Http, Metadata},
};

struct Server {
    url: String,
    stop: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}
impl Server {
    fn new() -> Self {
        let certificate =
            CertificateDer::from_pem_slice(include_bytes!("../fixtures/localhost.pem")).unwrap();
        // Public, test-only key, never used for a deployed endpoint.
        let key =
            PrivateKeyDer::from_pem_slice(include_bytes!("../fixtures/localhost.key")).unwrap();
        let config = Arc::new(
            ServerConfig::builder()
                .with_no_client_auth()
                .with_single_cert(vec![certificate], key)
                .unwrap(),
        );
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let url = format!("https://{}", listener.local_addr().unwrap());
        let redirect = url.clone();
        let stop = Arc::new(AtomicBool::new(false));
        let flag = stop.clone();
        let thread = std::thread::spawn(move || {
            while !flag.load(Ordering::SeqCst) {
                let (socket, _) = match listener.accept() {
                    Ok(pair) => pair,
                    Err(_) => {
                        std::thread::sleep(Duration::from_millis(2));
                        continue;
                    }
                };
                socket
                    .set_read_timeout(Some(Duration::from_millis(500)))
                    .unwrap();
                socket
                    .set_write_timeout(Some(Duration::from_millis(500)))
                    .unwrap();
                let mut stream =
                    StreamOwned::new(ServerConnection::new(config.clone()).unwrap(), socket);
                let mut request = [0; 8192];
                let Ok(size) = stream.read(&mut request) else {
                    continue;
                };
                let request = String::from_utf8_lossy(&request[..size]);
                let path = request.split_whitespace().nth(1).unwrap_or("");
                let response = match path {
                    "/large-length" => "HTTP/1.1 200 OK\r\nContent-Length: 2000001\r\nConnection: close\r\n\r\n".into(),
                    "/large-stream" => format!("HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n{}", "x".repeat(2_000_001)),
                    "/redirect" => format!("HTTP/1.1 302 Found\r\nLocation: {redirect}/redirect\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"),
                    "/insecure" => "HTTP/1.1 302 Found\r\nLocation: http://127.0.0.1/unsafe\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".into(),
                    "/error" => "HTTP/1.1 503 Unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".into(),
                    _ => { if path == "/slow" { std::thread::sleep(Duration::from_millis(200)); } "HTTP/1.1 200 OK\r\nContent-Length: 5\r\nConnection: close\r\n\r\nhello".into() }
                };
                let _ = stream.write_all(response.as_bytes());
                let _ = stream.flush();
            }
        });
        Self {
            url,
            stop,
            thread: Some(thread),
        }
    }
}
impl Drop for Server {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        self.thread.take().unwrap().join().unwrap();
    }
}
fn client(runner: &Runner) -> Http {
    Http::new(
        Path::new(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/localhost.pem"
        )),
        runner,
    )
    .unwrap()
}
#[tokio::test]
async fn https_client_enforces_trust_redirects_status_and_both_body_limits() {
    let server = Server::new();
    let runner = Runner::new("/missing");
    let http = client(&runner);
    assert_eq!(http.get(&server.url).await.unwrap(), b"hello");
    for path in [
        "large-length",
        "large-stream",
        "redirect",
        "insecure",
        "error",
    ] {
        assert!(
            http.get(&format!("{}/{path}", server.url)).await.is_err(),
            "{path}"
        );
    }
    assert!(http.get("http://127.0.0.1/unsafe").await.is_err());
    assert!(Http::new(Path::new("/missing-ca"), &runner).is_err());
}
#[tokio::test]
async fn metadata_deadlines_and_cancellation_do_not_wait_for_http_completion() {
    let server = Server::new();
    let mut runner = Runner::new("/missing");
    runner.timeout = Duration::from_millis(40);
    let http = client(&runner);
    let start = Instant::now();
    assert!(http.get(&format!("{}/slow", server.url)).await.is_err());
    assert!(start.elapsed() < Duration::from_millis(150));
    runner.cancelled.store(true, Ordering::SeqCst);
    assert!(http.get(&server.url).await.is_err());
}
