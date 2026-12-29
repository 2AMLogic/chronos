//! Zero-dependency WASI WebAssembly runner for `chronos` static timing analysis.
//!
//! Reads a section-delimited request (`===CLOCK_PS===`, `===LIBERTY===`,
//! `===VERILOG===`, `===SDC===`, `===SPEF===`) from standard
//! input, executes Liberty/Verilog/SDC/SPEF parsing and min/max static timing
//! analysis via `chronos`, and emits deterministic RFC 8259 JSON to standard
//! output using only the Rust standard library.

#![forbid(unsafe_code)]

use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use std::io::{self, Read};
use std::process::ExitCode;

use chronos::graph::{EdgeKind, TimingGraph, VertexId};
use chronos::liberty::{parse as parse_library, Direction, Library, TimingSense};
use chronos::netlist::{link_design, parse as parse_verilog, Design, Module, Netlist, Terminal};
use chronos::sta::{
    analyze_and_build_graph, Adjustment, Analysis, AnalysisOptions, ClockLimits, LimitKind,
    LimitStatus, Path, PathPoint, StaError, TimingConstraints, TimingResult, Transition,
};
use chronos::{sdc, spef};

fn main() -> ExitCode {
    let mut input = String::new();
    if let Err(err) = io::stdin().read_to_string(&mut input) {
        eprintln!("[stdin] failed to read request: {err}");
        return ExitCode::FAILURE;
    }
    match run_sta_json(&input) {
        Ok(json) => {
            println!("{json}");
            ExitCode::SUCCESS
        }
        Err(err) => {
            eprintln!("{err}");
            ExitCode::FAILURE
        }
    }
}

#[derive(Debug, Default)]
struct Request {
    clock_ps: Option<f64>,
    liberty: String,
    verilog: String,
    sdc: String,
    spef: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Section {
    None,
    ClockPs,
    Liberty,
    Verilog,
    Sdc,
    Spef,
}

fn parse_request(input: &str) -> Result<Request, String> {
    let mut req = Request::default();
    let mut clock_raw = String::new();
    let mut section = Section::None;

    for raw_line in input.split('\n') {
        let trimmed = raw_line.strip_suffix('\r').unwrap_or(raw_line);
        match trimmed {
            "===CLOCK_PS===" => {
                section = Section::ClockPs;
                continue;
            }
            "===LIBERTY===" => {
                section = Section::Liberty;
                continue;
            }
            "===VERILOG===" => {
                section = Section::Verilog;
                continue;
            }
            "===SDC===" => {
                section = Section::Sdc;
                continue;
            }
            "===SPEF===" => {
                section = Section::Spef;
                continue;
            }
            _ => {}
        }

        let target = match section {
            Section::None => continue,
            Section::ClockPs => &mut clock_raw,
            Section::Liberty => &mut req.liberty,
            Section::Verilog => &mut req.verilog,
            Section::Sdc => &mut req.sdc,
            Section::Spef => &mut req.spef,
        };
        if !target.is_empty() {
            target.push('\n');
        }
        target.push_str(trimmed);
    }

    let clock_trimmed = clock_raw.trim();
    if !clock_trimmed.is_empty() {
        let period: f64 = clock_trimmed
            .parse()
            .map_err(|_| format!("[clock] invalid clock period {clock_trimmed:?}; expected ps"))?;
        if !period.is_finite() || period <= 0.0 {
            return Err(format!(
                "[clock] clock period must be finite and positive, got {clock_trimmed}"
            ));
        }
        req.clock_ps = Some(period);
    }

    if req.liberty.trim().is_empty() {
        return Err("[liberty] missing ===LIBERTY=== section".to_owned());
    }
    if req.verilog.trim().is_empty() {
        return Err("[verilog] missing ===VERILOG=== section".to_owned());
    }

    Ok(req)
}

fn select_top_module<'s, 'a>(design: &'s Design<'a>) -> Result<&'s Module<'a>, String> {
    if design.modules.len() <= 1 {
        return design
            .modules
            .first()
            .ok_or_else(|| "[verilog] netlist contains no module".to_owned());
    }
    let module_names: HashSet<&str> = design.modules.iter().map(|m| m.name).collect();
    let mut instantiated: HashSet<&str> = HashSet::new();
    for m in &design.modules {
        for inst in &m.instances {
            if module_names.contains(inst.cell) {
                instantiated.insert(inst.cell);
            }
        }
    }
    Ok(design
        .modules
        .iter()
        .find(|m| !instantiated.contains(m.name))
        .unwrap_or(&design.modules[0]))
}

fn terminal_cell_type<'a>(netlist: &'a Netlist<'_>, terminal: Terminal) -> &'a str {
    match terminal {
        Terminal::Port(net) => match netlist.nets[net.0].port {
            Some(Direction::Input) => "INPUT",
            Some(Direction::Output) => "OUTPUT",
            Some(Direction::Inout) => "INOUT",
            _ => "PORT",
        },
        Terminal::Pin { instance, .. } => &netlist.instances[instance].cell.name,
    }
}

fn terminal_instance_name<'a>(netlist: &'a Netlist<'_>, terminal: Terminal) -> Option<&'a str> {
    match terminal {
        Terminal::Port(_) => None,
        Terminal::Pin { instance, .. } => Some(&netlist.instances[instance].name),
    }
}

fn terminal_short_pin<'a>(netlist: &'a Netlist<'_>, terminal: Terminal) -> &'a str {
    match terminal {
        Terminal::Port(net) => &netlist.nets[net.0].name,
        Terminal::Pin { instance, pin } => &netlist.instances[instance].pins[pin].pin.name,
    }
}

fn direction_name(dir: Direction) -> &'static str {
    match dir {
        Direction::Input => "input",
        Direction::Output => "output",
        Direction::Inout => "inout",
        Direction::Internal => "internal",
    }
}

fn sense_name(sense: TimingSense) -> &'static str {
    match sense {
        TimingSense::PositiveUnate => "positive_unate",
        TimingSense::NegativeUnate => "negative_unate",
        TimingSense::NonUnate => "non_unate",
    }
}

struct GraphCtx<'a, 'lib> {
    netlist: &'a Netlist<'lib>,
    graph: &'a TimingGraph<'lib>,
    vertex_by_pin: &'a HashMap<String, usize>,
}

fn find_edge_between(graph: &TimingGraph<'_>, u: usize, v: usize) -> Option<usize> {
    graph.vertices[u]
        .fanout
        .iter()
        .copied()
        .find(|&eid| graph.edges[eid.0].to == VertexId(v))
        .map(|eid| eid.0)
}

fn launch_split_index(
    path: &Path,
    graph: &TimingGraph<'_>,
    netlist: &Netlist<'_>,
    vertex_by_pin: &HashMap<String, usize>,
) -> Option<usize> {
    // If startpoint names an instance, find its clock pin in `path.points`.
    netlist.instance(&path.startpoint)?;
    path.points.iter().position(|pt| {
        vertex_by_pin.get(&pt.pin).is_some_and(|&vid| {
            graph.vertices[vid].clock
                && terminal_instance_name(netlist, graph.vertices[vid].terminal)
                    == Some(path.startpoint.as_str())
        })
    })
}

struct EnrichedStage {
    pin: String,
    vertex_id: Option<usize>,
    instance: Option<String>,
    cell_type: String,
    short_pin: String,
    transition: Transition,
    segment: &'static str,
    net_name: Option<String>,
    wire_delay_ps: f64,
    cell_delay_ps: f64,
    derate: Option<f64>,
    /// Ideal clock network latency: neither a wire nor a cell delays it.
    clock_latency_ps: f64,
    slew_ps: f64,
    cap_ff: Option<f64>,
    fanout: Option<u32>,
    arrival_ps: f64,
    required_ps: Option<f64>,
    slack_ps: Option<f64>,
}

