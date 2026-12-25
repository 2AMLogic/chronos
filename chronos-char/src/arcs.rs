//! Discover the arcs and every side input assignment that sensitizes them.

use super::{groups, identifier, Error};
use chronos::liberty::{Cell, Direction, Expr, Group, Item, TimingSense};

pub(crate) struct Plan<'a> {
    pub inputs: Vec<&'a str>,
    pub arcs: Vec<(&'a str, Arc)>,
}

fn only_inputs(expr: &Expr, inputs: &[&str]) -> bool {
    match expr {
        Expr::Const(_) => true,
        Expr::Var(name) => inputs.contains(&name.as_str()),
        Expr::Not(arg) => only_inputs(arg, inputs),
        Expr::And(args) | Expr::Or(args) | Expr::Xor(args) => {
            args.iter().all(|arg| only_inputs(arg, inputs))
        }
    }
}

pub(crate) fn plan<'a>(cell: &'a Cell, group: &Group) -> Result<Plan<'a>, Error> {
    // Some groups (e.g. statetable and bus) are absent from the typed
    // model. Do not turn those into unconditional scalar timing arcs.
    for item in &group.items {
        if let Item::Group(child) = item {
            if !matches!(child.name, "pin" | "pg_pin") {
                return Err(Error::Invalid(format!(
                    "unsupported {} group in {}",
                    child.name, cell.name
                )));
            }
        }
    }
    if groups(&group.items, "pin").any(|p| {
        p.items
            .iter()
            .any(|item| matches!(item, Item::Attr(a) if a.name == "three_state"))
    }) {
        return Err(Error::Invalid(format!(
            "three-state output in {}",
            cell.name
        )));
    }
    identifier(&cell.name)?;
    let mut inputs = Vec::new();
    let mut outputs = Vec::new();
    for pin in &cell.pins {
        identifier(&pin.name)?;
        match pin.direction {
            Direction::Input => inputs.push(pin.name.as_str()),
            Direction::Output => outputs.push(pin),
            _ => return Err(Error::Invalid(format!("unsupported pin {}", pin.name))),
        }
    }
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

    let mut arcs = Vec::new();
    for pin in outputs {
        let function = pin
            .function
            .as_ref()
            .filter(|f| only_inputs(f, &inputs))
            .ok_or_else(|| {
                Error::Invalid(format!(
                    "expected a function of the inputs for {}/{}",
                    cell.name, pin.name
                ))
            })?;
        for arc in discover(&inputs, function) {
            arcs.push((pin.name.as_str(), arc));
        }
    }
    for (i, input) in inputs.iter().enumerate() {
        if !arcs.iter().any(|(_, arc)| arc.input == i) {
            return Err(Error::UnusedInput {
                cell: cell.name.clone(),
                pin: input.to_string(),
            });
        }
    }

    Ok(Plan { inputs, arcs })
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
fn discover(inputs: &[&str], function: &Expr) -> Vec<Arc> {
    let table: Vec<_> = (0..1 << inputs.len())
        .map(|mask: usize| {
            function.eval(&|name| {
                inputs
                    .iter()
                    .position(|&pin| pin == name)
                    .map(|i| mask & (1 << i) != 0)
            })
        })
        .collect();
    let mut arcs = Vec::new();
    for input in 0..inputs.len() {
        let bit = 1 << input;
        let mut states = Vec::new();
        for (high, &before) in table.iter().enumerate() {
            let after = table[high | bit];
            if before != after {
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
        let arcs = |inputs: &[&str], text: &str| discover(inputs, &Expr::parse(text).unwrap());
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
}
