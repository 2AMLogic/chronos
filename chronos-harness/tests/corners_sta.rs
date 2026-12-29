//! The fixtures at their three corners through `chronos::sta::analyze_corners`,
//! over one timing topology.
//!
//! Each corner's analysis is compared with a standalone
//! `analyze_with_options` run linked to the same corner library, every
//! floating-point field by its bit pattern; the derived corner files are
//! checked against the functions that derive them; and the merged view of
//! `async_reset` is compared with three OpenSTA 3.1.0 reports captured from
//! its corner libraries, within 0.0001 ps, winner included.

use std::error::Error;

use chronos::netlist::link;
use chronos::sta;
use chronos_harness::corners;
use chronos_harness::design;
use chronos_harness::fixtures;
use chronos_harness::opensta::parse_checks;
use chronos_harness::report::{Analysis, CheckKind, MergedReport};

type R<T> = Result<T, Box<dyn Error>>;

/// The last of the four decimals the oracle prints, in ps.
const TOLERANCE: f64 = 1e-4;

fn analysis(analysis: sta::Analysis) -> Analysis {
    match analysis {
        sta::Analysis::Min => Analysis::Min,
        sta::Analysis::Max => Analysis::Max,
    }
}

#[test]
fn the_derived_files_are_what_their_functions_derive() {
    let pipeline = fixtures::by_name("rc_pipeline").unwrap();
    for corner in [&corners::SLOW, &corners::FAST] {
        corners::check_library(corner).unwrap();
        corners::check_spef(corner, pipeline).unwrap();
    }
    // The typical corner is the shared library and the fixture's own file.
    assert_eq!(corners::TYPICAL.library_path(), fixtures::cells());
    assert_eq!(corners::TYPICAL.spef_path(pipeline), pipeline.spef());
}

#[test]
fn every_fixture_times_the_same_at_its_corners_as_a_standalone_run() -> R<()> {
    for fixture in fixtures::ALL {
        design::with_corners(fixture, |design| {
            assert_eq!(design.corners.len(), 3);
            for (corner, loaded) in design.timing.corners.iter().zip(&design.corners) {
                assert_eq!(corner.name, loaded.name);
                let netlist = link(design.module, &loaded.library)?;
                let alone = sta::analyze_with_options(
                    &netlist,
                    &design.constraints,
                    loaded.spef.as_ref(),
                    &loaded.options,
                )?;
                // Every floating-point field by its bit pattern: the debug
                // text of a float is the shortest that reads back as the
                // same bits, and tells -0.0 from 0.0.
                assert_eq!(
                    format!("{:?}", corner.result),
                    format!("{alone:?}"),
                    "{} at {}",
                    fixture.name,
                    corner.name
                );
                assert!(
                    !corner.result.paths.is_empty(),
                    "{} has endpoints",
                    fixture.name
                );
                // The checks of the corner are those of its paths, each kind
                // kept apart: the worst of an analysis is the one reported.
                for path in &corner.result.paths {
                    let worst = corner
                        .checks
                        .iter()
                        .filter(|check| {
                            check.endpoint == path.endpoint && check.analysis == path.analysis
                        })
                        .map(|check| check.slack)
                        .fold(f64::INFINITY, f64::min);
                    assert_eq!(
                        worst, path.slack,
                        "{} {} at {}",
                        path.endpoint, path.analysis, corner.name
                    );
                }
            }
            Ok(())
        })?;
    }
    Ok(())
}

#[test]
fn each_corner_changes_the_timing_and_each_change_reaches_the_result() -> R<()> {
    // The pin capacitances: the slow corner loads n1 of inv_chain with
    // 2.2 fF of pin beside its 4 fF of wire, the fast corner with 1.8 fF.
    design::with_corners(&fixtures::ALL[0], |design| {
        let cap = |corner: usize| {
            let result = &design.timing.corners[corner].result;
            result
                .loads
                .iter()
                .find(|load| load.name == "n1")
                .unwrap()
                .cap_ff
        };
        assert_eq!((cap(0), cap(1), cap(2)), (6.0, 6.2, 5.8));
        // The tables: the latest path to out1 is the slow corner's and the
        // earliest the fast corner's.
        let rows = &design.timing.merged.rows;
        assert_eq!(rows.len(), 2);
        assert_eq!(
            (rows[0].check, rows[0].analysis, rows[0].corner.as_str()),
            (sta::CheckKind::Output, sta::Analysis::Min, "fast")
        );
        assert_eq!(
            (rows[1].check, rows[1].analysis, rows[1].corner.as_str()),
            (sta::CheckKind::Output, sta::Analysis::Max, "slow")
        );
        assert!(rows[1].slack < rows[0].slack);
        Ok(())
    })?;

    // The parasitics: rc_pipeline reads another SPEF file at each corner,
    // and its clock wire, the slowest of the three in the slow corner,
    // delays the capture of ff2 the most.
    design::with_corners(fixtures::by_name("rc_pipeline").unwrap(), |design| {
        let cap = |corner: usize| {
            design.timing.corners[corner]
                .result
                .loads
                .iter()
                .find(|load| load.name == "ck")
                .unwrap()
                .cap_ff
        };
        // 4.5 fF of extracted capacitance and 3.0 fF of pin capacitance at
        // the typical corner, both scaled with the corner.
        assert_eq!((cap(0), cap(1), cap(2)), (7.5, 8.25, 6.75));
        let capture = |corner: usize| {
            design.timing.corners[corner]
                .result
                .paths
                .iter()
                .find(|path| path.endpoint == "ff2/D" && path.analysis == sta::Analysis::Max)
                .unwrap()
                .capture_points
                .last()
                .unwrap()
                .arrival
        };
        assert!(capture(1) > capture(0) && capture(0) > capture(2));
        Ok(())
    })?;

    // Everywhere, both derived corners win a check of their own.
    for fixture in fixtures::ALL {
        design::with_corners(fixture, |design| {
            let winners: std::collections::BTreeSet<&str> = design
                .timing
                .merged
                .rows
                .iter()
                .map(|row| row.corner.as_str())
                .collect();
            assert!(winners.contains("slow"), "{}: {winners:?}", fixture.name);
            assert!(winners.contains("fast"), "{}: {winners:?}", fixture.name);
            Ok(())
        })?;
    }
    Ok(())
}

