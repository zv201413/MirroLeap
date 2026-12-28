#!/usr/bin/python3
"""Verify real H.264 decoding stays near the latest frame when rendering stalls."""
import re
import time
from pathlib import Path

import gi

gi.require_version("Gst", "1.0")
from gi.repository import Gst

Gst.init(None)
native = (Path(__file__).resolve().parents[1] / "src-tauri/src/ios_uxplay.rs").read_text()
converter = re.search(r'const VIDEO_CONVERTER: &str = "([^"]+)";', native).group(1)
decoder = re.search(r'"-vd",\s*"([^"]+)"', native).group(1)
# Use the exact decoder/converter arguments from the receiver. The slow sink
# consumes only 10 fps while 1080p H.264 frames arrive at 30 fps for four seconds.
pipeline = Gst.parse_launch(
    'videotestsrc is-live=true num-buffers=120 ! '
    'video/x-raw,format=I420,width=1920,height=1080,framerate=30/1 ! '
    'openh264enc bitrate=8000000 complexity=low ! h264parse ! '
    f'{decoder} name=decoder ! {converter} ! '
    'identity sleep-time=100000 ! fakesink name=video_sink sync=false signal-handoffs=true'
)
decoded, displayed = [], []


def record_decoded(pad, info):
    decoded.append(info.get_buffer().pts)
    return Gst.PadProbeReturn.OK


pipeline.get_by_name("decoder").get_static_pad("src").add_probe(
    Gst.PadProbeType.BUFFER, record_decoded
)
pipeline.get_by_name("video_sink").connect(
    "handoff", lambda sink, buffer, pad: displayed.append(buffer.pts)
)
started = time.monotonic()
try:
    pipeline.set_state(Gst.State.PLAYING)
    message = pipeline.get_bus().timed_pop_filtered(
        20 * Gst.SECOND, Gst.MessageType.ERROR | Gst.MessageType.EOS
    )
    if message is None:
        raise RuntimeError("Overloaded rendering did not finish within 20 seconds")
    if message.type == Gst.MessageType.ERROR:
        error, detail = message.parse_error()
        raise RuntimeError(f"{error}: {detail}")
    elapsed = time.monotonic() - started
finally:
    pipeline.set_state(Gst.State.NULL)

assert len(decoded) == 120, f"H.264 decoder lost frames: {len(decoded)}"
assert displayed and displayed[-1] == decoded[-1], "Display did not catch up to the final frame"
assert len(displayed) < 80, f"Stale decoded frames accumulated: {len(displayed)}"
assert elapsed < 8, f"Display backlog took {elapsed:.2f}s to drain"
print(f"PASS: decoded {len(decoded)} 1080p frames, displayed {len(displayed)}, "
      f"dropped {len(decoded) - len(displayed)} stale frames; final frame reached in {elapsed:.2f}s")
