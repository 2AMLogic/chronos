//! Discover the arcs and every side input assignment that sensitizes them.

use super::{groups, partition_pins, validate_cell, Error};
use chronos::liberty::{Cell, Expr, Group, Item, TimingSense};

pub(crate) struct Plan<'a> {
    pub inputs: Vec<&'a str>,
    pub arcs: Vec<(&'a str, Arc)>,
    /// The output of a cell with a `three_state` condition, when it has one.
    pub three_state: Option<ThreeState<'a>>,
}

/// What the `three_state` condition of the one output of a cell adds.
pub(crate) struct ThreeState<'a> {
    pub output: &'a str,
    /// Whether the output is released, by input state: bit i of the index
    /// says input i is high.
    pub released: Vec<bool>,
    /// The inputs that enable and release the output, in pin order.
    pub controls: Vec<Control>,
}

/// An input that enables the output on one edge and releases it on the
/// other.
#[derive(Debug, PartialEq)]
pub(crate) struct Control {
    pub input: usize,
    pub switches: Vec<Switch>,
}

/// One side input assignment under which a control switches the output
/// between driven and released.
#[derive(Debug, PartialEq)]
pub(crate) struct Switch {
    /// The high side inputs, the control's own bit clear.
    pub high: usize,
    /// Whether the rising edge of the control enables the output.
    pub enables_on_rise: bool,
    /// The level the output drives while enabled.
    pub level: bool,
}

pub(crate) fn plan<'a>(cell: &'a Cell, group: &Group) -> Result<Plan<'a>, Error> {
    validate_cell(cell, group, None)?;
    let (inputs, outputs) = partition_pins(cell)?;
    if inputs.is_empty()
        || inputs.len() > 12
        || outputs.is_empty()
        || cell.pins.iter().any(|pin| !pin.timing.is_empty())
    {
        return Err(Error::Invalid(format!(
            "expected a combinational skeleton with 1–12 inputs for {}",
            cell.name
        )));
    }

    let condition = three_state(cell, group, &inputs)?;
    if condition.is_some() && outputs.len() != 1 {
        return Err(Error::Invalid(format!(
            "expected one output beside a three_state condition in {}",
            cell.name
        )));
    }
    let released = condition.as_ref().map(|c| truth_table(&inputs, c));

    let mut arcs = Vec::new();
    let mut switching = None;
    for pin in outputs {
        let function = pin
            .function
            .as_ref()
            .filter(|f| f.all_variables(&|name| inputs.contains(&name)))
            .ok_or_else(|| {
                Error::Invalid(format!(
                    "expected a function of the inputs for {}/{}",
                    cell.name, pin.name
                ))
            })?;
        let driven = released
            .clone()
            .unwrap_or_else(|| vec![false; 1 << inputs.len()]);
        for arc in discover(&inputs, function, &driven) {
            arcs.push((pin.name.as_str(), arc));
        }
        if let Some(released) = &released {
            let controls = controls(&inputs, function, released);
            if controls.is_empty() {
                return Err(Error::Invalid(format!(
                    "no input enables and releases {}/{}",
                    cell.name, pin.name
                )));
            }
            if let Some(control) = controls.iter().find(|c| {
                [false, true]
                    .iter()
                    .any(|&level| c.switches.iter().all(|s| s.level != level))
            }) {
                return Err(Error::Invalid(format!(
                    "{}/{} cannot be enabled by {} at both output levels",
                    cell.name, pin.name, inputs[control.input]
                )));
            }
            switching = Some(ThreeState {
                output: pin.name.as_str(),
                released: released.clone(),
                controls,
            });
        }
    }
    for (i, input) in inputs.iter().enumerate() {
        let controls = switching
            .iter()
            .flat_map(|t| &t.controls)
            .any(|c| c.input == i);
        if !controls && !arcs.iter().any(|(_, arc)| arc.input == i) {
            return Err(Error::UnusedInput {
                cell: cell.name.clone(),
                pin: input.to_string(),
            });
        }
    }

    Ok(Plan {
        inputs,
        arcs,
        three_state: switching,
    })
}

/// The `three_state` condition of the skeleton's output pin, which the
/// engine's model keeps as a flag only.
fn three_state(cell: &Cell, group: &Group, inputs: &[&str]) -> Result<Option<Expr>, Error> {
    let invalid = || {
        Error::Invalid(format!(
            "expected one three_state condition of the inputs on an output of {}",
            cell.name
        ))
    };
    let mut condition = None;
    for (pin, source) in cell.pins.iter().zip(groups(&group.items, "pin")) {
        for item in &source.items {
            match item {
                Item::Attr(a) if a.name == "three_state" => {
                    let expr = Expr::parse(a.value.unquoted())
                        .ok()
                        .filter(|e| e.all_variables(&|name| inputs.contains(&name)))
                        .ok_or_else(invalid)?;
                    if inputs.contains(&pin.name.as_str()) || condition.replace(expr).is_some() {
                        return Err(invalid());
                    }
                }
                Item::ComplexAttr(a) if a.name == "three_state" => return Err(invalid()),
                _ => {}
            }
        }
    }
    Ok(condition)
}

