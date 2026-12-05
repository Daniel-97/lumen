// Filter disjoint scene branches, never an ancestor of an overridden window.
export function globalBranches(root, excluded) {
    const targets = [];
    const branches = [];
    function visit(actor) {
        if (actor === excluded)
            return;
        if (excluded && actor.contains(excluded)) {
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
