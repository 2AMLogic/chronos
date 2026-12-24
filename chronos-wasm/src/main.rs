//! Zero-dependency WASI WebAssembly runner for `chronos` static timing analysis.
//!
//! Reads a section-delimited request (`===TOP===`, `===CLOCK_PS===`,
//! `===LIBERTY===`, `===VERILOG===`, `===SDC===`, `===SPEF===`) from standard
//! input, executes Liberty/Verilog/SDC/SPEF parsing and min/max static timing
//! analysis via `chronos`, and emits deterministic RFC 8259 JSON to standard
//! output using only the Rust standard library.

#![forbid(unsafe_code)]

use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use std::io::{self, Read};
use std::process::ExitCode;

use chronos::graph::{build, EdgeKind, TimingGraph, VertexId};
use chronos::liberty::{
    parse as parse_library, Direction, Library, PowerTable, Table, TimingSense, Variable,
};
use chronos::netlist::{link, parse as parse_verilog, Design, Module, Netlist, Terminal};
use chronos::sta::{
    analyze, analyze_with_spef, Adjustment, Analysis, Path, PathPoint, TimingConstraints,
    TimingResult, Transition,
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
    top: String,
    clock_ps: Option<f64>,
    liberty: String,
    verilog: String,
    sdc: String,
    spef: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Section {
    None,
    Top,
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
            "===TOP===" => {
                section = Section::Top;
                continue;
            }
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
            Section::Top => &mut req.top,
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

    req.top = req.top.trim().to_owned();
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

fn select_top_module<'s, 'a>(
    design: &'s Design<'a>,
    requested: &str,
) -> Result<&'s Module<'a>, String> {
    if !requested.is_empty() {
        return design
            .module(requested)
            .ok_or_else(|| format!("[verilog] top module {requested:?} not found in netlist"));
    }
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

fn pin_report_name(netlist: &Netlist<'_>, terminal: Terminal) -> String {
    match terminal {
        Terminal::Port(net) => netlist.nets[net.0].name.clone(),
        Terminal::Pin { instance, pin } => {
            let inst = &netlist.instances[instance];
            format!("{}/{}", inst.name, inst.pins[pin].pin.name)
        }
    }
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

fn eval_power_table(table: &PowerTable, slew_in: f64, cap_out: f64) -> f64 {
    let axis = |v: Variable| match v {
        Variable::InputNetTransition
        | Variable::InputTransitionTime
        | Variable::RelatedPinTransition
        | Variable::ConstrainedPinTransition => slew_in,
        Variable::TotalOutputNetCapacitance | Variable::EqualOrOppositeOutputNetCapacitance => {
            cap_out
        }
    };
    match table {
        PowerTable::Scalar(val) => *val,
        PowerTable::Table(Table::One { variable_1, table }) => table.eval(axis(*variable_1)),
        PowerTable::Table(Table::Two {
            variable_1,
            variable_2,
            table,
        }) => table.eval(axis(*variable_1), axis(*variable_2)),
    }
}

struct PowerSummary {
    leakage_available: bool,
    internal_available: bool,
    instances_with_leakage: usize,
    internal_power_groups: usize,
    total_leakage_nw: Option<f64>,
    critical_switching_energy_fj: Option<f64>,
}

struct GraphCtx<'a, 'lib> {
    netlist: &'a Netlist<'lib>,
    graph: &'a TimingGraph<'lib>,
    vertex_by_pin: &'a HashMap<String, usize>,
}

fn compute_power_summary(ctx: &GraphCtx<'_, '_>, critical_path: Option<&Path>) -> PowerSummary {
    let netlist = ctx.netlist;
    let graph = ctx.graph;
    let vertex_by_pin = ctx.vertex_by_pin;
    let mut instances_with_leakage = 0usize;
    let mut total_leakage_w = 0.0_f64;
    let mut internal_power_groups = 0usize;

    for inst in &netlist.instances {
        let cell = inst.cell;
        for pin in &cell.pins {
            internal_power_groups += pin.internal_power.len();
        }
        if let Some(w) = cell.cell_leakage_power {
            if w.is_finite() {
                instances_with_leakage += 1;
                total_leakage_w += w;
            }
        } else if !cell.leakage_power.is_empty() {
            let sum: f64 = cell.leakage_power.iter().map(|lp| lp.value).sum();
            let avg = sum / (cell.leakage_power.len() as f64);
            if avg.is_finite() {
                instances_with_leakage += 1;
                total_leakage_w += avg;
            }
        }
    }

    let leakage_available = instances_with_leakage > 0;
    let internal_available = internal_power_groups > 0;
    let total_leakage_nw = leakage_available.then_some(total_leakage_w * 1e9);

    let mut switching_fj = 0.0_f64;
    let mut evaluated_arcs = 0usize;
    if internal_available {
        if let Some(path) = critical_path {
            for pair in path.points.windows(2) {
                let prev = &pair[0];
                let curr = &pair[1];
                let (Some(&u), Some(&v)) =
                    (vertex_by_pin.get(&prev.pin), vertex_by_pin.get(&curr.pin))
                else {
                    continue;
                };
                let is_arc = graph.vertices[u].fanout.iter().any(|&eid| {
                    graph.edges[eid.0].to == VertexId(v)
                        && matches!(graph.edges[eid.0].kind, EdgeKind::Arc { .. })
                });
                if !is_arc {
                    continue;
                }
                if let Terminal::Pin { instance, pin } = graph.vertices[v].terminal {
                    let lib_pin = netlist.instances[instance].pins[pin].pin;
                    let rel_name = terminal_short_pin(netlist, graph.vertices[u].terminal);
                    let matching = lib_pin
                        .internal_power
                        .iter()
                        .find(|ip| ip.related_pin.as_deref() == Some(rel_name))
                        .or_else(|| {
                            lib_pin
                                .internal_power
                                .iter()
                                .find(|ip| ip.related_pin.is_none())
                        });
                    if let Some(ip) = matching {
                        let chosen = match curr.transition {
                            Transition::Rise => ip.rise_power.as_ref().or(ip.power.as_ref()),
                            Transition::Fall => ip.fall_power.as_ref().or(ip.power.as_ref()),
                        };
                        if let Some(pt) = chosen {
                            let val = eval_power_table(pt, prev.slew, curr.cap.unwrap_or(0.0));
                            if val.is_finite() {
                                switching_fj += val;
                                evaluated_arcs += 1;
                            }
                        }
                    }
                }
            }
        }
    }

    PowerSummary {
        leakage_available,
        internal_available,
        instances_with_leakage,
        internal_power_groups,
        total_leakage_nw,
        critical_switching_energy_fj: (evaluated_arcs > 0).then_some(switching_fj),
    }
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
                            wire_delay_ps = pt.delay;
                            net_name = Some(netlist.nets[nid.0].name.clone());
                        }
                        EdgeKind::Arc { .. } => {
                            cell_delay_ps = pt.delay;
                        }
                    }
                } else {
                    cell_delay_ps = pt.delay;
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
    let module = select_top_module(&design, &req.top)?;
    let netlist = link(module, &library).map_err(|e| format!("[link] {e}"))?;

    let graph = build(&netlist).map_err(|e| format!("[graph] {e}"))?;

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

    let timing: TimingResult = match &parsed_spef {
        Some(s) => analyze_with_spef(&netlist, &graph, &constraints, s)
            .map_err(|e| format!("[sta] {e}"))?,
        None => analyze(&netlist, &graph, &constraints).map_err(|e| format!("[sta] {e}"))?,
    };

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
        vertex_by_pin.insert(pin_report_name(netlist, vertex.terminal), idx);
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
    let status = if paths.is_empty() {
        "UNCONSTRAINED"
    } else if wns_ps < 0.0 {
        "VIOLATED"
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
                                max_opt(&mut e_delay_max[eid], pt.delay);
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
                                max_opt(&mut e_delay_max[eid], pt.delay);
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

    // Compute critical path stage metrics.
    let (crit_data_delay, crit_arrival, crit_required, crit_wire_delay, crit_cell_delay) =
        if let Some(cp) = critical {
            let split = launch_split_index(cp, graph, netlist, &vertex_by_pin);
            let launch_time = match split {
                Some(idx) => cp.points[idx].arrival,
                None => cp.points.first().map_or(0.0, |pt| pt.arrival),
            };
            let (stages, wire_ps, cell_ps) = enrich_points(
                &cp.points,
                TraceSpec {
                    analysis: cp.analysis,
                    path_slack: Some(cp.slack),
                    launch_clock_idx: split,
                    is_capture: false,
                },
                &ctx,
            );
            let data_wire: f64 = stages
                .iter()
                .filter(|s| s.segment == "data")
                .map(|s| s.wire_delay_ps)
                .sum();
            let data_cell: f64 = stages
                .iter()
                .filter(|s| s.segment == "data")
                .map(|s| s.cell_delay_ps)
                .sum();
            let _ = (wire_ps, cell_ps);
            (
                Some(cp.arrival - launch_time),
                Some(cp.arrival),
                Some(cp.required),
                Some(data_wire),
                Some(data_cell),
            )
        } else {
            (None, None, None, None, None)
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
    let power = compute_power_summary(&ctx, critical);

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
    j.field_f64("tns_ps", tns_ps);
    j.field_f64("wns_setup_ps", wns_setup);
    j.field_f64("tns_setup_ps", tns_setup);
    j.field_opt_f64("worst_setup_slack_ps", worst_setup_slack);
    j.field_f64("wns_hold_ps", wns_hold);
    j.field_f64("tns_hold_ps", tns_hold);
    j.field_opt_f64("worst_hold_slack_ps", worst_hold_slack);
    j.field_opt_f64("critical_path_delay_ps", crit_data_delay);
    j.field_opt_f64("critical_arrival_ps", crit_arrival);
    j.field_opt_f64("critical_required_ps", crit_required);
    j.field_opt_f64("critical_wire_delay_ps", crit_wire_delay);
    j.field_opt_f64("critical_cell_delay_ps", crit_cell_delay);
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

    j.key("power");
    j.begin_obj();
    j.field_bool("leakage_available", power.leakage_available);
    j.field_bool("internal_available", power.internal_available);
    j.field_usize("instances_with_leakage", power.instances_with_leakage);
    j.field_usize("internal_power_groups", power.internal_power_groups);
    j.field_opt_f64("total_leakage_nw", power.total_leakage_nw);
    j.field_opt_f64(
        "critical_switching_energy_fj",
        power.critical_switching_energy_fj,
    );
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
    for (idx, p) in paths.iter().enumerate() {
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
        j.field_f64("data_delay_ps", p.arrival - launch_time);
        j.field_f64("total_wire_delay_ps", total_wire);
        j.field_f64("total_cell_delay_ps", total_cell);

        j.key("adjustments");
        j.begin_arr();
        for adj in &p.adjustments {
            let (kind, label) = match adj {
                Adjustment::OutputDelay(_) => ("output_delay", "output external delay"),
                Adjustment::Setup(_) => ("setup", "library setup time"),
                Adjustment::Hold(_) => ("hold", "library hold time"),
                Adjustment::Recovery(_) => ("recovery", "library recovery time"),
                Adjustment::Removal(_) => ("removal", "library removal time"),
            };
            j.begin_obj();
            j.field_str("kind", kind);
            j.field_str("label", label);
            j.field_f64("delay_ps", adj.signed());
            j.end_obj();
        }
        j.end_arr();

        j.key("stages");
        j.begin_arr();
        for s in &stages {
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
        let label = pin_report_name(netlist, vertex.terminal);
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
            let pin_label = pin_report_name(netlist, vertex.terminal);
            let clk_label = pin_report_name(netlist, graph.vertices[chk.related.0].terminal);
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
    match path.adjustments.first() {
        Some(Adjustment::Setup(_)) => "setup",
        Some(Adjustment::Hold(_)) => "hold",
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
    j.field_f64("slew_ps", s.slew_ps);
    j.field_opt_f64("cap_ff", s.cap_ff);
    j.field_opt_u32("fanout", s.fanout);
    j.field_f64("arrival_ps", s.arrival_ps);
    j.field_opt_f64("required_ps", s.required_ps);
    j.field_opt_f64("slack_ps", s.slack_ps);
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
        if !v.is_finite() {
            self.val_null();
            return;
        }
        self.pre_value();
        let rounded = (v * 1e6).round() / 1e6;
        let clean = if rounded == 0.0 { 0.0 } else { rounded };
        let _ = write!(self.buf, "{clean}");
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

    fn build_payload(
        top: &str,
        clock_ps: Option<f64>,
        verilog: &str,
        sdc: &str,
        spef: &str,
    ) -> String {
        let mut s = String::new();
        s.push_str("===TOP===\n");
        s.push_str(top);
        s.push_str("\n===CLOCK_PS===\n");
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

    /// Strict recursive RFC 8259 JSON syntax validator in pure `std` for unit tests.
    struct JsonValidator<'a> {
        bytes: &'a [u8],
        pos: usize,
    }

    impl<'a> JsonValidator<'a> {
        fn validate(src: &'a str) -> Result<(), String> {
            let mut v = Self {
                bytes: src.as_bytes(),
                pos: 0,
            };
            v.skip_ws();
            v.parse_value()?;
            v.skip_ws();
            if v.pos != v.bytes.len() {
                return Err(format!("trailing bytes at offset {}", v.pos));
            }
            Ok(())
        }

        fn skip_ws(&mut self) {
            while self.pos < self.bytes.len()
                && matches!(self.bytes[self.pos], b' ' | b'\t' | b'\n' | b'\r')
            {
                self.pos += 1;
            }
        }

        fn peek(&self) -> Option<u8> {
            self.bytes.get(self.pos).copied()
        }

        fn parse_value(&mut self) -> Result<(), String> {
            self.skip_ws();
            match self.peek() {
                Some(b'{') => self.parse_object(),
                Some(b'[') => self.parse_array(),
                Some(b'"') => self.parse_string(),
                Some(b't') => self.expect_kw(b"true"),
                Some(b'f') => self.expect_kw(b"false"),
                Some(b'n') => self.expect_kw(b"null"),
                Some(b'-' | b'0'..=b'9') => self.parse_number(),
                other => Err(format!("unexpected byte {other:?} at {}", self.pos)),
            }
        }

        fn expect_kw(&mut self, kw: &[u8]) -> Result<(), String> {
            if self.bytes.get(self.pos..self.pos + kw.len()) == Some(kw) {
                self.pos += kw.len();
                Ok(())
            } else {
                Err(format!("invalid keyword at {}", self.pos))
            }
        }

        fn parse_string(&mut self) -> Result<(), String> {
            self.pos += 1; // opening quote
            while self.pos < self.bytes.len() {
                let b = self.bytes[self.pos];
                self.pos += 1;
                match b {
                    b'"' => return Ok(()),
                    b'\\' => {
                        let Some(&esc) = self.bytes.get(self.pos) else {
                            return Err("unterminated escape".to_owned());
                        };
                        self.pos += 1;
                        match esc {
                            b'"' | b'\\' | b'/' | b'b' | b'f' | b'n' | b'r' | b't' => {}
                            b'u' => {
                                for _ in 0..4 {
                                    let Some(&h) = self.bytes.get(self.pos) else {
                                        return Err("short \\u escape".to_owned());
                                    };
                                    if !h.is_ascii_hexdigit() {
                                        return Err("non-hex \\u escape".to_owned());
                                    }
                                    self.pos += 1;
                                }
                            }
                            _ => return Err(format!("invalid escape \\{}", esc as char)),
                        }
                    }
                    0x00..=0x1f => return Err(format!("unescaped control byte {b:#x}")),
                    _ => {}
                }
            }
            Err("unterminated string".to_owned())
        }

        fn parse_number(&mut self) -> Result<(), String> {
            let start = self.pos;
            if self.peek() == Some(b'-') {
                self.pos += 1;
            }
            match self.peek() {
                Some(b'0') => self.pos += 1,
                Some(b'1'..=b'9') => {
                    self.pos += 1;
                    while matches!(self.peek(), Some(b'0'..=b'9')) {
                        self.pos += 1;
                    }
                }
                _ => return Err(format!("invalid number at {start}")),
            }
            if self.peek() == Some(b'.') {
                self.pos += 1;
                if !matches!(self.peek(), Some(b'0'..=b'9')) {
                    return Err(format!("missing fraction digits at {}", self.pos));
                }
                while matches!(self.peek(), Some(b'0'..=b'9')) {
                    self.pos += 1;
                }
            }
            if matches!(self.peek(), Some(b'e' | b'E')) {
                self.pos += 1;
                if matches!(self.peek(), Some(b'+' | b'-')) {
                    self.pos += 1;
                }
                if !matches!(self.peek(), Some(b'0'..=b'9')) {
                    return Err(format!("missing exponent digits at {}", self.pos));
                }
                while matches!(self.peek(), Some(b'0'..=b'9')) {
                    self.pos += 1;
                }
            }
            Ok(())
        }

        fn parse_array(&mut self) -> Result<(), String> {
            self.pos += 1;
            self.skip_ws();
            if self.peek() == Some(b']') {
                self.pos += 1;
                return Ok(());
            }
            loop {
                self.parse_value()?;
                self.skip_ws();
                match self.peek() {
                    Some(b',') => {
                        self.pos += 1;
                    }
                    Some(b']') => {
                        self.pos += 1;
                        return Ok(());
                    }
                    other => return Err(format!("expected ',' or ']' in array, got {other:?}")),
                }
            }
        }

        fn parse_object(&mut self) -> Result<(), String> {
            self.pos += 1;
            self.skip_ws();
            if self.peek() == Some(b'}') {
                self.pos += 1;
                return Ok(());
            }
            loop {
                self.skip_ws();
                if self.peek() != Some(b'"') {
                    return Err(format!("expected string key at {}", self.pos));
                }
                self.parse_string()?;
                self.skip_ws();
                if self.peek() != Some(b':') {
                    return Err(format!("expected ':' at {}", self.pos));
                }
                self.pos += 1;
                self.parse_value()?;
                self.skip_ws();
                match self.peek() {
                    Some(b',') => {
                        self.pos += 1;
                    }
                    Some(b'}') => {
                        self.pos += 1;
                        return Ok(());
                    }
                    other => return Err(format!("expected ',' or '}}' in object, got {other:?}")),
                }
            }
        }
    }

    #[test]
    fn preset_inv_chain_emits_valid_json_and_matches_golden_wns() {
        let req = build_payload(
            "inv_chain",
            None,
            include_str!("../../fixtures/inv_chain/inv_chain.v"),
            include_str!("../../fixtures/inv_chain/inv_chain.sdc"),
            "",
        );
        let json = run_sta_json(&req).expect("inv_chain STA succeeds");
        JsonValidator::validate(&json).expect("valid RFC 8259 JSON");
        assert!(json.contains("\"design\":\"inv_chain\""), "{json}");
        assert!(json.contains("\"status\":\"VIOLATED\""), "{json}");
        assert!(json.contains("\"wns_ps\":-117.432"), "{json}");

        // Overriding clock period to 230 ps makes inv_chain meet timing!
        let met_req = build_payload(
            "inv_chain",
            Some(230.0),
            include_str!("../../fixtures/inv_chain/inv_chain.v"),
            include_str!("../../fixtures/inv_chain/inv_chain.sdc"),
            "",
        );
        let met_json = run_sta_json(&met_req).expect("inv_chain 230 ps STA succeeds");
        JsonValidator::validate(&met_json).expect("valid RFC 8259 JSON");
        assert!(met_json.contains("\"status\":\"MET\""), "{met_json}");
        assert!(met_json.contains("\"wns_ps\":0"), "{met_json}");
    }

    #[test]
    fn preset_comb_mux_adder_emits_valid_json_and_matches_golden_wns() {
        let req = build_payload(
            "comb_mux_adder",
            None,
            include_str!("../../fixtures/comb_mux_adder/comb_mux_adder.v"),
            include_str!("../../fixtures/comb_mux_adder/comb_mux_adder.sdc"),
            "",
        );
        let json = run_sta_json(&req).expect("comb_mux_adder STA succeeds");
        JsonValidator::validate(&json).expect("valid RFC 8259 JSON");
        assert!(json.contains("\"design\":\"comb_mux_adder\""), "{json}");
        assert!(json.contains("\"wns_ps\":-106.2"), "{json}");
        assert!(json.contains("\"tns_ps\":-196.25"), "{json}");
    }

    #[test]
    fn preset_reg_to_reg_emits_valid_json_and_transitions_with_clock_slider() {
        let req = build_payload(
            "reg_to_reg",
            None,
            include_str!("../../fixtures/reg_to_reg/reg_to_reg.v"),
            include_str!("../../fixtures/reg_to_reg/reg_to_reg.sdc"),
            "",
        );
        let json = run_sta_json(&req).expect("reg_to_reg STA succeeds");
        JsonValidator::validate(&json).expect("valid RFC 8259 JSON");
        assert!(json.contains("\"design\":\"reg_to_reg\""), "{json}");
        assert!(json.contains("\"status\":\"MET\""), "{json}");
        assert!(json.contains("\"worst_setup_slack_ps\":11.6325"), "{json}");

        // Tightening clock to 75 ps causes a setup violation.
        let tight = build_payload(
            "reg_to_reg",
            Some(75.0),
            include_str!("../../fixtures/reg_to_reg/reg_to_reg.v"),
            include_str!("../../fixtures/reg_to_reg/reg_to_reg.sdc"),
            "",
        );
        let tight_json = run_sta_json(&tight).expect("reg_to_reg 75 ps STA succeeds");
        JsonValidator::validate(&tight_json).expect("valid RFC 8259 JSON");
        assert!(
            tight_json.contains("\"status\":\"VIOLATED\""),
            "{tight_json}"
        );
    }

    #[test]
    fn preset_rc_pipeline_with_spef_emits_elmore_wire_delays() {
        let req = build_payload(
            "rc_pipeline",
            None,
            include_str!("../../fixtures/rc_pipeline/rc_pipeline.v"),
            include_str!("../../fixtures/rc_pipeline/rc_pipeline.sdc"),
            include_str!("../../fixtures/rc_pipeline/rc_pipeline.spef"),
        );
        let json = run_sta_json(&req).expect("rc_pipeline STA succeeds");
        JsonValidator::validate(&json).expect("valid RFC 8259 JSON");
        assert!(json.contains("\"design\":\"rc_pipeline\""), "{json}");
        assert!(json.contains("\"has_spef\":true"), "{json}");
        assert!(json.contains("\"spef_net_count\":3"), "{json}");
        assert!(json.contains("\"wns_ps\":-8.135"), "{json}");
        assert!(json.contains("\"wire_delay_ps\":7.75"), "{json}");
        assert!(json.contains("\"wire_delay_ps\":7.5"), "{json}");
    }

    #[test]
    fn preset_async_reset_emits_its_recovery_and_removal_checks() {
        let req = build_payload(
            "async_reset",
            None,
            include_str!("../../fixtures/async_reset/async_reset.v"),
            include_str!("../../fixtures/async_reset/async_reset.sdc"),
            "",
        );
        let json = run_sta_json(&req).expect("async_reset STA succeeds");
        JsonValidator::validate(&json).expect("valid RFC 8259 JSON");
        assert!(json.contains("\"design\":\"async_reset\""), "{json}");
        assert!(json.contains("\"status\":\"VIOLATED\""), "{json}");
        assert!(json.contains("\"wns_ps\":-2.7125"), "{json}");
        assert!(json.contains("\"tns_ps\":-4.425"), "{json}");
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
    fn power_tables_and_escaped_identifiers_serialize_valid_json() {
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
        let json = run_sta_json(&input).expect("power + escaped instance succeeds");
        JsonValidator::validate(&json).expect("escaped quote produces valid JSON");
        assert!(json.contains("\"leakage_available\":true"), "{json}");
        assert!(json.contains("\"internal_available\":true"), "{json}");
        assert!(json.contains("\"total_leakage_nw\":12.5"), "{json}");
    }
}
