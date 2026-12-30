//! The module emission dispatcher. One dynamic module emits a named target
//! format; the concrete value routes to the family emitter that owns it.
//!
//! Same format emission keeps the family writers' echo tier: an unchanged
//! parsed module emits its retained source bytes exactly. Cross format
//! emission serializes the typed value and reports what the target cannot
//! represent through the returned diagnostics.

use powerio_core::{Destination, Diagnostic, EmitResult, Error, PioModule};
use powerio_prob::{
    BalancedOperatingPointFlag, BalancedOperatingPointQuantity, MulticonductorOperatingPointFlag,
    MulticonductorOperatingPointQuantity, OperatingPoint,
};
use powerio_tx::{BalancedNetwork, BranchSolution};

use crate::PioValue;
use std::borrow::Cow;

pub mod codes {
    powerio_core::diagnostic_codes! {
        REQUEST_EMIT_UNKNOWN_FORMAT = "REQUEST.EMIT.UNKNOWN_FORMAT", Error,
            "the requested target format name is not recognized", category = Request;
        REQUEST_EMIT_UNSUPPORTED_VALUE_TYPE = "REQUEST.EMIT.UNSUPPORTED_VALUE_TYPE", Error,
            "the module's value type cannot be emitted in the requested format", category = Request;
        EMIT_CALCULATION_DATA_OMITTED = "EMIT.CALCULATION.DATA_OMITTED", Warning,
            "the target grid exchange format does not represent the complete calculation definition", category = Output;
        EMIT_SOLUTION_DATA_OMITTED = "EMIT.SOLUTION.DATA_OMITTED", Warning,
            "the target grid exchange format does not represent every solution result", category = Output;
        EMIT_RELAXATION_DATA_OMITTED = "EMIT.RELAXATION.DATA_OMITTED", Warning,
            "the target grid exchange format does not represent an SOCWR relaxation result", category = Output;
        EMIT_OPERATING_POINT_DATA_OMITTED = "EMIT.OPERATING_POINT.DATA_OMITTED", Warning,
            "the target grid exchange format does not represent every operating point quantity", category = Output;
    }
}

/// True when `format` names the PyPSA CSV folder target.
fn is_pypsa_dir(format: &str) -> bool {
    crate::resolve_format(format).is_some_and(|info| info.token == "pypsa-csv")
}

fn is_cgmes_dir(format: &str) -> bool {
    crate::resolve_format(format).is_some_and(|info| info.token == "cgmes")
}

fn is_goc3(format: &str) -> bool {
    crate::resolve_format(format).is_some_and(|info| info.token == "goc3-json")
}

/// True when `format` names the GridFM directory target.
fn is_gridfm_dir(format: &str) -> bool {
    crate::resolve_format(format).is_some_and(|info| info.token == "gridfm")
}

/// True when two names identify the same supported directory format. The
/// retained source carries the format selected by the parser; this comparison
/// admits the public aliases at emission without treating an arbitrary
/// declared directory token as an echoable format.
fn same_directory_format(source: &str, requested: &str) -> bool {
    if is_pypsa_dir(source) && is_pypsa_dir(requested) {
        return true;
    }
    if is_cgmes_dir(source) && is_cgmes_dir(requested) {
        return true;
    }
    #[cfg(feature = "gridfm")]
    if source.eq_ignore_ascii_case("gridfm") && requested.eq_ignore_ascii_case("gridfm") {
        return true;
    }
    false
}

/// The exact artifact inventory of an unchanged directory source when the
/// requested format is that source's format. Entry names come from the
/// source's bounded portable directory walk, and every byte is acquired
/// through the source's confined, no-symlink path rather than by reopening a
/// caller-controlled path here.
fn echo_retained_directory(
    module: &PioModule<PioValue>,
    format: &str,
) -> Result<Option<Vec<powerio_core::MemoryArtifact>>, Error> {
    let Some(source) = module.source().filter(|source| source.is_directory()) else {
        return Ok(None);
    };
    let Some(source_format) = source.format() else {
        return Ok(None);
    };
    if !same_directory_format(source_format.as_str(), format) {
        return Ok(None);
    }

    let mut artifacts = Vec::new();
    for name in source.entry_names()? {
        let buffer = source.buffer(&name)?;
        artifacts.push(powerio_core::MemoryArtifact::new(
            name,
            buffer.bytes().to_vec(),
        ));
    }
    Ok(Some(artifacts))
}

/// A typed sibling module over `value` carrying every common record and the
/// retained source from the dynamic module. Source descriptors are added
/// first because source map and diagnostic spans validate against them.
fn typed_sibling<T>(module: &PioModule<PioValue>, value: T) -> Result<PioModule<T>, Error> {
    let mut out = PioModule::new(value).with_producer(module.producer().clone());
    for descriptor in module.sources() {
        out.add_source_descriptor(descriptor.clone())?;
    }
    for entry in module.source_map() {
        out.add_source_map_entry(entry.clone())?;
    }
    for diagnostic in module.diagnostics() {
        out.add_diagnostic(diagnostic.clone())?;
    }
    for entry in module.history() {
        out.add_history_entry(entry.clone())?;
    }
    for (namespace, value) in module.extensions() {
        out.insert_extension(namespace.clone(), value.clone())?;
    }
    Ok(match module.source() {
        Some(source) => out.with_source(source.clone()),
        None => out,
    })
}

/// The module's retained source's exact original bytes, when that source's
/// content is already `format`: the byte exact echo tier every kind should
/// get, not just [`PioValue::BalancedNetwork`] and
/// [`PioValue::MulticonductorNetwork`] (whose family emitters already carry
/// it through `powerio_tx::emit` and `powerio_dist::emit`).
/// `None` when there is no retained source, or its content is not `format`.
///
/// A source declared with an explicit format token (the C ABI and bindings
/// route this way) is trusted directly; a source routed here by content (a
/// bare `.json` file with no declared format, the common case for the CLI
/// and a plain `Source::open`) is reclassified the same way `powerio::parse`'s
/// own routing already did once to land on this kind in the first place.
fn retained_source_matches_case_format(module: &PioModule<PioValue>, format: &str) -> bool {
    use powerio_tx::format::routing::{
        Detection, JsonClass, classify_format_name, classify_json_text,
    };

    let Some(source) = module.source() else {
        return false;
    };
    // A one file representation can echo its primary buffer. A source set
    // cannot: its primary file is only one input to the typed value (for
    // example, the problem file beside a GO Challenge 3 solution).
    if source.acquired_buffers().len() != 1 {
        return false;
    }
    let Some(requested) = classify_format_name(format).known() else {
        return false;
    };
    let actual = if let Some(declared) = source.format() {
        let Some(actual) = classify_format_name(declared.as_str()).known() else {
            return false;
        };
        actual
    } else {
        let Ok(buffer) = source.primary_buffer() else {
            return false;
        };
        let Ok(text) = std::str::from_utf8(buffer.content_bytes()) else {
            return false;
        };
        match classify_json_text(text) {
            JsonClass::Case(Detection::Known(found)) => found,
            _ => return false,
        }
    };
    requested == actual
}

