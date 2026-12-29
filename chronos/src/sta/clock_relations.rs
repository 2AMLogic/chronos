//! Clock groups and uncertainties between two clocks, laid out by launch
//! clock.
//!
//! Every endpoint treats two launch clocks alike when, against each capture
//! clock, both are cut off or both pay the same margins. Such clocks share a
//! class, and a data arrival carries the class of its launch clock, so that a
//! sweep keeps apart exactly the arrivals an endpoint can tell apart. Class 0
//! holds the launches no relation singles out: without clock groups and
//! uncertainties between clocks it is the only one.

use std::collections::BTreeMap;

use crate::sdc::MinMax;

use super::{Analysis, ArrivalTag, TimingConstraints, Uncertainty};

/// What holds between a launch clock and one capture clock.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct Relation {
    /// The two are in different groups: no check is made.
    suppressed: bool,
    /// The uncertainty stated between the two.
    margin: MinMax<f64>,
}

/// The relations of the constraints.
pub(super) struct ClockRelations {
    /// The class of each launch clock outside class 0.
    class_of: BTreeMap<String, usize>,
    /// The relations of each class by capture clock, the ordinary ones left
    /// out.
    classes: Vec<BTreeMap<String, Relation>>,
}

impl ClockRelations {
    pub(super) fn new(constraints: &TimingConstraints) -> Self {
        let mut relations = Self {
            class_of: BTreeMap::new(),
            classes: vec![BTreeMap::new()],
        };
        if constraints.clock_groups.is_empty() && constraints.interclock_uncertainty.is_empty() {
            return relations;
        }
        for launch in constraints.clocks.keys() {
            let row: BTreeMap<String, Relation> = constraints
                .clocks
                .keys()
                .filter_map(|capture| {
                    let relation = Relation {
                        suppressed: constraints
                            .clock_groups
                            .iter()
                            .any(|groups| groups.separates(launch, capture)),
                        margin: constraints
                            .interclock_uncertainty
                            .get(&(launch.clone(), capture.clone()))
                            .copied()
                            .unwrap_or_default(),
                    };
                    (relation != Relation::default()).then(|| (capture.clone(), relation))
                })
                .collect();
            let class = match relations.classes.iter().position(|known| *known == row) {
                Some(class) => class,
                None => {
                    relations.classes.push(row);
                    relations.classes.len() - 1
                }
            };
            if class != 0 {
                relations.class_of.insert(launch.clone(), class);
            }
        }
        relations
    }

    /// The class of data that `launch` launches, or that no clock does.
    pub(super) fn class(&self, launch: Option<&str>) -> usize {
        launch
            .and_then(|name| self.class_of.get(name))
            .copied()
            .unwrap_or(0)
    }

    fn get(&self, class: usize, capture: &str) -> Relation {
        self.classes[class]
            .get(capture)
            .copied()
            .unwrap_or_default()
    }

    /// Whether data of the class `class` is not checked against `capture`.
    pub(super) fn suppressed(&self, class: usize, capture: &str) -> bool {
        self.get(class, capture).suppressed
    }

    /// Whether the data arrival `tag` is not checked against `capture`.
    pub(super) fn separates(&self, tag: ArrivalTag, capture: &str) -> bool {
        matches!(tag, ArrivalTag::Data { relation, .. } if self.suppressed(relation, capture))
    }

    /// The uncertainty in ps stated between the launch of `tag` and
    /// `capture` for `analysis`, if one is.
    pub(super) fn margin(&self, tag: ArrivalTag, capture: &str, analysis: Analysis) -> Option<f64> {
        let ArrivalTag::Data { relation, .. } = tag else {
            return None;
        };
        let margin = self.get(relation, capture).margin;
        match analysis {
            Analysis::Max => margin.max,
            Analysis::Min => margin.min,
        }
    }

    /// The uncertainty a check of `tag` against `capture` pays under
    /// `analysis`: the one stated between the two clocks, else `ordinary`.
    pub(super) fn uncertainty(
        &self,
        tag: ArrivalTag,
        capture: &str,
        analysis: Analysis,
        mut ordinary: Uncertainty,
    ) -> Uncertainty {
        if let Some(stated) = self.margin(tag, capture, analysis) {
            match analysis {
                Analysis::Max => ordinary.setup = stated,
                Analysis::Min => ordinary.hold = stated,
            }
        }
        ordinary
    }
}
