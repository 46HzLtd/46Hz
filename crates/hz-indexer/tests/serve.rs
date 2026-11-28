//! The accept loop against real TCP clients: header-read timeout (slowloris),
//! idle connections, the connection cap, the connection age limit and drain.

use std::net::SocketAddr;
use std::time::{Duration, Instant};

use hz_indexer::Indexer;
use hz_indexer::config::IndexerConfig;
use hz_indexer::serve::ServeLimits;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::sync::oneshot;
use tokio::task::JoinHandle;

struct Running {
    addr: SocketAddr,
    stop: Option<oneshot::Sender<()>>,
    task: JoinHandle<Result<(), hz_indexer::IndexerError>>,
    _dir: tempfile::TempDir,
}

impl Running {
    async fn stop(mut self) -> Duration {
        let started = Instant::now();
        let _ = self.stop.take().unwrap().send(());
        tokio::time::timeout(Duration::from_secs(20), &mut self.task)
            .await
            .expect("indexer stops")
            .unwrap()
            .unwrap();
        started.elapsed()
    }
}

async fn start(limits: ServeLimits) -> Running {
    let dir = tempfile::tempdir().unwrap();
    let servers_file = dir.path().join("servers.toml");
    std::fs::write(&servers_file, "").unwrap();
    let indexer = Indexer::bind(IndexerConfig {
        bind: "127.0.0.1:0".parse().unwrap(),
        servers_file,
        probe_interval_seconds: 3600,
        rate_limit_requests: 0,
        ..IndexerConfig::default()
    })
    .await
    .unwrap()
    .with_limits(limits);
    let addr = indexer.local_addr().unwrap();
    let mut snapshots = indexer.snapshots();
    let (stop, stopped) = oneshot::channel::<()>();
    let task = tokio::spawn(indexer.run(async move {
        let _ = stopped.await;
    }));
    tokio::time::timeout(Duration::from_secs(10), snapshots.wait_for(Option::is_some))
        .await
        .expect("ready")
        .unwrap();
    Running {
        addr,
        stop: Some(stop),
        task,
        _dir: dir,
    }
}

const HEALTH: &[u8] = b"GET /api/v1/health HTTP/1.1\r\nHost: indexer\r\n\r\n";

/// Reads until the server closes the connection (or `limit` passes).
async fn read_until_closed(stream: &mut TcpStream, limit: Duration) -> Option<String> {
    let mut bytes = Vec::new();
    match tokio::time::timeout(limit, stream.read_to_end(&mut bytes)).await {
        Ok(_) => Some(String::from_utf8_lossy(&bytes).into_owned()),
        Err(_) => None,
    }
}

/// Reads one complete response from a keep-alive connection.
async fn read_response(stream: &mut TcpStream) -> String {
    let mut bytes = Vec::new();
    let mut buf = [0u8; 4096];
    loop {
        let n = tokio::time::timeout(Duration::from_secs(5), stream.read(&mut buf))
            .await
            .expect("response within 5s")
            .unwrap();
        assert!(n > 0, "closed before a full response");
        bytes.extend_from_slice(&buf[..n]);
        let text = String::from_utf8_lossy(&bytes).into_owned();
        if let Some(head_end) = text.find("\r\n\r\n") {
            let length: usize = text[..head_end]
                .lines()
                .find_map(|line| {
                    let (name, value) = line.split_once(':')?;
                    name.eq_ignore_ascii_case("content-length")
                        .then(|| value.trim().parse().ok())?
                })
                .expect("content-length");
            if bytes.len() >= head_end + 4 + length {
                return text;
            }
        }
    }
}