fn echo_retained_source(module: &PioModule<PioValue>, format: &str) -> Option<Vec<u8>> {
    if !retained_source_matches_case_format(module, format) {
        return None;
    }
    let source = module.source()?;
    let buffer = source.primary_buffer().ok()?;
    let bytes = buffer.bytes();
    bmopf_echo_allowed(format, bytes).then(|| bytes.to_vec())
}

fn unsupported_type(module: &PioModule<PioValue>, format: &str) -> Error {
    Error::new(
        &codes::REQUEST_EMIT_UNSUPPORTED_VALUE_TYPE,
        format!(
            "a {} module cannot be emitted as {format}; serialize writes PowerIO IR",
            module.value().type_name()
        ),
    )
}

fn unknown_format(format: &str) -> Error {
    // The descriptor still resolves the token in a build without the GridFM
    // emitter, so the refusal names the missing feature rather than the name.
    if cfg!(not(feature = "gridfm")) && is_gridfm_dir(format) {
        return Error::new(
            &codes::REQUEST_EMIT_UNKNOWN_FORMAT,
            format!(
                "{format} names the GridFM Parquet directory format, which this build compiled without the `gridfm` feature"
            ),
        );
    }
    Error::new(
        &codes::REQUEST_EMIT_UNKNOWN_FORMAT,
        format!("{format} is not a recognized target format name"),
    )
}

/// Facade emission options. Defaults preserve the ordinary source-echo and
/// canonical writer behavior for every format.
#[derive(Clone, Debug, Default)]
#[non_exhaustive]
pub struct EmitOptions {
    /// Fresh SINCAL generation is experimental and must be requested explicitly.
    /// When present, this bypasses retained-source echo even for unchanged input.
    #[cfg(feature = "sincal")]
    pub sincal_experimental: Option<crate::SincalExperimentalOptions>,
}

/// Emit one module as `format` into `output`. The concrete value routes to its
/// grid exchange format implementation. PowerIO IR uses [`crate::serialize`]
/// instead.
///
/// `output` names the file or directory to write, or is a
/// [`powerio_core::Destination`], which is how a memory destination and its
/// artifact root name are given.
///
/// # Errors
/// `REQUEST.EMIT.UNKNOWN_FORMAT` for a format name nothing recognizes,
/// `REQUEST.EMIT.UNSUPPORTED_VALUE_TYPE` for a value the
/// named format cannot state, and the family writer's own failure otherwise.
///
/// # Panics
/// Never on external input: the fixed artifact names are valid by
/// construction, and the solution columns a family writer reads are length
/// checked by the solution constructors.
pub fn emit<T>(
    module: &PioModule<T>,
    format: &str,
    output: impl powerio_core::IntoDestination,
) -> Result<EmitResult, Error>
where
    T: Clone + Into<PioValue>,
{
    emit_with_options(module, format, &EmitOptions::default(), output)
}

/// Emit with explicit facade options. An experimental SINCAL request always
/// creates fresh typed output; it does not fall back to retained source echo.
/// The default options are equivalent to [`emit`].
///
/// # Errors
/// The same failures as [`emit`], invalid options for the selected format/value,
/// or unsupported physics in the explicitly selected experimental profile.
pub fn emit_with_options<T>(
    module: &PioModule<T>,
    format: &str,
    options: &EmitOptions,
    output: impl powerio_core::IntoDestination,
) -> Result<EmitResult, Error>
where
    T: Clone + Into<PioValue>,
{
    let module = module.clone().map_value(Into::into);
    if powerio_tx::format::parse_target_format(format)
        != Some(powerio_tx::TargetFormat::MatpowerAcDc)
        && contains_ac_dc_equipment(module.value())
    {
        let e = powerio_tx::Error::UnsupportedAcDc;
        return Err(Error::new(e.code(), e.to_string()));
    }
    let destination = output.into_destination()?;
    #[cfg(feature = "sincal")]
    if let Some(options) = &options.sincal_experimental {
        return crate::sincal_write::emit(&module, format, options, destination);
    }
    // Without the sincal feature no option changes emission yet.
    #[cfg(not(feature = "sincal"))]
    let _: &EmitOptions = options;
    let result = emit_dynamic(&module, format, destination)?;
    let from_sincal = module.sources().iter().any(|source| {
        source
            .format()
            .is_some_and(|f| is_sincal_format(f.as_str()))
    });
    if from_sincal
        && !is_sincal_format(format)
        && !result.diagnostics().iter().any(|d| {
            matches!(
                d.code(),
                "EMIT.SINCAL.RETAINED_SOURCE_OMITTED" | "EMIT.DIST.SINCAL_RETAINED_SOURCE_OMITTED"
            )
        })
    {
        Ok(result.__with_diagnostics(vec![Diagnostic::of(
            &powerio_tx::diagnostics::codes::EMIT_SINCAL_RETAINED_SOURCE_OMITTED,
            "Cross-format emission includes the typed electrical profile; fault, dynamic, protection, diagram, result and other native source-only data are omitted.",
        )]))
    } else {
        Ok(result)
    }
}

fn calculation_data_omitted(value_type: &str, format: &str) -> Diagnostic {
    Diagnostic::of(
        &codes::EMIT_CALCULATION_DATA_OMITTED,
        format!(
            "{format} represents a grid case, not the complete {value_type}; emitted its electrical network"
        ),
    )
}

fn solution_data_omitted(value_type: &str, format: &str) -> Diagnostic {
    Diagnostic::of(
        &codes::EMIT_SOLUTION_DATA_OMITTED,
        format!(
            "{format} cannot represent every {value_type} result; emitted the network values it supports, while PowerIO IR retains the complete solution"
        ),
    )
}

fn relaxation_data_omitted(format: &str) -> Diagnostic {
    Diagnostic::of(
        &codes::EMIT_RELAXATION_DATA_OMITTED,
        format!(
            "{format} cannot represent SOCWR W-space values or the objective lower bound; emitted the instance network without treating the relaxation as an AC power flow solution"
        ),
    )
}

fn operating_point_data_omitted(format: &str) -> Diagnostic {
    Diagnostic::of(
        &codes::EMIT_OPERATING_POINT_DATA_OMITTED,
        format!(
            "{format} has no source-neutral field for net bus injection columns; emitted the other operating point quantities"
        ),
    )
}