struct TraceSpec {
    analysis: Analysis,
    path_slack: Option<f64>,
    launch_clock_idx: Option<usize>,
    is_capture: bool,
}

fn enrich_points(
    points: &[PathPoint],
    spec: TraceSpec,
    ctx: &GraphCtx<'_, '_>,
) -> (Vec<EnrichedStage>, f64, f64) {
    let netlist = ctx.netlist;
    let graph = ctx.graph;
    let vertex_by_pin = ctx.vertex_by_pin;
    let analysis = spec.analysis;
    let path_slack = spec.path_slack;
    let launch_clock_idx = spec.launch_clock_idx;
    let is_capture = spec.is_capture;
    let mut stages = Vec::with_capacity(points.len());
    let mut total_wire_ps = 0.0_f64;
    let mut total_cell_ps = 0.0_f64;

    for (idx, pt) in points.iter().enumerate() {
        let vid = vertex_by_pin.get(&pt.pin).copied();
        let (instance, cell_type, short_pin) = match vid {
            Some(v) => {
                let term = graph.vertices[v].terminal;
                (
                    terminal_instance_name(netlist, term).map(str::to_owned),
                    terminal_cell_type(netlist, term).to_owned(),
                    terminal_short_pin(netlist, term).to_owned(),
                )
            }
            None => (None, "UNKNOWN".to_owned(), pt.pin.clone()),
        };

        let mut wire_delay_ps = 0.0;
        let mut cell_delay_ps = 0.0;
        let mut net_name = None;

        if idx > 0 {
            let prev_vid = vertex_by_pin.get(&points[idx - 1].pin).copied();
            if let (Some(u), Some(v)) = (prev_vid, vid) {
                if let Some(eid) = find_edge_between(graph, u, v) {
                    match graph.edges[eid].kind {
                        EdgeKind::Net(nid) => {
                            wire_delay_ps = pt.delay - pt.clock_latency;
                            net_name = Some(netlist.nets[nid.0].name.clone());
                        }
                        EdgeKind::Arc { .. } => {
                            cell_delay_ps = pt.delay - pt.clock_latency;
                        }
                    }
                } else {
                    cell_delay_ps = pt.delay - pt.clock_latency;
                }
            }
        } else if let Some(v) = vid {
            if let Terminal::Port(nid) = graph.vertices[v].terminal {
                net_name = Some(netlist.nets[nid.0].name.clone());
            }
        }

        total_wire_ps += wire_delay_ps;
        total_cell_ps += cell_delay_ps;

        let segment = if is_capture {
            "clock_capture"
        } else if let Some(split) = launch_clock_idx {
            if idx <= split {
                "clock_launch"
            } else {
                "data"
            }
        } else {
            "data"
        };

        let required_ps = path_slack.map(|slack| match analysis {
            Analysis::Max => pt.arrival + slack,
            Analysis::Min => pt.arrival - slack,
        });

        stages.push(EnrichedStage {
            pin: pt.pin.clone(),
            vertex_id: vid,
            instance,
            cell_type,
            short_pin,
            transition: pt.transition,
            segment,
            net_name,
            wire_delay_ps,
            cell_delay_ps,
            derate: pt.derate,
            clock_latency_ps: pt.clock_latency,
            slew_ps: pt.slew,
            cap_ff: pt.cap,
            fanout: pt.fanout,
            arrival_ps: pt.arrival,
            required_ps,
            slack_ps: path_slack,
        });
    }

    (stages, total_wire_ps, total_cell_ps)
}

fn min_opt(slot: &mut Option<f64>, val: f64) {
    *slot = Some(match *slot {
        Some(prev) => prev.min(val),
        None => val,
    });
}

fn max_opt(slot: &mut Option<f64>, val: f64) {
    *slot = Some(match *slot {
        Some(prev) => prev.max(val),
        None => val,
    });
}

pub fn run_sta_json(stdin_text: &str) -> Result<String, String> {
    let req = parse_request(stdin_text)?;

    let lib_ast = parse_library(&req.liberty).map_err(|e| format!("[liberty] {e}"))?;
    let library = Library::from_ast(&lib_ast).map_err(|e| format!("[liberty] {e}"))?;

    let design = parse_verilog(&req.verilog).map_err(|e| format!("[verilog] {e}"))?;
    let module = select_top_module(&design)?;
    let netlist =
        link_design(&design, Some(module.name), &library).map_err(|e| format!("[link] {e}"))?;

    let sdc_parsed = sdc::parse(&req.sdc, &netlist, &library).map_err(|e| format!("[sdc] {e}"))?;
    let mut constraints =
        TimingConstraints::try_from(&sdc_parsed).map_err(|e| format!("[sdc] {e}"))?;

    if let Some(clock_ps) = req.clock_ps {
        for clock in constraints.clocks.values_mut() {
            if clock.period > 0.0 {
                let ratio = clock_ps / clock.period;
                for edge in &mut clock.waveform {
                    *edge *= ratio;
                }
            }
            clock.period = clock_ps;
        }
    }

    let parsed_spef = if req.spef.trim().is_empty() {
        None
    } else {
        Some(spef::parse(&req.spef).map_err(|e| format!("[spef] {e}"))?)
    };

    let (timing, graph) = analyze_and_build_graph(
        &netlist,
        &constraints,
        parsed_spef.as_ref(),
        &AnalysisOptions::default(),
    )
    .map_err(|e| match e {
        StaError::Graph(error) => format!("[graph] {error}"),
        _ => format!("[sta] {e}"),
    })?;

    Ok(format_response(
        &library,
        &netlist,
        &graph,
        &constraints,
        parsed_spef.as_ref(),
        &timing,
    ))
}

