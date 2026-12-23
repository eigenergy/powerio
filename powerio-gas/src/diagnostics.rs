//! Registered diagnostics for gas interchange and validation.

use powerio_core::DiagnosticInfo;

pub mod codes {
    powerio_core::diagnostic_codes! {
        MATGAS_INVALID = "PARSE.MATGAS.INVALID", Error, "invalid or unsupported MATGAS input", category = Parse;
        MATGAS_UNSUPPORTED = "READ.MATGAS.UNSUPPORTED_EQUIPMENT", Error, "active equipment cannot be projected", category = Data;
        MATGAS_CAP = "READ.MATGAS.SYNTHESIZED_BOUND", Warning, "a flow bound was synthesized";
        MATGAS_NOMINATION = "READ.MATGAS.NOMINATION", Warning, "dispatchable terminal reduced to its nomination";
        MATGAS_PRICE = "READ.MATGAS.PRICE", Warning, "a price is retained only in source";
        MATGAS_PRESSURE = "READ.MATGAS.PRESSURE", Remark, "a junction pressure or bound was adjusted";
        MATGAS_DEVICE = "READ.MATGAS.DEVICE", Warning, "a device feature was simplified";
        MATGAS_OMITTED = "READ.MATGAS.OMITTED", Remark, "table retained only in source";
        JSON = "PARSE.GAS.JSON", Error, "invalid gas JSON document", category = Parse;
        FORMAT = "VALIDATE.GAS.FORMAT", Error, "unknown gas format", category = Data;
        EMPTY = "VALIDATE.GAS.EMPTY", Error, "required collection is empty", category = Data;
        EMPTY_ID = "VALIDATE.GAS.EMPTY_ID", Error, "element identifier is empty", category = Data;
        DUPLICATE_ID = "VALIDATE.GAS.DUPLICATE_ID", Error, "element identifier is repeated", category = Data;
        UNKNOWN_NODE = "VALIDATE.GAS.UNKNOWN_NODE", Error, "referenced junction is missing", category = Data;
        UNKNOWN_LINK = "VALIDATE.GAS.UNKNOWN_LINK", Error, "referenced link is missing", category = Data;
        UNKNOWN_RECEIPT = "VALIDATE.GAS.UNKNOWN_RECEIPT", Error, "referenced receipt is missing", category = Data;
        KIND = "VALIDATE.GAS.EQUIPMENT_KIND", Error, "incompatible equipment for this field", category = Data;
        LOOP = "VALIDATE.GAS.SELF_LOOP", Error, "link endpoints coincide", category = Data;
        BOUNDS = "VALIDATE.GAS.BOUNDS", Error, "invalid bounds", category = Data;
        VALUE = "VALIDATE.GAS.VALUE", Error, "value is nonfinite or outside its domain", category = Data;
        DIRECTION = "VALIDATE.GAS.DIRECTION", Error, "incompatible device direction", category = Data;
        INVENTORY = "VALIDATE.GAS.INVENTORY", Error, "inventory reference or anchor is missing", category = Data;
    }
}

/// All diagnostics registered by this crate.
pub fn registry() -> Vec<&'static DiagnosticInfo> {
    codes::ALL.to_vec()
}