/// Project one scalar inventory and the time-dependent attributes needed by
/// the Python binary writers. Keep at most one additional operating point live.
#[doc(hidden)]
pub fn __pypsa_series(
    module: &PioModule<PioValue>,
    max_bytes: usize,
) -> Result<(EmitResult, powerio_tx::format::PypsaColumns), Error> {
    let PioValue::TimeSeries(series) = module.value() else {
        return Err(unsupported_type(module, "pypsa-csv"));
    };
    // A retained folder already carries the whole axis, native names and
    // source-only components. Import that inventory once without projecting.
    if let Some(artifacts) = echo_retained_directory(module, "pypsa-csv")? {
        let result = Destination::memory("case")?.__commit_artifacts(
            true,
            powerio_core::Fidelity::ExactSameFormat,
            artifacts,
            Vec::new(),
        )?;
        return Ok((result, powerio_tx::format::PypsaColumns::new()));
    }
    let mut diagnostics = Vec::new();
    let points = series.iter().map(|(_, value)| {
        let (network, findings) = __balanced_projection(value, "pypsa-csv")
            .ok_or_else(|| unsupported_type(module, "pypsa-csv"))?;
        diagnostics.extend(findings);
        Ok(network)
    });
    let (result, frames) = powerio_tx::format::__emit_pypsa_series(points, max_bytes)?;
    Ok((result.__with_diagnostics(diagnostics), frames))
}

pub(crate) fn network_with_balanced_operating_point(
    point: &OperatingPoint<BalancedNetwork>,
    format: &str,
) -> (BalancedNetwork, Vec<Diagnostic>) {
    let mut network = point.network().clone();
    let mut overrides_electrical_state = false;

    if let Some(values) = point.values(BalancedOperatingPointQuantity::BusVoltageMagnitude) {
        overrides_electrical_state = true;
        for (bus, (_, value)) in network.buses_mut().iter_mut().zip(values) {
            bus.vm = value;
        }
    }
    if let Some(values) = point.values(BalancedOperatingPointQuantity::BusVoltageAngle) {
        overrides_electrical_state = true;
        for (bus, (_, value)) in network.buses_mut().iter_mut().zip(values) {
            bus.va = value.to_degrees();
        }
    }
    if let Some(values) = point.values(BalancedOperatingPointQuantity::GeneratorActivePower) {
        overrides_electrical_state = true;
        for (generator, (_, value)) in network.generators_mut().iter_mut().zip(values) {
            generator.pg = value;
        }
    }
    if let Some(values) = point.values(BalancedOperatingPointQuantity::GeneratorReactivePower) {
        overrides_electrical_state = true;
        for (generator, (_, value)) in network.generators_mut().iter_mut().zip(values) {
            generator.qg = value;
        }
    }
    if let Some(values) = point.values(BalancedOperatingPointQuantity::GeneratorVoltageSetpoint) {
        overrides_electrical_state = true;
        for (generator, (_, value)) in network.generators_mut().iter_mut().zip(values) {
            generator.vg = value;
        }
    }
    if let Some(flags) = point.flags(BalancedOperatingPointFlag::GeneratorInService) {
        overrides_electrical_state = true;
        for (generator, (_, value)) in network.generators_mut().iter_mut().zip(flags) {
            generator.in_service = value;
        }
    }
    if let Some(values) = point.values(BalancedOperatingPointQuantity::LoadActivePower) {
        overrides_electrical_state = true;
        for (load, (_, value)) in network.loads_mut().iter_mut().zip(values) {
            load.p = value;
        }
    }
    if let Some(values) = point.values(BalancedOperatingPointQuantity::LoadReactivePower) {
        overrides_electrical_state = true;
        for (load, (_, value)) in network.loads_mut().iter_mut().zip(values) {
            load.q = value;
        }
    }
    if let Some(flags) = point.flags(BalancedOperatingPointFlag::BranchInService) {
        overrides_electrical_state = true;
        for (branch, (_, value)) in network.branches_mut().iter_mut().zip(flags) {
            branch.in_service = value;
        }
    }
    if let Some(values) = point.values(BalancedOperatingPointQuantity::BranchTapRatio) {
        overrides_electrical_state = true;
        for (branch, (_, value)) in network.branches_mut().iter_mut().zip(values) {
            branch.tap = value;
        }
    }
    if let Some(values) = point.values(BalancedOperatingPointQuantity::BranchPhaseShift) {
        overrides_electrical_state = true;
        for (branch, (_, value)) in network.branches_mut().iter_mut().zip(values) {
            branch.shift = value;
        }
    }
    if let Some(flags) = point.flags(BalancedOperatingPointFlag::SwitchClosed) {
        overrides_electrical_state = true;
        for (switch, (_, value)) in network.switches_mut().iter_mut().zip(flags) {
            switch.closed = value;
        }
    }

    let has_unrepresented_injections = point
        .values(BalancedOperatingPointQuantity::BusActiveInjection)
        .is_some()
        || point
            .values(BalancedOperatingPointQuantity::BusReactiveInjection)
            .is_some();
    let mut diagnostics: Vec<_> = has_unrepresented_injections
        .then(|| operating_point_data_omitted(format))
        .into_iter()
        .collect();
    // An operating-point column describes a new state, not a solved branch
    // result. Even an unchanged first point of a series must not inherit flows
    // that later points cannot supply. A point with no overrides keeps them.
    if (overrides_electrical_state || has_unrepresented_injections)
        && clear_branch_results(&mut network)
    {
        diagnostics.push(Diagnostic::of(
            &codes::EMIT_OPERATING_POINT_DATA_OMITTED,
            format!("{format}: base-network branch results were cleared because operating-point columns supply a new electrical state without branch results"),
        ));
    }
    (network, diagnostics)
}

// Avoid copying the shared branch table when there are no flows to clear.
fn clear_branch_results(network: &mut BalancedNetwork) -> bool {
    let flow_keys = ["pf", "qf", "pt", "qt"];
    if !network
        .branches()
        .iter()
        .any(|b| b.solution.is_some() || flow_keys.iter().any(|key| b.extras.contains_key(*key)))
    {
        return false;
    }
    for branch in network.branches_mut() {
        branch.solution = None;
        for key in flow_keys {
            branch.extras.remove(key);
        }
    }
    true
}

