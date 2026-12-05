// Run with: gjs -m tests/gnome-probe/system-test.js
import {SystemState} from '../../plugins/gnome/lumen@lumen/system.js';
import {globalBranches} from '../../plugins/gnome/lumen@lumen/scene.js';

function assert(value, message) {
    if (!value)
        throw new Error(message);
}
function rejects(action) {
    let failed = false;
    try { action(); } catch { failed = true; }
    assert(failed, 'Invalid operation accepted');
}
const neutral = [1, 1, 1, 0];
const system = new SystemState();
rejects(() => system.setEnabled(true, 6, 1000));
assert(!system.hasEffect(), 'Empty state has an effect');
system.apply('night', neutral, 0, 1000);
system.apply('invert', neutral, 6, 2000);
system.apply('custom', [0.8, 1, 1, 0], 6, 3000);
assert(system.snapshot(4000).remaining_ms === 5000, 'Wrong countdown');
system.revert();
assert(system.state.preset === 'night' && system.state.confirmed, 'Trial chain lost original state');
system.setEnabled(false, 0, 5000);
assert(!system.state.active && system.state.preset === 'night', 'Pause removed saved preset');
system.setEnabled(true, 6, 6000);
system.revert();
assert(!system.state.active && system.state.preset === 'night', 'Resume rollback did not restore pause');
system.apply('custom', neutral, 6, 10000);
system.update([0.75, 1, 1, 0], 0, 12000);
assert(system.deadline === 16000, 'Slider refresh restarted the trial');
system.update([0.7, 1, 1, 0], 6, 13000);
assert(system.deadline === 19000, 'Explicit restart did not update deadline');
system.confirm();
system.revert();
assert(system.state.params[0] === 0.7 && system.state.confirmed, 'Late revert changed confirmed state');
system.update([0.6, 1, 1, 0], 0, 20000);
assert(system.deadline === 26000, 'Confirmed edit did not arm a new trial');
system.revert();
assert(system.state.params[0] === 0.7, 'Custom rollback lost confirmed parameters');
const before = JSON.stringify(system.snapshot(20000));
rejects(() => system.apply('invalid', neutral, 6, 20000));
rejects(() => system.update([NaN, 1, 1, 0], 0, 20000));
rejects(() => system.setEnabled('false', 0, 20000));
assert(JSON.stringify(system.snapshot(20000)) === before, 'Rejected input mutated state');
system.apply('neutral', neutral, 0, 20000);
assert(!system.hasEffect(), 'Neutral preset blocks direct scanout');
system.apply('custom', neutral, 0, 20000);
assert(!system.hasEffect(), 'Neutral custom parameters have an effect');
system.clear();
assert(!system.state.preset && system.previous === null && !system.deadline, 'Clear retained trial state');

function actor(name, children = []) {
    return {name, get_children: () => children,
        contains(other) { return children.some(child => child === other || child.contains(other)); }};
}
const own = actor('own');
const inherited = actor('inherited');
const clone = actor('own-clone');
const inheritedClone = actor('inherited-clone');
const background = actor('background');
const panel = actor('panel');
const overview = actor('overview', [clone, inheritedClone, actor('overview-label')]);
const windows = actor('windows', [background, own, inherited]);
const root = actor('root', [windows, panel, overview]);
const excluded = new Set([own, inherited, clone, inheritedClone]);
const result = globalBranches(root, excluded);
assert(JSON.stringify(result.targets.map(a => a.name)) ===
    '["background","panel","overview-label"]', 'Window or Overview clone received a parent filter');
windows.get_children().push(actor('new-window'));
assert(globalBranches(root, excluded).targets.some(a => a.name === 'new-window'), 'New window not covered');
assert(globalBranches(root, new Set()).targets[0] === root, 'Empty scene partition failed');
print('PASS: global rollback, pause/resume, slider timing and multiple window/clone exclusions');
