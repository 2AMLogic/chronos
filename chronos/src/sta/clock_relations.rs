//! Clock groups and uncertainties between two clocks, laid out by launch
//! clock.
//!
//! Every endpoint treats two launch clock edges alike when, against each edge
//! of each capture clock, both are cut off or both pay the same margins. Such
//! launches share a class, and a data arrival carries the class of the edge
//! that launched it, so that a
//! sweep keeps apart exactly the arrivals an endpoint can tell apart. Class 0
//! holds the launches no relation singles out: without clock groups and
//! uncertainties between clocks it is the only one.

use std::collections::BTreeMap;

use crate::sdc::MinMax;

use super::{sdc_edge, Analysis, ArrivalTag, TimingConstraints, Transition, Uncertainty};

/// What holds between a launch clock edge and one capture clock.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct Relation {
    /// The two are in different groups: no check is made.
    suppressed: bool,
    /// The uncertainty stated between the two, by the capture edge.
    margins: [MinMax<f64>; 2],
}

/// The relations of the constraints.
pub(super) struct ClockRelations {
    /// The class of each edge of each launch clock with one outside class 0.
    class_of: BTreeMap<String, [usize; 2]>,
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
            let classes = [Transition::Rise, Transition::Fall]
                .map(|edge| relations.class_for(constraints, launch, edge));
            if classes != [0; 2] {
                relations.class_of.insert(launch.clone(), classes);
            }
        }
        relations
    }

    /// The class of the edge `edge` of the clock `launch`, added if no edge
    /// before it has the same relations.
    fn class_for(
        &mut self,
        constraints: &TimingConstraints,
        launch: &str,
        edge: Transition,
    ) -> usize {
        let row: BTreeMap<String, Relation> = constraints
            .clocks
            .keys()
            .filter_map(|capture| {
                let stated = constraints
                    .interclock_uncertainty
                    .get(&(launch.to_owned(), capture.clone()));
                let relation = Relation {
                    suppressed: constraints
                        .clock_groups
                        .iter()
                        .any(|groups| groups.separates(launch, capture)),
                    margins: [Transition::Rise, Transition::Fall].map(|to| {
                        stated.map_or_else(MinMax::default, |stated| {
                            stated.get(sdc_edge(edge), sdc_edge(to))
                        })
                    }),
                };
                (relation != Relation::default()).then(|| (capture.clone(), relation))
            })
            .collect();
        self.classes
            .iter()
            .position(|known| *known == row)
            .unwrap_or_else(|| {
                self.classes.push(row);
                self.classes.len() - 1
            })
    }

    /// The class of data that the clock edge `launch` launches, or that no
    /// clock does.
    pub(super) fn class(&self, launch: Option<(&str, Transition)>) -> usize {
        launch.map_or(0, |(name, edge)| {
            self.class_of
                .get(name)
                .map_or(0, |classes| classes[edge.index()])
        })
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

    /// The uncertainty in ps stated between the launch of `tag` and the
    /// edge `edge` of `capture` for `analysis`, if one is.
    pub(super) fn margin(
        &self,
        tag: ArrivalTag,
        (capture, edge): (&str, Transition),
        analysis: Analysis,
    ) -> Option<f64> {
        let ArrivalTag::Data { relation, .. } = tag else {
            return None;
        };
        let margin = self.get(relation, capture).margins[edge.index()];
        match analysis {
            Analysis::Max => margin.max,
            Analysis::Min => margin.min,
        }
    }

    /// The uncertainty a check of `tag` against the capture clock edge
    /// `capture` pays under `analysis`: the one stated between the two
    /// clock edges, else `ordinary`.
    pub(super) fn uncertainty(
        &self,
        tag: ArrivalTag,
        capture: (&str, Transition),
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