fn network_with_multiconductor_operating_point(
    point: &OperatingPoint<powerio_dist::MulticonductorNetwork>,
    format: &str,
) -> (powerio_dist::MulticonductorNetwork, Vec<Diagnostic>) {
    let mut network = point.network().clone();

    if let Some(values) = point.values(MulticonductorOperatingPointQuantity::LoadActivePower) {
        let mut values = values.map(|(_, value)| value);
        for load in network.loads_mut() {
            for value in &mut load.p_nom {
                *value = values
                    .next()
                    .expect("an operating point has one value per load terminal");
            }
        }
        debug_assert!(values.next().is_none());
    }
    if let Some(values) = point.values(MulticonductorOperatingPointQuantity::LoadReactivePower) {
        let mut values = values.map(|(_, value)| value);
        for load in network.loads_mut() {
            for value in &mut load.q_nom {
                *value = values
                    .next()
                    .expect("an operating point has one value per load terminal");
            }
        }
        debug_assert!(values.next().is_none());
    }
    if let Some(values) = point.values(MulticonductorOperatingPointQuantity::GeneratorActivePower) {
        let mut values = values.map(|(_, value)| value);
        for generator in network.generators_mut() {
            for value in &mut generator.p_nom {
                *value = values
                    .next()
                    .expect("an operating point has one value per generator terminal");
            }
        }
        debug_assert!(values.next().is_none());
    }
    if let Some(values) = point.values(MulticonductorOperatingPointQuantity::GeneratorReactivePower)
    {
        let mut values = values.map(|(_, value)| value);
        for generator in network.generators_mut() {
            for value in &mut generator.q_nom {
                *value = values
                    .next()
                    .expect("an operating point has one value per generator terminal");
            }
        }
        debug_assert!(values.next().is_none());
    }
    if let Some(flags) = point.flags(MulticonductorOperatingPointFlag::SwitchClosed) {
        for (switch, (_, closed)) in network.switches_mut().iter_mut().zip(flags) {
            switch.open = !closed;
        }
    }

    let mut omitted = Vec::new();
    if point
        .values(MulticonductorOperatingPointQuantity::TerminalVoltageMagnitude)
        .is_some()
    {
        omitted.push("terminal voltage magnitude");
    }
    if point
        .values(MulticonductorOperatingPointQuantity::TerminalVoltageAngle)
        .is_some()
    {
        omitted.push("terminal voltage angle");
    }
    if point
        .values(MulticonductorOperatingPointQuantity::TransformerTap)
        .is_some()
    {
        omitted.push("transformer tap");
    }
    if point
        .values(MulticonductorOperatingPointQuantity::CapacitorSteps)
        .is_some()
    {
        omitted.push("capacitor steps");
    }
    let diagnostics = if omitted.is_empty() {
        Vec::new()
    } else {
        vec![Diagnostic::of(
            &codes::EMIT_OPERATING_POINT_DATA_OMITTED,
            format!(
                "{format} cannot represent these operating point quantities in the source-neutral network model: {}; emitted the other quantities",
                omitted.join(", ")
            ),
        )]
    };
    (network, diagnostics)
}

fn network_with_dc_pf_solution(solution: &powerio_prob::DcPfSolution) -> BalancedNetwork {
    let mut network = solution.network().clone();
    for bus in network.buses_mut() {
        bus.va = solution
            .bus_voltage_angle(bus.id)
            .expect("a solution contains one angle per network bus");
    }
    if let Some(dispatch) = solution.generator_dispatch() {
        for (generator, active_power) in network.generators_mut().iter_mut().zip(&dispatch.p_mw) {
            generator.pg = *active_power;
        }
        if !dispatch.q_mvar.is_empty() {
            for (generator, reactive_power) in
                network.generators_mut().iter_mut().zip(&dispatch.q_mvar)
            {
                generator.qg = *reactive_power;
            }
        }
    }
    network
}

fn network_with_ac_pf_solution(solution: &powerio_prob::AcPfSolution) -> BalancedNetwork {
    let mut network = solution.network().clone();
    for bus in network.buses_mut() {
        bus.vm = solution
            .bus_voltage_magnitude(bus.id)
            .expect("a solution contains one magnitude per network bus");
        bus.va = solution
            .bus_voltage_angle(bus.id)
            .expect("a solution contains one angle per network bus");
    }
    for (branch, identity) in network
        .branches_mut()
        .iter_mut()
        .zip(solution.branch_order())
    {
        branch.solution = Some(BranchSolution::new(
            solution
                .branch_from_active_flow(&identity)
                .expect("a solution contains one from active flow per branch"),
            solution
                .branch_from_reactive_flow(&identity)
                .expect("a solution contains one from reactive flow per branch"),
            solution
                .branch_to_active_flow(&identity)
                .expect("a solution contains one to active flow per branch"),
            solution
                .branch_to_reactive_flow(&identity)
                .expect("a solution contains one to reactive flow per branch"),
        ));
    }
    if let Some(dispatch) = solution.generator_dispatch() {
        for (generator, active_power) in network.generators_mut().iter_mut().zip(&dispatch.p_mw) {
            generator.pg = *active_power;
        }
        if !dispatch.q_mvar.is_empty() {
            for (generator, reactive_power) in
                network.generators_mut().iter_mut().zip(&dispatch.q_mvar)
            {
                generator.qg = *reactive_power;
            }
        }
    }
    network
}

fn network_with_dc_opf_solution(solution: &powerio_prob::DcOpfSolution) -> BalancedNetwork {
    let mut network = solution.network().clone();
    for bus in network.buses_mut() {
        bus.va = solution
            .bus_voltage_angle(bus.id)
            .expect("a solution contains one angle per network bus");
    }
    for (generator, identity) in network
        .generators_mut()
        .iter_mut()
        .zip(solution.generator_order())
    {
        generator.pg = solution
            .generator_active_power(&identity)
            .expect("a solution contains one active power per generator");
    }
    network
}

pub(crate) fn network_with_ac_opf_solution(
    solution: &powerio_prob::AcOpfSolution,
) -> BalancedNetwork {
    let mut network = solution.network().clone();
    for bus in network.buses_mut() {
        bus.vm = solution
            .bus_voltage_magnitude(bus.id)
            .expect("a solution contains one magnitude per network bus");
        bus.va = solution
            .bus_voltage_angle(bus.id)
            .expect("a solution contains one angle per network bus");
    }
    for (branch, identity) in network
        .branches_mut()
        .iter_mut()
        .zip(solution.branch_order())
    {
        branch.solution = Some(BranchSolution::new(
            solution
                .branch_from_active_flow(&identity)
                .expect("a solution contains one from active flow per branch"),
            solution
                .branch_from_reactive_flow(&identity)
                .expect("a solution contains one from reactive flow per branch"),
            solution
                .branch_to_active_flow(&identity)
                .expect("a solution contains one to active flow per branch"),
            solution
                .branch_to_reactive_flow(&identity)
                .expect("a solution contains one to reactive flow per branch"),
        ));
    }
    for (generator, identity) in network
        .generators_mut()
        .iter_mut()
        .zip(solution.generator_order())
    {
        generator.pg = solution
            .generator_active_power(&identity)
            .expect("a solution contains one active power per generator");
        generator.qg = solution
            .generator_reactive_power(&identity)
            .expect("a solution contains one reactive power per generator");
    }
    network
}

