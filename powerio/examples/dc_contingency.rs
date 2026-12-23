// Prepare independent DC power flow inputs without solving a base case.
// Run from the workspace with cargo run -p powerio --example dc_contingency.
use powerio::{
    BalancedNetwork, BranchSusceptanceFormula, BusId, CalculationUpdate, ComponentId,
    ContingencyAction, ContingencyCase, DcPfInstance, Destination, EmitResult, EmittedOutput,
    OperatingPointUpdate, PioModule, PioValue, PsseEquipmentIndex, ResolvedCase, Source,
    apply_updates, deserialize, emit, parse, serialize, to_dc_pf_instance,
};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

const CASE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../tests/data/case9.m");
const CON: &str = "\
CONTINGENCY 'line'
OPEN LINE FROM BUS 4 TO BUS 5 CIRCUIT 1
END
CONTINGENCY 'line'
OPEN LINE FROM BUS 7 TO BUS 8 CIRCUIT 1
END
CONTINGENCY 'radial'
OPEN LINE FROM BUS 1 TO BUS 4 CIRCUIT 1
END
CONTINGENCY 'missing'
OPEN LINE FROM BUS 4 TO BUS 5 CIRCUIT ZZ
END
END";
const SUB: &str = "SUBSYSTEM 'central'\n BUS 5\n BUS 6\nEND\nEND";
const MON: &str = "\
MONITOR BRANCHES IN SUBSYSTEM 'central'
MONITOR INTERFACE 'transfer' RATING 100 MW
 5 6 1
END
END";

fn reopen(output: EmitResult, name: &str) -> Result<Source> {
    for note in output.diagnostics() {
        eprintln!("{} {}", note.code(), note.message());
    }
    let EmittedOutput::Memory { mut artifacts } = output.into_output() else {
        return Err("expected an in-memory file".into());
    };
    assert_eq!(artifacts.len(), 1);
    Ok(Source::from_memory(name, artifacts.remove(0).into_bytes())?)
}

fn round_trip(module: &PioModule<PioValue>) -> Result<PioModule<PioValue>> {
    let stored = serialize(module, Destination::memory("input.pio.json")?)?;
    let restored = deserialize(reopen(stored, "input.pio.json")?)?;
    assert_eq!(
        powerio::serialize_diagnostics(module.diagnostics())?,
        powerio::serialize_diagnostics(restored.diagnostics())?
    );
    for note in restored.diagnostics() {
        eprintln!("{} {}", note.code(), note.message());
    }
    Ok(restored)
}

fn selection(name: &str, text: &str) -> Result<PioModule<PioValue>> {
    round_trip(&parse(Source::from_memory(
        name,
        text.as_bytes().to_vec(),
    )?)?)
}

fn base_case(load_mw: f64, generation_mw: f64) -> Result<PioModule<PioValue>> {
    let mut case = parse(CASE)?;
    // Editing through value_mut prevents replay of the unedited MATPOWER file.
    let PioValue::BalancedNetwork(net) = case.value_mut() else {
        return Err("expected a balanced network".into());
    };
    net.loads_mut()
        .iter_mut()
        .find(|l| l.bus == BusId(5))
        .ok_or("missing load")?
        .p = load_mw;
    net.generators_mut()
        .iter_mut()
        .find(|g| g.bus == BusId(3))
        .ok_or("missing generator")?
        .pg = generation_mw;
    let fresh = emit(&case, "matpower", Destination::memory("edited.m")?)?;
    let saved = parse(reopen(fresh, "edited.m")?)?;
    let mut dc = to_dc_pf_instance(&saved)?;
    *dc.value_mut() = dc
        .value()
        .clone()
        .with_branch_susceptance_formula(BranchSusceptanceFormula::SeriesSusceptanceNoPhaseShift);
    // DC IR rejects specifications that a network edit would silently rebuild.
    round_trip(&dc.map_value(PioValue::from))
}

fn branch_id(net: &BalancedNetwork, row: usize) -> Result<ComponentId> {
    let line = net.branches().get(row).ok_or("missing branch")?;
    Ok(ComponentId::new(
        "branch",
        line.uid.as_deref().ok_or("missing branch ID")?,
    )?)
}

fn opening(
    net: &BalancedNetwork,
    case: &ContingencyCase,
    bound: &ResolvedCase,
) -> Result<ComponentId> {
    let [ContingencyAction::OpenBranch { .. }] = case.actions.as_slice() else {
        return Err("expected one branch opening".into());
    };
    let [element] = bound.components.as_slice() else {
        return Err("expected one bound element".into());
    };
    if !bound.is_resolved() || element.component_type != "branch" || !element.in_service {
        return Err("expected an in-service branch".into());
    }
    let id = branch_id(net, element.row)?;
    if element.id.as_ref() != Some(&id) || net.branches()[element.row].is_transformer() {
        return Err("expected an ordinary line with the resolved ID".into());
    }
    Ok(id)
}

fn replay(base: &DcPfInstance, branch: ComponentId) -> Result<DcPfInstance> {
    let mut input = base.clone();
    let open = OperatingPointUpdate::BranchInService {
        branch,
        in_service: false,
    };
    apply_updates(&mut input, &[CalculationUpdate::OperatingPoint(open)])?;
    Ok(input)
}

fn main() -> Result<()> {
    let con = selection("outages.con", CON)?;
    let sub = selection("area.sub", SUB)?;
    let mon = selection("flows.mon", MON)?;
    let (
        PioValue::ContingencySet(cases),
        PioValue::SubsystemSet(areas),
        PioValue::MonitoredSet(flows),
    ) = (con.value(), sub.value(), mon.value())
    else {
        return Err("expected contingency, subsystem and monitor files".into());
    };
    let module = base_case(107.0, 85.0)?;
    let PioValue::DcPfInstance(base) = module.value() else {
        return Err("expected a DC power flow instance".into());
    };
    let net = base.network();
    let index = PsseEquipmentIndex::new(net);
    let expanded = cases.expand_with(&index, areas);
    let resolved = expanded.set.resolve_with(&index);
    let monitors = flows.resolve_with(&index, areas);
    // Keep the original selections too. Empty expansions have no case row.
    for note in expanded
        .diagnostics
        .iter()
        .chain(&resolved.diagnostics())
        .chain(&monitors.diagnostics())
    {
        eprintln!("{} {}", note.code(), note.message());
    }
    for interface in &monitors.interfaces {
        for member in &interface.members {
            let id = branch_id(net, member.row)?;
            let limit = interface.rating_mw.ok_or("missing interface limit")?;
            println!(
                "{} {id} reversed={} limit={limit} MW",
                interface.name, member.reversed
            );
        }
    }
    // Names can repeat. Pair each position with this exact base and selection.
    for (position, (case, bound)) in expanded.set.cases.iter().zip(&resolved.cases).enumerate() {
        print!("{position} {} ", case.name);
        if !bound.is_resolved() {
            println!("unresolved {:?}", bound.unresolved);
            continue;
        }
        match opening(net, case, bound) {
            Ok(id) => {
                let input = replay(base, id.clone())?;
                assert_eq!(input.specifications(), base.specifications());
                println!("prepared opening of {id}");
            }
            Err(reason) => println!("unsupported {reason}"),
        }
    }
    Ok(())
}