fn format_response(
    library: &Library,
    netlist: &Netlist<'_>,
    graph: &TimingGraph<'_>,
    constraints: &TimingConstraints,
    spef: Option<&spef::Spef>,
    timing: &TimingResult,
) -> String {
    let mut vertex_by_pin: HashMap<String, usize> = HashMap::with_capacity(graph.vertices.len());
    for (idx, vertex) in graph.vertices.iter().enumerate() {
        vertex_by_pin.insert(netlist.report_name(vertex.terminal), idx);
    }

    // Deduplicate paths to worst-slack per (endpoint, analysis) and sort worst slack first.
    let mut paths: Vec<Path> = timing.paths.clone();
    paths.sort_by(|a, b| {
        a.endpoint
            .cmp(&b.endpoint)
            .then(a.analysis.cmp(&b.analysis))
            .then_with(|| a.slack.total_cmp(&b.slack))
            .then_with(|| a.clock.cmp(&b.clock))
    });
    paths.dedup_by(|a, b| a.endpoint == b.endpoint && a.analysis == b.analysis);

    // Sort all reported endpoint paths by slack ascending (preferring Max on exact tie).
    paths.sort_by(|a, b| {
        a.slack
            .total_cmp(&b.slack)
            .then_with(|| b.analysis.cmp(&a.analysis))
            .then_with(|| a.endpoint.cmp(&b.endpoint))
    });

    let mut wns_setup = 0.0_f64;
    let mut tns_setup = 0.0_f64;
    let mut worst_setup_slack: Option<f64> = None;
    let mut setup_count = 0usize;

    let mut wns_hold = 0.0_f64;
    let mut tns_hold = 0.0_f64;
    let mut worst_hold_slack: Option<f64> = None;
    let mut hold_count = 0usize;
    let mut violating_count = 0usize;

    for p in &paths {
        if p.slack < 0.0 {
            violating_count += 1;
        }
        match p.analysis {
            Analysis::Max => {
                setup_count += 1;
                min_opt(&mut worst_setup_slack, p.slack);
                if p.slack < 0.0 {
                    wns_setup = wns_setup.min(p.slack);
                    tns_setup += p.slack;
                }
            }
            Analysis::Min => {
                hold_count += 1;
                min_opt(&mut worst_hold_slack, p.slack);
                if p.slack < 0.0 {
                    wns_hold = wns_hold.min(p.slack);
                    tns_hold += p.slack;
                }
            }
        }
    }

    let wns_ps = wns_setup.min(wns_hold);
    let tns_ps = tns_setup + tns_hold;
    // Pulse width and period limits count with or without a timed path. A
    // known violation comes before a limit that was not checked.
    let limits = timing.clock_limits.status();
    let status = if wns_ps < 0.0 || limits == LimitStatus::Violated {
        "VIOLATED"
    } else if limits == LimitStatus::Unchecked {
        "UNCHECKED"
    } else if paths.is_empty() && limits == LimitStatus::NoLimits {
        "UNCONSTRAINED"
    } else {
        "MET"
    };

    // Critical path is paths[0] (overall worst slack; or worst setup path if preferred).
    let critical = paths.first();

    // Annotate graph vertices and edges with worst slack, arrivals, slews, and critical flags.
    let v_len = graph.vertices.len();
    let e_len = graph.edges.len();
    let mut v_worst_slack: Vec<Option<f64>> = vec![None; v_len];
    let mut v_worst_setup: Vec<Option<f64>> = vec![None; v_len];
    let mut v_worst_hold: Vec<Option<f64>> = vec![None; v_len];
    let mut v_arrival_max: Vec<Option<f64>> = vec![None; v_len];
    let mut v_slew_max: Vec<Option<f64>> = vec![None; v_len];
    let mut v_on_crit = vec![false; v_len];
    let mut v_on_capt = vec![false; v_len];

    let mut e_worst_slack: Vec<Option<f64>> = vec![None; e_len];
    let mut e_delay_max: Vec<Option<f64>> = vec![None; e_len];
    let mut e_on_crit = vec![false; e_len];
    let mut e_on_capt = vec![false; e_len];

    for (p_idx, p) in paths.iter().enumerate() {
        let is_crit = p_idx == 0;
        for (i, pt) in p.points.iter().enumerate() {
            if let Some(&vid) = vertex_by_pin.get(&pt.pin) {
                min_opt(&mut v_worst_slack[vid], p.slack);
                match p.analysis {
                    Analysis::Max => {
                        min_opt(&mut v_worst_setup[vid], p.slack);
                        max_opt(&mut v_arrival_max[vid], pt.arrival);
                        max_opt(&mut v_slew_max[vid], pt.slew);
                    }
                    Analysis::Min => {
                        min_opt(&mut v_worst_hold[vid], p.slack);
                    }
                }
                if is_crit {
                    v_on_crit[vid] = true;
                }
                if i > 0 {
                    if let Some(&prev_vid) = vertex_by_pin.get(&p.points[i - 1].pin) {
                        if let Some(eid) = find_edge_between(graph, prev_vid, vid) {
                            min_opt(&mut e_worst_slack[eid], p.slack);
                            if p.analysis == Analysis::Max || e_delay_max[eid].is_none() {
                                max_opt(&mut e_delay_max[eid], pt.delay - pt.clock_latency);
                            }
                            if is_crit {
                                e_on_crit[eid] = true;
                            }
                        }
                    }
                }
            }
        }
        for (i, pt) in p.capture_points.iter().enumerate() {
            if let Some(&vid) = vertex_by_pin.get(&pt.pin) {
                if is_crit {
                    v_on_capt[vid] = true;
                }
                if i > 0 {
                    if let Some(&prev_vid) = vertex_by_pin.get(&p.capture_points[i - 1].pin) {
                        if let Some(eid) = find_edge_between(graph, prev_vid, vid) {
                            if e_delay_max[eid].is_none() {
                                max_opt(&mut e_delay_max[eid], pt.delay - pt.clock_latency);
                            }
                            if is_crit {
                                e_on_capt[eid] = true;
                            }
                        }
                    }
                }
            }
        }
    }

    let ctx = GraphCtx {
        netlist,
        graph,
        vertex_by_pin: &vertex_by_pin,
    };

    // Split and stage each path once; the summary and `paths` array both read this.
    let staged: Vec<(Vec<EnrichedStage>, f64, f64, f64)> = paths
        .iter()
        .map(|p| {
            let split = launch_split_index(p, graph, netlist, &vertex_by_pin);
            let launch_time = match split {
                Some(s) => p.points[s].arrival,
                None => p.points.first().map_or(0.0, |pt| pt.arrival),
            };
            let (stages, total_wire, total_cell) = enrich_points(
                &p.points,
                TraceSpec {
                    analysis: p.analysis,
                    path_slack: Some(p.slack),
                    launch_clock_idx: split,
                    is_capture: false,
                },
                &ctx,
            );
            (stages, total_wire, total_cell, launch_time)
        })
        .collect();

    // Critical path summary: its delays count the `data` stages only.
    let crit_staged = staged.first();
    let crit_data_delay = critical
        .zip(crit_staged)
        .map(|(cp, (.., launch_time))| cp.arrival - launch_time);
    let data_sum = |delay: fn(&EnrichedStage) -> f64| {
        crit_staged.map(|(stages, ..)| {
            stages
                .iter()
                .filter(|s| s.segment == "data")
                .map(delay)
                .sum::<f64>()
        })
    };

    let topological_levels = graph
        .vertices
        .iter()
        .map(|v| v.level)
        .max()
        .map_or(0, |m| m + 1);
    let port_count = netlist.nets.iter().filter(|n| n.port.is_some()).count();
    let spef_net_count = spef.map_or(0, |s| s.nets.len());
    let has_spef = spef_net_count > 0;

    let first_clock = constraints.clocks.iter().next();

    let spef_net_names: HashSet<&str> = spef
        .map(|s| s.nets.iter().map(|n| n.name.as_str()).collect())
        .unwrap_or_default();

    // Emit JSON manually using pure std.
    let mut j = JsonWriter::new();
    j.begin_obj();

    j.field_str("design", &netlist.module);
    j.field_str("library", &library.name);
    j.field_str("status", status);
    j.field_bool("has_spef", has_spef);
    j.field_usize("spef_net_count", spef_net_count);

    j.key("summary");
    j.begin_obj();
    j.field_opt_str("clock_name", first_clock.map(|(name, _)| name.as_str()));
    j.field_opt_f64("clock_period_ps", first_clock.map(|(_, c)| c.period));
    j.field_bool(
        "clock_propagated",
        first_clock
            .is_some_and(|(_, c)| c.propagation == chronos::sta::ClockPropagation::Propagated),
    );
    j.field_f64("wns_ps", wns_ps);
    write_clock_limits(&mut j, &timing.clock_limits);
    j.field_f64("tns_ps", tns_ps);
    j.field_f64("wns_setup_ps", wns_setup);
    j.field_f64("tns_setup_ps", tns_setup);
    j.field_opt_f64("worst_setup_slack_ps", worst_setup_slack);
    j.field_f64("wns_hold_ps", wns_hold);
    j.field_f64("tns_hold_ps", tns_hold);
    j.field_opt_f64("worst_hold_slack_ps", worst_hold_slack);
    j.field_opt_f64("critical_path_delay_ps", crit_data_delay);
    j.field_opt_f64("critical_arrival_ps", critical.map(|cp| cp.arrival));
    j.field_opt_f64("critical_required_ps", critical.map(|cp| cp.required));
    j.field_opt_f64("critical_wire_delay_ps", data_sum(|s| s.wire_delay_ps));
    j.field_opt_f64("critical_cell_delay_ps", data_sum(|s| s.cell_delay_ps));
    j.field_usize("topological_levels", topological_levels);
    j.field_usize("vertex_count", v_len);
    j.field_usize("edge_count", e_len);
    j.field_usize("cell_count", netlist.instances.len());
    j.field_usize("net_count", netlist.nets.len());
    j.field_usize("port_count", port_count);
    j.field_usize("endpoint_count", paths.len());
    j.field_usize("setup_endpoint_count", setup_count);
    j.field_usize("hold_endpoint_count", hold_count);
    j.field_usize("violating_endpoint_count", violating_count);
    j.end_obj();

    j.key("clocks");
    j.begin_arr();
    for (name, clk) in &constraints.clocks {
        j.begin_obj();
        j.field_str("name", name);
        j.field_f64("period_ps", clk.period);
        j.key("waveform_ps");
        j.begin_arr();
        for &edge in &clk.waveform {
            j.val_f64(edge);
        }
        j.end_arr();
        j.field_bool(
            "propagated",
            clk.propagation == chronos::sta::ClockPropagation::Propagated,
        );
        j.key("sources");
        j.begin_arr();
        for src in &clk.sources {
            j.val_str(src);
        }
        j.end_arr();
        j.end_obj();
    }
    j.end_arr();

    j.field_opt_usize("critical_path_index", (!paths.is_empty()).then_some(0));

    j.key("paths");
    j.begin_arr();
    for (idx, (p, (stages, total_wire, total_cell, launch_time))) in
        paths.iter().zip(&staged).enumerate()
    {
        let (capture_stages, _, _) = enrich_points(
            &p.capture_points,
            TraceSpec {
                analysis: match p.analysis {
                    Analysis::Min => Analysis::Max,
                    Analysis::Max => Analysis::Min,
                },
                path_slack: None,
                launch_clock_idx: None,
                is_capture: true,
            },
            &ctx,
        );

        j.begin_obj();
        j.field_usize("index", idx);
        j.field_str(
            "analysis",
            match p.analysis {
                Analysis::Max => "max",
                Analysis::Min => "min",
            },
        );
        j.field_str("check_type", check_type(p));
        j.field_str("startpoint", &p.startpoint);
        j.field_str("endpoint", &p.endpoint);
        j.field_str("clock", &p.clock);
        j.field_str("status", if p.slack < 0.0 { "VIOLATED" } else { "MET" });
        j.field_f64("slack_ps", p.slack);
        j.field_f64("arrival_ps", p.arrival);
        j.field_f64("required_ps", p.required);
        j.field_f64("capture_ps", p.capture);
        for (key, reference) in [
            ("launch_reference", p.launch_reference),
            ("capture_reference", p.capture_reference),
        ] {
            if let Some(reference) = reference {
                j.key(key);
                j.begin_obj();
                j.field_f64("edge_ps", reference.edge);
                j.field_f64("latency_ps", reference.latency);
                j.field_f64("input_delay_ps", reference.input_delay);
                j.end_obj();
            }
        }
        j.field_f64("data_delay_ps", p.arrival - launch_time);
        j.field_f64("total_wire_delay_ps", *total_wire);
        j.field_f64("total_cell_delay_ps", *total_cell);
        let total_latency = stages.iter().map(|s| s.clock_latency_ps).sum::<f64>();
        j.field_f64("total_clock_latency_ps", total_latency);

        j.key("adjustments");
        j.begin_arr();
        for adj in &p.adjustments {
            let (kind, label) = match adj {
                Adjustment::MaxDelay(_) => ("max_delay", "max_delay"),
                Adjustment::MinDelay(_) => ("min_delay", "min_delay"),
                Adjustment::OutputDelay(_) => ("output_delay", "output external delay"),
                Adjustment::Setup(_) => ("setup", "library setup time"),
                Adjustment::Hold(_) => ("hold", "library hold time"),
                Adjustment::NonSeqSetup(_) => ("setup", "library non-sequential setup time"),
                Adjustment::NonSeqHold(_) => ("hold", "library non-sequential hold time"),
                Adjustment::Recovery(_) => ("recovery", "library recovery time"),
                Adjustment::Removal(_) => ("removal", "library removal time"),
                Adjustment::GatingSetup(_) => ("gating_setup", "clock gating setup time"),
                Adjustment::GatingHold(_) => ("gating_hold", "clock gating hold time"),
                Adjustment::SetupUncertainty(_) => ("clock_uncertainty", "clock uncertainty"),
                Adjustment::HoldUncertainty(_) => ("clock_uncertainty", "clock uncertainty"),
                Adjustment::SetupReconvergence(_) | Adjustment::HoldReconvergence(_) => {
                    ("clock_reconvergence", "clock reconvergence pessimism")
                }
            };
            j.begin_obj();
            j.field_str("kind", kind);
            j.field_str("label", label);
            j.field_f64("delay_ps", adj.signed());
            let library_check = matches!(kind, "setup" | "hold" | "recovery" | "removal");
            if let Some(factor) = p.check_derate.filter(|_| library_check) {
                j.key("derate");
                j.val_exact_f64(factor);
            }
            j.end_obj();
        }
        j.end_arr();

        j.key("stages");
        j.begin_arr();
        for s in stages {
            write_stage(&mut j, s);
        }
        j.end_arr();

        j.key("capture_stages");
        j.begin_arr();
        for s in &capture_stages {
            write_stage(&mut j, s);
        }
        j.end_arr();

        j.end_obj();
    }
    j.end_arr();

    j.key("graph");
    j.begin_obj();

    j.key("nodes");
    j.begin_arr();
    for (vid, vertex) in graph.vertices.iter().enumerate() {
        let label = netlist.report_name(vertex.terminal);
        let kind = match vertex.terminal {
            Terminal::Port(_) => match vertex.direction {
                Direction::Input => "input_port",
                Direction::Output => "output_port",
                Direction::Inout => "inout_port",
                Direction::Internal => "port",
            },
            Terminal::Pin { .. } => "pin",
        };
        j.begin_obj();
        j.field_usize("id", vid);
        j.field_str("label", &label);
        j.field_str("kind", kind);
        j.field_opt_str("instance", terminal_instance_name(netlist, vertex.terminal));
        j.field_str("cell_type", terminal_cell_type(netlist, vertex.terminal));
        j.field_str("pin", terminal_short_pin(netlist, vertex.terminal));
        j.field_str("direction", direction_name(vertex.direction));
        j.field_usize("level", vertex.level);
        j.field_bool("is_clock", vertex.clock);
        j.field_bool("is_endpoint", vertex.is_end_point());
        j.field_opt_f64("worst_slack_ps", v_worst_slack[vid]);
        j.field_opt_f64("worst_setup_slack_ps", v_worst_setup[vid]);
        j.field_opt_f64("worst_hold_slack_ps", v_worst_hold[vid]);
        j.field_opt_f64("arrival_max_ps", v_arrival_max[vid]);
        j.field_opt_f64("slew_max_ps", v_slew_max[vid]);
        j.field_bool("on_critical_path", v_on_crit[vid]);
        j.field_bool("on_capture_path", v_on_capt[vid]);
        j.end_obj();
    }
    j.end_arr();

    j.key("edges");
    j.begin_arr();
    for (eid, edge) in graph.edges.iter().enumerate() {
        let (kind, net_name, is_spef_net, sense) = match edge.kind {
            EdgeKind::Net(nid) => {
                let n = netlist.nets[nid.0].name.as_str();
                let annotated =
                    spef_net_names.contains(n) || e_delay_max[eid].is_some_and(|d| d > 0.0);
                ("net", Some(n), annotated, None)
            }
            EdgeKind::Arc { sense, .. } => ("arc", None, false, sense.map(sense_name)),
        };
        j.begin_obj();
        j.field_usize("id", eid);
        j.field_usize("from", edge.from.0);
        j.field_usize("to", edge.to.0);
        j.field_str("kind", kind);
        j.field_opt_str("net_name", net_name);
        j.field_bool("has_spef", is_spef_net);
        j.field_opt_str("timing_sense", sense);
        j.field_opt_f64("delay_max_ps", e_delay_max[eid]);
        j.field_opt_f64("worst_slack_ps", e_worst_slack[eid]);
        j.field_bool("on_critical_path", e_on_crit[eid]);
        j.field_bool("on_capture_path", e_on_capt[eid]);
        j.end_obj();
    }
    j.end_arr();

    j.key("checks");
    j.begin_arr();
    let mut seen_check_pairs: HashSet<(usize, usize)> = HashSet::new();
    for (vid, vertex) in graph.vertices.iter().enumerate() {
        for chk in &vertex.checks {
            let pair = (vid, chk.related.0);
            if !seen_check_pairs.insert(pair) {
                continue;
            }
            let pin_label = netlist.report_name(vertex.terminal);
            let clk_label = netlist.report_name(graph.vertices[chk.related.0].terminal);
            j.begin_obj();
            j.field_usize("pin_vertex", vid);
            j.field_usize("clock_vertex", chk.related.0);
            j.field_opt_str("instance", terminal_instance_name(netlist, vertex.terminal));
            j.field_str("cell_type", terminal_cell_type(netlist, vertex.terminal));
            j.field_str("pin", &pin_label);
            j.field_str("clock_pin", &clk_label);
            j.field_opt_f64("setup_slack_ps", v_worst_setup[vid]);
            j.field_opt_f64("hold_slack_ps", v_worst_hold[vid]);
            j.field_bool("on_critical_path", v_on_crit[vid]);
            j.end_obj();
        }
    }
    j.end_arr();

    j.end_obj(); // graph
    j.end_obj(); // root
    j.finish()
}