fn emit_balanced_network(
    module: &PioModule<PioValue>,
    network: &BalancedNetwork,
    format: &str,
    destination: Destination,
    preserve_retained_source: bool,
    diagnostics: Vec<Diagnostic>,
) -> Result<EmitResult, Error> {
    let typed = typed_sibling(module, network.clone())?;
    let typed = if preserve_retained_source && retained_source_matches_case_format(module, format) {
        typed
    } else {
        typed.sever_source()
    };
    let result = if is_pypsa_dir(format) {
        powerio_tx::__emit_pypsa_csv(&typed, destination)
    } else {
        #[cfg(feature = "gridfm")]
        if is_gridfm_dir(format) {
            let mut diagnostics = diagnostics;
            let dataset = powerio_matrix::build_gridfm_dataset(
                network,
                0,
                &powerio_matrix::GridfmOptions::default(),
            )
            .map_err(|error| Error::new(error.code(), error.to_string()).with_cause(error))?;
            diagnostics.extend(dataset.diagnostics);
            return destination.__commit_artifacts(
                true,
                powerio_core::Fidelity::Canonical,
                dataset.artifacts,
                diagnostics,
            );
        }
        let Some(target) = powerio_tx::format::parse_target_format(format) else {
            return Err(unknown_format(format));
        };
        powerio_tx::emit(&typed, target, destination)
    }?;
    Ok(result.__with_diagnostics(diagnostics))
}

fn emit_multiconductor_network(
    module: &PioModule<PioValue>,
    network: powerio_dist::MulticonductorNetwork,
    format: &str,
    destination: Destination,
    preserve_retained_source: bool,
    diagnostics: Vec<Diagnostic>,
) -> Result<EmitResult, Error> {
    let Some(target) = powerio_dist::parse_dist_target_format(format) else {
        return Err(unknown_format(format));
    };
    let typed = typed_sibling(module, network)?;
    let retained_project = matches!(
        target,
        powerio_dist::DistTargetFormat::Dss
            | powerio_dist::DistTargetFormat::Gridlabd
            | powerio_dist::DistTargetFormat::GridlabdArras
    ) && module
        .source()
        .and_then(powerio_core::Source::format)
        .and_then(|id| powerio_dist::parse_dist_target_format(id.as_str()))
        == Some(target);
    let typed = if preserve_retained_source
        && (retained_project || retained_source_matches_case_format(module, format))
    {
        typed
    } else {
        typed.sever_source()
    };
    powerio_dist::emit(&typed, target, destination)
        .map(|result| result.__with_diagnostics(diagnostics))
}

fn emit_goc3_solution(
    solution: &powerio_prob::AcScucSolution,
    destination: Destination,
) -> Result<EmitResult, Error> {
    let text = powerio_prob::__internal::__emit_goc3_output(solution)?;
    let artifact = powerio_core::MemoryArtifact::new(
        powerio_core::ArtifactPath::new("solution.json")
            .expect("static name is a valid artifact path"),
        text.into_bytes(),
    );
    destination.__commit_artifacts(
        false,
        powerio_core::Fidelity::Canonical,
        vec![artifact],
        Vec::new(),
    )
}

/// Write one geographic layer as the canonical `.geo.json` document. No grid
/// exchange format states a standalone layer, so any other target is refused
/// by value type.
fn emit_geo_layer(
    layer: &powerio_tx::GeoLayer,
    format: &str,
    destination: Destination,
) -> Result<EmitResult, Error> {
    if !crate::is_geo_layer_token(format) {
        // A `.pwd` display reads into a layer but has no writer, so naming it
        // as the target is a different mistake from naming a grid case.
        return Err(if crate::is_pwd_display_token(format) {
            Error::new(
                &codes::REQUEST_EMIT_UNSUPPORTED_VALUE_TYPE,
                format!(
                    "{format} names the PowerWorld display file, which has no writer; write the layer as `geo-json`"
                ),
            )
        } else if known_format_name(format) {
            Error::new(
                &codes::REQUEST_EMIT_UNSUPPORTED_VALUE_TYPE,
                format!(
                    "{format} states a grid case, not powerio.GeoLayer; write a layer as `geo-json` or place it onto a case with apply_geo_layer"
                ),
            )
        } else {
            unknown_format(format)
        });
    }
    let text = layer
        .to_geojson_checked()
        .map_err(|error| Error::new(error.code(), error.to_string()).with_cause(error))?;
    let artifact = powerio_core::MemoryArtifact::new(
        powerio_core::ArtifactPath::new(powerio_tx::geo::GEO_LAYER_EXTENSION)
            .expect("static name is a valid artifact path"),
        text.into_bytes(),
    );
    destination.__commit_artifacts(
        false,
        powerio_core::Fidelity::Canonical,
        vec![artifact],
        Vec::new(),
    )
}

/// Emit a water network as EPANET `.inp`: the retained source bytes when the
/// module still holds the `.inp` it was parsed from, else the canonical text.
fn emit_water_network(
    module: &PioModule<PioValue>,
    network: &powerio_water::WaterNetwork,
    format: &str,
    destination: Destination,
) -> Result<EmitResult, Error> {
    if !powerio_water::is_inp_token(format) {
        return Err(if known_format_name(format) {
            Error::new(
                &codes::REQUEST_EMIT_UNSUPPORTED_VALUE_TYPE,
                format!(
                    "{format} states a grid case, not powerio.WaterNetwork; write a water network as `{}`",
                    powerio_water::EPANET_INP
                ),
            )
        } else {
            unknown_format(format)
        });
    }
    let retained = module.source().and_then(|source| {
        source
            .format()
            .is_some_and(|f| f.as_str() == powerio_water::EPANET_INP)
            .then(|| source.primary_buffer().ok())
            .flatten()
            .map(|buffer| buffer.bytes().to_vec())
    });
    let (fidelity, bytes) = match retained {
        Some(bytes) => (powerio_core::Fidelity::ExactSameFormat, bytes),
        None => (
            powerio_core::Fidelity::Canonical,
            powerio_water::inp::write_inp(network).into_bytes(),
        ),
    };
    let artifact = powerio_core::MemoryArtifact::new(
        powerio_core::ArtifactPath::new("network.inp")
            .expect("static name is a valid artifact path"),
        bytes,
    );
    destination.__commit_artifacts(false, fidelity, vec![artifact], Vec::new())
}

/// The three PSS/E contingency analysis files that a module value can be, or
/// `None` for every other value.
fn contingency_file_of_value(value: &PioValue) -> Option<crate::ContingencyFile> {
    match value {
        PioValue::ContingencySet(_) => Some(crate::ContingencyFile::Con),
        PioValue::SubsystemSet(_) => Some(crate::ContingencyFile::Sub),
        PioValue::MonitoredSet(_) => Some(crate::ContingencyFile::Mon),
        _ => None,
    }
}

