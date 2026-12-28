use crate::ios_file_exchange::{Exchange, FileInfo, MirrorStatus};
use base64::{engine::general_purpose::STANDARD, Engine};
use serde::Serialize;
use std::net::Ipv4Addr;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use tauri::{AppHandle, Emitter, Manager, WebviewUrl, WebviewWindowBuilder, Window};

pub(crate) const WINDOW: &str = "ios-files";

#[derive(Default)]
pub(crate) struct PanelState(Mutex<PanelSession>);

#[derive(Default)]
struct PanelSession {
    generation: u64,
    exchange: Option<Arc<Exchange>>,
}

/// The homepage owns its QR session independently of the file-transfer window.
#[cfg(target_os = "linux")]
#[derive(Default)]
pub(crate) struct HomeState {
    session: Mutex<HomeSession>,
    preparing: tokio::sync::Mutex<()>,
}

#[cfg(target_os = "linux")]
#[derive(Default)]
struct HomeSession {
    generation: u64,
    active: Option<(Ipv4Addr, Arc<Exchange>, Pairing)>,
}

fn require_panel(window: &Window) -> Result<(), String> {
    if window.label() == WINDOW {
        Ok(())
    } else {
        Err("Open iOS file transfer first".into())
    }
}

fn lan_addresses() -> Result<Vec<Ipv4Addr>, String> {
    let mut addresses = Vec::new();
    for interface in if_addrs::get_if_addrs().map_err(|error| error.to_string())? {
        if let std::net::IpAddr::V4(ip) = interface.ip() {
            if (ip.is_private() || ip.is_link_local())
                && !addresses.iter().any(|&(existing, _)| existing == ip)
            {
                addresses.push((
                    ip,
                    (
                        !interface.is_oper_up(),
                        interface.is_p2p,
                        ip.is_link_local(),
                    ),
                ));
            }
        }
    }
    addresses.sort_by_key(|&(_, priority)| priority);
    Ok(addresses.into_iter().map(|(ip, _)| ip).collect())
}

