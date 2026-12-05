"""Solid-color Wayland window for rendering measurements in a disposable VM."""
import argparse

import gi

gi.require_version("Gtk", "4.0")
from gi.repository import Gio, Gtk

parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("--fullscreen", action="store_true")
parser.add_argument("--title", default="Lumen GNOME probe")
parser.add_argument("--small", action="store_true")
parser.add_argument("--transparent", action="store_true")
args = parser.parse_args()
app = Gtk.Application(application_id="io.github.lumen.RenderingFixture",
                      flags=Gio.ApplicationFlags.NON_UNIQUE)


def activate(app):
    window = Gtk.ApplicationWindow(
        application=app, title=args.title,
        default_width=320 if args.small else 600, default_height=240 if args.small else 400)
    if args.transparent:
        provider = Gtk.CssProvider()
        provider.load_from_data(b"window { background-color: transparent; }")
        Gtk.StyleContext.add_provider_for_display(window.get_display(), provider,
                                                  Gtk.STYLE_PROVIDER_PRIORITY_APPLICATION)
    area = Gtk.DrawingArea()

    def draw(_area, context, _width, _height):
        if args.transparent:
            context.set_source_rgba(0.2, 0.6, 0.8, 0.5)
        else:
            context.set_source_rgb(0.8, 0.6, 0.4)
        context.paint()

    area.set_draw_func(draw)
    window.set_child(area)
    if args.fullscreen:
        window.fullscreen()
    window.present()


app.connect("activate", activate)
app.run([])