/// The module's retained source bytes when the value is a PSS/E contingency
/// analysis file and `format` names that same file. The three tokens are not
/// grid case names, so `retained_source_matches_case_format` never claims
/// them; this is the same rule stated over the contingency tokens.
fn retained_contingency_source(module: &PioModule<PioValue>, format: &str) -> Option<Vec<u8>> {
    let kind = contingency_file_of_value(module.value())?;
    if crate::contingency_file_of_token(format)? != kind {
        return None;
    }
    let source = module.source()?;
    if source.acquired_buffers().len() != 1 {
        return None;
    }
    if crate::contingency_file_of_token(source.format()?.as_str())? != kind {
        return None;
    }
    Some(source.primary_buffer().ok()?.bytes().to_vec())
}

/// Write one PSS/E contingency analysis file as canonical text. Each of the
/// three files is its own target: a `.con` written as `psse-sub` would state
/// a different grammar, so only the token naming this value's own file is
/// accepted.
fn emit_contingency_file(
    value: &PioValue,
    kind: crate::ContingencyFile,
    format: &str,
    destination: Destination,
) -> Result<EmitResult, Error> {
    if crate::contingency_file_of_token(format) != Some(kind) {
        return Err(if crate::contingency_file_of_token(format).is_some() {
            Error::new(
                &codes::REQUEST_EMIT_UNSUPPORTED_VALUE_TYPE,
                format!(
                    "{format} names another PSS/E contingency analysis file, not {}; write this one as `{}`",
                    kind.type_name(),
                    kind.token()
                ),
            )
        } else if known_format_name(format) {
            Error::new(
                &codes::REQUEST_EMIT_UNSUPPORTED_VALUE_TYPE,
                format!(
                    "{format} states a grid case, not {}; write this file as `{}`",
                    kind.type_name(),
                    kind.token()
                ),
            )
        } else {
            unknown_format(format)
        });
    }
    let text = match value {
        PioValue::ContingencySet(set) => set.to_con(),
        PioValue::SubsystemSet(set) => set.to_sub(),
        PioValue::MonitoredSet(set) => set.to_mon(),
        _ => unreachable!("the value variant selected the file kind"),
    };
    let artifact = powerio_core::MemoryArtifact::new(
        powerio_core::ArtifactPath::new(kind.artifact_name())
            .expect("static name is a valid artifact path"),
        text.into_bytes(),
    );
    destination.__commit_artifacts(
        false,
        powerio_core::Fidelity::Canonical,
        vec![artifact],
        Vec::new(),
    )
}

fn contains_ac_dc_equipment(value: &PioValue) -> bool {
    let network = match value {
        PioValue::BalancedNetwork(n) => Some(n),
        PioValue::BalancedOperatingPoint(p) => Some(p.network()),
        PioValue::TimeSeries(s) => return s.iter().any(|(_, v)| contains_ac_dc_equipment(v)),
        PioValue::ScenarioSet(s) => {
            return s
                .iter()
                .any(|entry| contains_ac_dc_equipment(entry.value()));
        }
        PioValue::AcOtsInstance(i) => Some(i.network()),
        PioValue::DcPfSolution(s) => Some(s.network()),
        PioValue::AcPfSolution(s) => Some(s.network()),
        PioValue::DcOpfSolution(s) => Some(s.network()),
        PioValue::AcOpfSolution(s) => Some(s.network()),
        PioValue::SocwrOpfSolution(s) => Some(s.network()),
        PioValue::AcScucSolution(s) => Some(s.instance().network()),
        PioValue::AcOtsSolution(s) => Some(s.network()),
        _ => balanced_calculation_network(value),
    };
    network.is_some_and(|n| n.ac_dc_equivalent().is_some())
}

fn balanced_calculation_network(value: &PioValue) -> Option<&BalancedNetwork> {
    match value {
        PioValue::DcPfInstance(instance) => Some(instance.network()),
        PioValue::AcPfInstance(instance) => Some(instance.network()),
        PioValue::DcOpfInstance(instance) => Some(instance.network()),
        PioValue::AcOpfInstance(instance) => Some(instance.network()),
        PioValue::AcScucInstance(instance) => Some(instance.network()),
        _ => None,
    }
}

fn multiconductor_calculation_network(
    value: &PioValue,
) -> Option<&powerio_dist::MulticonductorNetwork> {
    match value {
        PioValue::McAcPfInstance(instance) => Some(instance.network()),
        PioValue::McAcOpfInstance(instance) => Some(instance.network()),
        PioValue::McSequentialSimulation(sim) => Some(sim.network()),
        // The source network, not the prepared formulation network: emitting
        // the latter would silently drop lowered and omitted components.
        PioValue::LinDist3FlowPfInstance(instance) => Some(instance.source_network()),
        PioValue::LinDist3FlowOpfInstance(instance) => Some(instance.source_network()),
        _ => None,
    }
}

/// The physical case represented by a balanced value on a fresh write.
/// Shared by scalar writers and the optional Python transports.
#[doc(hidden)]
pub fn __balanced_projection<'a>(
    value: &'a PioValue,
    format: &str,
) -> Option<(Cow<'a, BalancedNetwork>, Vec<Diagnostic>)> {
    if let Some(network) = balanced_calculation_network(value) {
        return Some((
            Cow::Borrowed(network),
            vec![calculation_data_omitted(value.type_name(), format)],
        ));
    }
    let network = match value {
        PioValue::BalancedNetwork(net) => return Some((Cow::Borrowed(net), Vec::new())),
        PioValue::BalancedOperatingPoint(point) => {
            let (network, diagnostics) = network_with_balanced_operating_point(point, format);
            return Some((Cow::Owned(network), diagnostics));
        }
        PioValue::DcPfSolution(s) => Cow::Owned(network_with_dc_pf_solution(s)),
        PioValue::AcPfSolution(s) => Cow::Owned(network_with_ac_pf_solution(s)),
        PioValue::DcOpfSolution(s) => Cow::Owned(network_with_dc_opf_solution(s)),
        PioValue::AcOpfSolution(s) => Cow::Owned(network_with_ac_opf_solution(s)),
        PioValue::AcScucSolution(s) => Cow::Borrowed(s.instance().network()),
        PioValue::SocwrOpfSolution(s) => {
            return Some((
                Cow::Borrowed(s.network()),
                vec![relaxation_data_omitted(format)],
            ));
        }
        _ => return None,
    };
    Some((
        network,
        vec![solution_data_omitted(value.type_name(), format)],
    ))
}

