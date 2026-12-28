#!/usr/bin/python3
"""Check real 1080p H.264 frames retain their pixels between decoding and display."""
import hashlib
import time
from pathlib import Path

import gi

gi.require_version("Gst", "1.0")
from gi.repository import Gst

Gst.init(None)
# UxPlay's original -avdec pipeline: no decoded-frame dropping, automatic
# decoder thread count, and the normal timestamp-synchronized video sink.
pipeline = Gst.parse_launch(
    'videotestsrc is-live=true num-buffers=120 ! '
    'video/x-raw,format=I420,width=1920,height=1080,framerate=30/1 ! '
    'openh264enc bitrate=8000000 complexity=low ! h264parse ! '
    'avdec_h264 name=decoder ! videoconvert ! '
    'video/x-raw,format=I420 ! identity sleep-time=20000 ! '
    'fakesink name=video_sink sync=true signal-handoffs=true'
)
decoded, displayed = [], []


def frame(buffer):
    pixels = buffer.extract_dup(0, buffer.get_size())
    return buffer.pts, hashlib.sha256(pixels).digest()


def record_decoded(pad, info):
    decoded.append(frame(info.get_buffer()))
    return Gst.PadProbeReturn.OK


pipeline.get_by_name("decoder").get_static_pad("src").add_probe(
    Gst.PadProbeType.BUFFER, record_decoded
)
pipeline.get_by_name("video_sink").connect(
    "handoff", lambda sink, buffer, pad: displayed.append(frame(buffer))
)
started = time.monotonic()
try:
    pipeline.set_state(Gst.State.PLAYING)
    message = pipeline.get_bus().timed_pop_filtered(
        20 * Gst.SECOND, Gst.MessageType.ERROR | Gst.MessageType.EOS
    )
    if message is None:
        raise RuntimeError("Video integrity check did not finish within 20 seconds")
    if message.type == Gst.MessageType.ERROR:
        error, detail = message.parse_error()
        raise RuntimeError(f"{error}: {detail}")
    elapsed = time.monotonic() - started
finally:
    pipeline.set_state(Gst.State.NULL)

assert len(decoded) == 120, f"H.264 decoder lost frames: {len(decoded)}"
assert len(displayed) == 120, f"Display lost frames: {len(displayed)}"
assert decoded == displayed, "Frame order or decoded pixels changed before display"
print(f"PASS: all {len(displayed)} 1080p frames retained their order and pixel hashes; {elapsed:.2f}s")