#[test]
fn a_corner_is_timed_at_the_slew_thresholds_of_its_library() -> R<()> {
    // Two libraries that differ in their slew thresholds alone, at a wire
    // model that reads them: the corner that fails ff2/D most is the one
    // with the 10-90 % library, though its name sorts last. Under one set of
    // thresholds the two would tie and the name that sorts first would win.
    design::with_corners(fixtures::by_name("rc_pipeline").unwrap(), |design| {
        let typical = &design.corners[0];
        let mut wide = typical.library.clone();
        let thresholds = &mut wide.slew_thresholds;
        (thresholds.lower_rise, thresholds.upper_rise) = (10.0, 90.0);
        (thresholds.lower_fall, thresholds.upper_fall) = (10.0, 90.0);
        let corners = [("a20_80", &typical.library), ("z10_90", &wide)].map(|(name, library)| {
            let mut corner = sta::Corner::new(name, library);
            corner.spef = typical.spef.as_ref();
            corner.options.wire_model = sta::WireModel::TwoMoment;
            corner
        });
        let timing = sta::analyze_corners(design.module, &design.constraints, &corners)?;
        let row = timing
            .merged
            .rows
            .iter()
            .find(|row| row.endpoint == "ff2/D" && row.check == sta::CheckKind::Setup)
            .unwrap();
        assert_eq!(row.corner, "z10_90");
        Ok(())
    })?;
    Ok(())
}

#[test]
fn the_corners_share_one_topology_and_must_agree_on_the_arcs_they_time() -> R<()> {
    // A corner that leaves the clear and preset arcs out where the first
    // corner times them would give the graph another topology.
    design::with_corners(fixtures::by_name("async_reset").unwrap(), |design| {
        let mut corners = design.corners.clone();
        corners[1].options.clear_preset_arcs = false;
        let corners: Vec<sta::Corner<'_>> = corners.iter().map(|corner| corner.corner()).collect();
        let error = sta::analyze_corners(design.module, &design.constraints, &corners).unwrap_err();
        assert_eq!(
            error,
            sta::CornerError::GraphOptions {
                corner: "slow".to_owned()
            }
        );

        // A corner whose cell states the clear arc as a preset arc is refused
        // by the corner and the cell.
        let mut corners = design.corners.clone();
        let source = corners::SLOW.library_text()?;
        corners[1].library = chronos::liberty::Library::from_ast(&chronos::liberty::parse(
            &source.replace("timing_type : clear;", "timing_type : preset;"),
        )?)?;
        let corners: Vec<sta::Corner<'_>> = corners.iter().map(|corner| corner.corner()).collect();
        let error = sta::analyze_corners(design.module, &design.constraints, &corners).unwrap_err();
        assert_eq!(
            error,
            sta::CornerError::Topology {
                corner: "slow".to_owned(),
                error: chronos::graph::TopologyError::Arc {
                    cell: "DFFRN".to_owned(),
                    pin: "Q".to_owned(),
                    arc: 1,
                }
            },
        );
        Ok(())
    })?;
    Ok(())
}

