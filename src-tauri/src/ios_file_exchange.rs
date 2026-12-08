use axum::body::Body;
use axum::extract::{Path as RoutePath, Query, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{Html, IntoResponse};
use axum::routing::{get, post};
use axum::{Json, Router};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use futures_util::StreamExt;
use percent_encoding::{utf8_percent_encode, NON_ALPHANUMERIC};
use serde::{Deserialize, Serialize};
use std::io;
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use tempfile::{NamedTempFile, TempDir, TempPath};
use tokio::fs::File;
use tokio::io::AsyncWriteExt;
use tokio::net::TcpListener;
use tokio::sync::Notify;
use tokio_util::io::ReaderStream;
use tokio_util::sync::CancellationToken;

const COOKIE: &str = "mirroleap_exchange";

#[derive(Clone, Serialize)]
pub(crate) struct FileInfo {
    pub(crate) id: u64,
    pub(crate) name: String,
    pub(crate) size: u64,
    pub(crate) received: bool,
}

struct Entry {
    info: FileInfo,
    path: PathBuf,
}

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum MirrorPhase {
    Waiting,
    #[cfg(target_os = "linux")]
    Starting,
    #[cfg(target_os = "linux")]
    Ready,
    #[cfg(target_os = "linux")]
    Failed,
}

#[derive(Clone, Serialize)]
pub(crate) struct MirrorStatus {
    pub(crate) name: String,
    pub(crate) pin: u16,
    phase: MirrorPhase,
    error: Option<String>,
}

pub(crate) struct Exchange {
    address: String,
    token: String,
    outgoing_dir: TempDir,
    pub(crate) received_dir: PathBuf,
    entries: Mutex<Vec<Entry>>,
    next_id: AtomicU64,
    paired: AtomicBool,
    pair_notification: Notify,
    mirror: Mutex<Option<MirrorStatus>>,
    closed: CancellationToken,
}

impl Exchange {
    pub(crate) async fn start(
        ip: IpAddr,
        cache: &Path,
        received_dir: PathBuf,
        mirroring: bool,
    ) -> io::Result<Arc<Self>> {
        let listener = TcpListener::bind((ip, 0)).await?;
        let address = format!("http://{}", listener.local_addr()?);
        let mut secret = [0; 24];
        getrandom::fill(&mut secret).map_err(|error| io::Error::other(error.to_string()))?;
        let mirror = if mirroring {
            let mut seed = [0; 5];
            getrandom::fill(&mut seed).map_err(|error| io::Error::other(error.to_string()))?;
            Some(MirrorStatus {
                name: format!("MirroLeap-{:02X}{:02X}{:02X}", seed[0], seed[1], seed[2]),
                pin: 1000 + u16::from_be_bytes([seed[3], seed[4]]) % 9000,
                phase: MirrorPhase::Waiting,
                error: None,
            })
        } else {
            None
        };
        tokio::fs::create_dir_all(cache).await?;
        tokio::fs::create_dir_all(&received_dir).await?;
        let exchange = Arc::new(Self {
            address,
            token: URL_SAFE_NO_PAD.encode(secret),
            outgoing_dir: tempfile::tempdir_in(cache)?,
            received_dir,
            entries: Mutex::new(Vec::new()),
            next_id: AtomicU64::new(1),
            paired: AtomicBool::new(false),
            pair_notification: Notify::new(),
            mirror: Mutex::new(mirror),
            closed: CancellationToken::new(),
        });
        let router = Router::new()
            .route("/", get(phone_page))
            .route("/api/pair", post(pair))
            .route("/api/mirror", get(mirror_status))
            .route("/api/files", get(files))
            .route("/api/download/{id}", get(download))
            .route("/api/upload", post(upload))
            .with_state(exchange.clone());
        let closed = exchange.closed.clone();
        tokio::spawn(async move {
            let _ = axum::serve(listener, router)
                .with_graceful_shutdown(closed.cancelled_owned())
                .await;
        });
        Ok(exchange)
    }

    pub(crate) fn pair_url(&self) -> String {
        format!("{}/#{}", self.address, self.token)
    }

    pub(crate) fn paired(&self) -> bool {
        self.paired.load(Ordering::Acquire)
    }

    pub(crate) fn mirror(&self) -> Option<MirrorStatus> {
        self.mirror.lock().unwrap().clone()
    }

    #[cfg(target_os = "linux")]
    pub(crate) async fn wait_for_phone(&self) -> bool {
        if !self.paired() {
            tokio::select! {
                _ = self.closed.cancelled() => return false,
                _ = self.pair_notification.notified() => (),
            }
        }
        !self.is_closed()
    }

    #[cfg(target_os = "linux")]
    pub(crate) async fn wait_closed(&self) {
        self.closed.cancelled().await;
    }

    #[cfg(target_os = "linux")]
    pub(crate) fn set_mirror_phase(&self, phase: MirrorPhase, error: Option<String>) {
        if let Some(mirror) = self.mirror.lock().unwrap().as_mut() {
            mirror.phase = phase;
            mirror.error = error;
        }
    }
    pub(crate) fn stop(&self) {
        self.closed.cancel();
    }

    pub(crate) fn is_closed(&self) -> bool {
        self.closed.is_cancelled()
    }

    pub(crate) fn files(&self) -> Vec<FileInfo> {
        self.entries
            .lock()
            .unwrap()
            .iter()
            .map(|entry| entry.info.clone())
            .collect()
    }

    fn path(&self, id: u64, received: bool) -> Option<(String, PathBuf)> {
        self.entries
            .lock()
            .unwrap()
            .iter()
            .find(|entry| entry.info.id == id && entry.info.received == received)
            .map(|entry| (entry.info.name.clone(), entry.path.clone()))
    }

    pub(crate) fn received_path(&self, id: u64) -> Option<PathBuf> {
        self.path(id, true).map(|(_, path)| path)
    }

    fn next_id(&self) -> u64 {
        self.next_id.fetch_add(1, Ordering::Relaxed)
    }

    fn record(&self, id: u64, name: String, size: u64, received: bool, path: PathBuf) {
        let info = FileInfo {
            id,
            name,
            size,
            received,
        };
        self.entries.lock().unwrap().push(Entry { info, path });
    }

    pub(crate) async fn stage(&self, source: &Path) -> io::Result<()> {
        let mut input = File::open(source).await?;
        if !input.metadata().await?.is_file() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Expected a file",
            ));
        }
        let name = safe_file_name(&source.file_name().unwrap_or_default().to_string_lossy());
        let temp_dir = tempfile::tempdir_in(self.outgoing_dir.path())?;
        let path = temp_dir.path().join(&name);
        let mut output = File::create(&path).await?;
        let size = tokio::select! {
            biased;
            _ = self.closed.cancelled() => return Err(io::ErrorKind::Interrupted.into()),
            result = async {
                let size = tokio::io::copy(&mut input, &mut output).await?;
                output.flush().await?;
                Ok::<_, io::Error>(size)
            } => result?,
        };
        drop(output);
        let _ = temp_dir.keep();
        self.record(self.next_id(), name, size, false, path);
        Ok(())
    }
}

