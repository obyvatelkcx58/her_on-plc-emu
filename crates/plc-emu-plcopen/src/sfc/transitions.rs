use std::collections::{HashMap, HashSet};

use roxmltree::Node;

use crate::{
    Result, attr, both, child, first_element, flag, line, links, named, negate, network,
    sfc::{
        Chart, Drawn, Key, Transition, chart_of, definition, expression, id, is_blank, key, place,
        scope, single,
    },
    text_of,
};

impl<'a, 'i> Chart<'a, 'i> {
    /// The transitions in the order they are decided in.
    pub(super) fn transitions(
        &self,
        drawn: &[Node<'a, 'i>],
        steps: &[String],
    ) -> Result<Vec<Transition<'a, 'i>>> {
        let mut leads: HashMap<Key, Vec<String>> = HashMap::new();
        for node in drawn {
            let target = match node.tag_name().name() {
                "step" | "macroStep" => named(self.step(*node, true)?)?,
                "jumpStep" => {
                    let target = attr(*node, "targetName").unwrap_or("");
                    steps
                        .iter()
                        .find(|s| s.eq_ignore_ascii_case(target))
                        .cloned()
                        .ok_or_else(|| {
                            format!(
                                "{}, line {}: a jump to {target:?}, which is no step",
                                self.pou,
                                line(*node)
                            )
                        })?
                }
                _ => continue,
            };
            for transition in self.before(
                *node,
                "transition",
                ["selectionConvergence", "simultaneousDivergence"],
                &mut HashSet::new(),
            )? {
                let to = leads.entry(key(transition)?).or_default();
                if !to.contains(&target) {
                    to.push(target.clone());
                }
            }
        }
        let mut transitions = Vec::new();
        for node in drawn.iter().filter(|n| n.tag_name().name() == "transition") {
            let id = id(*node)?;
            let mut from = Vec::new();
            for step in self.before(
                *node,
                "step",
                ["selectionDivergence", "simultaneousConvergence"],
                &mut HashSet::new(),
            )? {
                from.push(named(step)?);
            }
            if from.is_empty() {
                return Err(format!(
                    "{}, line {}: a transition follows no step",
                    self.pou,
                    line(*node)
                ));
            }
            // A tool that has no priority to write may write 0.
            let priority = attr(*node, "priority")
                .and_then(|p| p.parse().ok())
                .filter(|p| *p > 0)
                .unwrap_or(u32::MAX);
            transitions.push(Transition {
                id,
                flag: format!("_sfc_{}t{id}", scope(*node)),
                node: *node,
                rank: (priority, place(*node, "x")),
                from,
                to: leads.remove(&key(*node)?).unwrap_or_default(),
            });
        }
        transitions.sort_by(|a, b| {
            a.rank
                .0
                .cmp(&b.rank.0)
                .then(a.rank.1.total_cmp(&b.rank.1))
                .then(a.id.cmp(&b.id))
        });
        Ok(transitions)
    }

