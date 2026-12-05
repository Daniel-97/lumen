import Clutter from 'gi://Clutter';
import Cogl from 'gi://Cogl';
import Gio from 'gi://Gio';
import GLib from 'gi://GLib';
import Meta from 'gi://Meta';

import {Extension} from 'resource:///org/gnome/shell/extensions/extension.js';
import * as Main from 'resource:///org/gnome/shell/ui/main.js';
import {PRESETS, NEUTRAL, shader, validateParams, validateTrial} from './filters.js';
import {SystemState} from './system.js';
import {globalBranches} from './scene.js';
import {snapshotForLock} from './session.js';

const BUS = 'io.github.lumen.Gnome';
const PATH = '/io/github/lumen/Gnome';
const EFFECT = 'lumen-window-filter';
const GLOBAL_EFFECT = 'lumen-system-filter';
const XML = `<node><interface name="${BUS}">
    <method name="Request"><arg type="s" direction="in"/><arg type="s" direction="out"/></method>
</interface></node>`;

export default class LumenExtension extends Extension {
    enable() {
        const saved = this._lockSnapshot;
        this._lockSnapshot = null;
        this._epoch = saved?.epoch ?? GLib.uuid_string_random();
        this._generation = GLib.uuid_string_random();
        this._filters = new Map();
        this._system = new SystemState();
        this._systemTimer = 0;
        this._globalNodes = new Map();
        this._sceneIdle = 0;
        this._blocked = false;
        this._lastWindow = null;
        this._focusSignal = global.display.connect('notify::focus-window', () => this._rememberFocus());
        this._rememberFocus();
        this._createdSignal = global.display.connect('window-created', () => this._queueGlobalSync());
        try {
            if (saved) {
                const actors = new Set(this._actors());
                for (const record of saved.windows) {
                    if (actors.has(record.actor))
                        this._apply({id: this._id(record.actor), preset: record.preset,
                            params: record.params, trial: 0});
                }
                this._system.state = saved.system;
                this._systemChanged();
            }
            this._dbus = Gio.DBusExportedObject.wrapJSObject(XML, this);
            this._dbus.export(Gio.DBus.session, PATH);
            const owner = Gio.bus_own_name_on_connection(
                Gio.DBus.session, BUS, Gio.BusNameOwnerFlags.DO_NOT_QUEUE,
                null, () => {
                    if (this._owner === owner)
                        this._resetAll();
                });
            this._owner = owner;
        } catch (error) {
            this.disable();
            throw error;
        }
    }

    disable() {
        this._lockSnapshot = Main.sessionMode.isLocked
            ? snapshotForLock(this._epoch, this._filters, this._system) : null;
        this._dbus?.unexport();
        const owner = this._owner;
        this._owner = 0;
        if (owner)
            Gio.bus_unown_name(owner);
        if (this._focusSignal)
            global.display.disconnect(this._focusSignal);
        this._focusSignal = 0;
        if (this._createdSignal)
            global.display.disconnect(this._createdSignal);
        this._createdSignal = 0;
        this._resetAll();
        this._lastWindow = null;
        this._dbus = null;
    }

    Request(payload) {
        if (payload.length > 4096)
            throw new Error('Request too large');
        const request = JSON.parse(payload);
        if (!request || typeof request !== 'object' || Array.isArray(request))
            throw new Error('Invalid request');
        if (Main.sessionMode.isLocked || !Main.sessionMode.hasWindows)
            throw new Error('Lumen requires an unlocked desktop');
        let result = null;
        switch (request.op) {
        case 'hello':
            result = {version: 2, system: true, presets: PRESETS, generation: this._generation};
            break;
        case 'windows':
            result = this._actors().slice(0, 512).map(actor => this._window(actor));
            break;
        case 'active':
            result = this._active();
            break;
        case 'focus_panel': {
            const actor = global.get_window_actors().find(a => this._isPanel(a.meta_window));
            if (actor)
                Main.activateWindow(actor.meta_window);
            break;
        }
        case 'filters':
            result = [...this._filters.values()].map(record => ({
                ...this._window(record.actor), preset: record.preset,
                params: record.preset === 'custom' ? record.params : null,
            }));
            break;
        case 'apply':
            this._apply(request);
            break;
        case 'update':
            this._update(request);
            break;
        case 'confirm': {
            const record = this._filters.get(request.id);
            if (!record)
                throw new Error('Filter no longer exists');
            this._stopTimer(record);
            break;
        }
        case 'clear':
            if (request.id === null) {
                this._reset();
            } else {
                this._actor(request.id);
                this._remove(request.id);
            }
            break;
        case 'system_state':
            result = this._system.snapshot(this._now());
            break;
        case 'system_apply':
            this._system.apply(request.preset, request.params ?? NEUTRAL, request.trial, this._now());
            this._systemChanged();
            break;
        case 'system_update': {
            const uniformsOnly = this._system.state.active && this._system.state.preset === 'custom';
            this._system.update(request.params, request.trial, this._now());
            this._systemChanged(uniformsOnly);
            break;
        }
        case 'system_enabled':
            this._system.setEnabled(request.enabled, request.trial, this._now());
            this._systemChanged();
            break;
        case 'system_confirm':
            this._system.confirm();
            this._syncSystemTimer();
            break;
        case 'system_revert':
            this._system.revert();
            this._systemChanged();
            break;
        case 'system_clear':
            this._system.clear();
            this._systemChanged();
            break;
        default:
            throw new Error('Unknown Lumen operation');
        }
        return JSON.stringify(result);
    }