async fn phone_page() -> impl IntoResponse {
    (
        [
            (header::CACHE_CONTROL, "no-store"),
            (header::REFERRER_POLICY, "no-referrer"),
            (
                header::CONTENT_SECURITY_POLICY,
                "default-src 'none'; connect-src 'self'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; frame-ancestors 'none'; base-uri 'none'",
            ),
        ],
        Html(include_str!("ios_file_exchange.html")),
    )
}

async fn pair(State(exchange): State<Arc<Exchange>>, headers: HeaderMap) -> impl IntoResponse {
    let token = headers
        .get(header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("Bearer "));
    if exchange.is_closed()
        || !same_origin(&exchange, &headers)
        || token != Some(exchange.token.as_str())
    {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    exchange.paired.store(true, Ordering::Release);
    exchange.pair_notification.notify_one();
    (
        StatusCode::NO_CONTENT,
        [(
            header::SET_COOKIE,
            format!(
                "{COOKIE}={}; HttpOnly; SameSite=Strict; Path=/",
                exchange.token
            ),
        )],
    )
        .into_response()
}

fn same_origin(exchange: &Exchange, headers: &HeaderMap) -> bool {
    headers
        .get(header::ORIGIN)
        .is_none_or(|origin| origin.as_bytes() == exchange.address.as_bytes())
}

fn authorized(exchange: &Exchange, headers: &HeaderMap) -> bool {
    !exchange.is_closed()
        && headers
            .get(header::COOKIE)
            .and_then(|value| value.to_str().ok())
            .is_some_and(|cookies| {
                cookies.split(';').any(|cookie| {
                    cookie.trim().split_once('=') == Some((COOKIE, exchange.token.as_str()))
                })
            })
}

async fn mirror_status(
    State(exchange): State<Arc<Exchange>>,
    headers: HeaderMap,
) -> impl IntoResponse {
    if !authorized(&exchange, &headers) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    (
        [(header::CACHE_CONTROL, "no-store")],
        Json(exchange.mirror()),
    )
        .into_response()
}

async fn files(State(exchange): State<Arc<Exchange>>, headers: HeaderMap) -> impl IntoResponse {
    if !authorized(&exchange, &headers) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let outgoing: Vec<_> = exchange
        .files()
        .into_iter()
        .filter(|file| !file.received)
        .collect();
    ([(header::CACHE_CONTROL, "no-store")], Json(outgoing)).into_response()
}

async fn download(
    State(exchange): State<Arc<Exchange>>,
    RoutePath(id): RoutePath<u64>,
    headers: HeaderMap,
) -> impl IntoResponse {
    if !authorized(&exchange, &headers) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let Some((name, path)) = exchange.path(id, false) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let Ok(file) = File::open(path).await else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let Ok(metadata) = file.metadata().await else {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    };
    let filename = utf8_percent_encode(&name, NON_ALPHANUMERIC);
    let fallback: String = name
        .chars()
        .map(|character| if character.is_ascii() { character } else { '_' })
        .collect();
    let body = ReaderStream::new(file).take_until(exchange.closed.clone().cancelled_owned());
    (
        [
            (header::CONTENT_TYPE, "application/octet-stream".to_string()),
            (header::CONTENT_LENGTH, metadata.len().to_string()),
            (header::CACHE_CONTROL, "no-store".to_string()),
            (
                header::CONTENT_DISPOSITION,
                format!("attachment; filename=\"{fallback}\"; filename*=UTF-8''{filename}"),
            ),
        ],
        Body::from_stream(body),
    )
        .into_response()
}

#[derive(Deserialize)]
struct UploadName {
    name: String,
}

async fn upload(
    State(exchange): State<Arc<Exchange>>,
    Query(upload): Query<UploadName>,
    headers: HeaderMap,
    body: Body,
) -> impl IntoResponse {
    if !authorized(&exchange, &headers) || !same_origin(&exchange, &headers) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let name = safe_file_name(&upload.name);
    let Ok(temporary) = NamedTempFile::new_in(&exchange.received_dir) else {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    };
    let (file, temporary) = temporary.into_parts();
    let mut output = File::from_std(file);
    let mut stream = body.into_data_stream();
    let size = tokio::select! {
        biased;
        _ = exchange.closed.cancelled() => return StatusCode::GONE.into_response(),
        result = async {
            let mut size = 0u64;
            while let Some(chunk) = stream.next().await {
                let chunk = chunk.map_err(|_| StatusCode::BAD_REQUEST)?;
                output.write_all(&chunk).await.map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
                size += chunk.len() as u64;
            }
            output.flush().await.map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
            Ok::<_, StatusCode>(size)
        } => match result {
            Ok(size) => size,
            Err(status) => return status.into_response(),
        },
    };
    drop(output);
    if exchange.is_closed() {
        return StatusCode::GONE.into_response();
    }
    let Ok(path) = publish_received(temporary, &exchange.received_dir, &name) else {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    };
    let name = path
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    exchange.record(exchange.next_id(), name, size, true, path);
    StatusCode::CREATED.into_response()
}

fn publish_received(mut temp: TempPath, dir: &Path, name: &str) -> io::Result<PathBuf> {
    let original = Path::new(name);
    let stem = original
        .file_stem()
        .and_then(|part| part.to_str())
        .unwrap_or(name);
    let extension = original
        .extension()
        .and_then(|part| part.to_str())
        .map(|part| format!(".{part}"))
        .unwrap_or_default();
    for number in 0u32.. {
        let target = if number == 0 {
            dir.join(name)
        } else {
            dir.join(format!("{stem} ({number}){extension}"))
        };
        match temp.persist_noclobber(&target) {
            Ok(()) => return Ok(target),
            Err(error) if error.error.kind() == io::ErrorKind::AlreadyExists => temp = error.path,
            Err(error) => return Err(error.error),
        }
    }
    Err(io::Error::other("No available file name"))
}

fn safe_file_name(raw: &str) -> String {
    let mut name: String = raw
        .chars()
        .map(|character| {
            if character.is_control() || "/\\:*?\"<>|".contains(character) {
                '_'
            } else {
                character
            }
        })
        .collect();
    while name.len() > 220 {
        name.pop();
    }
    name.truncate(name.trim_end_matches(['.', ' ']).len());
    if name.is_empty() {
        return "file".into();
    }
    let stem = name
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end()
        .to_ascii_uppercase();
    if matches!(
        stem.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) || ["COM", "LPT"].iter().any(|prefix| {
        stem.strip_prefix(prefix).is_some_and(|suffix| {
            matches!(
                suffix,
                "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
            )
        })
    }) {
        name.insert(0, '_');
    }
    name
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn mirroring_waits_for_authenticated_scan() {
        let temp = tempfile::tempdir().unwrap();
        let exchange = Exchange::start(
            "127.0.0.1".parse().unwrap(),
            temp.path(),
            temp.path().join("received"),
            true,
        )
        .await
        .unwrap();
        let pair_url = exchange.pair_url();
        let (address, token) = pair_url.split_once("/#").unwrap();
        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        let mirror = format!("{address}/api/mirror");
        assert_eq!(
            client.get(&mirror).send().await.unwrap().status(),
            StatusCode::UNAUTHORIZED
        );
        assert!(!exchange.paired());

        let response = client
            .post(format!("{address}/api/pair"))
            .bearer_auth(token)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::NO_CONTENT);
        assert!(exchange.wait_for_phone().await);
        let cookie = response.headers()[header::SET_COOKIE]
            .to_str()
            .unwrap()
            .split(';')
            .next()
            .unwrap();
        let response = client
            .get(mirror)
            .header(header::COOKIE, cookie)
            .send()
            .await
            .unwrap();
        let status: serde_json::Value = response.json().await.unwrap();
        assert_eq!(status["phase"], "waiting");
        assert!(status["name"].as_str().unwrap().starts_with("MirroLeap-"));
        assert!((1000..10000).contains(&status["pin"].as_u64().unwrap()));
        exchange.stop();
        assert!(!exchange.wait_for_phone().await);
    }

    #[tokio::test]
    async fn paired_exchange_transfers_bytes_in_both_directions() {
        let temp = tempfile::tempdir().unwrap();
        let received_dir = temp.path().join("received");
        let exchange = Exchange::start(
            "127.0.0.1".parse().unwrap(),
            temp.path(),
            received_dir.clone(),
            false,
        )
        .await
        .unwrap();
        let pair_url = exchange.pair_url();
        let (address, token) = pair_url.split_once("/#").unwrap();
        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        let api = |route: &str| format!("{address}/api/{route}");
        assert_eq!(
            client.get(api("files")).send().await.unwrap().status(),
            StatusCode::UNAUTHORIZED
        );
        let response = client
            .post(api("pair"))
            .bearer_auth(token)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::NO_CONTENT);
        let cookie = response.headers()[header::SET_COOKIE]
            .to_str()
            .unwrap()
            .split(';')
            .next()
            .unwrap();
        assert!(exchange.paired());

        let source = temp.path().join("桌面.txt");
        let desktop_bytes = b"Windows file";
        tokio::fs::write(&source, desktop_bytes).await.unwrap();
        exchange.stage(&source).await.unwrap();
        tokio::fs::write(source, b"edited after drag")
            .await
            .unwrap();
        let download = client
            .get(api("download/1"))
            .header(header::COOKIE, cookie)
            .send()
            .await
            .unwrap();
        assert_eq!(download.status(), StatusCode::OK);
        assert!(download.headers()[header::CONTENT_DISPOSITION]
            .to_str()
            .unwrap()
            .contains("filename*=UTF-8''"));
        assert_eq!(download.bytes().await.unwrap().as_ref(), desktop_bytes);

        let route = api("upload?name=notes.bin");
        let request = |body: &'static [u8]| {
            client
                .post(&route)
                .header(header::COOKIE, cookie)
                .body(body)
                .send()
        };
        assert_eq!(
            client
                .post(&route)
                .header(header::COOKIE, cookie)
                .header(header::ORIGIN, "http://localhost:9999")
                .body("foreign")
                .send()
                .await
                .unwrap()
                .status(),
            StatusCode::UNAUTHORIZED,
        );
        let (first, second) = tokio::join!(request(b"from phone 1"), request(b"from phone 2"));
        assert_eq!(first.unwrap().status(), StatusCode::CREATED);
        assert_eq!(second.unwrap().status(), StatusCode::CREATED);
        let mut received_bytes = Vec::new();
        for file in exchange.files().into_iter().filter(|file| file.received) {
            let path = exchange.received_path(file.id).unwrap();
            assert_eq!(path.parent(), Some(received_dir.as_path()));
            let bytes = tokio::fs::read(path).await.unwrap();
            assert_eq!(file.size, bytes.len() as u64);
            received_bytes.push(bytes);
            assert_eq!(
                client
                    .get(api(&format!("download/{}", file.id)))
                    .header(header::COOKIE, cookie)
                    .send()
                    .await
                    .unwrap()
                    .status(),
                StatusCode::NOT_FOUND
            );
        }
        received_bytes.sort();
        assert_eq!(
            received_bytes,
            [b"from phone 1".to_vec(), b"from phone 2".to_vec()]
        );
        assert!(received_dir.join("notes.bin").is_file());
        assert!(received_dir.join("notes (1).bin").is_file());
        exchange.stop();
        assert!(exchange.is_closed());
    }

    #[test]
    fn file_names_are_safe_for_windows_downloads() {
        assert_eq!(safe_file_name("报告 ﹡.pdf"), "报告 ﹡.pdf");
        assert_eq!(safe_file_name("report.pdf. "), "report.pdf");
        assert_eq!(safe_file_name("COM¹.txt"), "_COM¹.txt");
        assert_eq!(safe_file_name("folder\\hello.txt"), "folder_hello.txt");
        assert_eq!(safe_file_name(".."), "file");
    }
}