/// The check a path ends with, as its adjustment names it. A path to an
/// output port, which has no check, keeps the one of its analysis.
fn check_type(path: &Path) -> &'static str {
    match path.adjustments.last() {
        Some(Adjustment::Setup(_) | Adjustment::NonSeqSetup(_)) => "setup",
        Some(Adjustment::Hold(_) | Adjustment::NonSeqHold(_)) => "hold",
        Some(Adjustment::Recovery(_)) => "recovery",
        Some(Adjustment::Removal(_)) => "removal",
        _ => match path.analysis {
            Analysis::Max => "setup",
            Analysis::Min => "hold",
        },
    }
}

fn write_stage(j: &mut JsonWriter, s: &EnrichedStage) {
    j.begin_obj();
    j.field_str("pin", &s.pin);
    j.field_opt_usize("vertex_id", s.vertex_id);
    j.field_opt_str("instance", s.instance.as_deref());
    j.field_str("cell_type", &s.cell_type);
    j.field_str("short_pin", &s.short_pin);
    j.field_str(
        "transition",
        match s.transition {
            Transition::Rise => "rise",
            Transition::Fall => "fall",
        },
    );
    j.field_str("segment", s.segment);
    j.field_opt_str("net_name", s.net_name.as_deref());
    j.field_f64("wire_delay_ps", s.wire_delay_ps);
    j.field_f64("cell_delay_ps", s.cell_delay_ps);
    if let Some(factor) = s.derate {
        j.key("derate");
        j.val_exact_f64(factor);
    }
    j.field_f64("clock_latency_ps", s.clock_latency_ps);
    j.field_f64("slew_ps", s.slew_ps);
    j.field_opt_f64("cap_ff", s.cap_ff);
    j.field_opt_u32("fanout", s.fanout);
    j.field_f64("arrival_ps", s.arrival_ps);
    j.field_opt_f64("required_ps", s.required_ps);
    j.field_opt_f64("slack_ps", s.slack_ps);
    j.end_obj();
}