fn emit_network_or_calculation(
    module: &PioModule<PioValue>,
    format: &str,
    destination: Destination,
) -> Result<EmitResult, Error> {
    if matches!(module.value(), PioValue::AcScucInstance(_)) && is_goc3(format) {
        return Err(unsupported_type(module, format));
    }
    if let Some((network, diagnostics)) = __balanced_projection(module.value(), format) {
        let preserve_source = matches!(module.value(), PioValue::BalancedNetwork(_));
        return emit_balanced_network(
            module,
            &network,
            format,
            destination,
            preserve_source,
            diagnostics,
        );
    }
    if let Some(network) = multiconductor_calculation_network(module.value()) {
        return emit_multiconductor_network(
            module,
            network.clone(),
            format,
            destination,
            false,
            vec![calculation_data_omitted(module.value().type_name(), format)],
        );
    }
    match &module.value() {
        PioValue::MulticonductorNetwork(network) => emit_multiconductor_network(
            module,
            network.clone(),
            format,
            destination,
            true,
            Vec::new(),
        ),
        PioValue::MulticonductorOperatingPoint(point) => {
            let (network, diagnostics) = network_with_multiconductor_operating_point(point, format);
            emit_multiconductor_network(module, network, format, destination, false, diagnostics)
        }
        _ => unreachable!("caller selected a value that is not a network or calculation"),
    }
}

fn emit_multiconductor_solution_network(
    module: &PioModule<PioValue>,
    network: &powerio_dist::MulticonductorNetwork,
    format: &str,
    destination: Destination,
) -> Result<EmitResult, Error> {
    emit_multiconductor_network(
        module,
        network.clone(),
        format,
        destination,
        false,
        vec![solution_data_omitted(module.value().type_name(), format)],
    )
}

fn emit_solution(
    module: &PioModule<PioValue>,
    format: &str,
    destination: Destination,
) -> Result<EmitResult, Error> {
    if let PioValue::AcScucSolution(solution) = module.value()
        && is_goc3(format)
    {
        return emit_goc3_solution(solution, destination);
    }
    if let Some((network, diagnostics)) = __balanced_projection(module.value(), format) {
        return emit_balanced_network(module, &network, format, destination, false, diagnostics);
    }
    match &module.value() {
        PioValue::McAcPfSolution(solution) => {
            emit_multiconductor_solution_network(module, solution.network(), format, destination)
        }
        PioValue::McAcOpfSolution(solution) => {
            emit_multiconductor_solution_network(module, solution.network(), format, destination)
        }
        PioValue::LinDist3FlowPfSolution(solution) => emit_multiconductor_solution_network(
            module,
            solution.instance().source_network(),
            format,
            destination,
        ),
        PioValue::LinDist3FlowOpfSolution(solution) => emit_multiconductor_solution_network(
            module,
            solution.instance().source_network(),
            format,
            destination,
        ),
        _ => unreachable!("caller selected a value that is not a solution"),
    }
}

/// Refuses a `bmopf-json@<version>` request. PowerIO writes one BMOPF, as
/// `bmopf-json`, so a token naming a version selects nothing.
fn refuse_bmopf_version_suffix(format: &str) -> Result<(), Error> {
    if format.starts_with("bmopf-json@") {
        return Err(Error::new(
            &codes::REQUEST_EMIT_UNKNOWN_FORMAT,
            format!("{format} names a BMOPF version; PowerIO writes one BMOPF, as `bmopf-json`"),
        ));
    }
    Ok(())
}

/// Whether retained BMOPF source bytes may be echoed: only a document that
/// states the schema PowerIO writes. A document from an older draft, or
/// stating none, is written fresh instead.
fn bmopf_echo_allowed(format: &str, bytes: &[u8]) -> bool {
    powerio_dist::parse_dist_target_format(format)
        != Some(powerio_dist::DistTargetFormat::BmopfJson)
        || std::str::from_utf8(bytes).is_ok_and(powerio_dist::bmopf::__states_written_version)
}

pub(crate) fn is_sincal_format(format: &str) -> bool {
    crate::resolve_format(format).is_some_and(|f| {
        matches!(
            f.token,
            "sincal" | "sincal-balanced" | "sincal-multiconductor"
        )
    })
}

/// Binary retained-source echo is separate from fresh electrical writing.
#[cfg(feature = "sincal")]
fn echo_sincal(
    module: &PioModule<PioValue>,
    format: &str,
    destination: Destination,
) -> Result<EmitResult, Error> {
    if !matches!(
        module.value(),
        PioValue::BalancedNetwork(_) | PioValue::MulticonductorNetwork(_)
    ) {
        return Err(unsupported_type(module, "sincal"));
    }
    let target = crate::resolve_format(format).map(|f| f.token);
    if matches!(
        (target, module.value()),
        (Some("sincal-balanced"), PioValue::MulticonductorNetwork(_))
            | (Some("sincal-multiconductor"), PioValue::BalancedNetwork(_))
    ) {
        return Err(unsupported_type(module, format));
    }
    let source = module.source().filter(|source| source.format().is_some_and(|f| is_sincal_format(f.as_str())))
        .ok_or_else(|| Error::new(&powerio_tx::diagnostics::codes::EMIT_SINCAL_FRESH_UNSUPPORTED,
            "SINCAL currently supports unchanged retained-source echo only. Edited, constructed, or IR-restored networks require the separate experimental fresh writer."))?;
    let primary = source.primary_buffer()?;
    // deserialize retains the IR document as its acquired source. A caller
    // supplying a native format hint must not relabel those JSON bytes as a
    // SINCAL project and enable an invalid native echo.
    if !primary.bytes().starts_with(b"SQLite format 3\0")
        && !primary.bytes().starts_with(b"PK\x03\x04")
        && !primary.bytes().starts_with(b"\0\x01\0\0Standard Jet DB\0")
    {
        return Err(Error::new(
            &powerio_tx::diagnostics::codes::EMIT_SINCAL_FRESH_UNSUPPORTED,
            "The retained bytes are not a native SINCAL database or archive; source metadata alone cannot enable native echo.",
        ));
    }
    destination.__commit_artifacts(
        false,
        powerio_core::Fidelity::ExactSameFormat,
        vec![powerio_core::MemoryArtifact::new(
            powerio_core::ArtifactPath::new("case.sinx")?,
            primary.bytes().to_vec(),
        )],
        Vec::new(),
    )
}

fn emit_egret_series(
    module: &PioModule<PioValue>,
    series: &crate::PioTimeSeries,
    format: &str,
    destination: Destination,
) -> Result<EmitResult, Error> {
    let mut diagnostics = Vec::new();
    let networks = series
        .iter()
        .map(|(_, value)| match value {
            PioValue::BalancedNetwork(network) => Ok(network.clone()),
            PioValue::BalancedOperatingPoint(point) => {
                let (network, findings) = network_with_balanced_operating_point(point, format);
                for finding in findings {
                    if !diagnostics.contains(&finding) {
                        diagnostics.push(finding);
                    }
                }
                Ok(network)
            }
            _ => Err(unsupported_type(module, format)),
        })
        .collect::<Result<Vec<_>, Error>>()?;
    let typed = powerio_core::TimeSeries::new(series.time_points().to_vec(), networks)?;
    powerio_tx::format::__emit_egret_time_series(&typed, destination)
        .map(|result| result.__with_diagnostics(diagnostics))
}

