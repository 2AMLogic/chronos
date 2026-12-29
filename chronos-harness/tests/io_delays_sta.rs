//! Edge-qualified I/O delays against external OpenSTA 3.1.0 captures.
//! Reproduction commands are in tests/data/opensta/io_delays/README.md.

use std::error::Error;
use std::path::Path;

use chronos::liberty::{parse as parse_library, Library};
use chronos::netlist::{link, parse, Netlist};
use chronos::sdc;
use chronos::sta::{self, Corner, TimingConstraints};
use chronos_harness::corners;
use chronos_harness::opensta::parse_report;
use chronos_harness::report::TimingReport;

type R<T> = Result<T, Box<dyn Error>>;

const DESIGN: &str = include_str!("data/opensta/io_delays/io_delays.v");
const SHARED: &str = include_str!("data/opensta/io_delays/shared.sdc");
const CASES: &[&str] = &[
    "shared",
    "propagated",
    "grouped",
    "uncertain",
    "excepted",
    "rise",
    "fall",
    "replacement",
    "opposite",
];

fn read(file: &str) -> R<String> {
    Ok(std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/data/opensta/io_delays")
            .join(file),
    )?)
}

fn library(path: impl AsRef<Path>) -> R<Library> {
    Ok(Library::from_ast(&parse_library(
        &std::fs::read_to_string(path)?,
    )?)?)
}

fn constraints(netlist: &Netlist<'_>, text: &str) -> R<TimingConstraints> {
    Ok(TimingConstraints::try_from(&sdc::parse(
        text,
        netlist,
        netlist.library,
    )?)?)
}

#[test]
fn repeated_commands_retain_the_delays_opensta_exports() -> R<()> {
    let lib = library(corners::TYPICAL.library_path())?;
    let design = parse(DESIGN)?;
    let netlist = link(&design.modules[0], &lib)?;
    let clocks = "create_clock -name c -period 100\ncreate_clock -name spare -period 100\ncreate_clock -name v -period 100\n";
    let matrix = read("matrix.txt")?;
    let mut names = vec![];
    for case in matrix.split("CASE ").skip(1) {
        let (name, case) = case.split_once('\n').unwrap();
        let (commands, export) = case.split_once("WRITE_SDC\n").unwrap();
        let parse = |text| sdc::parse(&format!("{clocks}{text}"), &netlist, &lib);
        assert_eq!(parse(commands)?, parse(export)?, "{name}");
        names.push(name);
    }
    assert_eq!(
        names,
        [
            "same",
            "same_add",
            "other",
            "other_add",
            "falling",
            "falling_add"
        ]
    );
    Ok(())
}

#[test]
fn paths_references_and_through_slacks_match_the_oracle() -> R<()> {
    let lib = library(corners::TYPICAL.library_path())?;
    let design = parse(DESIGN)?;
    let netlist = link(&design.modules[0], &lib)?;
    for &case in CASES {
        let mut text = SHARED.to_owned();
        if case != "shared" {
            text.push_str(&read(&format!("{case}.sdc"))?);
        }
        let constraints = constraints(&netlist, &text)?;
        let result = sta::analyze(&netlist, &constraints)?;
        let native = TimingReport::from_sta(&netlist.module, &constraints, &result);
        let oracle = parse_report(&read(&format!("{case}.txt"))?)?;
        assert_eq!(native.paths.len(), oracle.paths.len(), "{case}");
        for (path, expected) in native.paths.iter().zip(&oracle.paths) {
            let near = |actual: f64, want: f64| {
                assert!(
                    (actual - want).abs() <= 1e-4,
                    "{case} {:?}: {actual} vs {want}",
                    path.analysis
                )
            };
            assert_eq!(
                (&path.startpoint, &path.endpoint, path.analysis, &path.clock),
                (
                    &expected.startpoint,
                    &expected.endpoint,
                    expected.analysis,
                    &expected.clock
                ),
                "{case}"
            );
            assert_eq!(
                path.points.last().unwrap().transition,
                expected.points.last().unwrap().transition,
                "{case}"
            );
            near(path.arrival_ps, expected.arrival_ps);
            near(path.required_ps, expected.required_ps);
            near(path.slack_ps, expected.slack_ps);
            for (actual, want) in [
                (path.launch_reference, expected.launch_reference),
                (path.capture_reference, expected.capture_reference),
            ] {
                let (actual, want) = (actual.unwrap(), want.unwrap());
                near(actual.edge_ps, want.edge_ps);
                near(actual.latency_ps, want.latency_ps);
                near(actual.input_delay_ps, want.input_delay_ps);
            }
            // Every data path traverses the buffer, so its through-slack
            // must use the same winning launch/capture pair as the endpoint.
            let analysis = match path.analysis {
                chronos_harness::report::Analysis::Min => sta::Analysis::Min,
                chronos_harness::report::Analysis::Max => sta::Analysis::Max,
            };
            let through = result
                .slacks
                .iter()
                .find(|s| s.pin == "u_data/A" && s.analysis == analysis)
                .unwrap();
            near(through.slack, expected.slack_ps);
        }
    }
    Ok(())
}

#[test]
fn shared_port_times_identically_after_write_sdc_and_at_each_corner() -> R<()> {
    let libs = [
        library(corners::FAST.library_path())?,
        library(corners::SLOW.library_path())?,
    ];
    let corners = [Corner::new("fast", &libs[0]), Corner::new("slow", &libs[1])];
    let design = parse(DESIGN)?;
    let top = &design.modules[0];
    let netlist = link(top, &libs[0])?;
    let original = constraints(&netlist, SHARED)?;
    let exported = constraints(&netlist, &read("shared.export.sdc")?)?;
    let multi = sta::analyze_corners(top, &original, &corners)?;
    assert_eq!(multi, sta::analyze_corners(top, &exported, &corners)?);
    let mut standalone = Vec::new();
    for (corner, combined) in corners.iter().zip(&multi.corners) {
        let netlist = link(top, corner.library)?;
        let result = sta::analyze_with_options(&netlist, &original, None, &corner.options)?;
        assert_eq!(result, combined.result);
        standalone.push((corner.name.as_str(), result));
    }
    assert_eq!(multi.merged.rows.len(), 2);
    for row in &multi.merged.rows {
        let (name, slack) = standalone
            .iter()
            .map(|(name, result)| {
                let path = result
                    .paths
                    .iter()
                    .find(|p| p.endpoint == row.endpoint && p.analysis == row.analysis)
                    .unwrap();
                (*name, path.slack)
            })
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .unwrap();
        assert_eq!((row.corner.as_str(), row.slack), (name, slack));
    }
    Ok(())
}
