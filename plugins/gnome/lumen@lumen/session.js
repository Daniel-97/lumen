// Keep only confirmed state in memory while GNOME temporarily disables us.
export function snapshotForLock(epoch, filters, system) {
    const global = system.previous ?? system.state;
    return {
        epoch,
        windows: [...filters.values()]
            .filter(record => !record.timer)
            .map(record => ({
                actor: record.actor,
                preset: record.preset,
                params: [...record.params],
            })),
        system: {...global, params: [...global.params]},
    };
}
