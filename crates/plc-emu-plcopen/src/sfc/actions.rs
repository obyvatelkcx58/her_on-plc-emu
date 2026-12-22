use std::collections::BTreeMap;

use plc_emu_st::il::Exit;
use roxmltree::Node;

use crate::{
    Result, attr, child, children, first_element, graphical, instructions, line, named,
    sfc::{Action, Association, Chart, Work, definition, inputs},
    text_of, time_literal,
};

impl<'a, 'i> Chart<'a, 'i> {
    /// The statements of a condition in IL, which leave it in `name`.
    pub(super) fn condition(&mut self, list: Node<'a, 'i>, name: &str) -> Result<Vec<String>> {
        let scope = format!("{}_", name.trim_start_matches('_'));
        self.listed(list, &scope, Exit::Into(name))
    }

    /// The statements of an IL body of the chart's own.
    fn listed(&mut self, list: Node<'a, 'i>, scope: &str, exit: Exit<'_>) -> Result<Vec<String>> {
        let converted = instructions(self.node, list, scope, exit)?;
        self.out.hidden.extend(converted.hidden);
        Ok(converted.statements)
    }

    /// The statements of an LD or FBD body of the chart's own.
    pub(super) fn drawn(&mut self, graphic: Node<'a, 'i>, scope: &str) -> Result<Vec<String>> {
        let converted = graphical(graphic, self.pou, scope, false)?;
        self.out.warnings.extend(converted.warnings);
        self.out.hidden.extend(converted.hidden);
        Ok(converted.statements)
    }

    fn body(&mut self, body: Node<'a, 'i>, scope: &str, what: &str) -> Result<Work> {
        let statements = match body.tag_name().name() {
            "ST" => vec![text_of(body).trim_matches('\n').to_owned()],
            "LD" | "FBD" => self.drawn(body, scope)?,
            "IL" => self.listed(body, scope, Exit::Body)?,
            other => {
                return Err(format!(
                    "{}: {what} is in {other}, which is not supported",
                    self.pou
                ));
            }
        };
        let returns = statements.iter().any(|s| {
            s.split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
                .any(|word| word.eq_ignore_ascii_case("RETURN"))
        });
        if returns {
            self.out.warnings.push(format!(
                "{}: RETURN in {what} ends the scan of the whole chart, not only of the action",
                self.pou
            ));
        }
        Ok(Work::Body(statements))
    }

    /// What the action blocks control, each action once, in the order of the chart.
    pub(super) fn actions(
        &mut self,
        pou: Node<'a, 'i>,
        blocks: &[Node<'a, 'i>],
    ) -> Result<Vec<Action>> {
        let mut actions: Vec<Action> = Vec::new();
        let mut known: BTreeMap<String, usize> = BTreeMap::new();
        for block in blocks {
            let mut steps = Vec::new();
            for link in inputs(*block) {
                let step = self.source(*block, &link)?;
                if step.tag_name().name() != "step" {
                    return Err(format!(
                        "{}, line {}: an action block must be connected to a step",
                        self.pou,
                        line(*block)
                    ));
                }
                steps.push(named(step)?);
            }
            for action in children(*block, "action") {
                let at = line(action);
                let index = if let Some(reference) = child(action, "reference") {
                    let name = named(reference)?;
                    match known.get(&name.to_uppercase()) {
                        Some(index) => *index,
                        None => {
                            let work = match definition(pou, "actions", "action", &name) {
                                Some(body) => {
                                    self.body(body, &format!("{name}_"), &format!("action {name}"))?
                                }
                                None => Work::Variable(name.clone()),
                            };
                            known.insert(name.to_uppercase(), actions.len());
                            actions.push(Action {
                                work,
                                associations: Vec::new(),
                            });
                            actions.len() - 1
                        }
                    }
                } else if let Some(body) = child(action, "inline").and_then(first_element) {
                    let scope = format!("a{}_", actions.len() + 1);
                    let work =
                        self.body(body, &scope, &format!("the inline action of line {at}"))?;
                    actions.push(Action {
                        work,
                        associations: Vec::new(),
                    });
                    actions.len() - 1
                } else {
                    self.out.warnings.push(format!(
                        "{}, line {at}: an action that names nothing was left out",
                        self.pou
                    ));
                    continue;
                };
                let qualifier = attr(action, "qualifier").unwrap_or("N").to_uppercase();
                let duration = attr(action, "duration").unwrap_or("").trim();
                if duration.is_empty()
                    && matches!(qualifier.as_str(), "L" | "D" | "SD" | "DS" | "SL")
                {
                    return Err(format!(
                        "{}, line {at}: an action with the qualifier {qualifier} needs a duration",
                        self.pou
                    ));
                }
                for step in &steps {
                    actions[index].associations.push(Association {
                        step: step.clone(),
                        qualifier: qualifier.clone(),
                        duration: time_literal(duration),
                    });
                }
            }
        }
        if let Some(defined) = child(pou, "actions") {
            for action in children(defined, "action") {
                let name = named(action)?;
                if !known.contains_key(&name.to_uppercase()) {
                    self.out.warnings.push(format!(
                        "{}: action {name} is in no action block, so it was left out",
                        self.pou
                    ));
                }
            }
        }
        Ok(actions)
    }

