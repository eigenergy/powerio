//! The codes this crate emits.
//!
//! One [`DiagnosticInfo`] per family. The scopes `INP` and `WATER` belong to
//! this crate alone.

pub use powerio_core::{
    Diagnostic, DiagnosticCode, DiagnosticInfo, DiagnosticSeverity, check_registry,
    render_diagnostic, render_diagnostics,
};

pub mod codes {
    powerio_core::diagnostic_codes! {
        PARSE_INP_MALFORMED = "PARSE.INP.MALFORMED", Error,
            "an EPANET .inp line does not parse", category = Parse;
        PARSE_INP_NOT_UTF8 = "PARSE.INP.NOT_UTF8", Error,
            "an EPANET .inp source is not UTF-8 text", category = Parse;
        READ_INP_SECTION_RETAINED = "READ.INP.SECTION_RETAINED", Remark,
            "an EPANET section the model does not type is kept verbatim";
        READ_INP_LINE_OUTSIDE_SECTION = "READ.INP.LINE_OUTSIDE_SECTION", Warning,
            "a data line before the first section header was ignored";
        READ_INP_EXTRA_FIELDS = "READ.INP.EXTRA_FIELDS", Warning,
            "an EPANET line carries more fields than its section defines";
        VALIDATE_WATER_DUPLICATE_ID = "VALIDATE.WATER.DUPLICATE_ID", Error,
            "two nodes or two links share an ID", category = Data;
        VALIDATE_WATER_UNKNOWN_NODE = "VALIDATE.WATER.UNKNOWN_NODE", Error,
            "a link names a node the network does not define", category = Data;
        VALIDATE_WATER_UNKNOWN_REFERENCE = "VALIDATE.WATER.UNKNOWN_REFERENCE", Warning,
            "a pattern, curve, or link reference names nothing the network defines";
        VALIDATE_WATER_EPANET_LIMIT = "VALIDATE.WATER.EPANET_LIMIT", Warning,
            "EPANET would refuse this element: an ID over 31 characters or a link from a node to itself";
        BUILD_WATER_UNSUPPORTED = "BUILD.WATER.UNSUPPORTED", Error,
            "the hydraulic view cannot represent a network element", category = Data;
        BUILD_WATER_ASSUMPTION = "BUILD.WATER.ASSUMPTION", Remark,
            "the hydraulic view made a stated modelling assumption";
    }
}

/// Every code this crate registers.
#[must_use]
pub fn registry() -> Vec<&'static DiagnosticInfo> {
    codes::ALL.to_vec()
}

#[cfg(test)]
mod tests {
    #[test]
    fn registry_is_well_formed() {
        let problems = super::check_registry(super::registry());
        assert!(problems.is_empty(), "{problems:#?}");
    }
}