    /// Which transitions fire in this scan: one flag each.
    pub(super) fn decide(
        &mut self,
        pou: Node<'a, 'i>,
        transitions: &[Transition<'a, 'i>],
        others: &[Drawn<'a, 'i>],
    ) -> Result<()> {
        let mut networks = HashMap::new();
        for (chart, scope, nodes) in others {
            let mut network = network(nodes.iter().copied(), self.pou, scope, false)?;
            network.run()?;
            networks.insert(*chart, network);
        }
        let mut conditions = Vec::new();
        let mut converted: HashSet<String> = HashSet::new();
        for transition in transitions {
            let at = line(transition.node);
            let condition = child(transition.node, "condition");
            let negated = condition.is_some_and(|c| flag(c, "negated"));
            let content = condition.and_then(first_element).filter(|c| !is_blank(*c));
            // The statements to run before the condition, only where the transition can fire.
            let mut first = Vec::new();
            let text = match content.map(|c| (c.tag_name().name(), c)) {
                Some(("inline", inline)) => match first_element(inline) {
                    Some(st) if st.tag_name().name() == "ST" => expression(&text_of(st)),
                    Some(list) if list.tag_name().name() == "IL" => {
                        let name = format!("{}_is", transition.flag);
                        self.hide(name.clone(), "BOOL");
                        first = self.condition(list, &name)?;
                        name
                    }
                    _ => {
                        return Err(format!(
                            "{}, line {at}: an inline condition must be ST or IL",
                            self.pou
                        ));
                    }
                },
                Some(("reference", reference)) => {
                    let name = named(reference)?;
                    let body = definition(pou, "transitions", "transition", &name);
                    match body.map(|b| (b.tag_name().name(), b)) {
                        // Not a transition of the POU: a variable.
                        None => name,
                        Some(("ST", st)) => {
                            let text = text_of(st);
                            match single(&text, &name) {
                                Some(text) => text,
                                None => {
                                    if converted.insert(name.to_uppercase()) {
                                        self.hide(name.clone(), "BOOL");
                                    }
                                    first.push(text);
                                    name
                                }
                            }
                        }
                        Some(("LD" | "FBD", graphic)) => {
                            if converted.insert(name.to_uppercase()) {
                                self.hide(name.clone(), "BOOL");
                                let body = self.drawn(graphic, &format!("{name}_"))?;
                                self.out.statements.extend(body);
                            }
                            name
                        }
                        Some(("IL", list)) => {
                            // Its body goes before every use; its variables are declared once.
                            let known = self.out.hidden.len();
                            first = self.condition(list, &name)?;
                            if converted.insert(name.to_uppercase()) {
                                self.hide(name.clone(), "BOOL");
                            } else {
                                self.out.hidden.truncate(known);
                            }
                            name
                        }
                        Some((other, _)) => {
                            return Err(format!(
                                "{}: transition {name} is in {other}, which is not supported",
                                self.pou
                            ));
                        }
                    }
                }
                Some(("connectionPointIn" | "connection", _)) => {
                    let point = condition.and_then(|c| child(c, "connectionPointIn"));
                    let links = links(point.or(condition));
                    let network = networks
                        .get_mut(&chart_of(transition.node))
                        .ok_or_else(|| format!("{}, line {at}: no chart", self.pou))?;
                    network.wanted.extend(links.iter().map(|l| l.from));
                    let value = network.input(&links)?;
                    both(value.guard, Some(value.text)).unwrap_or_default()
                }
                _ => {
                    self.out.warnings.push(format!(
                        "{}, line {at}: a transition has no condition, so it never fires",
                        self.pou
                    ));
                    conditions.push(("FALSE".into(), first));
                    continue;
                }
            };
            conditions.push((negate(&text, negated), first));
        }
        for network in others
            .iter()
            .filter_map(|(chart, ..)| networks.remove(chart))
        {
            let chart = network.finish();
            self.out.warnings.extend(chart.warnings);
            self.out.hidden.extend(chart.hidden);
            self.out.statements.extend(chart.statements);
        }

        for (index, (transition, (condition, first))) in
            transitions.iter().zip(conditions).enumerate()
        {
            let mut enabled: Vec<String> =
                transition.from.iter().map(|s| format!("{s}.X")).collect();
            for earlier in &transitions[..index] {
                if earlier.from.iter().any(|s| transition.from.contains(s)) {
                    enabled.push(format!("NOT {}", earlier.flag));
                }
            }
            let flag = &transition.flag;
            self.push(format!("{flag} := FALSE;"));
            self.push(format!("IF {} THEN", enabled.join(" AND ")));
            self.out.statements.extend(first);
            self.push(format!("    {flag} := {condition};"));
            self.push("END_IF;".into());
        }
        Ok(())
    }

    /// Leaves the steps before the transitions that fire, then enters the ones after them.
    pub(super) fn change(
        &mut self,
        steps: &[String],
        initial: &[String],
        transitions: &[Transition<'a, 'i>],
    ) {
        let fired = |of: &dyn Fn(&Transition<'a, 'i>) -> bool| {
            let flags: Vec<&str> = transitions
                .iter()
                .filter(|t| of(t))
                .map(|t| t.flag.as_str())
                .collect();
            if flags.is_empty() {
                "FALSE".to_owned()
            } else {
                flags.join(" OR ")
            }
        };
        let mut lines = Vec::new();
        for step in steps {
            let mut entered = fired(&|t| t.to.contains(step));
            if initial.contains(step) {
                entered.push_str(" OR NOT _sfc_started");
            }
            lines.push(format!("_sfc_in_{step} := {entered};"));
            lines.push(format!(
                "_sfc_out_{step} := {};",
                fired(&|t| t.from.contains(step))
            ));
            lines.push(format!(
                "IF _sfc_out_{step} THEN {step}.X := FALSE; END_IF;"
            ));
            lines.push(format!(
                "IF _sfc_in_{step} THEN {step}.X := TRUE; {step}.T := T#0s; END_IF;"
            ));
        }
        lines.push("_sfc_started := TRUE;".into());
        self.out.statements.extend(lines);
    }
}