    /// The action control of the standard, and what the action does while it is on.
    pub(super) fn act(&mut self, number: usize, action: &Action) -> Result<()> {
        let stored = format!("_sfc_a{number}_stored");
        let mut on = Vec::new();
        let mut set = Vec::new();
        let mut resets = Vec::new();
        let mut timed = Vec::new();
        for (index, association) in action.associations.iter().enumerate() {
            let Association {
                step,
                qualifier,
                duration,
            } = association;
            match qualifier.as_str() {
                "" | "N" => on.push(format!("{step}.X")),
                "L" => on.push(format!("({step}.X AND {step}.T < {duration})")),
                "D" => on.push(format!("({step}.X AND {step}.T >= {duration})")),
                "P" | "P1" => on.push(format!("_sfc_in_{step}")),
                "P0" => on.push(format!("_sfc_out_{step}")),
                "S" => set.push(format!("{step}.X")),
                "DS" => set.push(format!("({step}.X AND {step}.T >= {duration})")),
                "R" => resets.push(format!("{step}.X")),
                "SD" | "SL" => {
                    let latch = format!("_sfc_a{number}_{index}_on");
                    let timer = format!("_sfc_a{number}_{index}_time");
                    self.hide(latch.clone(), "BOOL");
                    self.hide(timer.clone(), "TON");
                    self.push(format!("IF {step}.X THEN {latch} := TRUE; END_IF;"));
                    on.push(if qualifier == "SD" {
                        format!("{timer}.Q")
                    } else {
                        format!("({latch} AND NOT {timer}.Q)")
                    });
                    timed.push((latch, timer, duration));
                }
                other => {
                    return Err(format!(
                        "{}: {other:?} is not a qualifier of an action",
                        self.pou
                    ));
                }
            }
        }
        if !set.is_empty() {
            self.hide(stored.clone(), "BOOL");
            self.push(format!(
                "IF {} THEN {stored} := TRUE; END_IF;",
                set.join(" OR ")
            ));
            on.push(stored.clone());
        }
        if !resets.is_empty() {
            let cleared: Vec<String> = timed
                .iter()
                .map(|(latch, _, _)| latch)
                .chain((!set.is_empty()).then_some(&stored))
                .map(|latch| format!(" {latch} := FALSE;"))
                .collect();
            if !cleared.is_empty() {
                self.push(format!(
                    "IF {} THEN{} END_IF;",
                    resets.join(" OR "),
                    cleared.concat()
                ));
            }
        }
        for (latch, timer, duration) in &timed {
            self.push(format!("{timer}(IN := {latch}, PT := {duration});"));
        }
        let mut control = if on.is_empty() {
            "FALSE".to_owned()
        } else {
            on.join(" OR ")
        };
        if !resets.is_empty() {
            control = format!("({control}) AND NOT ({})", resets.join(" OR "));
        }
        match &action.work {
            Work::Variable(name) => self.push(format!("{name} := {control};")),
            Work::Body(statements) => {
                self.push(format!("IF {control} THEN"));
                self.out.statements.extend(statements.iter().cloned());
                self.push("END_IF;".into());
            }
        }
        Ok(())
    }
}
