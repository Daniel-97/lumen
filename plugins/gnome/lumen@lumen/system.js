import {NEUTRAL, shader, validateParams, validateTrial} from './filters.js';

// Pure state transitions; the extension owns the monotonic clock and timer.
export class SystemState {
    constructor() {
        this.clear();
    }

    clear() {
        this.state = {active: false, confirmed: true, preset: '', params: [...NEUTRAL]};
        this.previous = null;
        this.deadline = 0;
    }

    apply(preset, params, seconds, now) {
        shader(preset);
        params = validateParams(params);
        validateTrial(seconds);
        if (seconds > 0 && this.previous === null)
            this.previous = {...this.state, params: [...this.state.params]};
        this.state = {active: true, confirmed: seconds === 0, preset, params};
        this.deadline = seconds > 0 ? now + seconds * 1000 : 0;
        if (seconds === 0)
            this.previous = null;
    }

    update(params, seconds, now) {
        params = validateParams(params);
        validateTrial(seconds);
        if (this.state.active && this.state.preset === 'custom' && this.deadline && seconds === 0)
            this.state.params = params;
        else
            this.apply('custom', params, seconds || 6, now);
    }

    setEnabled(enabled, seconds, now) {
        if (typeof enabled !== 'boolean')
            throw new Error('Enabled must be a boolean');
        validateTrial(seconds);
        if (enabled) {
            if (!this.state.preset)
                throw new Error('No system preset is configured');
            this.apply(this.state.preset, this.state.params, seconds, now);
        } else {
            this.state = {...this.state, active: false, confirmed: true};
            this.previous = null;
            this.deadline = 0;
        }
    }

    confirm() {
        this.state.confirmed = true;
        this.previous = null;
        this.deadline = 0;
    }

    revert() {
        if (this.previous !== null)
            this.state = this.previous;
        this.previous = null;
        this.deadline = 0;
    }

    hasEffect() {
        return this.state.active && this.state.preset !== 'neutral' &&
            (this.state.preset !== 'custom' || this.state.params.some((p, i) => p !== NEUTRAL[i]));
    }

    snapshot(now) {
        return {...this.state,
            params: this.state.preset === 'custom' ? [...this.state.params] : null,
            remaining_ms: Math.max(0, Math.ceil(this.deadline - now))};
    }
}
