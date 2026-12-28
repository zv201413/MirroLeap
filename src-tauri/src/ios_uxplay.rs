use crate::ios_file_exchange::{Exchange, MirrorPhase};
use std::{process::Stdio, sync::Arc, time::Duration};
use tokio::{
    process::Command,
    time::{sleep, timeout},
};

// Drop stale decoded frames if rendering stalls. Keep this AFTER the H.264
// decoder: dropping compressed reference frames would corrupt later frames.
const VIDEO_CONVERTER: &str = "queue max-size-buffers=2 max-size-bytes=0 max-size-time=0 leaky=downstream ! videoconvert";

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
        .args([
            "-n",
            &mirror.name,
            "-nh",
            "-m",
            // Interactive mirroring should display frames as they arrive rather
            // than wait on the client's audio/video timestamps.
            "-vsync",
            "no",
            // Software decoding remains compatible with machines without a
            // working hardware decoder. Limit frame-thread buffering and load.
            "-vd",
            "avdec_h264 max-threads=2",
            "-vc",
            VIDEO_CONVERTER,
        ])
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
