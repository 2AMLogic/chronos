//! Case analysis: the logic values that `set_case_analysis` and the constants
//! of the netlist give its terminals, and what they leave of each timing arc.
//!
//! The behaviour is that of OpenSTA 3.1.0, observed by running it: see
//! `ROADMAP.md` and the module documentation of [`crate::sdc`].

use std::collections::HashMap;

use super::Role;
use crate::liberty::{Direction, Expr, TimingArc, TimingSense};
use crate::netlist::{CellInstance, Constant, Netlist, Terminal};

/// The most unknown pins of one expression that are enumerated; beyond it the
/// expression is evaluated operator by operator, and its sense is left as the
/// library states it.
const MAX_ENUMERATED: usize = 12;

/// A `set_case_analysis` value that differs from the one the logic before it
/// gives the same pin. The stated value holds, as in OpenSTA 3.1.0.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CaseConflict {
    /// The port bit or the pin.
    pub terminal: Terminal,
    /// The value the constraint states.
    pub value: bool,
    /// The value that the netlist and the other constraints give it.
    pub propagated: bool,
}

/// The logic value of every terminal that has one.
#[derive(Debug, Default)]
pub(super) struct Values {
    values: HashMap<Terminal, bool>,
    pub(super) conflicts: Vec<CaseConflict>,
}

impl Values {
    /// Whether no terminal has a value.
    pub(super) fn is_empty(&self) -> bool {
        self.values.is_empty()
    }

    pub(super) fn get(&self, terminal: Terminal) -> Option<bool> {
        self.values.get(&terminal).copied()
    }

    /// Propagates the constants of the netlist and the `case` values forward,
    /// over the nets and through the `function` of each output pin. A value of
    /// `case` holds at its own terminal; a later entry replaces an earlier one.
    pub(super) fn propagate(netlist: &Netlist<'_>, case: &[(Terminal, bool)]) -> Self {
        let stated: HashMap<Terminal, bool> = case.iter().copied().collect();
        let mut state = Self {
            values: stated.clone(),
            conflicts: Vec::new(),
        };

        // What each terminal drives.
        let mut loads: HashMap<Terminal, Vec<Terminal>> = HashMap::new();
        let mut tied = Vec::new();
        for bit in &netlist.nets {
            if let Some(driver) = bit.driver {
                let of_driver = loads.entry(driver).or_default();
                of_driver.extend(bit.loads.iter().copied().filter(|&load| load != driver));
            }
            if let Some(value) = bit.constant.as_ref().and_then(logic) {
                tied.extend(bit.loads.iter().map(|&load| (load, value)));
            }
        }
        for (instance, cell) in netlist.instances.iter().enumerate() {
            for (pin, connection) in cell.pins.iter().enumerate() {
                if let Some(value) = connection.constant.as_ref().and_then(logic) {
                    tied.push((Terminal::Pin { instance, pin }, value));
                }
            }
        }

        // Every instance is evaluated once, for the outputs that no input
        // decides, and again whenever one of its pins gains a value.
        let mut pending: Vec<usize> = (0..netlist.instances.len()).rev().collect();
        let mut changed: Vec<Terminal> = stated.keys().copied().collect();
        changed.sort_unstable();
        for (terminal, value) in tied {
            state.set(&stated, terminal, value, &mut changed);
        }
        loop {
            while let Some(from) = changed.pop() {
                if let Terminal::Pin { instance, .. } = from {
                    pending.push(instance);
                }
                let Some(value) = state.get(from) else {
                    continue;
                };
                for &load in loads.get(&from).map_or(&[][..], Vec::as_slice) {
                    state.set(&stated, load, value, &mut changed);
                }
            }
            let Some(instance) = pending.pop() else {
                break;
            };
            let cell = &netlist.instances[instance];
            for (pin, connection) in cell.pins.iter().enumerate() {
                if connection.pin.direction != Direction::Output || connection.pin.tristate {
                    continue;
                }
                let Some(function) = &connection.pin.function else {
                    continue;
                };
                if let Some(value) = state.evaluate(instance, cell, function) {
                    let terminal = Terminal::Pin { instance, pin };
                    state.set(&stated, terminal, value, &mut changed);
                }
            }
        }
        state.conflicts.sort_by_key(|conflict| conflict.terminal);
        state.conflicts.dedup();
        state
    }

    /// Gives `terminal` the value the logic before it has, unless it has one.
    /// A value only ever goes from unknown to known, so propagation ends.
    fn set(
        &mut self,
        stated: &HashMap<Terminal, bool>,
        terminal: Terminal,
        value: bool,
        changed: &mut Vec<Terminal>,
    ) {
        if let Some(&stated) = stated.get(&terminal) {
            if stated != value {
                self.conflicts.push(CaseConflict {
                    terminal,
                    value: stated,
                    propagated: value,
                });
            }
        } else if self.values.insert(terminal, value).is_none() {
            changed.push(terminal);
        }
    }

    /// The value of the pin `name` of the instance at `index`.
    fn pin(&self, index: usize, cell: &CellInstance<'_>, name: &str) -> Option<bool> {
        let pin = cell
            .pins
            .iter()
            .position(|connection| connection.pin.name == name)?;
        self.get(Terminal::Pin {
            instance: index,
            pin,
        })
    }