/// Regression: without a timer hyper's header-read timeout never fired, so
/// idle and trickling connections were held forever.
#[tokio::test]
async fn idle_and_slowloris_connections_are_closed() {
    let running = start(ServeLimits {
        header_read_timeout: Duration::from_millis(400),
        ..ServeLimits::new(64)
    })
    .await;

    // Never sends a byte.
    let mut idle = TcpStream::connect(running.addr).await.unwrap();
    // Sends an incomplete head, then trickles a header line now and then.
    let mut slow = TcpStream::connect(running.addr).await.unwrap();
    slow.write_all(b"GET /api/v1/health HTTP/1.1\r\nHost: x\r\n")
        .await
        .unwrap();
    let trickle = tokio::spawn(async move {
        for i in 0..20 {
            tokio::time::sleep(Duration::from_millis(100)).await;
            if slow
                .write_all(format!("X-Pad-{i}: y\r\n").as_bytes())
                .await
                .is_err()
            {
                break;
            }
        }
        read_until_closed(&mut slow, Duration::from_secs(5)).await
    });

    let started = Instant::now();
    let closed = read_until_closed(&mut idle, Duration::from_secs(5)).await;
    assert_eq!(
        closed.as_deref(),
        Some(""),
        "idle connection closed silently"
    );
    assert!(started.elapsed() < Duration::from_secs(3));
    let slow_reply = trickle.await.unwrap().expect("slow connection closed");
    assert!(
        slow_reply.is_empty() || slow_reply.starts_with("HTTP/1.1 408"),
        "{slow_reply}"
    );

    // A normal client is unaffected.
    let mut client = TcpStream::connect(running.addr).await.unwrap();
    client.write_all(HEALTH).await.unwrap();
    let response = read_response(&mut client).await;
    assert!(response.starts_with("HTTP/1.1 200"), "{response}");
    // ...and its idle keep-alive connection is closed by the same timeout.
    assert_eq!(
        read_until_closed(&mut client, Duration::from_secs(5))
            .await
            .as_deref(),
        Some("")
    );
    running.stop().await;
}

#[tokio::test]
async fn connections_beyond_the_cap_wait_for_a_free_slot() {
    let running = start(ServeLimits {
        header_read_timeout: Duration::from_secs(30),
        ..ServeLimits::new(1)
    })
    .await;

    let holder = TcpStream::connect(running.addr).await.unwrap();
    tokio::time::sleep(Duration::from_millis(200)).await; // accepted, holds the slot

    let mut waiting = TcpStream::connect(running.addr).await.unwrap();
    waiting.write_all(HEALTH).await.unwrap();
    let mut first = [0u8; 1];
    assert!(
        tokio::time::timeout(Duration::from_millis(500), waiting.read(&mut first))
            .await
            .is_err(),
        "no answer while the only slot is taken"
    );

    // The slot frees when the holder leaves; the queued client is then served
    // (the cancelled read above consumed nothing).
    drop(holder);
    let response = read_response(&mut waiting).await;
    assert!(response.starts_with("HTTP/1.1 200"), "{response}");
    running.stop().await;
}

#[tokio::test]
async fn old_keep_alive_connections_are_closed_after_their_request() {
    let running = start(ServeLimits {
        header_read_timeout: Duration::from_secs(30),
        max_connection_age: Duration::from_millis(500),
        ..ServeLimits::new(16)
    })
    .await;
    let mut client = TcpStream::connect(running.addr).await.unwrap();
    client.write_all(HEALTH).await.unwrap();
    assert!(read_response(&mut client).await.starts_with("HTTP/1.1 200"));
    let started = Instant::now();
    assert_eq!(
        read_until_closed(&mut client, Duration::from_secs(5))
            .await
            .as_deref(),
        Some(""),
        "closed at its age limit, long before the 30s header timeout"
    );
    assert!(started.elapsed() < Duration::from_secs(3));
    running.stop().await;
}

#[tokio::test]
async fn shutdown_closes_idle_connections_promptly() {
    let running = start(ServeLimits {
        header_read_timeout: Duration::from_secs(30),
        ..ServeLimits::new(16)
    })
    .await;
    let mut idle = TcpStream::connect(running.addr).await.unwrap();
    let mut keep_alive = TcpStream::connect(running.addr).await.unwrap();
    keep_alive.write_all(HEALTH).await.unwrap();
    assert!(
        read_response(&mut keep_alive)
            .await
            .starts_with("HTTP/1.1 200")
    );
    tokio::time::sleep(Duration::from_millis(100)).await;

    let took = running.stop().await;
    assert!(took < Duration::from_secs(5), "drain took {took:?}");
    for stream in [&mut idle, &mut keep_alive] {
        assert_eq!(
            read_until_closed(stream, Duration::from_secs(5))
                .await
                .as_deref(),
            Some("")
        );
    }
}
