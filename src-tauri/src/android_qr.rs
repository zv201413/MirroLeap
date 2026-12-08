use crate::commands::{
    adb_output, attempt_adb_connect, create_command, get_binary_path, parse_diagnostic_endpoint,
    parse_mdns_service_line, require_main_window,
};
use crate::ios_files::pairing_qr;
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use serde::Serialize;
use std::{
    net::SocketAddrV4,
    process::Stdio,
    sync::{Arc, Mutex},
    time::Duration,
};
use tauri::{AppHandle, Manager, State, Window};
use tokio::{
    io::AsyncWriteExt,
    time::{sleep, timeout},
};
use tokio_util::sync::CancellationToken;

const PAIRING_SERVICE: &str = "_adb-tls-pairing._tcp";
const CONNECT_SERVICE: &str = "_adb-tls-connect._tcp";
const SCAN_TIMEOUT: Duration = Duration::from_secs(120);
const POLL_INTERVAL: Duration = Duration::from_millis(750);

#[derive(Default)]
pub(crate) struct AndroidQrState(Mutex<Option<Arc<Session>>>);

struct Session {
    id: String,
    cancel: CancellationToken,
    status: Mutex<QrStatus>,
}

#[derive(Clone, Serialize)]
#[serde(tag = "phase", rename_all = "snake_case")]
pub(crate) enum QrStatus {
    Waiting,
    Pairing,
    Connecting,
    Connected { serial: String },
    Failed { reason: QrFailure },
}

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum QrFailure {
    Discovery,
    Expired,
    Pairing,
    Connection,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct AndroidQr {
    id: String,
    qr_png: String,
}

#[tauri::command]
pub(crate) fn adb_qr_start(
    window: Window,
    state: State<'_, AndroidQrState>,
    custom_path: Option<String>,
) -> Result<AndroidQr, String> {
    require_main_window(&window)?;
    let mut name = [0; 8];
    let mut password = [0; 16];
    getrandom::fill(&mut name).map_err(|err| err.to_string())?;
    getrandom::fill(&mut password).map_err(|err| err.to_string())?;
    let id = format!("studio-{:016x}", u64::from_be_bytes(name));
    let password = URL_SAFE_NO_PAD.encode(password);
    let qr_png = pairing_qr(&format!("WIFI:T:ADB;S:{id};P:{password};;"))?;
    let session = Arc::new(Session {
        id: id.clone(),
        cancel: CancellationToken::new(),
        status: Mutex::new(QrStatus::Waiting),
    });
    if let Some(previous) = state.0.lock().unwrap().replace(session.clone()) {
        previous.cancel.cancel();
    }

    let adb = get_binary_path("adb", custom_path);
    tauri::async_runtime::spawn(async move {
        let result = tokio::select! {
            biased;
            _ = session.cancel.cancelled() => return,
            result = pair_and_connect(&adb, &session, &password) => result,
        };
        *session.status.lock().unwrap() = match result {
            Ok(serial) => QrStatus::Connected { serial },
            Err(reason) => QrStatus::Failed { reason },
        };
    });
    Ok(AndroidQr { id, qr_png })
}

#[tauri::command]
pub(crate) fn adb_qr_status(
    window: Window,
    state: State<'_, AndroidQrState>,
    id: String,
) -> Result<Option<QrStatus>, String> {
    require_main_window(&window)?;
    Ok(state
        .0
        .lock()
        .unwrap()
        .as_ref()
        .filter(|session| session.id == id)
        .map(|session| session.status.lock().unwrap().clone()))
}

#[tauri::command]
pub(crate) fn adb_qr_stop(
    window: Window,
    state: State<'_, AndroidQrState>,
    id: String,
) -> Result<(), String> {
    require_main_window(&window)?;
    stop(&state, Some(&id));
    Ok(())
}

pub(crate) fn shutdown(app: &AppHandle) {
    stop(&app.state::<AndroidQrState>(), None);
}

fn stop(state: &AndroidQrState, id: Option<&str>) {
    let mut current = state.0.lock().unwrap();
    if current
        .as_ref()
        .is_some_and(|session| id.is_none_or(|id| id == session.id))
    {
        current.take().unwrap().cancel.cancel();
    }
}

fn mdns_address(output: &str, instance: &str, kind: &str) -> Option<SocketAddrV4> {
    output
        .lines()
        .filter_map(parse_mdns_service_line)
        .find_map(|(name, service, address)| {
            if name != instance || service != kind {
                return None;
            }
            parse_diagnostic_endpoint(&address).filter(|endpoint| !endpoint.ip().is_loopback())
        })
}

async fn mdns_services(adb: &str) -> Result<String, QrFailure> {
    let (success, output) = adb_output(adb, &["mdns", "services"])
        .await
        .map_err(|_| QrFailure::Discovery)?;
    if success {
        Ok(output)
    } else {
        Err(QrFailure::Discovery)
    }
}

async fn wait_for_scan(adb: &str, id: &str) -> Result<SocketAddrV4, QrFailure> {
    loop {
        let output = mdns_services(adb).await?;
        if let Some(address) = mdns_address(&output, id, PAIRING_SERVICE) {
            return Ok(address);
        }
        sleep(POLL_INTERVAL).await;
    }
}

fn paired_guid(output: &str) -> Option<&str> {
    output.lines().find_map(|line| {
        let line = line.trim().trim_start_matches("Enter pairing code: ");
        let (_, guid) = line
            .strip_prefix("Successfully paired to ")?
            .rsplit_once(" [guid=")?;
        let guid = guid.strip_suffix(']')?;
        (guid.starts_with("adb-")
            && (5..=63).contains(&guid.len())
            && guid
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_'))
        .then_some(guid)
    })
}

async fn pair(adb: &str, endpoint: SocketAddrV4, password: &str) -> Result<String, QrFailure> {
    let mut child = create_command(adb)
        .args(["pair", &endpoint.to_string()])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .map_err(|_| QrFailure::Pairing)?;
    let mut stdin = child.stdin.take().ok_or(QrFailure::Pairing)?;
    stdin
        .write_all(format!("{password}\n").as_bytes())
        .await
        .map_err(|_| QrFailure::Pairing)?;
    drop(stdin);
    let output = child
        .wait_with_output()
        .await
        .map_err(|_| QrFailure::Pairing)?;
    if !output.status.success() {
        return Err(QrFailure::Pairing);
    }
    paired_guid(&String::from_utf8_lossy(&output.stdout))
        .map(str::to_owned)
        .ok_or(QrFailure::Pairing)
}

async fn connect_paired(adb: &str, guid: &str) -> Result<String, QrFailure> {
    let serial = format!("{guid}.{CONNECT_SERVICE}");
    loop {
        if let Ok((true, state)) = adb_output(adb, &["-s", &serial, "get-state"]).await {
            if state == "device" {
                return Ok(serial);
            }
        }
        let output = mdns_services(adb)
            .await
            .map_err(|_| QrFailure::Connection)?;
        if mdns_address(&output, guid, CONNECT_SERVICE).is_some() {
            let _ = attempt_adb_connect(adb, &serial).await;
        }
        sleep(POLL_INTERVAL).await;
    }
}

async fn pair_and_connect(
    adb: &str,
    session: &Session,
    password: &str,
) -> Result<String, QrFailure> {
    let address = timeout(SCAN_TIMEOUT, wait_for_scan(adb, &session.id))
        .await
        .map_err(|_| QrFailure::Expired)??;
    *session.status.lock().unwrap() = QrStatus::Pairing;
    let guid = timeout(Duration::from_secs(20), pair(adb, address, password))
        .await
        .map_err(|_| QrFailure::Pairing)??;
    *session.status.lock().unwrap() = QrStatus::Connecting;
    timeout(Duration::from_secs(25), connect_paired(adb, &guid))
        .await
        .map_err(|_| QrFailure::Connection)?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn qr_lookup_matches_exact_instance_and_service_kind() {
        let output = concat!(
            "List of discovered mdns services\n",
            "studio-test-2\t_adb-tls-pairing._tcp\t192.168.1.2:40002\n",
            "studio-test\t_adb-tls-connect._tcp\t192.168.1.3:40003\n",
            "studio-test._adb-tls-pairing._tcp.local.\t192.168.1.4:40004\n",
            "adb-peer\t_adb-tls-connect._tcp\t192.168.1.4:40005\n",
        );
        assert_eq!(
            mdns_address(output, "studio-test", PAIRING_SERVICE),
            Some("192.168.1.4:40004".parse().unwrap())
        );
        assert_eq!(
            mdns_address(output, "adb-peer", CONNECT_SERVICE),
            Some("192.168.1.4:40005".parse().unwrap())
        );
        assert_eq!(mdns_address(output, "studio", PAIRING_SERVICE), None);
        assert_eq!(mdns_address(output, "adb-peer", PAIRING_SERVICE), None);
    }

    #[test]
    fn paired_guid_is_taken_only_from_the_adb_success_response() {
        assert_eq!(
            paired_guid("Enter pairing code: Successfully paired to 192.168.1.4:40004 [guid=adb-phone-AbC123]\n"),
            Some("adb-phone-AbC123")
        );
        assert_eq!(
            paired_guid("Failed: Wrong password or connection was dropped."),
            None
        );
        assert_eq!(
            paired_guid("Successfully paired to 192.168.1.4:40004 [guid=-invalid]"),
            None
        );
    }
}
