"""Short-lived native Mutter/PipeWire capture for tests, never a SPICE client.

Run as the unlocked desktop user. The recording indicator remains visible and
the session is stopped on exit. This is test code, not an extension API.
"""
import time

import gi
gi.require_version("Gst", "1.0")
gi.require_version("GstApp", "1.0")
gi.require_version("GstVideo", "1.0")
gi.require_version("GdkPixbuf", "2.0")
from gi.repository import Gio, GLib, Gst, GstApp, GstVideo, GdkPixbuf


class ScreenCapture:
    def __init__(self):
        Gst.init(None)
        self.bus = Gio.bus_get_sync(Gio.BusType.SESSION, None)
        self.session = None
        self.pipeline = None
        self.subscription = 0
        self.inhibit = None

    def _call(self, path, interface, method, params=None):
        return self.bus.call_sync("org.gnome.Mutter.ScreenCast", path, interface, method,
                                  params, None, Gio.DBusCallFlags.NONE, 3000, None).unpack()

    def __enter__(self):
        interface = "org.gnome.Mutter.ScreenCast"
        try:
            self.inhibit = self.bus.call_sync(
                "org.gnome.SessionManager", "/org/gnome/SessionManager",
                "org.gnome.SessionManager", "Inhibit",
                GLib.Variant("(susu)", ("Lumen tests", 0, "Short rendering verification", 8)),
                None, Gio.DBusCallFlags.NONE, 3000, None).unpack()[0]
            self.session = self._call("/org/gnome/Mutter/ScreenCast", interface,
                                      "CreateSession", GLib.Variant("(a{sv})", ({},)))[0]
            stream = self._call(self.session, interface + ".Session", "RecordMonitor",
                                GLib.Variant("(sa{sv})", ("", {
                                    "cursor-mode": GLib.Variant("u", 0)})))[0]
            nodes = []
            self.subscription = self.bus.signal_subscribe(
                interface, interface + ".Stream", "PipeWireStreamAdded",
                stream, None, Gio.DBusSignalFlags.NONE,
                lambda _bus, _sender, _path, _iface, _signal, params: nodes.append(params.unpack()[0]))
            self._call(self.session, interface + ".Session", "Start")
            deadline = time.monotonic() + 5
            context = GLib.MainContext.default()
            while not nodes and time.monotonic() < deadline:
                context.iteration(False)
                time.sleep(0.01)
            if not nodes:
                raise RuntimeError("No PipeWire stream from Mutter")
            self.pipeline = Gst.parse_launch(
                f"pipewiresrc path={nodes[0]} ! videoconvert ! video/x-raw,format=RGB ! "
                "appsink name=frames max-buffers=1 drop=true sync=false")
            self.pipeline.set_state(Gst.State.PLAYING)
            return self
        except Exception:
            self.__exit__(None, None, None)
            raise

    def read(self):
        time.sleep(0.4)
        sample = self.pipeline.get_by_name("frames").try_pull_sample(5 * Gst.SECOND)
        if sample is None:
            raise RuntimeError("No PipeWire video sample")
        info = GstVideo.VideoInfo.new_from_caps(sample.get_caps())
        buffer = sample.get_buffer()
        data = buffer.extract_dup(0, buffer.get_size())
        return GdkPixbuf.Pixbuf.new_from_bytes(GLib.Bytes.new(data), GdkPixbuf.Colorspace.RGB,
                                             False, 8, info.width, info.height, info.stride[0])

    def __exit__(self, _type, _value, _traceback):
        if self.pipeline:
            self.pipeline.set_state(Gst.State.NULL)
        if self.subscription:
            self.bus.signal_unsubscribe(self.subscription)
        try:
            if self.session:
                self._call(self.session, "org.gnome.Mutter.ScreenCast.Session", "Stop")
        finally:
            if self.inhibit is not None:
                self.bus.call_sync(
                    "org.gnome.SessionManager", "/org/gnome/SessionManager",
                    "org.gnome.SessionManager", "Uninhibit", GLib.Variant("(u)", (self.inhibit,)),
                    None, Gio.DBusCallFlags.NONE, 3000, None)