#[test]
fn the_merged_view_of_async_reset_agrees_with_three_opensta_reports() -> R<()> {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/opensta/corners");
    let text = |corner: &str| -> R<String> {
        Ok(std::fs::read_to_string(
            dir.join(format!("async_reset.{corner}.txt")),
        )?)
    };
    // The typical corner is the fixture's own capture, byte for byte.
    assert_eq!(
        text("typical")?,
        std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/data/opensta/async_reset.txt")
        )?
    );
    // The captures in the order of the corners of the corpus.
    const CAPTURES: [&str; 3] = ["typical", "slow", "fast"];
    let mut oracle = Vec::new();
    for corner in CAPTURES {
        oracle.push(parse_checks(&text(corner)?)?);
    }

    design::with_corners(fixtures::by_name("async_reset").unwrap(), |design| {
        let report = MergedReport::from_sta("async_reset", &design.timing, usize::MAX);
        assert!(!report.truncated);
        assert_eq!(report.endpoint_count, 4, "dout, ff1/D, ff1/RN and ff2/D");
        assert_eq!(report.rows.len(), 8);
        // Every row: each corner's own check agrees with its capture, the
        // merged slack is the least the captures state, and the corner that
        // gives it is the winner wherever the captures tell the corners
        // apart.
        for row in &report.rows {
            let at = |checks: &[chronos_harness::opensta::OracleCheck]| {
                checks
                    .iter()
                    .find(|check| {
                        check.endpoint == row.endpoint
                            && check.check == row.check
                            && check.analysis == row.analysis
                    })
                    .unwrap_or_else(|| {
                        panic!(
                            "{} {} {} in a capture",
                            row.endpoint, row.check, row.analysis
                        )
                    })
                    .slack_ps
            };
            let slacks: Vec<f64> = oracle.iter().map(|checks| at(checks)).collect();
            for (corner, slack) in design.timing.corners.iter().zip(&slacks) {
                let check = corner
                    .checks
                    .iter()
                    .find(|check| {
                        check.endpoint == row.endpoint
                            && CheckKind::from(check.check) == row.check
                            && analysis(check.analysis) == row.analysis
                    })
                    .unwrap();
                assert!(
                    (check.slack - slack).abs() <= TOLERANCE,
                    "{} {} {} at {}: {} against {}",
                    row.endpoint,
                    row.check,
                    row.analysis,
                    corner.name,
                    check.slack,
                    slack
                );
            }
            let (index, least) = slacks
                .iter()
                .enumerate()
                .min_by(|(_, a), (_, b)| a.total_cmp(b))
                .map(|(index, slack)| (index, *slack))
                .unwrap();
            assert!(
                (least - row.slack_ps).abs() <= TOLERANCE,
                "{} {} {}: {} against {}",
                row.endpoint,
                row.check,
                row.analysis,
                least,
                row.slack_ps
            );
            assert_eq!(
                slacks
                    .iter()
                    .filter(|slack| **slack - least <= TOLERANCE)
                    .count(),
                1,
                "ambiguous oracle winner for {} {} {}",
                row.endpoint,
                row.check,
                row.analysis
            );
            assert_eq!(
                CAPTURES[index], row.corner,
                "{} {}",
                row.endpoint, row.check
            );
        }

        // Setup and hold at ff1/D fail most at different corners.
        let winner = |check: CheckKind| {
            report
                .rows
                .iter()
                .find(|row| row.endpoint == "ff1/D" && row.check == check)
                .unwrap()
                .corner
                .clone()
        };
        assert_eq!(winner(CheckKind::Setup), "fast");
        assert_eq!(winner(CheckKind::Hold), "slow");
        // The four kinds of check at ff1 are kept apart, two under each
        // analysis, where the oracle reports them in two path groups.
        let at_ff1: Vec<(CheckKind, Analysis)> = report
            .rows
            .iter()
            .filter(|row| row.endpoint.starts_with("ff1/"))
            .map(|row| (row.check, row.analysis))
            .collect();
        assert_eq!(
            at_ff1,
            [
                (CheckKind::Setup, Analysis::Max),
                (CheckKind::Hold, Analysis::Min),
                (CheckKind::Recovery, Analysis::Max),
                (CheckKind::Removal, Analysis::Min),
            ]
        );
        Ok(())
    })?;
    Ok(())
}

#[test]
fn the_checks_of_a_capture_keep_full_pins_whatever_the_clock_is_named() -> R<()> {
    let text = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/data/opensta/corners/async_reset.typical.txt"),
    )?;
    let checks = parse_checks(&text)?;
    assert_eq!(checks.len(), 8);

    let renamed = parse_checks(&text.replace("clk", "recovery_clk"))?;
    let kinds = |checks: &[chronos_harness::opensta::OracleCheck]| {
        checks.iter().map(|check| check.check).collect::<Vec<_>>()
    };
    assert_eq!(kinds(&renamed), kinds(&checks));

    // Two pins of one instance stay apart.
    let two = parse_checks(&text.replace("ff1/RN", "ff1/D2"))?;
    assert!(two.iter().any(|check| check.endpoint == "ff1/D"));
    assert!(two.iter().any(|check| check.endpoint == "ff1/D2"));

    // A capture cut off before its last slack is refused.
    let cut = &text[..text.trim_end().rfind('\n').unwrap()];
    let cut = &cut[..cut
        .rfind("slack")
        .map_or(cut.len(), |at| cut[..at].rfind('\n').unwrap())];
    assert!(parse_checks(cut).is_err());
    Ok(())
}