fn emit_dynamic(
    module: &PioModule<PioValue>,
    format: &str,
    destination: Destination,
) -> Result<EmitResult, Error> {
    if is_sincal_format(format) {
        #[cfg(feature = "sincal")]
        return echo_sincal(module, format, destination);
        #[cfg(not(feature = "sincal"))]
        return Err(crate::sincal_feature_disabled());
    }
    refuse_bmopf_version_suffix(format)?;
    if let Some(artifacts) = echo_retained_directory(module, format)? {
        return destination.__commit_artifacts(
            true,
            powerio_core::Fidelity::ExactSameFormat,
            artifacts,
            Vec::new(),
        );
    }

    // A parse-only calculation format can still reproduce an unchanged
    // retained source exactly. A derived module has no retained source, so a
    // solved result never falls through to stale input bytes here. A
    // sequential simulation keeps its DSS script as provenance only: echoing
    // it would emit the profiles, controls, and `Solve` the network-only
    // projection omits, and only for a one-buffer deck.
    if !matches!(
        &module.value(),
        PioValue::BalancedNetwork(_)
            | PioValue::MulticonductorNetwork(_)
            | PioValue::McSequentialSimulation(_)
    ) && let Some(bytes) = echo_retained_source(module, format)
    {
        let artifact = powerio_core::MemoryArtifact::new(
            powerio_core::ArtifactPath::new("case").expect("static name is a valid artifact path"),
            bytes,
        );
        return destination.__commit_artifacts(
            false,
            powerio_core::Fidelity::ExactSameFormat,
            vec![artifact],
            Vec::new(),
        );
    }

    if let PioValue::GeoLayer(layer) = &module.value() {
        return emit_geo_layer(layer, format, destination);
    }

    if let PioValue::WaterNetwork(network) = &module.value() {
        return emit_water_network(module, network, format, destination);
    }

    if let Some(kind) = contingency_file_of_value(module.value()) {
        if let Some(bytes) = retained_contingency_source(module, format) {
            let artifact = powerio_core::MemoryArtifact::new(
                powerio_core::ArtifactPath::new(kind.artifact_name())
                    .expect("static name is a valid artifact path"),
                bytes,
            );
            return destination.__commit_artifacts(
                false,
                powerio_core::Fidelity::ExactSameFormat,
                vec![artifact],
                Vec::new(),
            );
        }
        return emit_contingency_file(module.value(), kind, format, destination);
    }

    match &module.value() {
        PioValue::TimeSeries(series)
            if powerio_tx::format::parse_target_format(format)
                == Some(powerio_tx::TargetFormat::EgretJson) =>
        {
            emit_egret_series(module, series, format, destination)
        }
        PioValue::BalancedNetwork(_)
        | PioValue::MulticonductorNetwork(_)
        | PioValue::BalancedOperatingPoint(_)
        | PioValue::MulticonductorOperatingPoint(_)
        | PioValue::DcPfInstance(_)
        | PioValue::AcPfInstance(_)
        | PioValue::DcOpfInstance(_)
        | PioValue::AcOpfInstance(_)
        | PioValue::McAcPfInstance(_)
        | PioValue::McAcOpfInstance(_)
        | PioValue::McSequentialSimulation(_)
        | PioValue::LinDist3FlowPfInstance(_)
        | PioValue::LinDist3FlowOpfInstance(_)
        | PioValue::AcScucInstance(_) => emit_network_or_calculation(module, format, destination),
        PioValue::DcPfSolution(_)
        | PioValue::AcPfSolution(_)
        | PioValue::DcOpfSolution(_)
        | PioValue::AcOpfSolution(_)
        | PioValue::SocwrOpfSolution(_)
        | PioValue::McAcPfSolution(_)
        | PioValue::McAcOpfSolution(_)
        | PioValue::LinDist3FlowPfSolution(_)
        | PioValue::LinDist3FlowOpfSolution(_)
        | PioValue::AcScucSolution(_) => emit_solution(module, format, destination),
        _ => {
            if known_format_name(format) {
                Err(unsupported_type(module, format))
            } else {
                Err(unknown_format(format))
            }
        }
    }
}

/// True when `format` is a name some family recognizes, used to tell "wrong
/// kind for this format" apart from "no such format".
fn known_format_name(format: &str) -> bool {
    crate::resolve_format(format).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;
    use powerio_core::{
        DiagnosticCode, DiagnosticSeverity, HistoryEntry, HistoryId, HistoryKind, Producer,
        SourceDescriptor, SourceId, SourceMapEntry, SourceRelation, SourceSpan,
    };
    use powerio_tx::{BalancedNetwork, Bus, BusId, BusType};

    #[test]
    fn a_typed_writer_sibling_preserves_every_common_record() {
        let network = BalancedNetwork::in_memory(
            "records",
            100.0,
            vec![Bus::new(BusId(1), BusType::Ref, 230.0)],
            vec![],
        );
        let source = powerio_core::Source::from_memory("case.m", b"case bytes".to_vec())
            .unwrap()
            .with_format(powerio_core::FormatId::new("matpower").unwrap());
        let source_id = SourceId::new("source-1").unwrap();
        let mut module = PioModule::new(PioValue::BalancedNetwork(network.clone()))
            .with_producer(Producer::new("records-test", "1").unwrap())
            .with_source(source);
        module
            .add_source_descriptor(SourceDescriptor::new(source_id.clone(), "case.m", 10).unwrap())
            .unwrap();
        module
            .add_source_map_entry(
                SourceMapEntry::new(
                    "/buses/0",
                    SourceRelation::Exact,
                    vec![SourceSpan::new(source_id, 0, 4).unwrap()],
                )
                .unwrap(),
            )
            .unwrap();
        module
            .add_diagnostic(powerio_core::Diagnostic::new(
                DiagnosticCode::new("READ.TEST.RECORD").unwrap(),
                DiagnosticSeverity::Remark,
                "record carried to the family writer",
            ))
            .unwrap();
        module
            .add_history_entry(
                HistoryEntry::new(
                    HistoryId::new("history-1").unwrap(),
                    HistoryKind::Parse,
                    "parse",
                )
                .unwrap(),
            )
            .unwrap();
        module
            .insert_extension("test.writer", serde_json::json!({"kept": true}))
            .unwrap();

        let sibling = typed_sibling(&module, network).unwrap();
        assert_eq!(sibling.producer(), module.producer());
        assert_eq!(sibling.sources(), module.sources());
        assert_eq!(sibling.source_map(), module.source_map());
        assert_eq!(sibling.diagnostics(), module.diagnostics());
        assert_eq!(sibling.history(), module.history());
        assert_eq!(sibling.extensions(), module.extensions());
        let sibling_source = sibling.source().unwrap();
        assert_eq!(sibling_source.name(), "case.m");
        assert_eq!(
            sibling_source.primary_buffer().unwrap().bytes(),
            b"case bytes"
        );
    }
}
