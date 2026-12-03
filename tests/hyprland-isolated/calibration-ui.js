const Atspi = imports.gi.Atspi;
Atspi.init();

function visit(node) {
    const name = node.get_name();
    if (name) print(`${node.get_role_name()}: ${name}`);
    if (node.get_state_set().contains(Atspi.StateType.FOCUSED)) print(`focus: ${name}`);
    if (node.get_role() === Atspi.Role.SLIDER) {
        try { print(`value: ${name} ${node.get_value_iface().get_current_value()}`); } catch (_) {}
    }
    const raw = ARGV[0] || '';
    const fuzzy = raw.startsWith('~');
    const bounds = raw.startsWith('bounds:');
    const target = raw === 'select' ? 'Tutto il sistema' : (bounds ? raw.slice(7) : (fuzzy ? raw.slice(1) : raw));
    const matches = fuzzy ? name.includes(target) : name === target;
    if (bounds && matches) {
        const rect = node.get_component_iface().get_extents(Atspi.CoordType.WINDOW);
        print(`bounds: ${JSON.stringify([rect.x, rect.y, rect.width, rect.height])}`);
    }
    if (!bounds && matches && (node.get_role() === Atspi.Role.PUSH_BUTTON || node.get_role() === Atspi.Role.CHECK_BOX)) {
        const action = node.get_action_iface();
        if (action && action.do_action(0)) print('Selected system');
    }
    for (let index = 0; index < node.get_child_count(); index++) {
        try {
            const child = node.get_child_at_index(index);
            if (child) visit(child);
        } catch (_) {
            // A refresh may replace a node between enumeration and lookup.
        }
    }
}

visit(Atspi.get_desktop(0));