    /// The value of `expr` over the pins of the instance, if the known ones
    /// decide it.
    fn evaluate(&self, index: usize, cell: &CellInstance<'_>, expr: &Expr) -> Option<bool> {
        let assignment = |name: &str| self.pin(index, cell, name);
        let unknown = unknown_names(expr, &assignment);
        if unknown.len() > MAX_ENUMERATED {
            return kleene(expr, &assignment);
        }
        let mut result = None;
        for case in 0..1_u32 << unknown.len() {
            let value = expr.eval(&|name| {
                assignment(name).or_else(|| {
                    let at = unknown.iter().position(|&n| n == name)?;
                    Some(case & (1 << at) != 0)
                })
            });
            if *result.get_or_insert(value) != value {
                return None;
            }
        }
        result
    }

    /// Whether any pin of the instance at `index` has a value.
    fn touches(&self, index: usize, cell: &CellInstance<'_>) -> bool {
        (0..cell.pins.len()).any(|pin| {
            self.values.contains_key(&Terminal::Pin {
                instance: index,
                pin,
            })
        })
    }

    /// What the constants leave of the timing group `arc` of the pin `pin`,
    /// whose related pin has no value, nor has `pin` unless the group is a
    /// check: `None` when the group is gone, else the sense it has now.
    pub(super) fn arc(
        &self,
        index: usize,
        cell: &CellInstance<'_>,
        pin: &str,
        arc: &TimingArc,
        role: Role,
        base: Option<TimingSense>,
    ) -> Option<Option<TimingSense>> {
        let stated = Some(base);
        if self.values.is_empty() || !self.touches(index, cell) {
            return stated;
        }
        let related = arc.related_pin.as_deref()?;
        let assignment = |name: &str| self.pin(index, cell, name);
        let holds = |when: &Expr| self.evaluate(index, cell, when) == Some(true);

        // A condition that is false removes its group, and one that is true
        // removes the unconditional groups beside it.
        match &arc.when {
            Some(when) if self.evaluate(index, cell, when) == Some(false) => return None,
            Some(_) => {}
            None => {
                let superseded = cell.cell.pin(pin).into_iter().flat_map(|pin| &pin.timing);
                if superseded
                    .filter(|other| {
                        other.related_pin == arc.related_pin && other.timing_type == arc.timing_type
                    })
                    .any(|other| other.when.as_ref().is_some_and(holds))
                {
                    return None;
                }
            }
        }

        let function = cell.cell.pin(pin).and_then(|pin| pin.function.as_ref());
        let Some(function) = function.filter(|_| role == Role::Combinational) else {
            return stated;
        };
        if !names(function).contains(&related)
            || names(function).iter().all(|&n| assignment(n).is_none())
        {
            return stated;
        }
        let mut unknown = unknown_names(function, &assignment);
        unknown.retain(|&name| name != related);
        if unknown.len() >= MAX_ENUMERATED {
            return stated;
        }
        let (mut rises, mut falls) = (false, false);
        for case in 0..1_u32 << unknown.len() {
            let of = |input: bool| {
                function.eval(&|name| {
                    if name == related {
                        return Some(input);
                    }
                    assignment(name).or_else(|| {
                        let at = unknown.iter().position(|&n| n == name)?;
                        Some(case & (1 << at) != 0)
                    })
                })
            };
            let (low, high) = (of(false), of(true));
            rises |= !low && high;
            falls |= low && !high;
        }
        match (rises, falls, arc.timing_sense) {
            // The output does not depend on the related pin any more.
            (false, false, _) => None,
            (true, false, Some(TimingSense::NegativeUnate))
            | (false, true, Some(TimingSense::PositiveUnate)) => None,
            (true, false, _) => Some(Some(TimingSense::PositiveUnate)),
            (false, true, _) => Some(Some(TimingSense::NegativeUnate)),
            (true, true, _) => stated,
        }
    }
}

/// The value of a one-bit constant; `None` for `x` and `z`.
fn logic(constant: &Constant) -> Option<bool> {
    (constant.unknown & 1 == 0).then_some(constant.value & 1 == 1)
}

/// Every name `expr` uses, once.
fn names(expr: &Expr) -> Vec<&str> {
    fn collect<'a>(expr: &'a Expr, into: &mut Vec<&'a str>) {
        match expr {
            Expr::Const(_) => {}
            Expr::Var(name) => {
                if !into.contains(&name.as_str()) {
                    into.push(name);
                }
            }
            Expr::Not(inner) => collect(inner, into),
            Expr::And(terms) | Expr::Or(terms) | Expr::Xor(terms) => {
                terms.iter().for_each(|term| collect(term, into));
            }
        }
    }
    let mut found = Vec::new();
    collect(expr, &mut found);
    found
}

/// The names of `expr` that `assignment` gives no value.
fn unknown_names<'a>(expr: &'a Expr, assignment: &dyn Fn(&str) -> Option<bool>) -> Vec<&'a str> {
    let mut unknown = names(expr);
    unknown.retain(|name| assignment(name).is_none());
    unknown
}

/// Three-valued evaluation, one operator at a time: what [`Values::evaluate`]
/// falls back on for an expression too wide to enumerate.
fn kleene(expr: &Expr, assignment: &dyn Fn(&str) -> Option<bool>) -> Option<bool> {
    let all = |terms: &[Expr], deciding: bool| {
        let mut known = true;
        for term in terms {
            match kleene(term, assignment) {
                Some(value) if value == deciding => return Some(deciding),
                Some(_) => {}
                None => known = false,
            }
        }
        known.then_some(!deciding)
    };
    match expr {
        Expr::Const(value) => Some(*value),
        Expr::Var(name) => assignment(name),
        Expr::Not(inner) => kleene(inner, assignment).map(|value| !value),
        Expr::And(terms) => all(terms, false),
        Expr::Or(terms) => all(terms, true),
        Expr::Xor(terms) => terms.iter().try_fold(false, |value, term| {
            kleene(term, assignment).map(|term| value ^ term)
        }),
    }
}
