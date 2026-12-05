// Partition into disjoint branches, never an ancestor of an excluded surface.
export function globalBranches(root, excluded) {
    const targets = [];
    const branches = [];
    function visit(actor) {
        if (excluded.has(actor))
            return;
        if ([...excluded].some(other => actor.contains(other))) {
            branches.push(actor);
            for (const child of actor.get_children())
                visit(child);
        } else {
            targets.push(actor);
        }
    }
    visit(root);
    return {targets, branches};
}