/// The `clock_limits` object of the summary: whether the design has pulse
/// width or period limits and how they came out, each check, and each limit
/// that was not checked.
fn write_clock_limits(j: &mut JsonWriter, limits: &ClockLimits) {
    let kind = |kind| match kind {
        LimitKind::HighPulse => "high_pulse",
        LimitKind::LowPulse => "low_pulse",
        LimitKind::Period => "period",
    };
    j.key("clock_limits");
    j.begin_obj();
    j.field_str(
        "status",
        match limits.status() {
            LimitStatus::NoLimits => "no_limits",
            LimitStatus::Violated => "violated",
            LimitStatus::Unchecked => "unchecked",
            LimitStatus::Met => "met",
        },
    );
    j.key("checks");
    j.begin_arr();
    for check in &limits.checks {
        j.begin_obj();
        j.field_str("pin", &check.pin);
        j.field_str("clock", &check.clock);
        j.field_str("kind", kind(check.kind));
        j.field_f64("required_ps", check.required);
        j.field_f64("actual_ps", check.actual);
        j.field_f64("slack_ps", check.slack);
        j.end_obj();
    }
    j.end_arr();
    j.key("unchecked");
    j.begin_arr();
    for limit in &limits.unchecked {
        j.begin_obj();
        j.field_str("pin", &limit.pin);
        j.field_opt_str("clock", limit.clock.as_deref());
        j.field_str("kind", kind(limit.kind));
        j.field_str("reason", &limit.reason.to_string());
        j.end_obj();
    }
    j.end_arr();
    j.end_obj();
}

/// Minimal, dependency-free RFC 8259 JSON serializer.
struct JsonWriter {
    buf: String,
    need_comma: Vec<bool>,
    after_key: bool,
}

impl JsonWriter {
    fn new() -> Self {
        Self {
            buf: String::with_capacity(8192),
            need_comma: Vec::new(),
            after_key: false,
        }
    }

    fn pre_value(&mut self) {
        if self.after_key {
            self.after_key = false;
            return;
        }
        if let Some(comma) = self.need_comma.last_mut() {
            if *comma {
                self.buf.push(',');
            } else {
                *comma = true;
            }
        }
    }

    fn begin_obj(&mut self) {
        self.pre_value();
        self.buf.push('{');
        self.need_comma.push(false);
    }

    fn end_obj(&mut self) {
        self.need_comma.pop();
        self.buf.push('}');
    }

    fn begin_arr(&mut self) {
        self.pre_value();
        self.buf.push('[');
        self.need_comma.push(false);
    }

    fn end_arr(&mut self) {
        self.need_comma.pop();
        self.buf.push(']');
    }

    fn key(&mut self, k: &str) {
        if let Some(comma) = self.need_comma.last_mut() {
            if *comma {
                self.buf.push(',');
            } else {
                *comma = true;
            }
        }
        write_escaped_str(&mut self.buf, k);
        self.buf.push(':');
        self.after_key = true;
    }

    fn val_str(&mut self, v: &str) {
        self.pre_value();
        write_escaped_str(&mut self.buf, v);
    }