#[derive(Debug, PartialEq)]
pub(crate) struct Arc {
    pub input: usize,
    pub sense: TimingSense,
    pub states: Vec<State>,
}

#[derive(Debug, PartialEq)]
pub(crate) struct State {
    pub high: usize,
    pub positive: bool,
}

/// Compare the two halves of the truth table on either side of each
/// input. The caller limits the input count and checks all variable names.
/// A data arc exists only where the output is driven before and after.
fn discover(inputs: &[&str], function: &Expr, released: &[bool]) -> Vec<Arc> {
    let table = truth_table(inputs, function);
    let mut arcs = Vec::new();
    for input in 0..inputs.len() {
        let bit = 1 << input;
        let mut states = Vec::new();
        for (high, &before) in table.iter().enumerate() {
            let after = table[high | bit];
            if before != after && !released[high] && !released[high | bit] {
                states.push(State {
                    high,
                    positive: after,
                });
            }
        }
        let Some(first) = states.first() else {
            continue;
        };
        let sense = if states.iter().any(|s| s.positive != first.positive) {
            TimingSense::NonUnate
        } else if first.positive {
            TimingSense::PositiveUnate
        } else {
            TimingSense::NegativeUnate
        };
        arcs.push(Arc {
            input,
            sense,
            states,
        });
    }
    arcs
}

fn truth_table(inputs: &[&str], expr: &Expr) -> Vec<bool> {
    (0..1 << inputs.len())
        .map(|mask: usize| {
            expr.eval(&|name| {
                inputs
                    .iter()
                    .position(|&pin| pin == name)
                    .map(|i| mask & (1 << i) != 0)
            })
        })
        .collect()
}

fn controls(inputs: &[&str], function: &Expr, released: &[bool]) -> Vec<Control> {
    let table = truth_table(inputs, function);
    (0..inputs.len())
        .filter_map(|input| {
            let bit = 1 << input;
            let switches: Vec<_> = (0..released.len())
                .filter(|&high| high & bit == 0 && released[high] != released[high | bit])
                .map(|high| Switch {
                    high,
                    enables_on_rise: released[high],
                    level: table[if released[high] { high | bit } else { high }],
                })
                .collect();
            (!switches.is_empty()).then_some(Control { input, switches })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use TimingSense::{NegativeUnate as Neg, NonUnate as Both, PositiveUnate as Pos};

    // Bit i is input i, with the switching input initially low. Each pair
    // names the high side inputs and whether a rising input raises the output.
    fn arc(input: usize, sense: TimingSense, states: &[(usize, bool)]) -> Arc {
        Arc {
            input,
            sense,
            states: states
                .iter()
                .map(|&(high, positive)| State { high, positive })
                .collect(),
        }
    }

    #[test]
    fn sensitizing_states_and_senses() {
        let arcs = |inputs: &[&str], text: &str| {
            let driven = vec![false; 1 << inputs.len()];
            discover(inputs, &Expr::parse(text).unwrap(), &driven)
        };
        assert_eq!(arcs(&["A"], "!A"), [arc(0, Neg, &[(0, false)])]);
        assert_eq!(
            arcs(&["A", "B"], "!(A & B)"),
            [arc(0, Neg, &[(2, false)]), arc(1, Neg, &[(1, false)])]
        );
        assert_eq!(
            arcs(&["A", "B", "S"], "(!S A) + (S B)"),
            [
                arc(0, Pos, &[(0, true), (2, true)]),
                arc(1, Pos, &[(4, true), (5, true)]),
                arc(2, Both, &[(1, false), (2, true)]),
            ]
        );
        assert_eq!(
            arcs(&["A", "B", "C"], "!(A B + C)"),
            [
                arc(0, Neg, &[(2, false)]),
                arc(1, Neg, &[(1, false)]),
                arc(2, Neg, &[(0, false), (1, false), (2, false)]),
            ]
        );
        assert_eq!(
            arcs(&["A", "B"], "A ^ B"),
            [
                arc(0, Both, &[(0, true), (2, false)]),
                arc(1, Both, &[(0, true), (1, false)]),
            ]
        );
    }

    #[test]
    fn a_three_state_condition_splits_data_from_control() {
        // A tri-state buffer: A is the data, EN releases the output low.
        let inputs = ["A", "EN"];
        let function = Expr::parse("A").unwrap();
        let released = truth_table(&inputs, &Expr::parse("!EN").unwrap());
        assert_eq!(
            discover(&inputs, &function, &released),
            [arc(0, Pos, &[(2, true)])]
        );
        let switch = |high, level| Switch {
            high,
            enables_on_rise: true,
            level,
        };
        assert_eq!(
            controls(&inputs, &function, &released),
            [Control {
                input: 1,
                switches: vec![switch(0, false), switch(1, true)],
            }]
        );
    }
}
