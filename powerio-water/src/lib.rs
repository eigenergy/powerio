//! Water distribution networks for PowerIO.
//!
//! [`WaterNetwork`] holds a network as its source states it, in the source's
//! units. [`parse`] reads an EPANET `.inp` file into a
//! [`PioModule<WaterNetwork>`](powerio_core::PioModule) that retains the
//! source bytes; [`emit_inp`] echoes those bytes for an unchanged module and
//! otherwise writes the canonical text. [`hydraulics::HydraulicSnapshot`]
//! converts the network at one instant to SI units with resistance and pump
//! laws, the form a solver formulates over, with each pump's efficiency
//! and energy price from `[ENERGY]` ([`WaterNetwork::energy`] reads that
//! section as typed data).
//!
//! ```no_run
//! let module = powerio_water::parse(powerio_core::Source::open("Net1.inp")?)?;
//! let snapshot = powerio_water::hydraulics::HydraulicSnapshot::build(
//!     module.value(),
//!     0,
//!     Default::default(),
//! )?;
//! println!("{} nodes, {} links", snapshot.nodes.len(), snapshot.links.len());
//! # Ok::<(), powerio_core::Error>(())
//! ```
//!
//! # Fidelity
//!
//! A same format emission of a parsed, unedited module returns the source
//! bytes. The canonical writer drops comments and normalizes whitespace but
//! keeps every value: numbers print as their shortest round trip
//! representation, `[OPTIONS]` and `[TIMES]` lines keep their stated keys and
//! values, and the sections the model does not type (controls, rules,
//! energy, quality, reporting, and the rest) are written back line for line.

pub mod controls;
pub mod diagnostics;
pub mod energy;
pub mod hydraulics;
pub mod inp;
pub mod map;
pub mod model;

pub use model::WaterNetwork;

use powerio_core::{Error, FormatId, PioModule, Source};

/// The directory of the networks this crate tests against, shipped in its
/// package with their licences: EPANET's example networks
/// (`epanet-examples/`), WaterModels.jl's test networks (`watermodels/`),
/// and PowerIO's own (`two_loop.inp`, `feature_tour.inp`). For downstream
/// solver tests; see the README in each directory for provenance.
#[cfg(feature = "test-data")]
#[must_use]
pub fn test_data_dir() -> &'static std::path::Path {
    std::path::Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data"))
}

/// The PowerIO format token for EPANET input files.
pub const EPANET_INP: &str = "epanet-inp";

/// Whether `name` names the EPANET input format: its token or the aliases
/// `epanet` and `inp`, ignoring case. Parse routing, format metadata, and
/// emission all accept exactly these.
#[must_use]
pub fn is_inp_token(name: &str) -> bool {
    [EPANET_INP, "epanet", "inp"]
        .iter()
        .any(|t| name.eq_ignore_ascii_case(t))
}

/// Parse an EPANET `.inp` source.
///
/// # Errors
/// A source that is not UTF-8, a malformed line, a duplicate ID, or a link
/// to an undefined node.
pub fn parse(source: Source) -> Result<PioModule<WaterNetwork>, Error> {
    let source = source.with_format(FormatId::new(EPANET_INP)?);
    let buffer = source.primary_buffer()?;
    let text = std::str::from_utf8(buffer.content_bytes()).map_err(|e| {
        Error::new(
            &diagnostics::codes::PARSE_INP_NOT_UTF8,
            format!("{}: {e}", buffer.name()),
        )
    })?;
    let read = inp::read_inp(text).map_err(|e| e.with_source(source.clone()))?;
    PioModule::parsed(read.network, source, read.diagnostics)
}

/// The EPANET text of a module: the retained source bytes when the module
/// still holds the `.inp` it was parsed from, else the canonical write.
#[must_use]
pub fn emit_inp(module: &PioModule<WaterNetwork>) -> String {
    if let Some(source) = module.source()
        && source.format().is_some_and(|f| f.as_str() == EPANET_INP)
        && let Ok(buffer) = source.primary_buffer()
        && let Ok(text) = std::str::from_utf8(buffer.bytes())
    {
        return text.to_owned();
    }
    inp::write_inp(module.value())
}