    fn val_bool(&mut self, v: bool) {
        self.pre_value();
        self.buf.push_str(if v { "true" } else { "false" });
    }

    fn val_null(&mut self) {
        self.pre_value();
        self.buf.push_str("null");
    }

    fn val_usize(&mut self, v: usize) {
        self.pre_value();
        let _ = write!(self.buf, "{v}");
    }

    fn val_u32(&mut self, v: u32) {
        self.pre_value();
        let _ = write!(self.buf, "{v}");
    }

    fn val_f64(&mut self, v: f64) {
        let scaled = v * 1e6;
        let rounded = if scaled.is_finite() {
            scaled.round() / 1e6
        } else {
            v
        };
        self.val_exact_f64(if rounded == 0.0 { 0.0 } else { rounded });
    }

    fn val_exact_f64(&mut self, v: f64) {
        if !v.is_finite() {
            self.val_null();
            return;
        }
        self.pre_value();
        let _ = write!(self.buf, "{v}");
    }

    fn field_str(&mut self, k: &str, v: &str) {
        self.key(k);
        self.val_str(v);
    }

    fn field_opt_str(&mut self, k: &str, v: Option<&str>) {
        self.key(k);
        match v {
            Some(s) => self.val_str(s),
            None => self.val_null(),
        }
    }

    fn field_bool(&mut self, k: &str, v: bool) {
        self.key(k);
        self.val_bool(v);
    }

    fn field_usize(&mut self, k: &str, v: usize) {
        self.key(k);
        self.val_usize(v);
    }

    fn field_opt_usize(&mut self, k: &str, v: Option<usize>) {
        self.key(k);
        match v {
            Some(n) => self.val_usize(n),
            None => self.val_null(),
        }
    }

    fn field_opt_u32(&mut self, k: &str, v: Option<u32>) {
        self.key(k);
        match v {
            Some(n) => self.val_u32(n),
            None => self.val_null(),
        }
    }

    fn field_f64(&mut self, k: &str, v: f64) {
        self.key(k);
        self.val_f64(v);
    }

    fn field_opt_f64(&mut self, k: &str, v: Option<f64>) {
        self.key(k);
        match v {
            Some(n) => self.val_f64(n),
            None => self.val_null(),
        }
    }

    fn finish(self) -> String {
        self.buf
    }
}

