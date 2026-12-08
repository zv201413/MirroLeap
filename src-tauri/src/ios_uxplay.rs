use crate::ios_file_exchange::{Exchange, MirrorPhase};
use std::{process::Stdio, sync::Arc, time::Duration};
use tokio::{
    process::Command,
    time::{sleep, timeout},
};

fn command() -> Command {
    let mut command = Command::new("uxplay");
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
    let mut child = match command()
        .args(["-n", &mirror.name, "-nh", "-m", "-avdec", "-pin"])
        .arg(mirror.pin.to_string())
        .spawn()
    {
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
