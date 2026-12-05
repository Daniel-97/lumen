// Run with: gjs -m tests/gnome-probe/scene-test.js
import {globalBranches} from '../../plugins/gnome/lumen-probe@lumen/scene.js';

function actor(name, children = []) {
    return {
        name,
        get_children: () => children,
        contains(child) {
            return children.some(candidate => candidate === child || candidate.contains(child));
        },
    };
}
const own = actor('own');
const inherited = actor('inherited');
const wallpaper = actor('wallpaper');
const windows = actor('windows', [wallpaper, inherited, own]);
const panel = actor('panel');
const root = actor('root', [windows, panel]);

function check(excluded, expectedTargets, expectedBranches) {
    const result = globalBranches(root, excluded);
    for (const [key, expected] of [['targets', expectedTargets], ['branches', expectedBranches]]) {
        const names = result[key].map(node => node.name);
        if (JSON.stringify(names) !== JSON.stringify(expected))
            throw new Error(`${key}: ${names} instead of ${expected}`);
    }
}
check(null, ['root'], []);
check(own, ['wallpaper', 'inherited', 'panel'], ['root', 'windows']);
check(root, [], []);
check(actor('closed-window'), ['root'], []);
windows.get_children().splice(1, 0, actor('new-window'));
check(own, ['wallpaper', 'new-window', 'inherited', 'panel'], ['root', 'windows']);
windows.get_children().pop();
root.get_children().push(own);
check(own, ['windows', 'panel'], ['root']);
print('PASS: disjoint global branches, insertion, reparenting and missing override');