fn write_escaped_str(out: &mut String, s: &str) {
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\x08' => out.push_str("\\b"),
            '\x0c' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIBERTY: &str = include_str!("../../fixtures/chronos_test_stdcells.lib");

    fn build_payload(clock_ps: Option<f64>, verilog: &str, sdc: &str, spef: &str) -> String {
        let mut s = String::new();
        s.push_str("===CLOCK_PS===\n");
        if let Some(p) = clock_ps {
            let _ = write!(s, "{p}");
        }
        s.push_str("\n===LIBERTY===\n");
        s.push_str(LIBERTY);
        s.push_str("\n===VERILOG===\n");
        s.push_str(verilog);
        s.push_str("\n===SDC===\n");
        s.push_str(sdc);
        s.push_str("\n===SPEF===\n");
        s.push_str(spef);
        s.push('\n');
        s
    }

    #[test]
    fn the_workbench_reports_the_paths_and_edges_of_the_cut_feedback_loop() {
        let req = build_payload(
            None,
            include_str!("../../chronos-harness/tests/data/opensta/disable_timing/feedback.v"),
            include_str!(
                "../../chronos-harness/tests/data/opensta/disable_timing/feedback.cut.sdc"
            ),
            "",
        );
        let report: serde_json::Value = serde_json::from_str(&run_sta_json(&req).unwrap()).unwrap();
        let paths = report["paths"].as_array().unwrap();
        assert_eq!(paths.len(), 2);
        for analysis in ["min", "max"] {
            assert!(paths.iter().any(|p| p["analysis"] == analysis
                && p["startpoint"] == "b"
                && p["endpoint"] == "y"));
        }
        let graph = &report["graph"];
        let id = |name| {
            &graph["nodes"]
                .as_array()
                .unwrap()
                .iter()
                .find(|node| node["label"] == name)
                .unwrap()["id"]
        };
        let has_arc = |from, to| {
            graph["edges"]
                .as_array()
                .unwrap()
                .iter()
                .any(|e| e["from"] == *id(from) && e["to"] == *id(to))
        };
        assert!(!has_arc("u2/A", "u2/ZN"));
        assert!(has_arc("u2/B", "u2/ZN"));
    }

    #[test]
    fn preset_inv_chain_emits_valid_json_and_matches_golden_wns() {
        let req = build_payload(
            None,
            include_str!("../../fixtures/inv_chain/inv_chain.v"),
            include_str!("../../fixtures/inv_chain/inv_chain.sdc"),
            "",
        );
        let json = run_sta_json(&req).expect("inv_chain STA succeeds");
        serde_json::from_str::<serde_json::Value>(&json).expect("valid RFC 8259 JSON");
        assert!(json.contains("\"design\":\"inv_chain\""), "{json}");
        assert!(json.contains("\"status\":\"VIOLATED\""), "{json}");
        assert!(json.contains("\"wns_ps\":-117.432"), "{json}");

        // Overriding clock period to 230 ps makes inv_chain meet timing!
        let met_req = build_payload(
            Some(230.0),
            include_str!("../../fixtures/inv_chain/inv_chain.v"),
            include_str!("../../fixtures/inv_chain/inv_chain.sdc"),
            "",
        );
        let met_json = run_sta_json(&met_req).expect("inv_chain 230 ps STA succeeds");
        serde_json::from_str::<serde_json::Value>(&met_json).expect("valid RFC 8259 JSON");
        assert!(met_json.contains("\"status\":\"MET\""), "{met_json}");
        assert!(met_json.contains("\"wns_ps\":0"), "{met_json}");
    }

    #[test]
    fn an_unchecked_or_broken_limit_shows_in_the_status() {
        // `A` of the first cell, `INV`.
        let library = LIBERTY.replacen("pin ( A ) {", "pin ( A ) { min_period : 100;", 1);
        assert_ne!(library, LIBERTY);
        let status = |sdc: &str| {
            let request = build_payload(
                Some(230.0),
                include_str!("../../fixtures/inv_chain/inv_chain.v"),
                sdc,
                "",
            )
            .replace(LIBERTY, &library);
            let report: serde_json::Value =
                serde_json::from_str(&run_sta_json(&request).unwrap()).unwrap();
            report["status"].as_str().unwrap().to_owned()
        };
        // The clock of the fixture is virtual: it reaches no pin.
        assert_eq!(
            status(include_str!("../../fixtures/inv_chain/inv_chain.sdc")),
            "UNCHECKED"
        );
        // Limits alone, with no timed path: checked, then broken.
        let limits_only = |period: u32| {
            let request = build_payload(
                None,
                "module top (clk);\n  input clk;\n  wire w;\n  \
                 INV i (.A(clk), .ZN(w));\nendmodule\n",
                &format!(
                    "create_clock -name clk -period {period} [get_ports clk]\nset_input_transition 5 [get_ports clk]\n"
                ),
                "",
            )
            .replace(LIBERTY, &library);
            let report: serde_json::Value =
                serde_json::from_str(&run_sta_json(&request).unwrap()).unwrap();
            assert!(report["paths"].as_array().unwrap().is_empty());
            report["status"].as_str().unwrap().to_owned()
        };
        assert_eq!(limits_only(230), "MET");
        assert_eq!(limits_only(90), "VIOLATED");
    }

    #[test]
    fn io_path_json_separates_latency_from_the_clock_edge_and_port_delay() {
        let request = build_payload(
            None,
            include_str!("../../fixtures/inv_chain/inv_chain.v"),
            include_str!("../../fixtures/inv_chain/clocks/latency_uncertainty.sdc"),
            "",
        );
        let report: serde_json::Value =
            serde_json::from_str(&run_sta_json(&request).unwrap()).unwrap();
        let path = report["paths"]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["analysis"] == "max")
            .unwrap();
        let launch = &path["launch_reference"];
        let capture = &path["capture_reference"];
        assert_eq!(launch["edge_ps"].as_f64(), Some(0.0));
        assert_eq!(launch["latency_ps"].as_f64(), Some(12.0));
        assert_eq!(launch["input_delay_ps"].as_f64(), Some(50.0));
        assert_eq!(capture["edge_ps"].as_f64(), Some(100.0));
        assert_eq!(capture["latency_ps"].as_f64(), Some(9.0));
    }

    #[test]
    fn path_stages_report_the_factor_that_scaled_each_increment() {
        let sdc = format!(
            "{}\nset_timing_derate -early -clock -cell_delay 0.90000001",
            include_str!("../../fixtures/reg_to_reg/derates/late_cell.sdc")
        );
        let request = build_payload(
            None,
            include_str!("../../fixtures/reg_to_reg/reg_to_reg.v"),
            &sdc,
            "",
        );
        let report: serde_json::Value =
            serde_json::from_str(&run_sta_json(&request).unwrap()).unwrap();
        let setup = report["paths"]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["analysis"] == "max" && p["endpoint"] == "ff2/D")
            .unwrap();
        for (trace, pin, factor, delay) in [
            ("stages", "ff1/Q", 1.1, 32.2025),
            ("capture_stages", "ckbuf2/Z", 0.90000001, 23.67),
        ] {
            let stages = setup[trace].as_array().unwrap();
            let stage = stages.iter().find(|s| s["pin"] == pin).unwrap();
            assert_eq!(stage["derate"].as_f64(), Some(factor));
            assert!((stage["cell_delay_ps"].as_f64().unwrap() - delay).abs() < 1e-9);
            assert!(stages[0].get("derate").is_none());
        }
    }

    #[test]
    fn large_finite_derates_produce_valid_json_until_timing_overflows() {
        let report = |factor| {
            let sdc = format!(
                "{}\nset_timing_derate -late -data -cell_delay {factor}",
                include_str!("../../fixtures/reg_to_reg/reg_to_reg.sdc")
            );
            run_sta_json(&build_payload(
                None,
                include_str!("../../fixtures/reg_to_reg/reg_to_reg.v"),
                &sdc,
                "",
            ))
        };
        let valid: serde_json::Value = serde_json::from_str(&report("1e303").unwrap()).unwrap();
        assert!(valid["summary"]["worst_setup_slack_ps"].as_f64().unwrap() < -1e303);
        assert!(report("1e308").unwrap_err().contains("scaled delay"));
    }

    #[test]
    fn ideal_clock_latency_is_not_reported_as_wire_delay() {
        let sdc = include_str!("../../fixtures/reg_to_reg/reg_to_reg.sdc").replace(
            "set_propagated_clock [get_clocks clk]",
            "set_clock_latency 10 [get_clocks clk]",
        );
        let request = build_payload(
            None,
            include_str!("../../fixtures/reg_to_reg/reg_to_reg.v"),
            &sdc,
            "",
        );
        let report: serde_json::Value =
            serde_json::from_str(&run_sta_json(&request).unwrap()).unwrap();
        let path = report["paths"]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["analysis"] == "max" && p["endpoint"] == "ff2/D")
            .unwrap();
        for (stages, pin) in [("stages", "ff1/CK"), ("capture_stages", "ff2/CK")] {
            let stage = path[stages]
                .as_array()
                .unwrap()
                .iter()
                .find(|s| s["pin"] == pin)
                .unwrap();
            assert_eq!(stage["clock_latency_ps"].as_f64(), Some(10.0), "{pin}");
            assert_eq!(stage["wire_delay_ps"].as_f64(), Some(0.0), "{pin}");
            assert_eq!(stage["cell_delay_ps"].as_f64(), Some(0.0), "{pin}");
        }
        assert_eq!(path["total_clock_latency_ps"].as_f64(), Some(10.0));
        assert_eq!(path["total_wire_delay_ps"].as_f64(), Some(0.0));
        let summed = ["total_clock_latency_ps", "total_cell_delay_ps"]
            .iter()
            .map(|key| path[*key].as_f64().unwrap())
            .sum::<f64>();
        assert!((path["arrival_ps"].as_f64().unwrap() - summed).abs() < 1e-6);
        assert_eq!(report["has_spef"], false);
        for edge in report["graph"]["edges"].as_array().unwrap() {
            assert_eq!(edge["has_spef"], false, "{edge}");
        }
    }

    #[test]
    fn preset_comb_mux_adder_emits_valid_json_and_matches_golden_wns() {
        let req = build_payload(
            None,
            include_str!("../../fixtures/comb_mux_adder/comb_mux_adder.v"),
            include_str!("../../fixtures/comb_mux_adder/comb_mux_adder.sdc"),
            "",
        );
        let json = run_sta_json(&req).expect("comb_mux_adder STA succeeds");
        serde_json::from_str::<serde_json::Value>(&json).expect("valid RFC 8259 JSON");
        assert!(json.contains("\"design\":\"comb_mux_adder\""), "{json}");
        assert!(json.contains("\"wns_ps\":-106.2"), "{json}");
        assert!(json.contains("\"tns_ps\":-196.25"), "{json}");
    }

    #[test]
    fn preset_reg_to_reg_emits_valid_json_and_transitions_with_clock_slider() {
        let req = build_payload(
            None,
            include_str!("../../fixtures/reg_to_reg/reg_to_reg.v"),
            include_str!("../../fixtures/reg_to_reg/reg_to_reg.sdc"),
            "",
        );
        let json = run_sta_json(&req).expect("reg_to_reg STA succeeds");
        serde_json::from_str::<serde_json::Value>(&json).expect("valid RFC 8259 JSON");
        assert!(json.contains("\"design\":\"reg_to_reg\""), "{json}");
        assert!(json.contains("\"status\":\"MET\""), "{json}");
        assert!(json.contains("\"worst_setup_slack_ps\":11.6325"), "{json}");

        // Tightening clock to 75 ps causes a setup violation.
        let tight = build_payload(
            Some(75.0),
            include_str!("../../fixtures/reg_to_reg/reg_to_reg.v"),
            include_str!("../../fixtures/reg_to_reg/reg_to_reg.sdc"),
            "",
        );
        let tight_json = run_sta_json(&tight).expect("reg_to_reg 75 ps STA succeeds");
        serde_json::from_str::<serde_json::Value>(&tight_json).expect("valid RFC 8259 JSON");
        assert!(
            tight_json.contains("\"status\":\"VIOLATED\""),
            "{tight_json}"
        );
    }

    #[test]
    fn preset_rc_pipeline_with_spef_emits_elmore_wire_delays() {
        let req = build_payload(
            None,
            include_str!("../../fixtures/rc_pipeline/rc_pipeline.v"),
            include_str!("../../fixtures/rc_pipeline/rc_pipeline.sdc"),
            include_str!("../../fixtures/rc_pipeline/rc_pipeline.spef"),
        );
        let json = run_sta_json(&req).expect("rc_pipeline STA succeeds");
        serde_json::from_str::<serde_json::Value>(&json).expect("valid RFC 8259 JSON");
        assert!(json.contains("\"design\":\"rc_pipeline\""), "{json}");
        assert!(json.contains("\"has_spef\":true"), "{json}");
        assert!(json.contains("\"spef_net_count\":3"), "{json}");
        assert!(json.contains("\"wns_ps\":-8.135"), "{json}");
        assert!(json.contains("\"wire_delay_ps\":7.75"), "{json}");
        assert!(json.contains("\"wire_delay_ps\":7.5"), "{json}");
    }

    #[test]
    fn preset_async_reset_emits_its_reset_checks_and_the_clear_path() {
        let req = build_payload(
            None,
            include_str!("../../fixtures/async_reset/async_reset.v"),
            include_str!("../../fixtures/async_reset/async_reset.sdc"),
            "",
        );
        let json = run_sta_json(&req).expect("async_reset STA succeeds");
        let report: serde_json::Value = serde_json::from_str(&json).expect("valid RFC 8259 JSON");
        assert!(json.contains("\"design\":\"async_reset\""), "{json}");
        assert!(json.contains("\"status\":\"VIOLATED\""), "{json}");
        // The worst path is the one the assertion of rn launches through the
        // clear arc of ff1 to the data pin of ff2.
        assert!(json.contains("\"wns_ps\":-21.95"), "{json}");
        assert!(json.contains("\"tns_ps\":-26.375"), "{json}");
        let worst = &report["paths"][0];
        assert_eq!(
            (
                worst["endpoint"].as_str(),
                worst["analysis"].as_str(),
                worst["startpoint"].as_str(),
                worst["slack_ps"].as_f64(),
            ),
            (Some("ff2/D"), Some("max"), Some("rn"), Some(-21.95)),
            "{worst}"
        );
        let stages = worst["stages"].as_array().unwrap();
        let of = |pin: &str| {
            stages
                .iter()
                .find(|s| s["pin"] == pin)
                .unwrap_or_else(|| panic!("no stage {pin} in {worst}"))
        };
        assert_eq!(
            (
                of("ff1/Q")["instance"].as_str(),
                of("ff1/Q")["cell_type"].as_str(),
                of("ff1/Q")["transition"].as_str(),
                of("ff1/Q")["cell_delay_ps"].as_f64(),
                of("ff1/Q")["segment"].as_str(),
                of("ff1/Q")["arrival_ps"].as_f64(),
            ),
            (
                Some("ff1"),
                Some("DFFRN"),
                Some("fall"),
                Some(23.2),
                Some("data"),
                Some(135.6)
            ),
            "{worst}"
        );
        // The graph carries the clear arc as an edge from the reset pin to
        // the output of ff1, with its delay and the slack of the path.
        let nodes = report["graph"]["nodes"].as_array().unwrap();
        let id_of = |label: &str| {
            nodes
                .iter()
                .find(|n| n["label"] == label)
                .map(|n| n["id"].as_u64().unwrap())
                .unwrap_or_else(|| panic!("no node {label} in {report}"))
        };
        let clear = report["graph"]["edges"]
            .as_array()
            .unwrap()
            .iter()
            .find(|e| {
                e["from"].as_u64() == Some(id_of("ff1/RN"))
                    && e["to"].as_u64() == Some(id_of("ff1/Q"))
            })
            .unwrap_or_else(|| panic!("no edge from ff1/RN to ff1/Q in {report}"));
        assert_eq!(
            (
                clear["kind"].as_str(),
                clear["timing_sense"].as_str(),
                clear["delay_max_ps"].as_f64(),
                clear["worst_slack_ps"].as_f64(),
                clear["on_critical_path"].as_bool(),
            ),
            (
                Some("arc"),
                Some("positive_unate"),
                Some(23.2),
                Some(-21.95),
                Some(true)
            ),
            "{clear}"
        );
        // Each check of the reset pin is reported under its own name.
        assert!(
            json.contains("\"check_type\":\"recovery\"")
                && json.contains("\"label\":\"library recovery time\"")
                && json.contains("\"delay_ps\":-13.0125"),
            "{json}"
        );
        assert!(
            json.contains("\"check_type\":\"removal\"")
                && json.contains("\"label\":\"library removal time\"")
                && json.contains("\"delay_ps\":6.4125"),
            "{json}"
        );
        // The other paths keep the check of their analysis.
        assert!(
            json.contains("\"check_type\":\"setup\"") && json.contains("\"check_type\":\"hold\""),
            "{json}"
        );
    }

    #[test]
    fn delay_bounds_keep_the_endpoint_check_type() {
        let req = build_payload(
            None,
            include_str!("../../fixtures/async_reset/async_reset.v"),
            include_str!("../../fixtures/async_reset/exceptions/delay_reset.sdc"),
            "",
        );
        let report: serde_json::Value = serde_json::from_str(&run_sta_json(&req).unwrap()).unwrap();
        for (check, kind, delay) in [
            ("recovery", "max_delay", 80.0),
            ("removal", "min_delay", 10.0),
        ] {
            let path = report["paths"]
                .as_array()
                .unwrap()
                .iter()
                .find(|p| p["check_type"] == check)
                .unwrap();
            let bound = &path["adjustments"][0];
            assert_eq!(bound["kind"], kind);
            assert_eq!(bound["delay_ps"], delay);
        }
    }

    #[test]
    fn escaped_identifiers_serialize_valid_json() {
        let power_lib = r#"
          library ( "power_demo" ) {
            time_unit : "1ps";
            capacitive_load_unit ( 1, ff );
            voltage_unit : "1V";
            current_unit : "1mA";
            pulling_resistance_unit ( 1, kohm );
            leakage_power_unit : "1nW";
            lu_table_template ( t2 ) {
              variable_1 : input_net_transition;
              variable_2 : total_output_net_capacitance;
              index_1 ( "5.0, 50.0" );
              index_2 ( "1.0, 20.0" );
            }
            cell ( INV ) {
              cell_leakage_power : 12.5;
              pin ( A ) { direction : input; capacitance : 2.0; }
              pin ( ZN ) {
                direction : output;
                function : "A'";
                timing () {
                  related_pin : "A";
                  timing_sense : negative_unate;
                  cell_rise ( t2 ) { values ( "20.0, 30.0", "35.0, 45.0" ); }
                  cell_fall ( t2 ) { values ( "18.0, 28.0", "33.0, 43.0" ); }
                  rise_transition ( t2 ) { values ( "10.0, 20.0", "20.0, 30.0" ); }
                  fall_transition ( t2 ) { values ( "10.0, 20.0", "20.0, 30.0" ); }
                }
                internal_power () {
                  related_pin : "A";
                  rise_power ( t2 ) { values ( "4.0, 8.0", "6.0, 10.0" ); }
                  fall_power ( t2 ) { values ( "3.0, 7.0", "5.0, 9.0" ); }
                }
              }
            }
          }
        "#;
        let verilog = "module top (in1, out1);\n  input in1;\n  output out1;\n  INV \\u\"1 (.A(in1), .ZN(out1));\nendmodule\n";
        let sdc = "create_clock -name vclk -period 100 -waveform {0 50}\nset_input_delay 10 -clock vclk [get_ports in1]\nset_input_transition 10 [get_ports in1]\nset_output_delay 10 -clock vclk [get_ports out1]\nset_load -pin_load 5 [get_ports out1]\n";
        let input =
            format!("===LIBERTY===\n{power_lib}\n===VERILOG===\n{verilog}\n===SDC===\n{sdc}\n");
        let json = run_sta_json(&input).expect("escaped instance succeeds");
        serde_json::from_str::<serde_json::Value>(&json)
            .expect("escaped quote produces valid JSON");
    }
}
