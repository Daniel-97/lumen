// Run with: gjs -m tests/gnome-probe/session-test.js
import {snapshotForLock} from '../../plugins/gnome/lumen@lumen/session.js';
import {SystemState} from '../../plugins/gnome/lumen@lumen/system.js';

function assert(value, message) {
    if (!value)
        throw new Error(message);
}
const actor = {};
const params = [0.8, 1, 1, 0];
const filters = new Map([
    ['confirmed', {actor, preset: 'custom', params, timer: 0}],
    ['pending', {actor: {}, preset: 'invert', params: [1, 1, 1, 0], timer: 42}],
]);
const system = new SystemState();
system.apply('night', [1, 1, 1, 0], 0, 1000);
system.apply('invert', [1, 1, 1, 0], 6, 2000);
const saved = snapshotForLock('session-id', filters, system);
assert(saved.epoch === 'session-id', 'Window IDs must remain stable across a lock');
assert(saved.windows.length === 1 && saved.windows[0].actor === actor, 'A pending window was saved');
assert(saved.system.preset === 'night' && saved.system.confirmed, 'Global trial was saved instead of baseline');
params[0] = 0.6;
system.clear();
filters.clear();
assert(saved.windows[0].params[0] === 0.8, 'Snapshot aliases mutable parameters');
assert(saved.system.preset === 'night', 'Clearing live state erased the snapshot');
system.apply('custom', [0.75, 1, 1, 0.2], 0, 3000);
system.setEnabled(false, 0, 4000);
const paused = snapshotForLock('session-id', filters, system);
assert(!paused.system.active && paused.system.params[0] === 0.75, 'Paused configuration was lost');
system.setEnabled(true, 6, 5000);
const resumedTrial = snapshotForLock('session-id', filters, system);
assert(!resumedTrial.system.active && resumedTrial.system.confirmed, 'Unconfirmed resume was kept');
system.clear();
system.apply('invert', [1, 1, 1, 0], 6, 6000);
const firstTrial = snapshotForLock('session-id', filters, system);
assert(!firstTrial.system.preset && !firstTrial.system.active, 'First global trial survived lock');
print('PASS: lock snapshot keeps confirmed filters, paused state and IDs, never trials');