    _actors() {
        return global.get_window_actors().filter(actor => {
            const type = actor.meta_window.get_window_type();
            return [Meta.WindowType.NORMAL, Meta.WindowType.DIALOG, Meta.WindowType.MODAL_DIALOG].includes(type);
        });
    }

    _id(actor) {
        return `${this._epoch}:${actor.meta_window.get_stable_sequence()}`;
    }

    _actor(id) {
        if (typeof id !== 'string' || id.length > 100)
            throw new Error('Invalid window identifier');
        const actor = this._actors().find(candidate => this._id(candidate) === id);
        if (!actor)
            throw new Error('Window no longer exists');
        return actor;
    }

    _window(actor) {
        const window = actor.meta_window;
        const rect = window.get_frame_rect();
        return {
            id: this._id(actor),
            class: (window.get_wm_class() ?? '').slice(0, 256),
            title: (window.get_title() ?? '').slice(0, 4096),
            geometry: `${rect.width}x${rect.height}+${rect.x}+${rect.y}`,
            workspace: window.get_workspace() ? String(window.get_workspace().index() + 1) : null,
            visible: !window.minimized && window.showing_on_its_workspace(),
        };
    }

    _isPanel(window) {
        return window.get_wm_class()?.toLowerCase() === 'lumen-panel';
    }

    _rememberFocus() {
        const window = global.display.focus_window;
        if (window && !this._isPanel(window))
            this._lastWindow = window;
    }

    _active() {
        const focus = global.display.focus_window;
        if (focus && this._isPanel(focus))
            return null;
        const windows = global.display.get_tab_list(Meta.TabList.NORMAL_ALL, null);
        const window = [focus, this._lastWindow, ...windows].find(candidate =>
            candidate && !this._isPanel(candidate) &&
            this._actors().some(actor => actor.meta_window === candidate));
        const actor = this._actors().find(candidate => candidate.meta_window === window);
        return actor ? this._window(actor) : null;
    }

    _apply(request) {
        const actor = this._actor(request.id);
        const seconds = validateTrial(request.trial);
        const params = validateParams(request.params ?? NEUTRAL);
        shader(request.preset);
        if (!this._filters.has(request.id) && this._filters.size >= 64)
            throw new Error('At most 64 filtered windows are supported');
        const effect = this._newEffect(request.preset, params);
        this._remove(request.id);
        const record = {actor, effect, preset: request.preset, params, timer: 0, signals: []};
        this._filters.set(request.id, record);
        try {
            this._updateInhibitor();
            actor.add_effect_with_name(EFFECT, effect);
            record.signals.push(actor.connect('destroy', () => this._remove(request.id, true)));
            for (const signal of ['parent-set', 'cloned', 'decloned'])
                record.signals.push(actor.connect(signal, () => this._queueGlobalSync()));
            this._arm(request.id, record, seconds);
            this._syncGlobal();
        } catch (error) {
            this._remove(request.id);
            throw error;
        }
    }

    _update(request) {
        const params = validateParams(request.params);
        const seconds = validateTrial(request.trial);
        const record = this._filters.get(request.id);
        if (!record || record.preset !== 'custom')
            throw new Error('Custom filter no longer exists');
        record.effect.set_uniform_float('lumen', 4, params);
        record.effect.queue_repaint();
        record.params = params;
        // Zero updates preserve a running timer, never silently confirm an edit.
        if (seconds > 0 || !record.timer)
            this._arm(request.id, record, seconds || 6);
    }

    _arm(id, record, seconds) {
        this._stopTimer(record);
        if (seconds > 0) {
            record.timer = GLib.timeout_add(GLib.PRIORITY_DEFAULT, seconds * 1000, () => {
                record.timer = 0;
                this._remove(id);
                return GLib.SOURCE_REMOVE;
            });
        }
    }

    _stopTimer(record) {
        if (record.timer)
            GLib.Source.remove(record.timer);
        record.timer = 0;
    }

