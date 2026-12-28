use crate::ios_file_exchange::{Exchange, MirrorPhase};
use std::{io::Write, path::PathBuf, process::Stdio, sync::Arc, time::Duration};
use tokio::{
    process::Command,
    time::{sleep, timeout},
};

fn command() -> Command {
    let bundled = "/usr/lib/mirroleap/uxplay";
    let receiver = if std::path::Path::new(bundled).is_file() {
        bundled
    } else {
        "uxplay"
    };
    // Flush receiver messages while it is running, including when launched
    // from the desktop where stdout is not a terminal.
    let mut command = if std::path::Path::new("/usr/bin/stdbuf").is_file() {
        let mut command = Command::new("/usr/bin/stdbuf");
        command.args(["-oL", "-eL", receiver]);
        command
    } else {
        Command::new(receiver)
    };
    command
        .env("UXPLAYRC", "/dev/null")
        .stdin(Stdio::null())
        .kill_on_drop(true);
    command
}

pub(crate) async fn check_receiver() -> Result<(), String> {
    match timeout(Duration::from_secs(3), command().arg("-v").output()).await {
        Ok(Ok(result)) if result.status.success() => Ok(()),
        _ => Err("iPhone/iPad mirroring needs UxPlay. On Ubuntu, install uxplay, avahi-daemon, gstreamer1.0-plugins-bad and gstreamer1.0-libav.".into()),
    }
}

pub(crate) async fn receive_after_scan(exchange: Arc<Exchange>) {
    if !exchange.wait_for_phone().await {
        return;
    }
    let Some(mirror) = exchange.mirror() else {
        return;
    };
    exchange.set_mirror_phase(MirrorPhase::Starting, None);
    let mut receiver = command();
    receiver.args(["-n", &mirror.name, "-nh", "-m", "-avdec"]);
    // Keep the original resolution and timestamp synchronization. Diagnose
    // decoder/transport failures without adding packet-level debug dumps.
    receiver.env("GST_DEBUG", "2");
    if let Some(log) = receiver_log() {
        if let Ok(stderr) = log.try_clone() {
            receiver.stdout(Stdio::from(log)).stderr(Stdio::from(stderr));
        }
    }
    let mut child = match receiver.spawn() {
        Ok(child) => child,
        Err(error) => {
            exchange.set_mirror_phase(MirrorPhase::Failed, Some(error.to_string()));
            return;
        }
    };
    let early_exit = tokio::select! {
        biased;
        _ = exchange.wait_closed() => {
            let _ = child.kill().await;
            return;
        }
        result = child.wait() => Some(result),
        _ = sleep(Duration::from_millis(700)) => None,
    };
    let stopped = if let Some(result) = early_exit {
        result
    } else {
        exchange.set_mirror_phase(MirrorPhase::Ready, None);
        tokio::select! {
            biased;
            _ = exchange.wait_closed() => {
                let _ = child.kill().await;
                return;
            }
            result = child.wait() => result,
        }
    };
    let detail = match stopped {
        Ok(status) => format!("UxPlay exited ({status}). Check that Avahi is running and the GStreamer plugins are installed."),
        Err(error) => error.to_string(),
    };
    exchange.set_mirror_phase(MirrorPhase::Failed, Some(detail));
}

fn receiver_log() -> Option<std::fs::File> {
    use std::os::unix::fs::OpenOptionsExt;
    let cache = std::env::var_os("XDG_CACHE_HOME")
        .filter(|path| !path.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".cache")))?;
    let directory = cache.join("com.kb.scrcpy-gui-v3");
    std::fs::create_dir_all(&directory).ok()?;
    let mut log = std::fs::OpenOptions::new()
        .write(true).create(true).truncate(true).mode(0o600)
        .open(directory.join("ios-receiver.log")).ok()?;
    writeln!(log, "MirroLeap iOS receiver; started {}", chrono::Local::now()).ok()?;
    Some(log)
}