pub(crate) fn open_panel(app: &AppHandle, mirroring: bool) -> Result<(), String> {
    if let Some(window) = app.get_webview_window(WINDOW) {
        window.show().map_err(|error| error.to_string())?;
        window.unminimize().map_err(|error| error.to_string())?;
        window
            .eval(format!("window.setIosMirroring?.({mirroring})"))
            .map_err(|error| error.to_string())?;
        return window.set_focus().map_err(|error| error.to_string());
    }
    WebviewWindowBuilder::new(app, WINDOW, WebviewUrl::App("ios-files.html".into()))
        .title("MirroLeap · iPhone / iPad")
        .initialization_script(format!("window.__MIRROLEAP_IOS_MIRROR__ = {mirroring};"))
        .inner_size(470.0, 630.0)
        .min_inner_size(350.0, 430.0)
        .center()
        .build()
        .map(|_| ())
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub(crate) async fn ios_files_open(
    window: Window,
    app: AppHandle,
    mirroring: Option<bool>,
) -> Result<(), String> {
    if window.label() != "main" {
        return Err("Open iOS file transfer from the main window".into());
    }
    open_panel(
        &app,
        cfg!(target_os = "linux") && mirroring.unwrap_or_default(),
    )
}

#[tauri::command]
pub(crate) fn ios_files_addresses(window: Window) -> Result<Vec<Ipv4Addr>, String> {
    require_panel(&window)?;
    lan_addresses()
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Pairing {
    url: String,
    qr_png: String,
}

#[tauri::command]
pub(crate) async fn ios_files_start(
    window: Window,
    app: AppHandle,
    address: Ipv4Addr,
    mirroring: Option<bool>,
) -> Result<Pairing, String> {
    require_panel(&window)?;
    if !lan_addresses()?.contains(&address) {
        return Err("Select an address on this PC's local network".into());
    }
    let state = app.state::<PanelState>();
    let generation = {
        let panel = state.0.lock().unwrap();
        if panel.exchange.is_some() {
            return Err("A file transfer session is already open".into());
        }
        panel.generation
    };
    let mirroring = mirroring.unwrap_or_default();
    let (exchange, pairing) = start_exchange(&app, address, mirroring).await?;
    let mut panel = state.0.lock().unwrap();
    if panel.generation != generation || panel.exchange.is_some() {
        exchange.stop();
        return Err("The transfer window changed while the session was starting".into());
    }
    receive_after_scan(&exchange, mirroring);
    panel.exchange = Some(exchange);
    Ok(pairing)
}

async fn start_exchange(
    app: &AppHandle,
    address: Ipv4Addr,
    mirroring: bool,
) -> Result<(Arc<Exchange>, Pairing), String> {
    #[cfg(target_os = "linux")]
    if mirroring {
        crate::ios_uxplay::check_receiver().await?;
    }
    #[cfg(not(target_os = "linux"))]
    if mirroring {
        return Err("Scan to mirror is available on Linux".into());
    }
    let cache = app
        .path()
        .app_cache_dir()
        .map_err(|error| error.to_string())?
        .join("ios-transfer");
    let received = app
        .path()
        .download_dir()
        .or_else(|_| app.path().home_dir().map(|dir| dir.join("Downloads")))
        .map_err(|error| error.to_string())?
        .join("MirroLeap");
    let exchange = Exchange::start(address.into(), &cache, received, mirroring)
        .await
        .map_err(|error| error.to_string())?;
    let url = exchange.pair_url();
    let qr_png = match pairing_qr(&url) {
        Ok(png) => png,
        Err(error) => {
            exchange.stop();
            return Err(error);
        }
    };
    Ok((exchange, Pairing { url, qr_png }))
}

fn receive_after_scan(exchange: &Arc<Exchange>, mirroring: bool) {
    #[cfg(target_os = "linux")]
    if mirroring {
        tauri::async_runtime::spawn(crate::ios_uxplay::receive_after_scan(exchange.clone()));
    }
    #[cfg(not(target_os = "linux"))]
    let _ = (exchange, mirroring);
}

#[cfg(target_os = "linux")]
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct HomePairing {
    addresses: Vec<Ipv4Addr>,
    address: Ipv4Addr,
    #[serde(flatten)]
    pairing: Pairing,
    paired: bool,
    mirror: Option<MirrorStatus>,
}

/// Reuses the current code while polling or returning from Settings. Serializing
/// preparation also prevents React StrictMode from starting duplicate receivers.
#[cfg(target_os = "linux")]
#[tauri::command]
pub(crate) async fn ios_mirror_pairing(
    window: Window,
    app: AppHandle,
    address: Option<Ipv4Addr>,
    renew: Option<bool>,
) -> Result<HomePairing, String> {
    if window.label() != "main" {
        return Err("Open iOS mirroring from the main window".into());
    }
    let state = app.state::<HomeState>();
    let _preparing = state.preparing.lock().await;
    let addresses = lan_addresses()?;
    let (generation, selected) = {
        let mut home = state.session.lock().unwrap();
        let selected = address
            .or_else(|| {
                home.active
                    .as_ref()
                    .map(|(ip, _, _)| *ip)
                    .filter(|ip| addresses.contains(ip))
            })
            .or_else(|| addresses.first().copied())
            .ok_or("No local IPv4 address is available. Connect this PC to Wi-Fi or Ethernet.")?;
        if !addresses.contains(&selected) {
            return Err("Select an address on this PC's local network".into());
        }
        if let Some((ip, exchange, pairing)) = home.active.as_ref() {
            if *ip == selected && !renew.unwrap_or_default() && !exchange.is_closed() {
                return Ok(HomePairing {
                    addresses,
                    address: *ip,
                    pairing: pairing.clone(),
                    paired: exchange.paired(),
                    mirror: exchange.mirror(),
                });
            }
        }
        if let Some((_, exchange, _)) = home.active.take() {
            exchange.stop();
        }
        (home.generation, selected)
    };
    let (exchange, pairing) = start_exchange(&app, selected, true).await?;
    let mut home = state.session.lock().unwrap();
    if home.generation != generation {
        exchange.stop();
        return Err("MirroLeap closed while the QR code was starting".into());
    }
    receive_after_scan(&exchange, true);
    let result = HomePairing {
        addresses,
        address: selected,
        pairing: pairing.clone(),
        paired: exchange.paired(),
        mirror: exchange.mirror(),
    };
    home.active = Some((selected, exchange, pairing));
    Ok(result)
}

#[cfg(target_os = "linux")]
pub(crate) fn stop_home(app: &AppHandle) {
    let state = app.state::<HomeState>();
    let mut home = state.session.lock().unwrap();
    home.generation = home.generation.wrapping_add(1);
    if let Some((_, exchange, _)) = home.active.take() {
        exchange.stop();
    }
}

pub(crate) fn pairing_qr(payload: &str) -> Result<String, String> {
    let code = qrcode::QrCode::new(payload.as_bytes()).map_err(|error| error.to_string())?;
    let quiet_zone = 4;
    let modules = code.width() + quiet_zone * 2;
    let scale = 6;
    let width = modules * scale;
    let mut pixels = vec![255; width * width];
    for y in 0..code.width() {
        for x in 0..code.width() {
            if code[(x, y)] == qrcode::Color::Light {
                continue;
            }
            let left = (x + quiet_zone) * scale;
            for row in (y + quiet_zone) * scale..(y + quiet_zone + 1) * scale {
                pixels[row * width + left..row * width + left + scale].fill(0);
            }
        }
    }
    let mut png = Vec::new();
    let mut encoder = png::Encoder::new(&mut png, width as u32, width as u32);
    encoder.set_color(png::ColorType::Grayscale);
    let mut writer = encoder.write_header().map_err(|error| error.to_string())?;
    writer
        .write_image_data(&pixels)
        .map_err(|error| error.to_string())?;
    writer.finish().map_err(|error| error.to_string())?;
    Ok(format!("data:image/png;base64,{}", STANDARD.encode(png)))
}

fn active(app: &AppHandle) -> Option<Arc<Exchange>> {
    app.state::<PanelState>().0.lock().unwrap().exchange.clone()
}

pub(crate) fn stop(app: &AppHandle) {
    let state = app.state::<PanelState>();
    let mut panel = state.0.lock().unwrap();
    panel.generation = panel.generation.wrapping_add(1);
    if let Some(exchange) = panel.exchange.take() {
        exchange.stop();
    }
}

#[tauri::command]
pub(crate) fn ios_files_stop(window: Window, app: AppHandle) -> Result<(), String> {
    require_panel(&window)?;
    stop(&app);
    Ok(())
}

#[derive(Serialize)]
pub(crate) struct Snapshot {
    paired: bool,
    files: Vec<FileInfo>,
    mirror: Option<MirrorStatus>,
}

#[tauri::command]
pub(crate) fn ios_files_status(window: Window, app: AppHandle) -> Result<Option<Snapshot>, String> {
    require_panel(&window)?;
    Ok(active(&app).map(|exchange| Snapshot {
        paired: exchange.paired(),
        files: exchange.files(),
        mirror: exchange.mirror(),
    }))
}

#[derive(Clone, Serialize)]
struct DropProgress {
    staging: bool,
    failed: Vec<String>,
}

pub(crate) fn stage_os_drop(app: AppHandle, paths: Vec<PathBuf>) {
    let Some(exchange) = active(&app) else { return };
    let _ = app.emit_to(
        WINDOW,
        "ios-files-drop",
        DropProgress {
            staging: true,
            failed: Vec::new(),
        },
    );
    tauri::async_runtime::spawn(async move {
        let mut failed = Vec::new();
        for path in paths {
            if exchange.is_closed() {
                return;
            }
            if exchange.stage(&path).await.is_err() {
                failed.push(
                    path.file_name()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .into_owned(),
                );
            }
        }
        if !exchange.is_closed() {
            let _ = app.emit_to(
                WINDOW,
                "ios-files-drop",
                DropProgress {
                    staging: false,
                    failed,
                },
            );
        }
    });
}

#[tauri::command]
pub(crate) async fn ios_files_drag(window: Window, app: AppHandle, id: u64) -> Result<(), String> {
    require_panel(&window)?;
    let path = active(&app)
        .and_then(|exchange| exchange.received_path(id))
        .ok_or("This file is no longer in the transfer session")?;
    if !tokio::fs::metadata(&path)
        .await
        .is_ok_and(|metadata| metadata.is_file())
    {
        return Err("The received file was moved or deleted".into());
    }
    let (finished, result) = tokio::sync::oneshot::channel();
    app.run_on_main_thread(move || {
        let _ = finished.send(start_native_drag(&window, path));
    })
    .map_err(|error| error.to_string())?;
    result.await.map_err(|error| error.to_string())?
}

#[cfg(target_os = "windows")]
fn start_native_drag(window: &Window, path: PathBuf) -> Result<(), String> {
    drag::start_drag(
        window,
        drag::DragItem::Files(vec![path]),
        drag::Image::Raw(include_bytes!("../icons/32x32.png").to_vec()),
        |_, _| {},
        drag::Options::default(),
    )
    .map_err(|error| error.to_string())
}

#[cfg(target_os = "linux")]
fn start_native_drag(window: &Window, path: PathBuf) -> Result<(), String> {
    use gtk::{gdk, glib, prelude::*};
    use std::{cell::RefCell, rc::Rc};

    let source = window.gtk_window().map_err(|error| error.to_string())?;
    let uri = glib::filename_to_uri(path, None).map_err(|error| error.to_string())?;
    let targets = gtk::TargetList::new(&[gtk::TargetEntry::new(
        "text/uri-list",
        gtk::TargetFlags::empty(),
        0,
    )]);
    let event = gtk::current_event();
    let context = source
        .drag_begin_with_coordinates(&targets, gdk::DragAction::COPY, 1, event.as_ref(), -1, -1)
        .ok_or("Could not start a file drag")?;
    let transfer = context.clone();
    let data_handler = source.connect_drag_data_get(move |_, context, selection, _, _| {
        if context == &transfer {
            selection.set_uris(&[uri.as_str()]);
        }
    });
    let handlers = Rc::new(RefCell::new(vec![data_handler]));
    let cleanup = Rc::clone(&handlers);
    let end_handler = source.connect_drag_end(move |source, ended| {
        if ended == &context {
            for handler in cleanup.borrow_mut().drain(..) {
                source.disconnect(handler);
            }
        }
    });
    handlers.borrow_mut().push(end_handler);
    Ok(())
}