    _remove(id, destroying = false) {
        const record = this._filters.get(id);
        if (!record)
            return;
        this._filters.delete(id);
        try {
            this._stopTimer(record);
            if (!destroying) {
                for (const signal of record.signals)
                    record.actor.disconnect(signal);
                record.actor.remove_effect_by_name(EFFECT);
            }
        } finally {
            try {
                this._syncGlobal();
            } finally {
                this._updateInhibitor();
            }
        }
    }

    _reset() {
        for (const id of this._filters?.keys() ?? [])
            this._remove(id);
    }

    _resetAll() {
        this._system.clear();
        this._syncSystemTimer();
        this._reset();
        this._syncGlobal();
        this._updateInhibitor();
    }

    _now() {
        return GLib.get_monotonic_time() / 1000;
    }

    _newEffect(preset, params) {
        const snippet = Cogl.Snippet.new(Cogl.SnippetHook.FRAGMENT, 'uniform vec4 lumen;', shader(preset));
        const effect = Clutter.ShaderEffect.new_with_snippet(snippet);
        if (preset === 'custom')
            effect.set_uniform_float('lumen', 4, params);
        return effect;
    }

    _updateInhibitor() {
        const needed = this._filters.size > 0 || this._system.hasEffect();
        if (needed === this._blocked)
            return;
        if (needed)
            global.compositor.disable_unredirect();
        else
            global.compositor.enable_unredirect();
        this._blocked = needed;
    }

    _syncSystemTimer() {
        if (this._systemTimer)
            GLib.Source.remove(this._systemTimer);
        this._systemTimer = 0;
        if (this._system.deadline) {
            const remaining = Math.max(1, Math.ceil(this._system.deadline - this._now()));
            this._systemTimer = GLib.timeout_add(GLib.PRIORITY_DEFAULT, remaining, () => {
                this._systemTimer = 0;
                this._system.revert();
                this._systemChanged();
                return GLib.SOURCE_REMOVE;
            });
        }
    }

    _systemChanged(uniformsOnly = false) {
        try {
            this._updateInhibitor();
            if (uniformsOnly && this._globalNodes.size && this._system.hasEffect()) {
                for (const node of this._globalNodes.values()) {
                    if (node.effect) {
                        node.effect.set_uniform_float('lumen', 4, this._system.state.params);
                        node.effect.queue_repaint();
                    }
                }
            } else {
                this._syncGlobal();
            }
            this._syncSystemTimer();
        } catch (error) {
            // A partial scene update must never leave the screen filtered.
            this._system.clear();
            this._syncSystemTimer();
            this._clearGlobalScene();
            this._updateInhibitor();
            throw error;
        }
    }

    _queueGlobalSync() {
        if (this._sceneIdle || !this._system.hasEffect())
            return;
        this._sceneIdle = GLib.idle_add(GLib.PRIORITY_DEFAULT, () => {
            this._sceneIdle = 0;
            try {
                this._syncGlobal();
            } catch (error) {
                console.error('Lumen scene update failed; clearing global filter', error);
                this._system.clear();
                this._systemChanged();
            }
            return GLib.SOURCE_REMOVE;
        });
    }

    _clearGlobalScene() {
        if (this._sceneIdle) {
            GLib.Source.remove(this._sceneIdle);
            this._sceneIdle = 0;
        }
        for (const [actor, node] of this._globalNodes) {
            for (const signal of node.signals)
                actor.disconnect(signal);
            if (node.effect)
                actor.remove_effect_by_name(GLOBAL_EFFECT);
        }
        this._globalNodes.clear();
    }

    _syncGlobal() {
        this._clearGlobalScene();
        if (!this._system.hasEffect())
            return;
        const windows = global.get_window_actors();
        const excluded = new Set(windows);
        // Overview clones already inherit their source window's effect.
        function findClones(actor) {
            if (actor instanceof Clutter.Clone && windows.includes(actor.get_source()))
                excluded.add(actor);
            for (const child of actor.get_children())
                findClones(child);
        }
        findClones(Main.uiGroup);
        const {targets, branches} = globalBranches(Main.uiGroup, excluded);
        const ownActors = new Set([...this._filters.values()].map(record => record.actor));
        targets.push(...windows.filter(actor => !ownActors.has(actor)));
        for (const actor of [...branches, ...targets]) {
            const node = {effect: null, signals: []};
            this._globalNodes.set(actor, node);
            node.signals.push(actor.connect('destroy', () => {
                this._globalNodes.delete(actor);
                this._queueGlobalSync();
            }));
            const signals = branches.includes(actor)
                ? ['child-added', 'child-removed'] : ['parent-set', 'cloned', 'decloned'];
            for (const signal of signals)
                node.signals.push(actor.connect(signal, () => this._queueGlobalSync()));
            if (!branches.includes(actor)) {
                node.effect = this._newEffect(this._system.state.preset, this._system.state.params);
                actor.add_effect_with_name(GLOBAL_EFFECT, node.effect);
            }
        }
    }
}
