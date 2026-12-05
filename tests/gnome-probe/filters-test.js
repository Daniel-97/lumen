// Run with: gjs -m tests/gnome-probe/filters-test.js
import {PRESETS, NEUTRAL, shader, validateParams, validateTrial} from '../../plugins/gnome/lumen@lumen/filters.js';

function rejects(action) {
    let rejected = false;
    try { action(); } catch { rejected = true; }
    if (!rejected)
        throw new Error('Invalid input accepted');
}
for (const value of [null, [], [1, 1, 1], [1, 1, 1, NaN], [1, 1, 1, Infinity],
    [0.29, 1, 1, 0], [1, 1.81, 1, 0], [1, 1, -0.01, 0], [1, 1, 1, 1.01]])
    rejects(() => validateParams(value));
if (JSON.stringify(validateParams(NEUTRAL)) !== '[1,1,1,0]')
    throw new Error('Neutral parameters changed');
for (const value of [-1, 31, 0.1, null, '6', NaN])
    rejects(() => validateTrial(value));
for (const value of [0, 6, 30])
    validateTrial(value);
for (const preset of PRESETS) {
    if (!shader(preset).includes('cogl_color_out'))
        throw new Error('Missing shader output');
}
rejects(() => shader('constructor'));
rejects(() => shader('arbitrary GLSL'));
print('PASS: GNOME shader whitelist, parameter ranges and trial validation');
