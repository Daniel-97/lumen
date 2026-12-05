// Experimental GNOME 51 rendering probe; no permanent filters or arbitrary code.
import Clutter from 'gi://Clutter';
import Cogl from 'gi://Cogl';
import Gio from 'gi://Gio';
import GLib from 'gi://GLib';

import {Extension} from 'resource:///org/gnome/shell/extensions/extension.js';
import * as Main from 'resource:///org/gnome/shell/ui/main.js';
import {globalBranches} from './scene.js';

const BUS = 'io.github.lumen.RenderingProbe';
const PATH = '/io/github/lumen/RenderingProbe';
const XML = `<node>
  <interface name="${BUS}">
    <method name="ListWindows"><arg type="s" direction="out"/></method>
    <method name="StartWindow"><arg type="s" direction="in"/></method>
    <method name="StartGlobal"/>
    <method name="Reset"/>
    <method name="GetState"><arg type="s" direction="out"/></method>
  </interface>
</node>`;
const EFFECT_NAME = 'lumen-rendering-probe';
const GLOBAL_EFFECT_NAME = 'lumen-rendering-probe-global';
const TRIAL_MS = 6000;

export default class LumenRenderingProbe extends Extension {
    enable() {
        this._trials = new Map();
        this._globalNodes = new Map();
        this._sceneIdle = 0;
        this._unredirectBlocked = false;
        this._sessionSignal = Main.sessionMode.connect('updated', () => {
            if (Main.sessionMode.isLocked || !Main.sessionMode.hasWindows)
                this.Reset();
        });
        this._dbus = Gio.DBusExportedObject.wrapJSObject(XML, this);
        this._dbus.export(Gio.DBus.session, PATH);
        this._busOwner = Gio.bus_own_name_on_connection(
            Gio.DBus.session, BUS, Gio.BusNameOwnerFlags.DO_NOT_QUEUE,
            null, () => this.Reset());
    }

    disable() {
        this._dbus?.unexport();
        if (this._busOwner)
            Gio.bus_unown_name(this._busOwner);
        this._busOwner = 0;
        if (this._sessionSignal)
            Main.sessionMode.disconnect(this._sessionSignal);
        this._sessionSignal = 0;
        this.Reset();
        this._dbus = null;
    }

    ListWindows() {
        return JSON.stringify(global.get_window_actors().map(actor => {
            const window = actor.meta_window;
            const rect = window.get_frame_rect();
            return {
                id: String(window.get_stable_sequence()),
                title: window.get_title(),
                app: window.get_wm_class(),
                rect: {x: rect.x, y: rect.y, width: rect.width, height: rect.height},
                fullscreen: window.is_fullscreen(),
            };
        }));
    }

    StartWindow(id) {
        this._requireSession();
        if (!/^[0-9]{1,20}$/.test(id))
            throw new Error('Invalid window identifier');
        const actor = global.get_window_actors().find(
            candidate => String(candidate.meta_window.get_stable_sequence()) === id);
        if (!actor)
            throw new Error('Window no longer exists');
        this._start('window', actor);
    }

    StartGlobal() {
        this._requireSession();
        this._start('global', Main.uiGroup);
    }

    Reset() {
        for (const key of this._trials?.keys() ?? [])
            this._clear(key);
    }

    GetState() {
        return JSON.stringify({
            trials: [...this._trials].map(([target, trial]) => ({
                target,
                remaining_ms: Math.max(0, (trial.deadline - GLib.get_monotonic_time()) / 1000),
            })),
            unredirect_blocked: this._unredirectBlocked,
        });
    }

    _requireSession() {
        if (Main.sessionMode.isLocked || !Main.sessionMode.hasWindows)
            throw new Error('Trials require an unlocked desktop session');
    }

    _start(key, actor) {
        this._clear(key);
        const trial = {actor, timer: 0, signals: [],
            deadline: GLib.get_monotonic_time() + TRIAL_MS * 1000};
        this._trials.set(key, trial);
        try {
            // Balance our own inhibitor only; never change another extension's.
            if (!this._unredirectBlocked) {
                global.compositor.disable_unredirect();
                this._unredirectBlocked = true;
            }
            if (key === 'window') {
                actor.add_effect_with_name(EFFECT_NAME, this._newEffect(0.75));
                trial.signals.push(actor.connect('parent-set', () => this._queueGlobalSync()));
            }
            trial.signals.push(actor.connect('destroy', () => this._clear(key, true)));
            trial.timer = GLib.timeout_add(GLib.PRIORITY_DEFAULT, TRIAL_MS, () => {
                trial.timer = 0;
                this._clear(key);
                return GLib.SOURCE_REMOVE;
            });
            this._syncGlobal();
        } catch (error) {
            this._clear(key);
            throw error;
        }
    }

    _clear(key, destroying = false) {
        const trial = this._trials.get(key);
        if (!trial)
            return;
        this._trials.delete(key);
        try {
            if (trial.timer)
                GLib.Source.remove(trial.timer);
            if (!destroying) {
                for (const signal of trial.signals)
                    trial.actor.disconnect(signal);
                if (key === 'window')
                    trial.actor.remove_effect_by_name(EFFECT_NAME);
            }
        } finally {
            try {
                this._syncGlobal();
            } finally {
                if (this._trials.size === 0 && this._unredirectBlocked) {
                    global.compositor.enable_unredirect();
                    this._unredirectBlocked = false;
                }
            }
        }
    }

    _newEffect(multiplier = 0.5) {
        const snippet = Cogl.Snippet.new(
            Cogl.SnippetHook.FRAGMENT, '', `cogl_color_out.rgb *= ${multiplier};`);
        return Clutter.ShaderEffect.new_with_snippet(snippet);
    }

    _queueGlobalSync() {
        if (this._sceneIdle || !this._trials.has('global'))
            return;
        // Reparenting emits removal and addition separately; use the final tree.
        this._sceneIdle = GLib.idle_add(GLib.PRIORITY_DEFAULT, () => {
            this._sceneIdle = 0;
            try {
                this._syncGlobal();
            } catch (error) {
                console.error('Lumen scene update failed; clearing trials', error);
                this.Reset();
            }
            return GLib.SOURCE_REMOVE;
        });
    }

    _syncGlobal() {
        if (this._sceneIdle) {
            GLib.Source.remove(this._sceneIdle);
            this._sceneIdle = 0;
        }
        for (const [actor, node] of this._globalNodes) {
            for (const signal of node.signals)
                actor.disconnect(signal);
            if (node.effect)
                actor.remove_effect_by_name(GLOBAL_EFFECT_NAME);
        }
        this._globalNodes.clear();
        if (!this._trials.has('global'))
            return;
        const excluded = this._trials.get('window')?.actor ?? null;
        const {targets, branches} = globalBranches(Main.uiGroup, excluded);
        for (const actor of [...branches, ...targets]) {
            const node = {effect: false, signals: []};
            this._globalNodes.set(actor, node);
            node.signals.push(actor.connect('destroy', () => {
                this._globalNodes.delete(actor);
                this._queueGlobalSync();
            }));
            if (branches.includes(actor)) {
                for (const signal of ['child-added', 'child-removed'])
                    node.signals.push(actor.connect(signal, () => this._queueGlobalSync()));
            } else {
                actor.add_effect_with_name(GLOBAL_EFFECT_NAME, this._newEffect());
                node.effect = true;
            }
        }
    }
}
