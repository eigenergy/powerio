//! PowSybl IIDM reader and writer: XIIDM XML and JIIDM JSON, versions 1.0
//! through 1.17 on input and 1.17 on output.
//!
//! Both encodings describe the same element tree. [`ParsedXiidm`] consumes
//! that tree as [`TreeEvent`] values, so one element mapping serves the XML
//! event stream and the JSON document alike. The JIIDM writer converts the
//! fresh XIIDM 1.17 text to PowSybl's JSON tree layout.

#![allow(
    clippy::format_push_string,
    reason = "XML emission appends fixed record fragments to one owned output buffer"
)]
#![allow(
    clippy::too_many_lines,
    reason = "the streaming event and table mappers keep XIIDM fields beside their source records"
)]

use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use powerio_core::__implementation::ElementMapBuilder;
use powerio_core::{ComponentId, RowRef};
use quick_xml::NsReader;
use quick_xml::events::{BytesDecl, BytesStart, Event};
use quick_xml::name::ResolveResult;

use crate::diagnostics::{Diagnostics, codes};
use crate::format::{TargetFormat, TextEmission, element_map};
use crate::network::{
    AcDcConverterControlMode, ActivePowerControl, Area, BalancedNetwork, BoundaryLine,
    BoundaryLineGeneration, Branch, BranchCharging, BranchCurrentRatings, BranchRatingSet,
    BranchSolution, Bus, BusBreakerBus, BusId, BusType, BusbarSection, CalculatedBus, CaseMetadata,
    ComponentAlias, ComponentMetadata, ConnectivityNode, CurveStyle, DcGround, DcLine, DcNode,
    DcSwitch, DcSwitchKind, DcTerminal, DetailedConnectivity, DroopCurve, DroopCurveSegment,
    EquipmentReactiveLimits, GeneratorEnergySource, Hvdc, HvdcConverter, HvdcConverterKind,
    HvdcConvertersMode, Impedance, InternalConnection, LineCommutatedConverter,
    LineCommutatedConverterReactiveModel, Load, LoadVoltageModel, LoadingLimits,
    MinMaxReactiveLimits, OmittedField, OmittedFieldName, OperationalLimitGroup,
    ReactiveCapabilityCurve, ReactiveCapabilityCurvePoint, ReactiveLimits, Shunt, ShuntBlock,
    SourceFormat, StaticVarCompensator, StaticVarCompensatorRegulationMode, Storage, Subnetwork,
    Substation, Switch, SwitchKind, SwitchedShuntControl, SwitchedShuntMode,
    TapChanger as NetworkTapChanger, TapChangerKind, TapChangerRegulationMode,
    TapChangerStep as NetworkTapChangerStep, TemporaryLimit, Terminal, TerminalReference, TieLine,
    TopologyEndpoint, TopologyKind, TopologySwitch, Transformer3W, TransformerControlMode,
    VoltageLevel, VoltageSourceConverter, Winding,
};
use crate::union_find::UnionFind;
use crate::{Error, Generator, Result};

const FORMAT: &str = "XIIDM XML";
const JSON_FORMAT: &str = "JIIDM JSON";
/// Retained three winding transformer `ratedU0` when it differs from
/// `ratedU1`: the voltage base the source stated its leg impedances on.
const XIIDM_RATED_U0_EXTRA: &str = "xiidm_rated_u0";
/// Identifier of the operational limits group that holds loading limits an
/// IIDM document older than 1.12 states directly on the equipment. PowSybl
/// files those limits under the same default group identifier.
const DEFAULT_OPERATIONAL_LIMITS_GROUP: &str = "DEFAULT";

const NAMESPACE: &str = "http://www.powsybl.org/schema/iidm/1_17";
const EQUIPMENT_NAMESPACE: &str = "http://www.powsybl.org/schema/iidm/equipment/1_17";
const NAMESPACE_PREFIX: &str = "http://www.powsybl.org/schema/iidm/";
const EQUIPMENT_NAMESPACE_PREFIX: &str = "http://www.powsybl.org/schema/iidm/equipment/";
/// IIDM 1.0 predates the PowSybl domain and declares the iTesla namespace.
const ITESLA_NAMESPACE_PREFIX: &str = "http://www.itesla_project.eu/schema/iidm/";
const EXTENSION_NAMESPACE_PREFIX: &str = "http://www.powsybl.org/schema/iidm/ext/";
/// The SlackTerminal extension namespace family. Every published version
/// (1.0 through 1.5) states one terminal reference, so the version selects only
/// the schema PowSybl validates against and not the data read here.
const SLACK_TERMINAL_NAMESPACE_PREFIX: &str =
    "http://www.powsybl.org/schema/iidm/ext/slack_terminal/";
/// The version PowSybl writes for IIDM 1.8 and later.
const SLACK_TERMINAL_NAMESPACE: &str = "http://www.powsybl.org/schema/iidm/ext/slack_terminal/1_5";
const ACTIVE_POWER_CONTROL_NAMESPACE_V1_0: &str =
    "http://www.itesla_project.eu/schema/iidm/ext/active_power_control/1_0";
const ACTIVE_POWER_CONTROL_NAMESPACE_V1_1: &str =
    "http://www.powsybl.org/schema/iidm/ext/active_power_control/1_1";
const ACTIVE_POWER_CONTROL_NAMESPACE_V1_2: &str =
    "http://www.powsybl.org/schema/iidm/ext/active_power_control/1_2";
const DEFAULT_BASE_MVA: f64 = 100.0;
const DEFAULT_CASE_DATE: &str = "1970-01-01T00:00:00.000Z";
const DEFAULT_SOURCE_MODEL_FORMAT: &str = "PowerIO";
const DEFAULT_VALIDATION_LEVEL: &str = "STEADY_STATE_HYPOTHESIS";
const MAX_XIIDM_BYTES: usize = 64 << 20;
const MAX_XIIDM_ELEMENT_DEPTH: usize = 256;

pub(crate) fn looks_like_xiidm(bytes: &[u8]) -> bool {
    let head = &bytes[..bytes.len().min(16_384)];
    let text = String::from_utf8_lossy(head);
    (text.contains(NAMESPACE_PREFIX)
        || text.contains(EQUIPMENT_NAMESPACE_PREFIX)
        || text.contains(ITESLA_NAMESPACE_PREFIX))
        && (text.contains(":network") || text.contains("<network"))
}

/// Whether JSON text is a PowSybl JIIDM document: an object whose first key
/// is `version` holding a `major.minor` string, which is the test PowSybl's
/// own JSON importer applies before reading anything else.
pub(crate) fn looks_like_jiidm(text: &str) -> bool {
    let rest = text.trim_start_matches('\u{feff}').trim_start();
    let Some(rest) = rest.strip_prefix('{') else {
        return false;
    };
    let Some(rest) = rest.trim_start().strip_prefix("\"version\"") else {
        return false;
    };
    let Some(rest) = rest.trim_start().strip_prefix(':') else {
        return false;
    };
    let Some(rest) = rest.trim_start().strip_prefix('"') else {
        return false;
    };
    let Some((version, _)) = rest.split_once('"') else {
        return false;
    };
    version.split_once('.').is_some_and(|(major, minor)| {
        !major.is_empty()
            && !minor.is_empty()
            && major.bytes().all(|value| value.is_ascii_digit())
            && minor.bytes().all(|value| value.is_ascii_digit())
    })
}

/// One PowSybl IIDM serialization version. The order is the release order,
/// so range comparisons select the versions a rule applies to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum XiidmVersion {
    V1_0,
    V1_1,
    V1_2,
    V1_3,
    V1_4,
    V1_5,
    V1_6,
    V1_7,
    V1_8,
    V1_9,
    V1_10,
    V1_11,
    V1_12,
    V1_13,
    V1_14,
    V1_15,
    V1_16,
    V1_17,
}

impl XiidmVersion {
    const ALL: [Self; 18] = [
        Self::V1_0,
        Self::V1_1,
        Self::V1_2,
        Self::V1_3,
        Self::V1_4,
        Self::V1_5,
        Self::V1_6,
        Self::V1_7,
        Self::V1_8,
        Self::V1_9,
        Self::V1_10,
        Self::V1_11,
        Self::V1_12,
        Self::V1_13,
        Self::V1_14,
        Self::V1_15,
        Self::V1_16,
        Self::V1_17,
    ];

    fn minor(self) -> u32 {
        self as u32
    }

    /// The version named by a namespace suffix such as `1_12`.
    fn from_suffix(suffix: &str) -> Option<Self> {
        let (major, minor) = suffix.split_once('_')?;
        if major != "1" {
            return None;
        }
        let minor: u32 = minor.parse().ok()?;
        Self::ALL
            .iter()
            .copied()
            .find(|value| value.minor() == minor)
    }

    /// The version named by a JIIDM `version` value such as `1.12`.
    fn from_label(label: &str) -> Option<Self> {
        Self::from_suffix(&label.replacen('.', "_", 1))
    }

    fn label(self) -> &'static str {
        match self {
            Self::V1_0 => "1.0",
            Self::V1_1 => "1.1",
            Self::V1_2 => "1.2",
            Self::V1_3 => "1.3",
            Self::V1_4 => "1.4",
            Self::V1_5 => "1.5",
            Self::V1_6 => "1.6",
            Self::V1_7 => "1.7",
            Self::V1_8 => "1.8",
            Self::V1_9 => "1.9",
            Self::V1_10 => "1.10",
            Self::V1_11 => "1.11",
            Self::V1_12 => "1.12",
            Self::V1_13 => "1.13",
            Self::V1_14 => "1.14",
            Self::V1_15 => "1.15",
            Self::V1_16 => "1.16",
            Self::V1_17 => "1.17",
        }
    }

    /// The XML namespace this version declares for a valid network. IIDM 1.0
    /// belongs to the iTesla domain; every later version to PowSybl's.
    fn namespace_uri(self) -> String {
        let prefix = if self == Self::V1_0 {
            ITESLA_NAMESPACE_PREFIX
        } else {
            NAMESPACE_PREFIX
        };
        format!("{prefix}1_{}", self.minor())
    }

    /// Equipment validation level documents exist from 1.7 on.
    fn supports_equipment_validation(self) -> bool {
        self >= Self::V1_7
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum XiidmValidation {
    Valid,
    Equipment,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ActivePowerControlVersion {
    V1_0,
    V1_1,
    V1_2,
}

impl ActivePowerControlVersion {
    fn from_namespace(namespace: Option<&str>) -> Option<Self> {
        Some(match namespace? {
            ACTIVE_POWER_CONTROL_NAMESPACE_V1_0 => Self::V1_0,
            ACTIVE_POWER_CONTROL_NAMESPACE_V1_1 => Self::V1_1,
            ACTIVE_POWER_CONTROL_NAMESPACE_V1_2 => Self::V1_2,
            _ => return None,
        })
    }
}

/// The extension namespaces the mapping reads, with the extension name and
/// version that name each one.
///
/// XIIDM states an extension's version in its namespace URI; JIIDM states it
/// in the root `extensionVersions` array instead, and PowSybl refuses an
/// extension element whose version that array does not name. The two spellings
/// meet here, so a namespace is added in one place.
const MAPPED_EXTENSION_NAMESPACES: [(&str, &str, &str); 4] = [
    (
        "activePowerControl",
        "1.0",
        ACTIVE_POWER_CONTROL_NAMESPACE_V1_0,
    ),
    (
        "activePowerControl",
        "1.1",
        ACTIVE_POWER_CONTROL_NAMESPACE_V1_1,
    ),
    (
        "activePowerControl",
        "1.2",
        ACTIVE_POWER_CONTROL_NAMESPACE_V1_2,
    ),
    ("slackTerminal", "1.5", SLACK_TERMINAL_NAMESPACE),
];

/// Whether an element inside an `<extension>` is one the mapping reads. Every
/// other extension child is counted as unmapped and skipped.
fn is_mapped_extension_child(tag: &str, namespace: Option<&str>) -> bool {
    match tag {
        "activePowerControl" => ActivePowerControlVersion::from_namespace(namespace).is_some(),
        "slackTerminal" => is_slack_terminal_namespace(namespace),
        _ => false,
    }
}

/// Whether a namespace URI names a version of the SlackTerminal extension.
fn is_slack_terminal_namespace(namespace: Option<&str>) -> bool {
    namespace
        .and_then(|uri| uri.strip_prefix(SLACK_TERMINAL_NAMESPACE_PREFIX))
        .and_then(|suffix| suffix.split_once('_'))
        .is_some_and(|(major, minor)| {
            major == "1" && !minor.is_empty() && minor.bytes().all(|byte| byte.is_ascii_digit())
        })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct XiidmNamespace {
    version: XiidmVersion,
    validation: XiidmValidation,
}

impl XiidmNamespace {
    /// The version and validation level a namespace URI names, or `None`
    /// when the URI is not one PowSybl writes: the equipment namespace exists
    /// from 1.7 on, the iTesla domain names only 1.0, and the PowSybl domain
    /// names 1.1 and later.
    fn from_uri(uri: &str) -> Option<Self> {
        if let Some(suffix) = uri.strip_prefix(EQUIPMENT_NAMESPACE_PREFIX) {
            let version = XiidmVersion::from_suffix(suffix)?;
            return version.supports_equipment_validation().then_some(Self {
                version,
                validation: XiidmValidation::Equipment,
            });
        }
        let version = if let Some(suffix) = uri.strip_prefix(ITESLA_NAMESPACE_PREFIX) {
            XiidmVersion::from_suffix(suffix).filter(|version| *version == XiidmVersion::V1_0)?
        } else {
            let suffix = uri.strip_prefix(NAMESPACE_PREFIX)?;
            XiidmVersion::from_suffix(suffix).filter(|version| *version > XiidmVersion::V1_0)?
        };
        Some(Self {
            version,
            validation: XiidmValidation::Valid,
        })
    }

    /// The namespace URI PowSybl writes for this version and validation
    /// level.
    fn uri(self) -> String {
        match self.validation {
            XiidmValidation::Valid => self.version.namespace_uri(),
            XiidmValidation::Equipment => {
                format!("{EQUIPMENT_NAMESPACE_PREFIX}1_{}", self.version.minor())
            }
        }
    }

    fn is_equipment(self) -> bool {
        self.validation == XiidmValidation::Equipment
    }

    fn matches_uri(self, uri: Option<&str>) -> bool {
        uri.and_then(Self::from_uri) == Some(self)
    }
}

fn is_xiidm_namespace_uri(uri: &str) -> bool {
    uri.strip_prefix(EQUIPMENT_NAMESPACE_PREFIX)
        .or_else(|| uri.strip_prefix(NAMESPACE_PREFIX))
        .or_else(|| uri.strip_prefix(ITESLA_NAMESPACE_PREFIX))
        .is_some_and(|version| {
            let Some((major, minor)) = version.split_once('_') else {
                return false;
            };
            !major.is_empty()
                && !minor.is_empty()
                && major.bytes().all(|value| value.is_ascii_digit())
                && minor.bytes().all(|value| value.is_ascii_digit())
        })
}

type Attrs = BTreeMap<String, String>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RawTopologyKind {
    BusBreaker,
    NodeBreaker,
}

#[derive(Clone, Debug)]
struct RawSubstation {
    id: String,
    country: Option<String>,
    operator: Option<String>,
    geographical_tags: Vec<String>,
}

#[derive(Clone, Debug)]
struct RawSubnetwork {
    component: ComponentId,
    parent: ComponentId,
    case_metadata: CaseMetadata,
    components: Vec<ComponentId>,
}

#[derive(Clone, Debug)]
struct RawVoltageLevel {
    id: String,
    substation: Option<String>,
    nominal_v: f64,
    low_voltage_limit: Option<f64>,
    high_voltage_limit: Option<f64>,
    topology: RawTopologyKind,
}

#[derive(Clone, Debug)]
struct RawArea {
    id: String,
    name: Option<String>,
    area_type: String,
    interchange_target: Option<f64>,
    voltage_levels: Vec<String>,
    boundary_count: usize,
}

#[derive(Clone, Debug)]
struct RawBus {
    id: Option<String>,
    name: Option<String>,
    voltage_level: String,
    nodes: Vec<i32>,
    v: Option<f64>,
    angle: Option<f64>,
}

#[derive(Clone, Debug)]
enum RawEndpoint {
    Bus(String),
    Node(i32),
}

#[derive(Clone, Debug)]
struct RawTerminalReference {
    id: String,
    terminal: u8,
}

/// One SlackTerminal extension: the voltage level it is attached to and the
/// terminal it names as that voltage level's power flow reference.
#[derive(Clone, Debug)]
struct RawSlackTerminal {
    voltage_level: String,
    reference: RawTerminalReference,
}

#[derive(Clone, Debug)]
struct RawSwitch {
    id: String,
    voltage_level: String,
    kind: SwitchKind,
    endpoint1: RawEndpoint,
    endpoint2: RawEndpoint,
    open: bool,
    retained: bool,
}

#[derive(Clone, Debug)]
struct RawBusbarSection {
    id: String,
    voltage_level: String,
    node: i32,
    /// IIDM 1.0 states the calculated bus voltage magnitude and angle on
    /// each busbar section instead of on a calculated bus record.
    legacy_voltage: Option<(f64, f64)>,
}

#[derive(Clone, Debug)]
struct RawInternalConnection {
    voltage_level: String,
    node1: i32,
    node2: i32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum EquipmentKind {
    Load,
    Generator,
    Battery,
    Shunt,
    StaticVarCompensator,
    BoundaryLine,
    Line,
    Transformer,
    ThreeWindingTransformer,
    VscConverterStation,
    LccConverterStation,
}

impl EquipmentKind {
    fn component_type(self) -> &'static str {
        match self {
            Self::Load => "load",
            Self::Generator => "generator",
            Self::Battery => "storage",
            Self::Shunt => "shunt",
            Self::StaticVarCompensator => "static_var_compensator",
            Self::BoundaryLine => "boundary_line",
            Self::Line | Self::Transformer => "branch",
            Self::ThreeWindingTransformer => "transformer_3w",
            Self::VscConverterStation | Self::LccConverterStation => "hvdc_converter",
        }
    }

    fn terminal_count(self) -> u8 {
        match self {
            Self::Load
            | Self::Generator
            | Self::Battery
            | Self::Shunt
            | Self::StaticVarCompensator
            | Self::BoundaryLine
            | Self::VscConverterStation
            | Self::LccConverterStation => 1,
            Self::Line | Self::Transformer => 2,
            Self::ThreeWindingTransformer => 3,
        }
    }
}

fn tap_tag(tag: &str) -> Option<ActiveTap> {
    let (kind, winding) = match tag {
        "ratioTapChanger" | "ratioTapChanger1" => (TapKind::Ratio, 0),
        "phaseTapChanger" | "phaseTapChanger1" => (TapKind::Phase, 0),
        "ratioTapChanger2" => (TapKind::Ratio, 1),
        "phaseTapChanger2" => (TapKind::Phase, 1),
        "ratioTapChanger3" => (TapKind::Ratio, 2),
        "phaseTapChanger3" => (TapKind::Phase, 2),
        _ => return None,
    };
    Some(ActiveTap { kind, winding })
}

/// The loading limits kind and optional side an element name states:
/// `currentLimits` inside an operational limits group, or `currentLimits2`
/// stated directly on equipment as every IIDM version before 1.12 does.
fn loading_limit_tag(tag: &str) -> Option<(LoadingLimitKind, Option<u8>)> {
    let (kind, rest) = [
        ("activePowerLimits", LoadingLimitKind::ActivePower),
        ("apparentPowerLimits", LoadingLimitKind::ApparentPower),
        ("currentLimits", LoadingLimitKind::Current),
    ]
    .into_iter()
    .find_map(|(prefix, kind)| tag.strip_prefix(prefix).map(|rest| (kind, rest)))?;
    match rest {
        "" => Some((kind, None)),
        "1" => Some((kind, Some(1))),
        "2" => Some((kind, Some(2))),
        "3" => Some((kind, Some(3))),
        _ => None,
    }
}

/// Move an attribute to the name later IIDM versions use for the same
/// field, when the source states it under its older name.
fn rename_attribute(attrs: &mut Attrs, from: &str, to: &str) {
    if let Some(value) = attrs.remove(from) {
        attrs.entry(to.to_owned()).or_insert(value);
    }
}

fn operational_limits_side(tag: &str) -> Option<u8> {
    match tag {
        "operationalLimitsGroup" | "operationalLimitsGroup1" => Some(1),
        "operationalLimitsGroup2" => Some(2),
        "operationalLimitsGroup3" => Some(3),
        _ => None,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TapKind {
    Ratio,
    Phase,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ActiveTap {
    kind: TapKind,
    winding: usize,
}

#[derive(Clone, Copy, Debug)]
struct TapStep {
    rho: f64,
    alpha: f64,
    r_percent: f64,
    x_percent: f64,
    g_percent: f64,
    b_percent: f64,
}

#[derive(Clone, Debug)]
struct TapChanger {
    tap_position: Option<i32>,
    solved_tap_position: Option<i32>,
    low_tap_position: i32,
    load_tap_changing_capabilities: bool,
    regulating: bool,
    regulation_mode: Option<TapChangerRegulationMode>,
    regulation_value: Option<f64>,
    target_deadband: Option<f64>,
    regulation_terminal: Option<RawTerminalReference>,
    steps: Vec<TapStep>,
}

impl TapChanger {
    fn assigned_step(&self) -> Option<TapStep> {
        let offset = self.tap_position?.checked_sub(self.low_tap_position)?;
        usize::try_from(offset)
            .ok()
            .and_then(|index| self.steps.get(index).copied())
    }

    #[allow(clippy::float_cmp)]
    fn calculation_step(&self, kind: TapKind) -> Option<TapStep> {
        self.assigned_step().or_else(|| {
            self.tap_position.is_none().then(|| {
                self.steps
                    .iter()
                    .copied()
                    .find(|step| match kind {
                        TapKind::Ratio => step.rho == 1.0,
                        TapKind::Phase => step.rho == 1.0 && step.alpha == 0.0,
                    })
                    .or_else(|| self.steps.first().copied())
            })?
        })
    }
}

#[derive(Clone, Debug)]
enum RawLoadModel {
    Zip {
        c0p: f64,
        c1p: f64,
        c2p: f64,
        c0q: f64,
        c1q: f64,
        c2q: f64,
    },
    Exponential {
        np: f64,
        nq: f64,
    },
}

#[derive(Clone, Debug)]
struct RawEquipment {
    kind: EquipmentKind,
    id: String,
    voltage_level: Option<String>,
    attrs: Attrs,
    reactive_limits: Option<ReactiveLimits>,
    load_model: Option<RawLoadModel>,
    shunt_linear: Option<(f64, f64, u32)>,
    shunt_sections: Vec<(f64, f64)>,
    shunt_conductance_omitted: bool,
    ratio_tap: Option<TapChanger>,
    phase_tap: Option<TapChanger>,
    winding_ratio_taps: [Option<TapChanger>; 3],
    winding_phase_taps: [Option<TapChanger>; 3],
    active_power_control: Option<ActivePowerControl>,
    regulating_terminal: Option<RawTerminalReference>,
    operational_limits: Vec<RawOperationalLimitsGroup>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LoadingLimitKind {
    ActivePower,
    ApparentPower,
    Current,
}

#[derive(Clone, Debug)]
struct RawTemporaryLimit {
    name: String,
    acceptable_duration: Option<i32>,
    value: Option<f64>,
    fictitious: bool,
}

#[derive(Clone, Debug, Default)]
struct RawLoadingLimits {
    permanent_limit: Option<f64>,
    permanent_name: Option<String>,
    temporary_limits: Vec<RawTemporaryLimit>,
}

#[derive(Clone, Debug)]
struct RawOperationalLimitsGroup {
    id: String,
    side: u8,
    /// The group holds loading limits stated directly on the equipment, the
    /// only form IIDM versions before 1.12 have. Such a group is the selected
    /// group of its side.
    implicit: bool,
    properties: BTreeMap<String, String>,
    active_power: Option<RawLoadingLimits>,
    apparent_power: Option<RawLoadingLimits>,
    current: Option<RawLoadingLimits>,
}

/// The loading limits element currently open: which kind it is and which
/// equipment group receives its temporary limits.
#[derive(Clone, Copy, Debug)]
struct ActiveLoadingLimit {
    kind: LoadingLimitKind,
    equipment: usize,
    group: usize,
}

#[derive(Clone, Debug)]
struct RawHvdcLine {
    id: String,
    attrs: Attrs,
}

#[derive(Clone, Debug)]
struct RawTieLine {
    id: String,
    boundary_line1: String,
    boundary_line2: String,
}

#[derive(Clone, Debug)]
struct RawAcDcConverter {
    id: String,
    voltage_level: String,
    attrs: Attrs,
    pcc_terminal: Option<RawTerminalReference>,
    droop_curve: Option<DroopCurve>,
}

#[derive(Clone, Debug)]
struct RawVoltageSourceConverter {
    common: RawAcDcConverter,
    reactive_limits: Option<ReactiveLimits>,
}

#[derive(Clone, Debug)]
struct RawLineCommutatedConverter {
    common: RawAcDcConverter,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RawAcDcConverterIndex {
    VoltageSource(usize),
    LineCommutated(usize),
}

#[derive(Clone, Debug)]
struct Frame {
    tag: String,
    component: Option<ComponentId>,
    equipment: Option<usize>,
    ac_dc_converter: Option<RawAcDcConverterIndex>,
    /// The two boundary line equipment records a tie line older than IIDM
    /// 1.10 states inline; its side suffixed loading limits belong to them.
    legacy_tie_sides: Option<[usize; 2]>,
}

impl Frame {
    fn new(tag: &str) -> Self {
        Self {
            tag: tag.to_owned(),
            component: None,
            equipment: None,
            ac_dc_converter: None,
            legacy_tie_sides: None,
        }
    }
}

/// The document encoding a tree came from; it names the module's source
/// format.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum IidmEncoding {
    #[default]
    Xml,
    Json,
}

/// One node of the IIDM element tree, independent of the encoding that
/// carried it. XML events and JSON objects both reduce to this sequence:
/// every element starts with its attributes, may carry text, and ends.
enum TreeEvent<'a> {
    Start {
        tag: &'a str,
        namespace: Option<&'a str>,
        attrs: Attrs,
        empty: bool,
    },
    Text(&'a str),
    End(&'a str),
}

#[derive(Clone, Debug)]
struct PendingAlias {
    component: ComponentId,
    alias_type: Option<String>,
    value: String,
}

#[derive(Default)]
struct ParsedXiidm {
    encoding: IidmEncoding,
    id: Option<String>,
    case_metadata: CaseMetadata,
    namespace: Option<XiidmNamespace>,
    root_seen: bool,
    current_subnetwork: Option<usize>,
    current_substation: Option<String>,
    current_voltage_level: Option<String>,
    current_area: Option<usize>,
    current_tap: Option<ActiveTap>,
    current_loading_limit: Option<ActiveLoadingLimit>,
    current_extension_target: Option<String>,
    /// Depth inside an extension subtree the mapping does not read; the
    /// events of that subtree are consumed without effect until it closes.
    skipped_depth: usize,
    frames: Vec<Frame>,
    pending_alias: Option<PendingAlias>,
    ids: HashSet<String>,
    metadata: BTreeMap<ComponentId, ComponentMetadata>,
    subnetworks: Vec<RawSubnetwork>,
    substations: Vec<RawSubstation>,
    voltage_levels: Vec<RawVoltageLevel>,
    areas: Vec<RawArea>,
    buses: Vec<RawBus>,
    switches: Vec<RawSwitch>,
    busbar_sections: Vec<RawBusbarSection>,
    internal_connections: Vec<RawInternalConnection>,
    equipment: Vec<RawEquipment>,
    equipment_by_id: HashMap<String, usize>,
    tie_lines: Vec<RawTieLine>,
    hvdc_lines: Vec<RawHvdcLine>,
    dc_nodes: Vec<DcNode>,
    dc_grounds: Vec<DcGround>,
    dc_lines: Vec<DcLine>,
    dc_switches: Vec<DcSwitch>,
    voltage_source_converters: Vec<RawVoltageSourceConverter>,
    line_commutated_converters: Vec<RawLineCommutatedConverter>,
    slack_terminals: Vec<RawSlackTerminal>,
}

pub(crate) fn parse_xiidm_source(
    text: &str,
    diagnostics: &mut Diagnostics,
) -> Result<BalancedNetwork> {
    parse_xiidm_bytes(text.as_bytes(), diagnostics)
}

pub(crate) fn parse_xiidm_bytes(
    bytes: &[u8],
    diagnostics: &mut Diagnostics,
) -> Result<BalancedNetwork> {
    if bytes.len() > MAX_XIIDM_BYTES {
        return Err(format_error(format!(
            "XIIDM XML exceeds the {MAX_XIIDM_BYTES} byte input limit"
        )));
    }
    let (text, mark_bytes) = xiidm_text(bytes)?;
    reject_xml_entities(&text)?;
    let mut reader = NsReader::from_str(&text);
    reader.config_mut().trim_text(true);
    reader.config_mut().check_end_names = true;
    reader.config_mut().expand_empty_elements = false;
    let mut parsed = ParsedXiidm::default();
    let mut element_depth = 0_usize;
    loop {
        let event_offset = reader.buffer_position() + mark_bytes;
        let (resolved, event) = reader
            .read_resolved_event()
            .map_err(|error| format_error(format!("malformed XML: {error}")))?;
        let namespace = resolved_namespace(resolved)?;
        match event {
            Event::Start(element) => {
                element_depth = element_depth
                    .checked_add(1)
                    .ok_or_else(|| format_error("XIIDM XML element depth overflow"))?;
                if element_depth > MAX_XIIDM_ELEMENT_DEPTH {
                    return Err(format_error(format!(
                        "XIIDM XML exceeds the {MAX_XIIDM_ELEMENT_DEPTH} element nesting limit"
                    )));
                }
                let tag = local_name(element.name().into_inner());
                let attrs = if parsed.skipped_depth > 0 {
                    Attrs::new()
                } else {
                    attributes(&element)?
                };
                let id = attrs.get("id").cloned();
                parsed
                    .consume(
                        TreeEvent::Start {
                            tag,
                            namespace: namespace.as_deref(),
                            attrs,
                            empty: false,
                        },
                        diagnostics,
                    )
                    .map_err(|error| locate(error, tag, id.as_deref(), event_offset))?;
            }
            Event::Empty(element) => {
                if element_depth >= MAX_XIIDM_ELEMENT_DEPTH {
                    return Err(format_error(format!(
                        "XIIDM XML exceeds the {MAX_XIIDM_ELEMENT_DEPTH} element nesting limit"
                    )));
                }
                let tag = local_name(element.name().into_inner());
                let attrs = if parsed.skipped_depth > 0 {
                    Attrs::new()
                } else {
                    attributes(&element)?
                };
                let id = attrs.get("id").cloned();
                parsed
                    .consume(
                        TreeEvent::Start {
                            tag,
                            namespace: namespace.as_deref(),
                            attrs,
                            empty: true,
                        },
                        diagnostics,
                    )
                    .map_err(|error| locate(error, tag, id.as_deref(), event_offset))?;
            }
            Event::End(element) => {
                let tag = local_name(element.name().into_inner());
                parsed
                    .consume(TreeEvent::End(tag), diagnostics)
                    .map_err(|error| locate(error, tag, None, event_offset))?;
                element_depth = element_depth.saturating_sub(1);
            }
            Event::Text(value) => {
                if parsed.skipped_depth == 0 && parsed.pending_alias.is_some() {
                    parsed.consume(TreeEvent::Text(&value), diagnostics)?;
                }
            }
            Event::CData(value) => {
                if parsed.skipped_depth == 0 && parsed.pending_alias.is_some() {
                    parsed.consume(TreeEvent::Text(&value), diagnostics)?;
                }
            }
            Event::GeneralRef(reference) => {
                // `&amp;` and the other predefined entities, and character
                // references, are ordinary text; the writer escapes names
                // with them, so the reader must take them back.
                let text = crate::format::xml::resolve_general_ref(&reference).ok_or_else(|| {
                    format_error("entity references other than the predefined XML entities are not accepted")
                })?;
                parsed.consume(TreeEvent::Text(&text), diagnostics)?;
            }
            Event::DocType(_) => {
                return Err(format_error("DTD declarations are not accepted"));
            }
            Event::Decl(declaration) => {
                validate_xml_encoding(&declaration)?;
            }
            Event::PI(_) | Event::Comment(_) => {}
            Event::Eof => break,
        }
    }
    parsed.finish(diagnostics)
}

pub(crate) fn parse_jiidm_source(
    text: &str,
    diagnostics: &mut Diagnostics,
) -> Result<BalancedNetwork> {
    if text.len() > MAX_XIIDM_BYTES {
        return Err(format_error(format!(
            "JIIDM JSON exceeds the {MAX_XIIDM_BYTES} byte input limit"
        )));
    }
    let document: JsonNode = serde_json::from_str(text.trim_start_matches('\u{feff}'))
        .map_err(|error| format_error(format!("malformed JIIDM JSON: {error}")))?;
    let JsonNode::Object(root) = &document else {
        return Err(format_error("JIIDM document is not a JSON object"));
    };
    let version_label = json_field_text(root, "version")
        .ok_or_else(|| format_error("JIIDM document has no string `version`"))?;
    let mut extension_versions = BTreeMap::new();
    if let Some((_, JsonNode::Array(entries))) =
        root.iter().find(|(key, _)| key == "extensionVersions")
    {
        for entry in entries {
            let JsonNode::Object(fields) = entry else {
                return Err(format_error(
                    "JIIDM `extensionVersions` entry is not an object",
                ));
            };
            let name = json_field_text(fields, "extensionName")
                .ok_or_else(|| format_error("JIIDM extension version has no `extensionName`"))?;
            let version = json_field_text(fields, "version")
                .ok_or_else(|| format_error("JIIDM extension version has no `version`"))?;
            extension_versions.insert(name.to_owned(), version.to_owned());
        }
    }
    let mut parsed = ParsedXiidm {
        encoding: IidmEncoding::Json,
        ..ParsedXiidm::default()
    };
    let namespace = match XiidmVersion::from_label(version_label) {
        Some(version) => {
            let equipment = json_field_text(root, "minimumValidationLevel") == Some("EQUIPMENT")
                && version.supports_equipment_validation();
            XiidmNamespace {
                version,
                validation: if equipment {
                    XiidmValidation::Equipment
                } else {
                    XiidmValidation::Valid
                },
            }
            .uri()
        }
        // An unknown version still names a PowSybl namespace, so the root
        // reader reports it with the same coded diagnostic as XML input.
        None => format!("{NAMESPACE_PREFIX}{}", version_label.replacen('.', "_", 1)),
    };
    let walker = JsonWalker {
        namespace: &namespace,
        extension_versions: &extension_versions,
    };
    walker.walk(&mut parsed, "network", root, None, 1, diagnostics)?;
    parsed.finish(diagnostics)
}

/// Text of a scalar string field in a JSON object.
fn json_field_text<'a>(fields: &'a [(String, JsonNode)], name: &str) -> Option<&'a str> {
    fields.iter().find_map(|(key, value)| match value {
        JsonNode::String(text) if key == name => Some(text.as_str()),
        _ => None,
    })
}

/// A JSON document with object keys in document order. PowSybl reads
/// attributes before child nodes and elements in sequence, so the order the
/// document states is the order the tree mapping receives.
#[derive(Clone, Debug)]
enum JsonNode {
    Null,
    Bool(bool),
    Number(serde_json::Number),
    String(String),
    Array(Vec<JsonNode>),
    Object(Vec<(String, JsonNode)>),
}

impl JsonNode {
    fn is_scalar(&self) -> bool {
        !matches!(self, Self::Array(_) | Self::Object(_))
    }
}

impl<'de> serde::Deserialize<'de> for JsonNode {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        struct NodeVisitor;

        impl<'de> serde::de::Visitor<'de> for NodeVisitor {
            type Value = JsonNode;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("a JSON value")
            }

            fn visit_bool<E>(self, value: bool) -> std::result::Result<JsonNode, E> {
                Ok(JsonNode::Bool(value))
            }

            fn visit_i64<E>(self, value: i64) -> std::result::Result<JsonNode, E> {
                Ok(JsonNode::Number(value.into()))
            }

            fn visit_u64<E>(self, value: u64) -> std::result::Result<JsonNode, E> {
                Ok(JsonNode::Number(value.into()))
            }

            fn visit_f64<E>(self, value: f64) -> std::result::Result<JsonNode, E>
            where
                E: serde::de::Error,
            {
                serde_json::Number::from_f64(value)
                    .map(JsonNode::Number)
                    .ok_or_else(|| E::custom("JSON number is not finite"))
            }

            fn visit_str<E>(self, value: &str) -> std::result::Result<JsonNode, E> {
                Ok(JsonNode::String(value.to_owned()))
            }

            fn visit_string<E>(self, value: String) -> std::result::Result<JsonNode, E> {
                Ok(JsonNode::String(value))
            }

            fn visit_unit<E>(self) -> std::result::Result<JsonNode, E> {
                Ok(JsonNode::Null)
            }

            fn visit_none<E>(self) -> std::result::Result<JsonNode, E> {
                Ok(JsonNode::Null)
            }

            fn visit_some<D>(self, deserializer: D) -> std::result::Result<JsonNode, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                serde::Deserialize::deserialize(deserializer)
            }

            fn visit_seq<A>(self, mut seq: A) -> std::result::Result<JsonNode, A::Error>
            where
                A: serde::de::SeqAccess<'de>,
            {
                let mut values = Vec::new();
                while let Some(value) = seq.next_element()? {
                    values.push(value);
                }
                Ok(JsonNode::Array(values))
            }

            fn visit_map<A>(self, mut map: A) -> std::result::Result<JsonNode, A::Error>
            where
                A: serde::de::MapAccess<'de>,
            {
                let mut entries = Vec::new();
                while let Some((key, value)) = map.next_entry::<String, JsonNode>()? {
                    entries.push((key, value));
                }
                Ok(JsonNode::Object(entries))
            }
        }

        deserializer.deserialize_any(NodeVisitor)
    }
}

/// PowSybl's JSON array field names and the element each entry is. Elements
/// outside this table repeat as plain object fields, as `voltageLevelRef`
/// does under an area.
const JIIDM_ARRAY_ELEMENTS: [(&str, &str); 46] = [
    ("networks", "network"),
    ("extensions", "extension"),
    ("switches", "switch"),
    ("steps", "step"),
    ("aliases", "alias"),
    ("areas", "area"),
    ("batteries", "battery"),
    ("areaBoundaries", "areaBoundary"),
    ("buses", "bus"),
    ("busbarSections", "busbarSection"),
    ("temporaryLimits", "temporaryLimit"),
    ("boundaryLines", "boundaryLine"),
    ("danglingLines", "danglingLine"),
    ("dcNodes", "dcNode"),
    ("dcGrounds", "dcGround"),
    ("dcLines", "dcLine"),
    ("dcSwitches", "dcSwitch"),
    ("segments", "segment"),
    ("generators", "generator"),
    ("hvdcLines", "hvdcLine"),
    ("lccConverterStations", "lccConverterStation"),
    ("lines", "line"),
    ("lineCommutatedConverters", "lineCommutatedConverter"),
    ("loads", "load"),
    ("internalConnections", "internalConnection"),
    ("overloadManagementSystems", "overloadManagementSystem"),
    ("properties", "property"),
    ("points", "point"),
    ("shunts", "shunt"),
    ("sections", "section"),
    ("shuntCompensators", "shuntCompensator"),
    ("staticVarCompensators", "staticVarCompensator"),
    ("substations", "substation"),
    ("threeWindingsTransformers", "threeWindingsTransformer"),
    ("tieLines", "tieLine"),
    ("twoWindingsTransformers", "twoWindingsTransformer"),
    ("voltageAngleLimits", "voltageAngleLimit"),
    ("voltageLevels", "voltageLevel"),
    ("fictitiousInjections", "inj"),
    ("voltageSourceConverters", "voltageSourceConverter"),
    ("vscConverterStations", "vscConverterStation"),
    ("grounds", "ground"),
    ("operationalLimitsGroups", "operationalLimitsGroup"),
    ("operationalLimitsGroups1", "operationalLimitsGroup1"),
    ("operationalLimitsGroups2", "operationalLimitsGroup2"),
    ("operationalLimitsGroups3", "operationalLimitsGroup3"),
];

fn jiidm_array_element(array: &str) -> Option<&'static str> {
    JIIDM_ARRAY_ELEMENTS
        .iter()
        .find(|(name, _)| *name == array)
        .map(|(_, element)| *element)
}

fn jiidm_array_name(element: &str) -> Option<&'static str> {
    JIIDM_ARRAY_ELEMENTS
        .iter()
        .find(|(_, name)| *name == element)
        .map(|(array, _)| *array)
}

/// Drives [`ParsedXiidm`] from a JIIDM object tree.
struct JsonWalker<'a> {
    namespace: &'a str,
    extension_versions: &'a BTreeMap<String, String>,
}

impl JsonWalker<'_> {
    /// The namespace of an extension element: the versioned active power
    /// control namespace when the document names a version the reader maps,
    /// otherwise a PowSybl extension namespace the mapping does not read.
    fn extension_namespace(&self, name: &str) -> String {
        let stated = self.extension_versions.get(name).map(String::as_str);
        let version = stated.unwrap_or("1.2");
        if name == "slackTerminal"
            && let Some(minor) = version.strip_prefix("1.")
            && !minor.is_empty()
            && minor.bytes().all(|byte| byte.is_ascii_digit())
        {
            return format!("{SLACK_TERMINAL_NAMESPACE_PREFIX}1_{minor}");
        }
        if let Some((_, _, namespace)) = MAPPED_EXTENSION_NAMESPACES
            .iter()
            .find(|(extension, mapped, _)| *extension == name && *mapped == version)
        {
            return (*namespace).to_owned();
        }
        // A document that states no version for an extension the mapping reads
        // still names its own namespace, which is the version PowerIO writes.
        if stated.is_none()
            && let Some((_, _, namespace)) = MAPPED_EXTENSION_NAMESPACES
                .iter()
                .find(|(extension, _, _)| *extension == name)
        {
            return (*namespace).to_owned();
        }
        format!(
            "{EXTENSION_NAMESPACE_PREFIX}{name}/{}",
            version.replacen('.', "_", 1)
        )
    }

    fn walk(
        &self,
        parsed: &mut ParsedXiidm,
        tag: &str,
        fields: &[(String, JsonNode)],
        namespace: Option<&str>,
        depth: usize,
        diagnostics: &mut Diagnostics,
    ) -> Result<()> {
        if depth > MAX_XIIDM_ELEMENT_DEPTH {
            return Err(format_error(format!(
                "JIIDM JSON exceeds the {MAX_XIIDM_ELEMENT_DEPTH} element nesting limit"
            )));
        }
        let root = depth == 1;
        let mut attrs = Attrs::new();
        let mut content = None;
        if root {
            attrs.insert("xmlns:iidm".to_owned(), self.namespace.to_owned());
        }
        for (key, value) in fields {
            if root && (key == "version" || key == "extensionVersions") {
                continue;
            }
            match value {
                JsonNode::String(text) if key == "content" => content = Some(text.as_str()),
                JsonNode::Bool(_) | JsonNode::Number(_) | JsonNode::String(_) => {
                    attrs.insert(key.clone(), json_scalar_text(value));
                }
                JsonNode::Array(values)
                    if !values.is_empty() && values.iter().all(JsonNode::is_scalar) =>
                {
                    attrs.insert(key.clone(), json_array_text(values));
                }
                JsonNode::Null | JsonNode::Array(_) | JsonNode::Object(_) => {}
            }
        }
        let element_namespace = namespace.unwrap_or(self.namespace);
        parsed.consume(
            TreeEvent::Start {
                tag,
                namespace: Some(element_namespace),
                attrs,
                empty: false,
            },
            diagnostics,
        )?;
        if let Some(text) = content {
            parsed.consume(TreeEvent::Text(text), diagnostics)?;
        }
        let in_extension = tag == "extension";
        for (key, value) in fields {
            // The root's own version fields are read before the walk, not as
            // elements of the network.
            if root && (key == "version" || key == "extensionVersions") {
                continue;
            }
            let child_namespace = if in_extension {
                Some(self.extension_namespace(key))
            } else {
                namespace.map(str::to_owned)
            };
            match value {
                JsonNode::Object(child) => {
                    self.walk(
                        parsed,
                        key,
                        child,
                        child_namespace.as_deref(),
                        depth + 1,
                        diagnostics,
                    )?;
                }
                JsonNode::Array(values) if !values.iter().all(JsonNode::is_scalar) => {
                    let element = jiidm_array_element(key).unwrap_or(key.as_str());
                    for entry in values {
                        let JsonNode::Object(child) = entry else {
                            return Err(format_error(format!(
                                "JIIDM array `{key}` mixes objects with scalar values"
                            )));
                        };
                        self.walk(
                            parsed,
                            element,
                            child,
                            child_namespace.as_deref(),
                            depth + 1,
                            diagnostics,
                        )?;
                    }
                }
                _ => {}
            }
        }
        parsed.consume(TreeEvent::End(tag), diagnostics)
    }
}

/// The attribute text of a JSON scalar, in the spelling the XML attribute
/// readers accept.
fn json_scalar_text(value: &JsonNode) -> String {
    match value {
        JsonNode::Bool(value) => value.to_string(),
        JsonNode::Number(value) => value.to_string(),
        JsonNode::String(value) => value.clone(),
        JsonNode::Null | JsonNode::Array(_) | JsonNode::Object(_) => String::new(),
    }
}

/// The attribute text of a JSON scalar array: PowSybl's XML writer joins
/// integer arrays with commas and encodes string arrays as one CSV record,
/// quoting values that contain a comma, a quote, or a line break.
fn json_array_text(values: &[JsonNode]) -> String {
    values
        .iter()
        .map(|value| match value {
            JsonNode::String(text) if text.contains([',', '"', '\n', '\r']) => {
                format!("\"{}\"", text.replace('"', "\"\""))
            }
            other => json_scalar_text(other),
        })
        .collect::<Vec<_>>()
        .join(",")
}

/// The document as UTF-8 text, and the length of a leading UTF-8 byte order
/// mark, which the text leaves out.
///
/// The text is UTF-8 unless a leading XML declaration names a single-byte
/// encoding; then the whole document is transcoded once. Offsets in read
/// errors count bytes of this text.
fn xiidm_text(bytes: &[u8]) -> Result<(std::borrow::Cow<'_, str>, u64)> {
    // The byte order mark, or the first bytes of `<?`, give UTF-16 away.
    let detected = quick_xml::encoding::detect_encoding(bytes);
    let mark_len = match &detected {
        Some(detected) if !detected.encoding().is_ascii_compatible() => {
            return Err(unsupported_xml_encoding(detected.encoding().name()));
        }
        Some(detected) => detected.bom_len(),
        None => 0,
    };
    let body = &bytes[mark_len..];
    let mark_bytes = mark_len as u64;
    // Only the declaration is read here. It is ASCII in every encoding the
    // reader accepts, so it reads before the document is transcoded. White
    // space and comments before the declaration are skipped.
    let mut probe = quick_xml::Reader::from_reader(body);
    probe.config_mut().trim_text(true);
    let declared = loop {
        match probe.read_event() {
            Ok(Event::Comment(_)) => {}
            Ok(Event::Decl(declaration)) => {
                validate_xml_encoding(&declaration)?;
                break declaration.encoder();
            }
            _ => break None,
        }
    };
    let text = match declared {
        Some(encoding) if encoding.name() != "UTF-8" => encoding
            .decode_without_bom_handling_and_without_replacement(body)
            .ok_or_else(|| {
                format_error(format!(
                    "malformed XML: cannot decode input using {}",
                    encoding.name()
                ))
            })?,
        _ => std::borrow::Cow::Borrowed(std::str::from_utf8(body).map_err(|error| {
            format_error(format!(
                "malformed XML: cannot decode input using UTF-8: {error}"
            ))
        })?),
    };
    Ok((text, mark_bytes))
}

/// Accept a declaration that names no encoding, UTF-8, or a recognized
/// single-byte encoding.
fn validate_xml_encoding(declaration: &BytesDecl<'_>) -> Result<()> {
    let Some(label) = declaration
        .encoding()
        .transpose()
        .map_err(|error| format_error(format!("malformed XML encoding declaration: {error}")))?
    else {
        return Ok(());
    };
    match declaration.encoder() {
        Some(encoding) if encoding.name() == "UTF-8" || encoding.is_single_byte() => Ok(()),
        _ => Err(unsupported_xml_encoding(&label)),
    }
}

fn unsupported_xml_encoding(name: &str) -> Error {
    format_error(format!(
        "unsupported XIIDM XML encoding `{name}`; use UTF-8 or a recognized single-byte encoding"
    ))
}

fn reject_xml_entities(text: &str) -> Result<()> {
    let upper = text.to_ascii_uppercase();
    if upper.contains("<!DOCTYPE") || upper.contains("<!ENTITY") {
        return Err(format_error(
            "DTD declarations and entity definitions are not accepted",
        ));
    }
    Ok(())
}

impl ParsedXiidm {
    /// The version of the document being read, once the root network has
    /// declared it.
    fn version(&self) -> Option<XiidmVersion> {
        self.namespace.map(|namespace| namespace.version)
    }

    fn version_at_most(&self, version: XiidmVersion) -> bool {
        self.version().is_some_and(|value| value <= version)
    }

    fn version_at_least(&self, version: XiidmVersion) -> bool {
        self.version().is_some_and(|value| value >= version)
    }

    /// Consume one tree event. Elements inside an extension subtree the
    /// mapping does not read are counted and otherwise ignored until that
    /// subtree closes; every other event reaches the element mapping.
    fn consume(&mut self, event: TreeEvent<'_>, diagnostics: &mut Diagnostics) -> Result<()> {
        match event {
            TreeEvent::Start {
                tag,
                namespace,
                attrs,
                empty,
            } => {
                if self.skipped_depth > 0 {
                    if !empty {
                        self.skipped_depth += 1;
                    }
                    return Ok(());
                }
                let mapped_extension_child = is_mapped_extension_child(tag, namespace);
                if self.current_extension_target.is_some()
                    && tag != "extension"
                    && !mapped_extension_child
                {
                    if namespace.is_none_or(is_xiidm_namespace_uri) {
                        return Err(format_error(format!(
                            "XIIDM model element `{tag}` appears inside an extension"
                        )));
                    }
                    diagnostics.push(
                        &codes::READ_XIIDM_ELEMENT_UNMAPPED,
                        format!(
                            "XIIDM extension element `{tag}` on `{}` is retained only by exact same format emission",
                            self.current_extension_target.as_deref().unwrap_or_default()
                        ),
                    );
                    if !empty {
                        self.skipped_depth = 1;
                    }
                    return Ok(());
                }
                self.start(tag, namespace, attrs, empty, diagnostics)
            }
            TreeEvent::Text(text) => {
                if self.skipped_depth == 0
                    && let Some(alias) = &mut self.pending_alias
                {
                    alias.value.push_str(text);
                }
                Ok(())
            }
            TreeEvent::End(tag) => {
                if self.skipped_depth > 0 {
                    self.skipped_depth -= 1;
                    return Ok(());
                }
                self.end(tag)
            }
        }
    }

    fn start(
        &mut self,
        tag: &str,
        namespace: Option<&str>,
        attrs: Attrs,
        empty: bool,
        diagnostics: &mut Diagnostics,
    ) -> Result<()> {
        if !self.root_seen && tag != "network" {
            return Err(format_error("root element is not `network`"));
        }
        if self.root_seen {
            let recognized_extension = self.current_extension_target.is_some()
                && is_mapped_extension_child(tag, namespace);
            if !recognized_extension
                && !self
                    .namespace
                    .is_some_and(|selected| selected.matches_uri(namespace))
            {
                return Err(format_error(format!(
                    "XIIDM element `{tag}` uses XML namespace `{}` instead of the root network namespace",
                    namespace.unwrap_or("(none)")
                )));
            }
        }
        let mut frame = Frame::new(tag);
        match tag {
            "network" => {
                let root = !self.root_seen;
                self.read_network(&attrs, &mut frame, diagnostics)?;
                if root
                    && !self
                        .namespace
                        .is_some_and(|selected| selected.matches_uri(namespace))
                {
                    return Err(format_error(format!(
                        "XIIDM root element uses XML namespace `{}` instead of its declared XIIDM namespace",
                        namespace.unwrap_or("(none)")
                    )));
                }
            }
            "extension" => {
                if self
                    .frames
                    .last()
                    .is_none_or(|frame| frame.tag != "network")
                {
                    return Err(format_error(
                        "XIIDM extension must be a direct child of a network",
                    ));
                }
                if self.current_extension_target.is_some() {
                    return Err(format_error(
                        "nested XIIDM extension elements are not supported",
                    ));
                }
                self.current_extension_target = Some(required_text(&attrs, "id")?.to_owned());
            }
            "activePowerControl" => {
                let version =
                    ActivePowerControlVersion::from_namespace(namespace).ok_or_else(|| {
                        format_error("activePowerControl uses an unsupported XML namespace")
                    })?;
                self.read_active_power_control(&attrs, version)?;
            }
            "dcNode" => {
                let id = required_text(&attrs, "id")?.to_owned();
                let component = self.register_component("dc_node", &id, &attrs)?;
                frame.component = Some(component.clone());
                let nominal_voltage_kv = required_f64(&attrs, "nominalV")?;
                if nominal_voltage_kv <= 0.0 {
                    return Err(format_error(format!(
                        "DC node `{id}` has nonpositive nominalV"
                    )));
                }
                self.dc_nodes.push(DcNode {
                    component,
                    nominal_voltage_kv: Some(nominal_voltage_kv),
                    dc_converter_unit: None,
                    dc_topological_node: None,
                    voltage_kv: optional_f64(&attrs, "v")?,
                });
            }
            "dcGround" => {
                let id = required_text(&attrs, "id")?.to_owned();
                let component = self.register_component("dc_ground", &id, &attrs)?;
                frame.component = Some(component.clone());
                let resistance_ohm = required_f64(&attrs, "r")?;
                if resistance_ohm < 0.0 {
                    return Err(format_error(format!(
                        "DC ground `{id}` has negative resistance"
                    )));
                }
                self.dc_grounds.push(DcGround {
                    component,
                    equipment_container: None,
                    dc_terminal: DcTerminal {
                        component: None,
                        sequence_number: None,
                        dc_node: Some(component_id("dc_node", required_text(&attrs, "dcNode")?)?),
                        dc_topological_node: None,
                        polarity: None,
                        connected: Some(required_bool(&attrs, "connected")?),
                        active_power_mw: optional_f64(&attrs, "dcP")?,
                        current_a: optional_f64(&attrs, "dcI")?,
                    },
                    rated_dc_voltage_kv: None,
                    resistance_ohm: Some(resistance_ohm),
                    inductance_h: None,
                });
            }
            "dcLine" => {
                let id = required_text(&attrs, "id")?.to_owned();
                let component = self.register_component("dc_line", &id, &attrs)?;
                frame.component = Some(component.clone());
                let resistance_ohm = required_f64(&attrs, "r")?;
                if resistance_ohm < 0.0 {
                    return Err(format_error(format!(
                        "DC line `{id}` has negative resistance"
                    )));
                }
                self.dc_lines.push(DcLine {
                    component,
                    equipment_container: None,
                    dc_terminal1: DcTerminal {
                        component: None,
                        sequence_number: None,
                        dc_node: Some(component_id("dc_node", required_text(&attrs, "dcNode1")?)?),
                        dc_topological_node: None,
                        polarity: None,
                        connected: Some(required_bool(&attrs, "connected1")?),
                        active_power_mw: optional_f64(&attrs, "dcP1")?,
                        current_a: optional_f64(&attrs, "dcI1")?,
                    },
                    dc_terminal2: DcTerminal {
                        component: None,
                        sequence_number: None,
                        dc_node: Some(component_id("dc_node", required_text(&attrs, "dcNode2")?)?),
                        dc_topological_node: None,
                        polarity: None,
                        connected: Some(required_bool(&attrs, "connected2")?),
                        active_power_mw: optional_f64(&attrs, "dcP2")?,
                        current_a: optional_f64(&attrs, "dcI2")?,
                    },
                    rated_dc_voltage_kv: None,
                    resistance_ohm: Some(resistance_ohm),
                    inductance_h: None,
                    capacitance_f: None,
                    length_km: None,
                });
            }
            "dcSwitch" => {
                let id = required_text(&attrs, "id")?.to_owned();
                let component = self.register_component("dc_switch", &id, &attrs)?;
                frame.component = Some(component.clone());
                let resistance_ohm = if self
                    .namespace
                    .is_some_and(|namespace| namespace.version >= XiidmVersion::V1_17)
                {
                    required_f64(&attrs, "r")?
                } else {
                    optional_f64(&attrs, "r")?.unwrap_or(0.0)
                };
                if resistance_ohm < 0.0 {
                    return Err(format_error(format!(
                        "DC switch `{id}` has negative resistance"
                    )));
                }
                let kind = match required_text(&attrs, "kind")? {
                    "BREAKER" => DcSwitchKind::Breaker,
                    "DISCONNECTOR" => DcSwitchKind::Disconnector,
                    other => {
                        return Err(format_error(format!(
                            "DC switch `{id}` has unknown kind `{other}`"
                        )));
                    }
                };
                self.dc_switches.push(DcSwitch {
                    component,
                    equipment_container: None,
                    dc_terminal1: DcTerminal {
                        component: None,
                        sequence_number: None,
                        dc_node: Some(component_id("dc_node", required_text(&attrs, "dcNode1")?)?),
                        dc_topological_node: None,
                        polarity: None,
                        connected: None,
                        active_power_mw: None,
                        current_a: None,
                    },
                    dc_terminal2: DcTerminal {
                        component: None,
                        sequence_number: None,
                        dc_node: Some(component_id("dc_node", required_text(&attrs, "dcNode2")?)?),
                        dc_topological_node: None,
                        polarity: None,
                        connected: None,
                        active_power_mw: None,
                        current_a: None,
                    },
                    kind,
                    rated_dc_voltage_kv: None,
                    open: Some(required_bool(&attrs, "open")?),
                    resistance_ohm: Some(resistance_ohm),
                });
            }
            "area" => {
                let id = required_text(&attrs, "id")?.to_owned();
                frame.component = Some(self.register_component("area", &id, &attrs)?);
                self.areas.push(RawArea {
                    id,
                    name: attrs.get("name").cloned(),
                    area_type: required_text(&attrs, "areaType")?.to_owned(),
                    interchange_target: optional_f64(&attrs, "interchangeTarget")?,
                    voltage_levels: Vec::new(),
                    boundary_count: 0,
                });
                self.current_area = Some(self.areas.len() - 1);
            }
            "voltageLevelRef" if self.current_area.is_some() => {
                let index = self.current_area.expect("matched area parent");
                self.areas[index]
                    .voltage_levels
                    .push(required_text(&attrs, "id")?.to_owned());
            }
            "areaBoundary" if self.current_area.is_some() => {
                let index = self.current_area.expect("matched area parent");
                self.areas[index].boundary_count += 1;
                diagnostics.push(
                    &codes::READ_XIIDM_FIELD_UNMAPPED,
                    format!(
                        "XIIDM area `{}` boundary `{}` is not represented in the balanced area table",
                        self.areas[index].id,
                        required_text(&attrs, "id")?
                    ),
                );
            }
            "substation" => {
                let id = required_text(&attrs, "id")?.to_owned();
                frame.component = Some(self.register_component("substation", &id, &attrs)?);
                self.current_substation = Some(id.clone());
                self.substations.push(RawSubstation {
                    id,
                    country: attrs.get("country").cloned(),
                    operator: attrs.get("tso").cloned(),
                    geographical_tags: attrs
                        .get("geographicalTags")
                        .map(|value| value.split(',').map(str::trim).map(str::to_owned).collect())
                        .unwrap_or_default(),
                });
            }
            "voltageLevel" => {
                let id = required_text(&attrs, "id")?.to_owned();
                frame.component = Some(self.register_component("voltage_level", &id, &attrs)?);
                let topology = match required_text(&attrs, "topologyKind")? {
                    "BUS_BREAKER" => RawTopologyKind::BusBreaker,
                    "NODE_BREAKER" => RawTopologyKind::NodeBreaker,
                    other => {
                        return Err(format_error(format!(
                            "voltage level `{id}` has unknown topologyKind `{other}`"
                        )));
                    }
                };
                self.current_voltage_level = Some(id.clone());
                self.voltage_levels.push(RawVoltageLevel {
                    id,
                    substation: self.current_substation.clone(),
                    nominal_v: required_f64(&attrs, "nominalV")?,
                    low_voltage_limit: optional_f64(&attrs, "lowVoltageLimit")?,
                    high_voltage_limit: optional_f64(&attrs, "highVoltageLimit")?,
                    topology,
                });
            }
            "bus" => {
                self.read_bus(&attrs, &mut frame)?;
                report_unmapped_bus_attributes(&attrs, diagnostics)?;
            }
            "busbarSection" => {
                let voltage_level = self.require_voltage_level(tag)?;
                let id = required_text(&attrs, "id")?.to_owned();
                frame.component = Some(self.register_component("busbar_section", &id, &attrs)?);
                let legacy_voltage = if self.version_at_most(XiidmVersion::V1_0) {
                    optional_f64(&attrs, "v")?.zip(optional_f64(&attrs, "angle")?)
                } else {
                    None
                };
                self.busbar_sections.push(RawBusbarSection {
                    id,
                    voltage_level,
                    node: required_i32(&attrs, "node")?,
                    legacy_voltage,
                });
            }
            "switch" => self.read_switch(&attrs, &mut frame, diagnostics)?,
            "internalConnection" => self.internal_connections.push(RawInternalConnection {
                voltage_level: self.require_voltage_level(tag)?,
                node1: required_i32(&attrs, "node1")?,
                node2: required_i32(&attrs, "node2")?,
            }),
            "load" => self.read_equipment(EquipmentKind::Load, attrs, &mut frame)?,
            "generator" => self.read_equipment(EquipmentKind::Generator, attrs, &mut frame)?,
            "battery" => {
                let mut attrs = attrs;
                if self.version_at_most(XiidmVersion::V1_7) {
                    rename_attribute(&mut attrs, "p0", "targetP");
                    rename_attribute(&mut attrs, "q0", "targetQ");
                }
                self.read_equipment(EquipmentKind::Battery, attrs, &mut frame)?;
            }
            "shunt" if self.version_at_most(XiidmVersion::V1_15) => {
                let mut attrs = attrs;
                let legacy_model = if self.version_at_most(XiidmVersion::V1_2) {
                    let model = (
                        0.0,
                        required_f64(&attrs, "bPerSection")?,
                        required_u32(&attrs, "maximumSectionCount")?,
                    );
                    let section_count = required_u32(&attrs, "currentSectionCount")?;
                    attrs.remove("bPerSection");
                    attrs.remove("maximumSectionCount");
                    attrs.remove("currentSectionCount");
                    attrs.insert("sectionCount".to_owned(), section_count.to_string());
                    if self.version_at_most(XiidmVersion::V1_1) {
                        attrs
                            .entry("voltageRegulatorOn".to_owned())
                            .or_insert_with(|| "false".to_owned());
                    }
                    Some(model)
                } else {
                    None
                };
                self.read_equipment(EquipmentKind::Shunt, attrs, &mut frame)?;
                if let Some(model) = legacy_model {
                    let equipment = frame.equipment.expect("equipment was read");
                    self.equipment[equipment].shunt_linear = Some(model);
                    self.equipment[equipment].shunt_conductance_omitted = true;
                }
            }
            "shuntCompensator" if self.version_at_least(XiidmVersion::V1_16) => {
                self.read_equipment(EquipmentKind::Shunt, attrs, &mut frame)?;
            }
            "staticVarCompensator" => {
                let mut attrs = attrs;
                if self.version_at_most(XiidmVersion::V1_2) {
                    rename_attribute(&mut attrs, "voltageSetPoint", "voltageSetpoint");
                    rename_attribute(&mut attrs, "reactivePowerSetPoint", "reactivePowerSetpoint");
                }
                self.read_equipment(EquipmentKind::StaticVarCompensator, attrs, &mut frame)?;
            }
            "boundaryLine" if self.version_at_least(XiidmVersion::V1_16) => {
                self.read_equipment(EquipmentKind::BoundaryLine, attrs, &mut frame)?;
            }
            "danglingLine" if self.version_at_most(XiidmVersion::V1_15) => {
                let mut attrs = attrs;
                if self.version_at_most(XiidmVersion::V1_10) {
                    rename_attribute(&mut attrs, "ucteXnodeCode", "pairingKey");
                }
                self.read_equipment(EquipmentKind::BoundaryLine, attrs, &mut frame)?;
            }
            "shunt" | "shuntCompensator" | "boundaryLine" | "danglingLine" => {
                return Err(format_error(format!(
                    "XIIDM element `{tag}` is not valid for the detected XIIDM version"
                )));
            }
            "vscConverterStation" => {
                self.read_equipment(EquipmentKind::VscConverterStation, attrs, &mut frame)?;
            }
            "lccConverterStation" => {
                self.read_equipment(EquipmentKind::LccConverterStation, attrs, &mut frame)?;
            }
            "voltageSourceConverter" => {
                self.read_voltage_source_converter(attrs, &mut frame)?;
            }
            "lineCommutatedConverter" => {
                self.read_line_commutated_converter(attrs, &mut frame)?;
            }
            "line" => self.read_equipment(EquipmentKind::Line, attrs, &mut frame)?,
            "twoWindingsTransformer" => {
                self.read_equipment(EquipmentKind::Transformer, attrs, &mut frame)?;
            }
            "threeWindingsTransformer" => {
                let mut attrs = attrs;
                // IIDM 1.0 has no `ratedU0`; the leg impedances are stated on
                // the first winding's rated voltage.
                if self.version_at_most(XiidmVersion::V1_0)
                    && !attrs.contains_key("ratedU0")
                    && let Some(rated_u1) = attrs.get("ratedU1").cloned()
                {
                    attrs.insert("ratedU0".to_owned(), rated_u1);
                }
                self.read_equipment(EquipmentKind::ThreeWindingTransformer, attrs, &mut frame)?;
            }
            "hvdcLine" => {
                let id = required_text(&attrs, "id")?.to_owned();
                frame.component = Some(self.register_component("hvdc", &id, &attrs)?);
                self.hvdc_lines.push(RawHvdcLine { id, attrs });
            }
            "tieLine" if self.version_at_most(XiidmVersion::V1_9) => {
                self.read_legacy_tie_line(&attrs, &mut frame, diagnostics)?;
            }
            "tieLine" => {
                let id = required_text(&attrs, "id")?.to_owned();
                frame.component = Some(self.register_component("tie_line", &id, &attrs)?);
                let modern = self.version_at_least(XiidmVersion::V1_16);
                self.tie_lines.push(RawTieLine {
                    id,
                    boundary_line1: required_text(
                        &attrs,
                        if modern {
                            "boundaryLineId1"
                        } else {
                            "danglingLineId1"
                        },
                    )?
                    .to_owned(),
                    boundary_line2: required_text(
                        &attrs,
                        if modern {
                            "boundaryLineId2"
                        } else {
                            "danglingLineId2"
                        },
                    )?
                    .to_owned(),
                });
            }
            "minMaxReactiveLimits" if self.current_ac_dc_converter().is_some() => {
                let limits = ReactiveLimits::MinMax(MinMaxReactiveLimits {
                    minimum_reactive_power_mvar: required_f64(&attrs, "minQ")?,
                    maximum_reactive_power_mvar: required_f64(&attrs, "maxQ")?,
                    properties: BTreeMap::new(),
                });
                self.set_voltage_source_converter_reactive_limits(limits)?;
            }
            "minMaxReactiveLimits" => {
                self.set_equipment_reactive_limits(ReactiveLimits::MinMax(MinMaxReactiveLimits {
                    minimum_reactive_power_mvar: required_f64(&attrs, "minQ")?,
                    maximum_reactive_power_mvar: required_f64(&attrs, "maxQ")?,
                    properties: BTreeMap::new(),
                }))?;
            }
            "reactiveCapabilityCurve" if self.current_ac_dc_converter().is_some() => {
                self.set_voltage_source_converter_reactive_limits(
                    ReactiveLimits::CapabilityCurve(ReactiveCapabilityCurve {
                        curve_style: CurveStyle::StraightLineYValues,
                        properties: BTreeMap::new(),
                        points: Vec::new(),
                    }),
                )?;
            }
            "reactiveCapabilityCurve" => {
                self.set_equipment_reactive_limits(ReactiveLimits::CapabilityCurve(
                    ReactiveCapabilityCurve {
                        curve_style: CurveStyle::StraightLineYValues,
                        properties: BTreeMap::new(),
                        points: Vec::new(),
                    },
                ))?;
            }
            "point" if self.current_ac_dc_converter().is_some() => {
                let converter = self.current_voltage_source_converter_mut()?;
                let Some(ReactiveLimits::CapabilityCurve(curve)) =
                    converter.reactive_limits.as_mut()
                else {
                    return Err(format_error(
                        "XIIDM reactive capability point has no curve parent",
                    ));
                };
                curve.points.push(ReactiveCapabilityCurvePoint {
                    active_power_mw: required_f64(&attrs, "p")?,
                    minimum_reactive_power_mvar: required_f64(&attrs, "minQ")?,
                    maximum_reactive_power_mvar: required_f64(&attrs, "maxQ")?,
                    properties: BTreeMap::new(),
                });
            }
            "point" => {
                let equipment = self.current_equipment()?;
                let Some(ReactiveLimits::CapabilityCurve(curve)) =
                    self.equipment[equipment].reactive_limits.as_mut()
                else {
                    return Err(format_error(
                        "XIIDM reactive capability point has no curve parent",
                    ));
                };
                curve.points.push(ReactiveCapabilityCurvePoint {
                    active_power_mw: required_f64(&attrs, "p")?,
                    minimum_reactive_power_mvar: required_f64(&attrs, "minQ")?,
                    maximum_reactive_power_mvar: required_f64(&attrs, "maxQ")?,
                    properties: BTreeMap::new(),
                });
            }
            "pccTerminal" => {
                let reference = parse_terminal_reference(&attrs)?;
                let common = self.current_ac_dc_converter_mut()?;
                if common.pcc_terminal.replace(reference).is_some() {
                    return Err(format_error(
                        "AC/DC converter has more than one pccTerminal",
                    ));
                }
            }
            "droopCurve" => {
                let common = self.current_ac_dc_converter_mut()?;
                if common
                    .droop_curve
                    .replace(DroopCurve {
                        segments: Vec::new(),
                    })
                    .is_some()
                {
                    return Err(format_error("AC/DC converter has more than one droopCurve"));
                }
            }
            "segment" => {
                let common = self.current_ac_dc_converter_mut()?;
                let curve = common
                    .droop_curve
                    .as_mut()
                    .ok_or_else(|| format_error("droop segment has no droopCurve parent"))?;
                curve.segments.push(DroopCurveSegment {
                    minimum_voltage_kv: required_f64(&attrs, "minV")?,
                    maximum_voltage_kv: required_f64(&attrs, "maxV")?,
                    k: required_f64(&attrs, "k")?,
                });
            }
            "zipModel" => {
                let index = self.current_equipment()?;
                self.equipment[index].load_model = Some(RawLoadModel::Zip {
                    c0p: required_f64(&attrs, "c0p")?,
                    c1p: required_f64(&attrs, "c1p")?,
                    c2p: required_f64(&attrs, "c2p")?,
                    c0q: required_f64(&attrs, "c0q")?,
                    c1q: required_f64(&attrs, "c1q")?,
                    c2q: required_f64(&attrs, "c2q")?,
                });
            }
            "exponentialModel" => {
                let index = self.current_equipment()?;
                self.equipment[index].load_model = Some(RawLoadModel::Exponential {
                    np: required_f64(&attrs, "np")?,
                    nq: required_f64(&attrs, "nq")?,
                });
            }
            "shuntLinearModel" => {
                let index = self.current_equipment()?;
                self.equipment[index].shunt_conductance_omitted =
                    !attrs.contains_key("gPerSection");
                self.equipment[index].shunt_linear = Some((
                    optional_f64(&attrs, "gPerSection")?.unwrap_or(0.0),
                    required_f64(&attrs, "bPerSection")?,
                    required_u32(&attrs, "maximumSectionCount")?,
                ));
            }
            "section" if self.current_equipment_kind() == Some(EquipmentKind::Shunt) => {
                let index = self.current_equipment()?;
                self.equipment[index].shunt_conductance_omitted |= !attrs.contains_key("g");
                self.equipment[index].shunt_sections.push((
                    optional_f64(&attrs, "g")?.unwrap_or(0.0),
                    required_f64(&attrs, "b")?,
                ));
            }
            tag if tap_tag(tag).is_some() => {
                let index = self.current_equipment()?;
                let active = tap_tag(tag).expect("matched tap tag");
                let legacy_fixed_phase_tap = active.kind == TapKind::Phase
                    && attrs
                        .get("regulationMode")
                        .is_some_and(|mode| mode == "FIXED_TAP")
                    && self
                        .namespace
                        .is_some_and(|namespace| namespace.version <= XiidmVersion::V1_13);
                // Before 1.12 a ratio tap changer states `targetV` instead of
                // a regulation mode and value; a stated target means voltage
                // regulation.
                let legacy_ratio_target = (active.kind == TapKind::Ratio
                    && self.version_at_most(XiidmVersion::V1_11))
                .then(|| optional_f64(&attrs, "targetV"))
                .transpose()?
                .flatten();
                let regulation_mode = if legacy_fixed_phase_tap {
                    diagnostics.push(
                        &codes::READ_XIIDM_VERSION_COMPATIBILITY,
                        format!(
                            "XIIDM {} phase tap changer on `{}` uses legacy FIXED_TAP mode; it is read as CURRENT_LIMITER with regulation disabled",
                            self.namespace.expect("version checked").version.label(),
                            self.equipment[index].id,
                        ),
                    );
                    Some(TapChangerRegulationMode::Current)
                } else if legacy_ratio_target.is_some() {
                    Some(TapChangerRegulationMode::Voltage)
                } else {
                    attrs
                        .get("regulationMode")
                        .map(|mode| parse_tap_regulation_mode(active.kind, mode))
                        .transpose()?
                };
                let load_tap_changing_capabilities = match active.kind {
                    TapKind::Phase
                        if self
                            .namespace
                            .is_some_and(|namespace| namespace.version <= XiidmVersion::V1_13) =>
                    {
                        true
                    }
                    TapKind::Ratio | TapKind::Phase => {
                        required_bool(&attrs, "loadTapChangingCapabilities")?
                    }
                };
                let source_regulating = optional_bool(&attrs, "regulating")?.unwrap_or(false);
                let regulating = if legacy_fixed_phase_tap {
                    false
                } else if active.kind == TapKind::Ratio
                    && self
                        .namespace
                        .is_some_and(|namespace| namespace.version <= XiidmVersion::V1_13)
                    && !load_tap_changing_capabilities
                    && source_regulating
                {
                    diagnostics.push(
                        &codes::READ_XIIDM_VERSION_COMPATIBILITY,
                        format!(
                            "XIIDM {} ratio tap changer on `{}` declares `regulating=true` without load tap changing capability; PowSybl treats regulation as disabled",
                            self.namespace.expect("version checked").version.label(),
                            self.equipment[index].id,
                        ),
                    );
                    false
                } else {
                    source_regulating
                };
                let tap = TapChanger {
                    tap_position: optional_i32(&attrs, "tapPosition")?,
                    solved_tap_position: optional_i32(&attrs, "solvedTapPosition")?,
                    low_tap_position: optional_i32(&attrs, "lowTapPosition")?.unwrap_or(0),
                    load_tap_changing_capabilities,
                    regulating,
                    regulation_mode,
                    regulation_value: match legacy_ratio_target {
                        Some(target) => Some(target),
                        None => optional_f64(&attrs, "regulationValue")?,
                    },
                    // IIDM 1.0 and 1.1 allow a regulating tap changer without
                    // a deadband; PowSybl reads that as a zero deadband.
                    target_deadband: match optional_f64(&attrs, "targetDeadband")? {
                        None if regulating && self.version_at_most(XiidmVersion::V1_1) => Some(0.0),
                        value => value,
                    },
                    regulation_terminal: None,
                    steps: Vec::new(),
                };
                match (self.equipment[index].kind, active.kind) {
                    (EquipmentKind::ThreeWindingTransformer, TapKind::Ratio) => {
                        self.equipment[index].winding_ratio_taps[active.winding] = Some(tap);
                    }
                    (EquipmentKind::ThreeWindingTransformer, TapKind::Phase) => {
                        self.equipment[index].winding_phase_taps[active.winding] = Some(tap);
                    }
                    (_, TapKind::Ratio) => self.equipment[index].ratio_tap = Some(tap),
                    (_, TapKind::Phase) => self.equipment[index].phase_tap = Some(tap),
                }
                self.current_tap = Some(active);
            }
            "step" if self.current_tap.is_some() => self.read_tap_step(&attrs)?,
            tag if operational_limits_side(tag).is_some() => {
                let equipment = self.current_equipment()?;
                self.equipment[equipment]
                    .operational_limits
                    .push(RawOperationalLimitsGroup {
                        id: required_text(&attrs, "id")?.to_owned(),
                        side: operational_limits_side(tag).expect("matched limit group"),
                        implicit: false,
                        properties: BTreeMap::new(),
                        active_power: None,
                        apparent_power: None,
                        current: None,
                    });
            }
            tag if loading_limit_tag(tag).is_some() => {
                let (kind, side) = loading_limit_tag(tag).expect("matched loading limits");
                let limits = RawLoadingLimits {
                    permanent_limit: optional_f64(&attrs, "permanentLimit")?,
                    permanent_name: attrs.get("permanentLimitName").cloned(),
                    temporary_limits: Vec::new(),
                };
                let parent = self.frames.last();
                let inside_group =
                    parent.is_some_and(|frame| operational_limits_side(&frame.tag).is_some());
                let (equipment, group) = if inside_group {
                    if side.is_some() {
                        return Err(format_error(format!(
                            "loading limits `{tag}` inside an operational limits group must not name a side"
                        )));
                    }
                    let equipment = self.current_equipment()?;
                    let group = self.equipment[equipment].operational_limits.len() - 1;
                    (equipment, group)
                } else if let Some(sides) = parent.and_then(|frame| frame.legacy_tie_sides) {
                    // A tie line older than IIDM 1.10 states each boundary
                    // line's limits with that side's suffix.
                    let side = side.filter(|side| (1..=2).contains(side)).ok_or_else(|| {
                        format_error(format!(
                            "tie line loading limits `{tag}` must name side 1 or 2"
                        ))
                    })?;
                    let equipment = sides[usize::from(side - 1)];
                    (
                        equipment,
                        self.implicit_operational_limits_group(equipment, 1),
                    )
                } else {
                    let equipment = self.current_equipment()?;
                    let side = side.unwrap_or(1);
                    if side > self.equipment[equipment].kind.terminal_count() {
                        return Err(format_error(format!(
                            "loading limits `{tag}` name a side `{}` does not have",
                            self.equipment[equipment].id
                        )));
                    }
                    (
                        equipment,
                        self.implicit_operational_limits_group(equipment, side),
                    )
                };
                frame.equipment = Some(equipment);
                let target = &mut self.equipment[equipment].operational_limits[group];
                let slot = match kind {
                    LoadingLimitKind::ActivePower => &mut target.active_power,
                    LoadingLimitKind::ApparentPower => &mut target.apparent_power,
                    LoadingLimitKind::Current => &mut target.current,
                };
                if slot.replace(limits).is_some() {
                    return Err(format_error(format!(
                        "equipment `{}` states `{tag}` more than once for one operational limits group",
                        self.equipment[equipment].id
                    )));
                }
                self.current_loading_limit = Some(ActiveLoadingLimit {
                    kind,
                    equipment,
                    group,
                });
            }
            "temporaryLimit" if self.current_loading_limit.is_some() => {
                let limit = RawTemporaryLimit {
                    name: required_text(&attrs, "name")?.to_owned(),
                    acceptable_duration: optional_i32(&attrs, "acceptableDuration")?,
                    value: optional_f64(&attrs, "value")?,
                    fictitious: optional_bool(&attrs, "fictitious")?.unwrap_or(false),
                };
                let active = self.current_loading_limit.expect("matched loading limit");
                let group = &mut self.equipment[active.equipment].operational_limits[active.group];
                let limits = match active.kind {
                    LoadingLimitKind::ActivePower => group.active_power.as_mut(),
                    LoadingLimitKind::ApparentPower => group.apparent_power.as_mut(),
                    LoadingLimitKind::Current => group.current.as_mut(),
                }
                .expect("loading limit exists");
                limits.temporary_limits.push(limit);
            }
            "alias" => {
                self.pending_alias = Some(PendingAlias {
                    component: self.current_component()?.clone(),
                    alias_type: attrs.get("type").cloned(),
                    value: String::new(),
                });
            }
            "property" => self.read_property(&attrs, diagnostics)?,
            "slackTerminal" => {
                let voltage_level = self
                    .current_extension_target
                    .clone()
                    .ok_or_else(|| format_error("slackTerminal appears outside an extension"))?;
                self.slack_terminals.push(RawSlackTerminal {
                    voltage_level,
                    reference: parse_terminal_reference(&attrs)?,
                });
            }
            "terminalRef" if self.current_tap.is_some() => {
                let reference = parse_terminal_reference(&attrs)?;
                let equipment = self.current_equipment()?;
                let active = self.current_tap.expect("tap parent exists");
                let tap = self.current_tap_mut(equipment, active)?;
                tap.regulation_terminal = Some(reference);
            }
            "regulatingTerminal" => {
                let equipment = self.current_equipment()?;
                self.equipment[equipment].regulating_terminal =
                    Some(parse_terminal_reference(&attrs)?);
            }
            "busBreakerTopology"
            | "nodeBreakerTopology"
            | "terminalRef"
            | "shuntNonLinearModel" => {}
            "selectedOperationalLimitsGroup" | "permanentLimit" => {
                diagnostics.push(
                    &codes::READ_XIIDM_FIELD_UNMAPPED,
                    format!("XIIDM `{tag}` data is not yet mapped"),
                );
            }
            other => diagnostics.push(
                &codes::READ_XIIDM_ELEMENT_UNMAPPED,
                format!("XIIDM element `{other}` is not mapped"),
            ),
        }
        if empty {
            if tag == "alias" {
                self.finish_alias()?;
            }
            if tap_tag(tag).is_some() {
                self.current_tap = None;
            }
            if loading_limit_tag(tag).is_some() {
                self.current_loading_limit = None;
            }
            if tag == "area" {
                self.current_area = None;
            }
            if tag == "extension" {
                self.current_extension_target = None;
            }
            if tag == "network"
                && frame
                    .component
                    .as_ref()
                    .is_some_and(|component| component.component_type() == "subnetwork")
            {
                self.current_subnetwork = None;
            }
        } else {
            self.frames.push(frame);
        }
        Ok(())
    }

    fn read_network(
        &mut self,
        attrs: &Attrs,
        frame: &mut Frame,
        diagnostics: &mut Diagnostics,
    ) -> Result<()> {
        if self.root_seen {
            if self.current_subnetwork.is_some()
                || self.frames.len() != 1
                || self.frames[0].tag != "network"
            {
                return Err(format_error(
                    "only one level of XIIDM subnetworks is supported",
                ));
            }
            let id = required_text(attrs, "id")?.to_owned();
            let component = self.register_component("subnetwork", &id, attrs)?;
            let parent = component_id(
                "balanced_network",
                self.id
                    .as_deref()
                    .ok_or_else(|| format_error("subnetwork has no root balanced network"))?,
            )?;
            let case_metadata = CaseMetadata {
                case_date: Some(required_text(attrs, "caseDate")?.to_owned()),
                forecast_distance: Some(required_i32(attrs, "forecastDistance")?),
                source_model_format: Some(required_text(attrs, "sourceFormat")?.to_owned()),
                minimum_validation_level: Some(
                    required_text(attrs, "minimumValidationLevel")?.to_owned(),
                ),
            };
            frame.component = Some(component.clone());
            self.subnetworks.push(RawSubnetwork {
                component,
                parent,
                case_metadata,
                components: Vec::new(),
            });
            self.current_subnetwork = Some(self.subnetworks.len() - 1);
            return Ok(());
        }
        let mut namespaces = attrs
            .iter()
            .filter(|(key, value)| key.starts_with("xmlns") && is_xiidm_namespace_uri(value));
        let (_, uri) = namespaces
            .next()
            .ok_or_else(|| format_error("network has no recognized XIIDM namespace"))?;
        if namespaces.next().is_some() {
            return Err(format_error(
                "network declares more than one XIIDM namespace",
            ));
        }
        let Some(namespace) = XiidmNamespace::from_uri(uri) else {
            diagnostics.push(
                &codes::PARSE_XIIDM_VERSION_UNSUPPORTED,
                format!(
                    "IIDM namespace `{uri}` is unsupported; PowerIO reads IIDM 1.0 through 1.17"
                ),
            );
            return Err(format_error(format!(
                "unsupported IIDM namespace `{uri}`; supported input versions are 1.0 through 1.17"
            )));
        };
        if namespace.version != XiidmVersion::V1_17 {
            diagnostics.push(
                &codes::READ_XIIDM_VERSION_COMPATIBILITY,
                format!(
                    "IIDM {} input was read; fresh XIIDM and JIIDM output uses 1.17",
                    namespace.version.label()
                ),
            );
        }
        self.namespace = Some(namespace);
        let id = required_text(attrs, "id")?.to_owned();
        frame.component = Some(self.register_component("balanced_network", &id, attrs)?);
        self.id = Some(id);
        // The validation level attribute exists from 1.7 on; every earlier
        // document is a steady state hypothesis.
        let minimum_validation_level = if namespace.version.supports_equipment_validation() {
            required_text(attrs, "minimumValidationLevel")?.to_owned()
        } else {
            attrs
                .get("minimumValidationLevel")
                .cloned()
                .unwrap_or_else(|| DEFAULT_VALIDATION_LEVEL.to_owned())
        };
        self.case_metadata = CaseMetadata {
            case_date: Some(required_text(attrs, "caseDate")?.to_owned()),
            forecast_distance: Some(optional_i32(attrs, "forecastDistance")?.unwrap_or(0)),
            source_model_format: Some(required_text(attrs, "sourceFormat")?.to_owned()),
            minimum_validation_level: Some(minimum_validation_level),
        };
        self.root_seen = true;
        Ok(())
    }

    fn read_bus(&mut self, attrs: &Attrs, frame: &mut Frame) -> Result<()> {
        let voltage_level = self.require_voltage_level("bus")?;
        // The bus's voltage level is the one most recently opened, so the
        // search from the end ends at once on a well formed document.
        let topology = self
            .voltage_levels
            .iter()
            .rev()
            .find(|value| value.id == voltage_level)
            .ok_or_else(|| format_error("bus has no declared voltage level"))?
            .topology;
        let (id, nodes) = if topology == RawTopologyKind::NodeBreaker {
            (None, parse_nodes(required_text(attrs, "nodes")?)?)
        } else {
            let id = required_text(attrs, "id")?.to_owned();
            frame.component = Some(self.register_component("bus", &id, attrs)?);
            (Some(id), Vec::new())
        };
        self.buses.push(RawBus {
            id,
            name: attrs.get("name").cloned(),
            voltage_level,
            nodes,
            v: optional_f64(attrs, "v")?,
            angle: optional_f64(attrs, "angle")?,
        });
        Ok(())
    }

    fn read_switch(
        &mut self,
        attrs: &Attrs,
        frame: &mut Frame,
        diagnostics: &mut Diagnostics,
    ) -> Result<()> {
        let voltage_level = self.require_voltage_level("switch")?;
        let id = required_text(attrs, "id")?.to_owned();
        // Versions before 1.8 could write a switch with the same bus or node
        // at both ends; PowSybl discards such a switch when reading them.
        if self.version_at_most(XiidmVersion::V1_7) {
            let same_ends = if attrs.contains_key("bus1") {
                attrs.get("bus1") == attrs.get("bus2")
            } else {
                attrs.get("node1") == attrs.get("node2")
            };
            if same_ends {
                diagnostics.push(
                    &codes::READ_XIIDM_VERSION_COMPATIBILITY,
                    format!(
                        "XIIDM {} switch `{id}` connects one end to itself; PowSybl discards it and so does this reader",
                        self.namespace.expect("version checked").version.label()
                    ),
                );
                return Ok(());
            }
        }
        frame.component = Some(self.register_component("switch", &id, attrs)?);
        let kind = match required_text(attrs, "kind")? {
            "BREAKER" => SwitchKind::Breaker,
            "DISCONNECTOR" => SwitchKind::Disconnector,
            "LOAD_BREAK_SWITCH" => SwitchKind::LoadBreakSwitch,
            other => {
                return Err(format_error(format!(
                    "switch `{id}` has unknown kind `{other}`"
                )));
            }
        };
        let (endpoint1, endpoint2) = if attrs.contains_key("bus1") {
            (
                RawEndpoint::Bus(required_text(attrs, "bus1")?.to_owned()),
                RawEndpoint::Bus(required_text(attrs, "bus2")?.to_owned()),
            )
        } else {
            (
                RawEndpoint::Node(required_i32(attrs, "node1")?),
                RawEndpoint::Node(required_i32(attrs, "node2")?),
            )
        };
        self.switches.push(RawSwitch {
            id,
            voltage_level,
            kind,
            endpoint1,
            endpoint2,
            open: optional_bool(attrs, "open")?.unwrap_or(false),
            retained: optional_bool(attrs, "retained")?.unwrap_or(false),
        });
        Ok(())
    }

    fn read_equipment(
        &mut self,
        kind: EquipmentKind,
        attrs: Attrs,
        frame: &mut Frame,
    ) -> Result<()> {
        let voltage_level = (kind.terminal_count() == 1)
            .then(|| self.require_voltage_level(kind.component_type()))
            .transpose()?;
        self.read_equipment_in(kind, attrs, frame, voltage_level)
    }

    /// Read one tie line of IIDM 1.9 or older, which states both boundary
    /// lines inline: each side's identity, impedance, terminal, and flows
    /// carry a `_1` or `_2` suffix, and the pairing key is the tie line's
    /// `ucteXnodeCode`. The two sides become boundary line equipment records
    /// and the tie line references them as later versions do.
    fn read_legacy_tie_line(
        &mut self,
        attrs: &Attrs,
        frame: &mut Frame,
        diagnostics: &mut Diagnostics,
    ) -> Result<()> {
        let id = required_text(attrs, "id")?.to_owned();
        frame.component = Some(self.register_component("tie_line", &id, attrs)?);
        let pairing_key = attrs.get("ucteXnodeCode").cloned();
        let mut sides = [0_usize; 2];
        let mut boundary_ids = [String::new(), String::new()];
        for side in 1..=2_u8 {
            let suffix = format!("_{side}");
            let boundary_id = required_text(attrs, &format!("id{suffix}"))?.to_owned();
            let voltage_level = required_text(attrs, &format!("voltageLevelId{side}"))?.to_owned();
            let mut boundary = Attrs::new();
            boundary.insert("id".to_owned(), boundary_id.clone());
            if let Some(name) = attrs.get(&format!("name{suffix}")) {
                boundary.insert("name".to_owned(), name.clone());
            }
            if let Some(fictitious) = attrs.get(&format!("fictitious{suffix}")) {
                boundary.insert("fictitious".to_owned(), fictitious.clone());
            }
            boundary.insert("p0".to_owned(), "0".to_owned());
            boundary.insert("q0".to_owned(), "0".to_owned());
            for name in ["r", "x"] {
                boundary.insert(
                    name.to_owned(),
                    required_text(attrs, &format!("{name}{suffix}"))?.to_owned(),
                );
            }
            for (name, first, second) in [("g", "g1", "g2"), ("b", "b1", "b2")] {
                let total = required_f64(attrs, &format!("{first}{suffix}"))?
                    + required_f64(attrs, &format!("{second}{suffix}"))?;
                boundary.insert(name.to_owned(), number(total));
            }
            if let Some(key) = &pairing_key {
                boundary.insert("pairingKey".to_owned(), key.clone());
            }
            for name in ["bus", "connectableBus", "node", "p", "q"] {
                if let Some(value) = attrs.get(&format!("{name}{side}")) {
                    boundary.insert(name.to_owned(), value.clone());
                }
            }
            if attrs.contains_key(&format!("xnodeP{suffix}"))
                || attrs.contains_key(&format!("xnodeQ{suffix}"))
            {
                diagnostics.push(
                    &codes::READ_XIIDM_FIELD_UNMAPPED,
                    format!(
                        "XIIDM tie line `{id}` states boundary flows `xnodeP{suffix}`/`xnodeQ{suffix}`; PowSybl recomputes them from the half lines and fresh output omits them"
                    ),
                );
            }
            let mut side_frame = Frame::new("danglingLine");
            self.read_equipment_in(
                EquipmentKind::BoundaryLine,
                boundary,
                &mut side_frame,
                Some(voltage_level),
            )?;
            sides[usize::from(side - 1)] = side_frame.equipment.expect("equipment was read");
            boundary_ids[usize::from(side - 1)] = boundary_id;
        }
        let [boundary_line1, boundary_line2] = boundary_ids;
        self.tie_lines.push(RawTieLine {
            id,
            boundary_line1,
            boundary_line2,
        });
        frame.legacy_tie_sides = Some(sides);
        Ok(())
    }

    fn read_equipment_in(
        &mut self,
        kind: EquipmentKind,
        attrs: Attrs,
        frame: &mut Frame,
        voltage_level: Option<String>,
    ) -> Result<()> {
        let id = required_text(&attrs, "id")?.to_owned();
        frame.component = Some(self.register_component(kind.component_type(), &id, &attrs)?);
        let equipment_index = self.equipment.len();
        frame.equipment = Some(equipment_index);
        if self
            .equipment_by_id
            .insert(id.clone(), equipment_index)
            .is_some()
        {
            return Err(format_error(format!("duplicate XIIDM equipment ID `{id}`")));
        }
        self.equipment.push(RawEquipment {
            kind,
            id,
            voltage_level,
            attrs,
            reactive_limits: None,
            load_model: None,
            shunt_linear: None,
            shunt_sections: Vec::new(),
            shunt_conductance_omitted: false,
            ratio_tap: None,
            phase_tap: None,
            winding_ratio_taps: std::array::from_fn(|_| None),
            winding_phase_taps: std::array::from_fn(|_| None),
            active_power_control: None,
            regulating_terminal: None,
            operational_limits: Vec::new(),
        });
        Ok(())
    }

    fn read_active_power_control(
        &mut self,
        attrs: &Attrs,
        version: ActivePowerControlVersion,
    ) -> Result<()> {
        let target = self
            .current_extension_target
            .as_deref()
            .ok_or_else(|| format_error("activePowerControl appears outside an extension"))?;
        let equipment_index = self.equipment_by_id.get(target).copied().ok_or_else(|| {
            format_error(format!(
                "activePowerControl references unknown equipment `{target}`"
            ))
        })?;
        let equipment = &mut self.equipment[equipment_index];
        if !matches!(
            equipment.kind,
            EquipmentKind::Generator | EquipmentKind::Battery
        ) {
            return Err(format_error(format!(
                "activePowerControl target `{target}` is not a generator or battery"
            )));
        }
        if equipment.active_power_control.is_some() {
            return Err(format_error(format!(
                "equipment `{target}` has more than one activePowerControl extension"
            )));
        }
        let droop_percent = match version {
            ActivePowerControlVersion::V1_0 => Some(required_f64(attrs, "droop")?),
            ActivePowerControlVersion::V1_1 | ActivePowerControlVersion::V1_2 => {
                optional_f64(attrs, "droop")?
            }
        };
        let participation_factor = match version {
            ActivePowerControlVersion::V1_0 => None,
            ActivePowerControlVersion::V1_1 | ActivePowerControlVersion::V1_2 => {
                optional_f64(attrs, "participationFactor")?
            }
        };
        if participation_factor.is_some_and(|value| value < 0.0) {
            return Err(format_error(format!(
                "activePowerControl on `{target}` has a negative participationFactor"
            )));
        }
        let (minimum_target_active_power_mw, maximum_target_active_power_mw) = match version {
            ActivePowerControlVersion::V1_2 => (
                optional_f64(attrs, "minTargetP")?,
                optional_f64(attrs, "maxTargetP")?,
            ),
            ActivePowerControlVersion::V1_0 | ActivePowerControlVersion::V1_1 => (None, None),
        };
        validate_active_power_control_target_limits(
            target,
            minimum_target_active_power_mw,
            maximum_target_active_power_mw,
            required_f64(&equipment.attrs, "minP")?,
            required_f64(&equipment.attrs, "maxP")?,
        )?;
        equipment.active_power_control = Some(ActivePowerControl {
            participate: required_bool(attrs, "participate")?,
            droop_percent,
            participation_factor,
            minimum_target_active_power_mw,
            maximum_target_active_power_mw,
        });
        Ok(())
    }

    fn read_voltage_source_converter(&mut self, attrs: Attrs, frame: &mut Frame) -> Result<()> {
        let id = required_text(&attrs, "id")?.to_owned();
        let component = self.register_component("voltage_source_converter", &id, &attrs)?;
        let voltage_level = self.require_voltage_level("voltageSourceConverter")?;
        frame.component = Some(component);
        frame.ac_dc_converter = Some(RawAcDcConverterIndex::VoltageSource(
            self.voltage_source_converters.len(),
        ));
        self.voltage_source_converters
            .push(RawVoltageSourceConverter {
                common: RawAcDcConverter {
                    id,
                    voltage_level,
                    attrs,
                    pcc_terminal: None,
                    droop_curve: None,
                },
                reactive_limits: None,
            });
        Ok(())
    }

    fn read_line_commutated_converter(&mut self, attrs: Attrs, frame: &mut Frame) -> Result<()> {
        let id = required_text(&attrs, "id")?.to_owned();
        let component = self.register_component("line_commutated_converter", &id, &attrs)?;
        let voltage_level = self.require_voltage_level("lineCommutatedConverter")?;
        frame.component = Some(component);
        frame.ac_dc_converter = Some(RawAcDcConverterIndex::LineCommutated(
            self.line_commutated_converters.len(),
        ));
        self.line_commutated_converters
            .push(RawLineCommutatedConverter {
                common: RawAcDcConverter {
                    id,
                    voltage_level,
                    attrs,
                    pcc_terminal: None,
                    droop_curve: None,
                },
            });
        Ok(())
    }

    fn current_ac_dc_converter(&self) -> Option<RawAcDcConverterIndex> {
        self.frames
            .iter()
            .rev()
            .find_map(|frame| frame.ac_dc_converter)
    }

    fn current_ac_dc_converter_mut(&mut self) -> Result<&mut RawAcDcConverter> {
        match self.current_ac_dc_converter() {
            Some(RawAcDcConverterIndex::VoltageSource(index)) => Ok(&mut self
                .voltage_source_converters
                .get_mut(index)
                .expect("registered voltage source converter")
                .common),
            Some(RawAcDcConverterIndex::LineCommutated(index)) => Ok(&mut self
                .line_commutated_converters
                .get_mut(index)
                .expect("registered line commutated converter")
                .common),
            None => Err(format_error("element has no AC/DC converter parent")),
        }
    }

    fn current_voltage_source_converter_mut(&mut self) -> Result<&mut RawVoltageSourceConverter> {
        let Some(RawAcDcConverterIndex::VoltageSource(index)) = self.current_ac_dc_converter()
        else {
            return Err(format_error(
                "reactive limits have no voltageSourceConverter parent",
            ));
        };
        Ok(self
            .voltage_source_converters
            .get_mut(index)
            .expect("registered voltage source converter"))
    }

    fn set_voltage_source_converter_reactive_limits(
        &mut self,
        limits: ReactiveLimits,
    ) -> Result<()> {
        let converter = self.current_voltage_source_converter_mut()?;
        if converter.reactive_limits.replace(limits).is_some() {
            return Err(format_error(
                "voltageSourceConverter has more than one reactive limits record",
            ));
        }
        Ok(())
    }

    fn set_equipment_reactive_limits(&mut self, limits: ReactiveLimits) -> Result<()> {
        let index = self.current_equipment()?;
        if self.equipment[index]
            .reactive_limits
            .replace(limits)
            .is_some()
        {
            return Err(format_error(format!(
                "{} `{}` has more than one reactive limits record",
                self.equipment[index].kind.component_type(),
                self.equipment[index].id
            )));
        }
        Ok(())
    }

    fn read_property(&mut self, attrs: &Attrs, diagnostics: &mut Diagnostics) -> Result<()> {
        let name = required_text(attrs, "name")?.to_owned();
        let value = required_text(attrs, "value")?.to_owned();
        let parent = self
            .frames
            .last()
            .map(|frame| frame.tag.clone())
            .unwrap_or_default();
        if loading_limit_tag(parent.as_str()).is_some() || parent == "temporaryLimit" {
            let group = self
                .current_loading_limit
                .map(|active| {
                    self.equipment[active.equipment].operational_limits[active.group]
                        .id
                        .clone()
                })
                .unwrap_or_default();
            diagnostics.push(
                &codes::READ_XIIDM_FIELD_UNMAPPED,
                format!(
                    "XIIDM operational limits group `{group}` has property `{name}={value}` on `{parent}`; the balanced operational limit model does not represent properties at that level and fresh XIIDM output omits it"
                ),
            );
            return Ok(());
        }
        if self
            .frames
            .iter()
            .any(|frame| operational_limits_side(&frame.tag).is_some())
        {
            let equipment = self.current_equipment()?;
            self.equipment[equipment]
                .operational_limits
                .last_mut()
                .ok_or_else(|| {
                    format_error("operational limits group property has no group parent")
                })?
                .properties
                .insert(name, value);
            return Ok(());
        }
        if matches!(
            self.current_ac_dc_converter(),
            Some(RawAcDcConverterIndex::VoltageSource(_))
        ) {
            let parent = self
                .frames
                .iter()
                .rev()
                .find_map(|frame| match frame.tag.as_str() {
                    "point" => Some(0_u8),
                    "reactiveCapabilityCurve" => Some(1),
                    "minMaxReactiveLimits" => Some(2),
                    _ => None,
                });
            if let Some(parent) = parent {
                let converter = self.current_voltage_source_converter_mut()?;
                let limits = converter
                    .reactive_limits
                    .as_mut()
                    .ok_or_else(|| format_error("reactive limit property has no parent"))?;
                match (parent, limits) {
                    (0, ReactiveLimits::CapabilityCurve(curve)) => {
                        curve
                            .points
                            .last_mut()
                            .ok_or_else(|| format_error("point property has no point parent"))?
                            .properties
                            .insert(name, value);
                    }
                    (1, ReactiveLimits::CapabilityCurve(curve)) => {
                        curve.properties.insert(name, value);
                    }
                    (2, ReactiveLimits::MinMax(limits)) => {
                        limits.properties.insert(name, value);
                    }
                    _ => {
                        return Err(format_error(
                            "reactive limit property does not match its XML parent",
                        ));
                    }
                }
                return Ok(());
            }
        }
        let reactive_limits_parent =
            self.frames
                .iter()
                .rev()
                .find_map(|frame| match frame.tag.as_str() {
                    "point" => Some(0_u8),
                    "reactiveCapabilityCurve" => Some(1),
                    "minMaxReactiveLimits" => Some(2),
                    _ => None,
                });
        if let Some(parent) = reactive_limits_parent
            && let Ok(index) = self.current_equipment()
        {
            let limits = self.equipment[index]
                .reactive_limits
                .as_mut()
                .ok_or_else(|| format_error("reactive limit property has no parent"))?;
            match (parent, limits) {
                (0, ReactiveLimits::CapabilityCurve(curve)) => {
                    curve
                        .points
                        .last_mut()
                        .ok_or_else(|| format_error("point property has no point parent"))?
                        .properties
                        .insert(name, value);
                }
                (1, ReactiveLimits::CapabilityCurve(curve)) => {
                    curve.properties.insert(name, value);
                }
                (2, ReactiveLimits::MinMax(limits)) => {
                    limits.properties.insert(name, value);
                }
                _ => {
                    return Err(format_error(
                        "reactive limit property does not match its XML parent",
                    ));
                }
            }
            return Ok(());
        }
        if self
            .frames
            .last()
            .is_some_and(|frame| frame.component.is_none())
        {
            diagnostics.push(
                &codes::READ_XIIDM_FIELD_UNMAPPED,
                format!(
                    "XIIDM `{parent}` has property `{name}={value}`; the corresponding source neutral record does not represent properties and fresh XIIDM output omits it"
                ),
            );
            return Ok(());
        }
        let component = self.current_component()?.clone();
        self.metadata
            .get_mut(&component)
            .expect("registered component")
            .properties
            .insert(name, value);
        Ok(())
    }

    fn read_tap_step(&mut self, attrs: &Attrs) -> Result<()> {
        let active = self.current_tap.expect("tap step has tap parent");
        let step = TapStep {
            rho: required_f64(attrs, "rho")?,
            alpha: if active.kind == TapKind::Phase {
                required_f64(attrs, "alpha")?
            } else {
                0.0
            },
            r_percent: optional_f64(attrs, "r")?.unwrap_or(0.0),
            x_percent: optional_f64(attrs, "x")?.unwrap_or(0.0),
            g_percent: optional_f64(attrs, "g")?.unwrap_or(0.0),
            b_percent: optional_f64(attrs, "b")?.unwrap_or(0.0),
        };
        let index = self.current_equipment()?;
        let equipment = &mut self.equipment[index];
        let tap = match (equipment.kind, active.kind) {
            (EquipmentKind::ThreeWindingTransformer, TapKind::Ratio) => {
                equipment.winding_ratio_taps[active.winding].as_mut()
            }
            (EquipmentKind::ThreeWindingTransformer, TapKind::Phase) => {
                equipment.winding_phase_taps[active.winding].as_mut()
            }
            (_, TapKind::Ratio) => equipment.ratio_tap.as_mut(),
            (_, TapKind::Phase) => equipment.phase_tap.as_mut(),
        }
        .expect("tap exists");
        tap.steps.push(step);
        Ok(())
    }

    /// The index of the operational limits group that receives loading
    /// limits stated directly on `equipment` for `side`, created on first
    /// use.
    fn implicit_operational_limits_group(&mut self, equipment: usize, side: u8) -> usize {
        let groups = &mut self.equipment[equipment].operational_limits;
        if let Some(index) = groups
            .iter()
            .position(|group| group.implicit && group.side == side)
        {
            return index;
        }
        groups.push(RawOperationalLimitsGroup {
            id: DEFAULT_OPERATIONAL_LIMITS_GROUP.to_owned(),
            side,
            implicit: true,
            properties: BTreeMap::new(),
            active_power: None,
            apparent_power: None,
            current: None,
        });
        groups.len() - 1
    }

    fn current_tap_mut(&mut self, equipment: usize, active: ActiveTap) -> Result<&mut TapChanger> {
        let equipment = &mut self.equipment[equipment];
        match (equipment.kind, active.kind) {
            (EquipmentKind::ThreeWindingTransformer, TapKind::Ratio) => {
                equipment.winding_ratio_taps[active.winding].as_mut()
            }
            (EquipmentKind::ThreeWindingTransformer, TapKind::Phase) => {
                equipment.winding_phase_taps[active.winding].as_mut()
            }
            (_, TapKind::Ratio) => equipment.ratio_tap.as_mut(),
            (_, TapKind::Phase) => equipment.phase_tap.as_mut(),
        }
        .ok_or_else(|| format_error("tap changer child has no tap changer parent"))
    }

    fn register_id(&mut self, id: &str) -> Result<()> {
        if id.is_empty() || !self.ids.insert(id.to_owned()) {
            return Err(format_error(format!(
                "duplicate or empty XIIDM identifier `{id}`"
            )));
        }
        Ok(())
    }

    fn register_component(&mut self, kind: &str, id: &str, attrs: &Attrs) -> Result<ComponentId> {
        self.register_id(id)?;
        let component = component_id(kind, id)?;
        self.metadata.insert(
            component.clone(),
            ComponentMetadata {
                component: component.clone(),
                name: attrs.get("name").cloned(),
                equipment_container: None,
                aliases: Vec::new(),
                external_identifiers: Vec::new(),
                properties: BTreeMap::new(),
                fictitious: optional_bool(attrs, "fictitious")?.unwrap_or(false),
            },
        );
        if let Some(subnetwork) = self.current_subnetwork {
            self.subnetworks[subnetwork]
                .components
                .push(component.clone());
        }
        Ok(component)
    }

    fn current_component(&self) -> Result<&ComponentId> {
        self.frames
            .iter()
            .rev()
            .find_map(|frame| frame.component.as_ref())
            .ok_or_else(|| format_error("alias or property has no identifiable parent"))
    }

    fn current_equipment(&self) -> Result<usize> {
        self.frames
            .iter()
            .rev()
            .find_map(|frame| frame.equipment)
            .ok_or_else(|| format_error("equipment child has no equipment parent"))
    }

    fn current_equipment_kind(&self) -> Option<EquipmentKind> {
        self.frames
            .iter()
            .rev()
            .find_map(|frame| frame.equipment)
            .map(|index| self.equipment[index].kind)
    }

    fn require_voltage_level(&self, tag: &str) -> Result<String> {
        self.current_voltage_level
            .clone()
            .ok_or_else(|| format_error(format!("`{tag}` appears outside a voltage level")))
    }

    fn end(&mut self, tag: &str) -> Result<()> {
        if tag == "alias" {
            self.finish_alias()?;
        }
        if tap_tag(tag).is_some() {
            self.current_tap = None;
        }
        if loading_limit_tag(tag).is_some() {
            self.current_loading_limit = None;
        }
        let frame = self
            .frames
            .pop()
            .ok_or_else(|| format_error(format!("unexpected closing element `{tag}`")))?;
        if frame.tag != tag {
            return Err(format_error(format!(
                "closing element `{tag}` does not match `{}`",
                frame.tag
            )));
        }
        if tag == "voltageLevel" {
            self.current_voltage_level = None;
        } else if tag == "substation" {
            self.current_substation = None;
        } else if tag == "area" {
            self.current_area = None;
        } else if tag == "extension" {
            self.current_extension_target = None;
        } else if tag == "network"
            && frame
                .component
                .as_ref()
                .is_some_and(|component| component.component_type() == "subnetwork")
        {
            self.current_subnetwork = None;
        }
        Ok(())
    }

    fn finish_alias(&mut self) -> Result<()> {
        let alias = self
            .pending_alias
            .take()
            .ok_or_else(|| format_error("closing alias without an open alias"))?;
        if alias.value.is_empty() {
            return Err(format_error("XIIDM alias is empty"));
        }
        self.metadata
            .get_mut(&alias.component)
            .expect("registered component")
            .aliases
            .push(ComponentAlias {
                value: alias.value,
                alias_type: alias.alias_type,
            });
        Ok(())
    }

    fn finish(self, diagnostics: &mut Diagnostics) -> Result<BalancedNetwork> {
        if !self.root_seen || !self.frames.is_empty() || self.pending_alias.is_some() {
            return Err(format_error("incomplete XIIDM document"));
        }
        build_network(&self, diagnostics)
    }
}

const EXACT_ASSIGNMENT_DIAGNOSTIC_LIMIT: usize = 8;
const ASSIGNMENT_DIAGNOSTIC_SAMPLE_LIMIT: usize = 5;

#[derive(Default)]
struct MissingAssignmentGroup {
    count: usize,
    sample_ids: Vec<String>,
}

type MissingAssignmentGroups = BTreeMap<(&'static str, &'static str), MissingAssignmentGroup>;

fn assignment_attributes(kind: EquipmentKind) -> &'static [&'static str] {
    match kind {
        EquipmentKind::Load | EquipmentKind::BoundaryLine => &["p0", "q0"],
        EquipmentKind::Generator => &["targetP", "targetQ", "targetV"],
        EquipmentKind::Battery => &["targetP", "targetQ"],
        EquipmentKind::Shunt => &["sectionCount"],
        _ => &[],
    }
}

fn omitted_assignment_name(kind: EquipmentKind, attribute: &str) -> Option<OmittedFieldName> {
    match (kind, attribute) {
        (
            EquipmentKind::Load
            | EquipmentKind::Generator
            | EquipmentKind::Battery
            | EquipmentKind::BoundaryLine,
            "p0" | "targetP",
        ) => Some(OmittedFieldName::ActivePower),
        (
            EquipmentKind::Load
            | EquipmentKind::Generator
            | EquipmentKind::Battery
            | EquipmentKind::BoundaryLine,
            "q0" | "targetQ",
        ) => Some(OmittedFieldName::ReactivePower),
        (EquipmentKind::Generator, "targetV") => Some(OmittedFieldName::VoltageSetpoint),
        _ => None,
    }
}

fn collect_omitted_fields(parsed: &ParsedXiidm) -> Result<Vec<OmittedField>> {
    let mut omitted = Vec::new();
    for equipment in &parsed.equipment {
        let component = component_id(equipment.kind.component_type(), &equipment.id)?;
        for &attribute in assignment_attributes(equipment.kind) {
            let Some(field) = omitted_assignment_name(equipment.kind, attribute) else {
                continue;
            };
            if !equipment.attrs.contains_key(attribute) {
                omitted.push(OmittedField {
                    component: component.clone(),
                    field,
                });
            }
        }
        if equipment.kind == EquipmentKind::Generator && !equipment.attrs.contains_key("ratedS") {
            omitted.push(OmittedField {
                component: component.clone(),
                field: OmittedFieldName::RatedApparentPower,
            });
        }
        if equipment.kind == EquipmentKind::Shunt && equipment.shunt_conductance_omitted {
            omitted.push(OmittedField {
                component,
                field: OmittedFieldName::ShuntConductancePerSection,
            });
        }
    }
    Ok(omitted)
}

fn omission_requires_equipment_validation(
    network: &BalancedNetwork,
    omitted: &OmittedField,
) -> bool {
    match (omitted.component.component_type(), omitted.field) {
        ("generator", OmittedFieldName::ReactivePower) => network
            .generators()
            .iter()
            .find(|generator| generator.uid.as_deref() == Some(omitted.component.local_id()))
            .is_none_or(|generator| !generator.voltage_regulation_on),
        ("generator", OmittedFieldName::VoltageSetpoint) => network
            .generators()
            .iter()
            .find(|generator| generator.uid.as_deref() == Some(omitted.component.local_id()))
            .is_none_or(|generator| generator.voltage_regulation_on),
        ("generator", OmittedFieldName::RatedApparentPower)
        | ("shunt", OmittedFieldName::ShuntConductancePerSection) => false,
        _ => true,
    }
}

fn parse_generator_energy_source(attrs: &Attrs) -> Result<GeneratorEnergySource> {
    match required_text(attrs, "energySource")? {
        "HYDRO" => Ok(GeneratorEnergySource::Hydro),
        "NUCLEAR" => Ok(GeneratorEnergySource::Nuclear),
        "WIND" => Ok(GeneratorEnergySource::Wind),
        "THERMAL" => Ok(GeneratorEnergySource::Thermal),
        "SOLAR" => Ok(GeneratorEnergySource::Solar),
        "OTHER" => Ok(GeneratorEnergySource::Other),
        value => Err(format_error(format!(
            "unknown XIIDM generator energySource `{value}`"
        ))),
    }
}

const fn generator_energy_source_text(source: GeneratorEnergySource) -> &'static str {
    match source {
        GeneratorEnergySource::Hydro => "HYDRO",
        GeneratorEnergySource::Nuclear => "NUCLEAR",
        GeneratorEnergySource::Wind => "WIND",
        GeneratorEnergySource::Thermal => "THERMAL",
        GeneratorEnergySource::Solar => "SOLAR",
        GeneratorEnergySource::Other => "OTHER",
    }
}

fn collect_missing_assignments(parsed: &ParsedXiidm) -> MissingAssignmentGroups {
    let mut groups = MissingAssignmentGroups::new();
    if !parsed.namespace.is_some_and(XiidmNamespace::is_equipment) {
        return groups;
    }
    for equipment in &parsed.equipment {
        let kind = equipment.kind.component_type();
        for &attribute in assignment_attributes(equipment.kind) {
            if equipment.attrs.contains_key(attribute) {
                continue;
            }
            let group = groups.entry((kind, attribute)).or_default();
            group.count += 1;
            if group.sample_ids.len() < ASSIGNMENT_DIAGNOSTIC_SAMPLE_LIMIT {
                group.sample_ids.push(equipment.id.clone());
            }
        }
    }

    groups
}

fn report_missing_assignment_summaries(
    groups: &MissingAssignmentGroups,
    diagnostics: &mut Diagnostics,
) {
    for (&(kind, attribute), group) in groups {
        if group.count <= EXACT_ASSIGNMENT_DIAGNOSTIC_LIMIT {
            continue;
        }
        let samples = group
            .sample_ids
            .iter()
            .map(|id| format!("`{id}`"))
            .collect::<Vec<_>>()
            .join(", ");
        diagnostics.push(
            &codes::READ_XIIDM_VALUE_DEFAULTED,
            format!(
                "{} XIIDM equipment-mode {kind} records have no `{attribute}`; the balanced calculation view uses 0 (sample IDs: {samples})",
                group.count
            ),
        );
    }
}

fn assigned_power_or_zero(
    parsed: &ParsedXiidm,
    equipment: &RawEquipment,
    attribute: &'static str,
    missing: &MissingAssignmentGroups,
    diagnostics: &mut Diagnostics,
) -> Result<f64> {
    if let Some(value) = optional_f64(&equipment.attrs, attribute)? {
        return Ok(value);
    }
    if parsed.namespace.is_some_and(XiidmNamespace::is_equipment) {
        if missing
            .get(&(equipment.kind.component_type(), attribute))
            .is_none_or(|group| group.count <= EXACT_ASSIGNMENT_DIAGNOSTIC_LIMIT)
        {
            diagnostics.push(
                &codes::READ_XIIDM_VALUE_DEFAULTED,
                format!(
                    "XIIDM equipment-mode `{}` `{}` has no `{attribute}`; the balanced calculation view uses 0",
                    equipment.kind.component_type(), equipment.id
                ),
            );
        }
        return Ok(0.0);
    }
    Err(format_error(format!(
        "{} `{}` is missing required numeric attribute `{attribute}`",
        equipment.kind.component_type(),
        equipment.id
    )))
}

fn assigned_section_count_or_zero(
    parsed: &ParsedXiidm,
    equipment: &RawEquipment,
    missing: &MissingAssignmentGroups,
    diagnostics: &mut Diagnostics,
) -> Result<Option<u32>> {
    if let Some(value) = optional_u32(&equipment.attrs, "sectionCount")? {
        return Ok(Some(value));
    }
    if parsed.namespace.is_some_and(XiidmNamespace::is_equipment) {
        if missing
            .get(&(equipment.kind.component_type(), "sectionCount"))
            .is_none_or(|group| group.count <= EXACT_ASSIGNMENT_DIAGNOSTIC_LIMIT)
        {
            diagnostics.push(
                &codes::READ_XIIDM_VALUE_DEFAULTED,
                format!(
                    "XIIDM equipment-mode shunt `{}` has no `sectionCount`; the balanced calculation view uses 0",
                    equipment.id
                ),
            );
        }
        return Ok(None);
    }
    Err(format_error(format!(
        "shunt `{}` is missing required numeric attribute `sectionCount`",
        equipment.id
    )))
}

#[allow(clippy::float_cmp)]
fn report_unmapped_bus_attributes(attrs: &Attrs, diagnostics: &mut Diagnostics) -> Result<()> {
    let id = attrs
        .get("id")
        .map_or_else(|| "calculated bus".to_owned(), |id| format!("bus `{id}`"));
    for attribute in ["fictitiousP0", "fictitiousQ0"] {
        if let Some(value) = optional_f64(attrs, attribute)?
            && value != 0.0
        {
            diagnostics.push(
                &codes::READ_XIIDM_FIELD_UNMAPPED,
                format!(
                    "XIIDM {id} has `{attribute}={value}`; the balanced bus table does not represent fictitious bus injection and fresh XIIDM output omits it"
                ),
            );
        }
    }
    Ok(())
}

fn report_unmapped_equipment_attributes(
    parsed: &ParsedXiidm,
    diagnostics: &mut Diagnostics,
) -> Result<()> {
    for equipment in &parsed.equipment {
        match equipment.kind {
            EquipmentKind::Generator => {
                if optional_bool(&equipment.attrs, "isCondenser")? == Some(true) {
                    diagnostics.push(
                        &codes::READ_XIIDM_FIELD_UNMAPPED,
                        format!(
                            "XIIDM generator `{}` has `isCondenser=true`; the balanced generator table does not represent synchronous condenser mode and fresh XIIDM output omits it",
                            equipment.id
                        ),
                    );
                }
                if let Some(value) = optional_f64(&equipment.attrs, "equivalentLocalTargetV")? {
                    diagnostics.push(
                        &codes::READ_XIIDM_FIELD_UNMAPPED,
                        format!(
                            "XIIDM generator `{}` has `equivalentLocalTargetV={value}`; the balanced generator table does not represent the equivalent local voltage target and fresh XIIDM output omits it",
                            equipment.id
                        ),
                    );
                }
            }
            EquipmentKind::Load => {
                if let Some(load_type) = equipment
                    .attrs
                    .get("loadType")
                    .filter(|value| value.as_str() != "UNDEFINED")
                {
                    diagnostics.push(
                        &codes::READ_XIIDM_FIELD_UNMAPPED,
                        format!(
                            "XIIDM load `{}` has `loadType={load_type}`; the balanced load table does not represent the XIIDM load type and fresh XIIDM output uses `UNDEFINED`",
                            equipment.id
                        ),
                    );
                }
            }
            EquipmentKind::Shunt => {
                if let Some(value) = optional_u32(&equipment.attrs, "solvedSectionCount")? {
                    diagnostics.push(
                        &codes::READ_XIIDM_FIELD_UNMAPPED,
                        format!(
                            "XIIDM shunt `{}` has `solvedSectionCount={value}`; the balanced shunt table does not distinguish solved and assigned section counts and fresh XIIDM output omits the solved count",
                            equipment.id
                        ),
                    );
                }
            }
            EquipmentKind::Transformer => {
                if let Some(value) = optional_f64(&equipment.attrs, "ratedS")? {
                    diagnostics.push(
                        &codes::READ_XIIDM_FIELD_UNMAPPED,
                        format!(
                            "XIIDM two winding transformer `{}` has `ratedS={value}`; the balanced branch table does not represent transformer nameplate apparent power and fresh XIIDM output omits it",
                            equipment.id
                        ),
                    );
                }
            }
            EquipmentKind::ThreeWindingTransformer => {
                for side in 1..=3 {
                    let attribute = format!("ratedS{side}");
                    if let Some(value) = optional_f64(&equipment.attrs, &attribute)? {
                        diagnostics.push(
                            &codes::READ_XIIDM_FIELD_UNMAPPED,
                            format!(
                                "XIIDM three winding transformer `{}` has `{attribute}={value}`; the balanced three winding transformer table does not represent winding nameplate apparent power and fresh XIIDM output omits it",
                                equipment.id
                            ),
                        );
                    }
                }
            }
            EquipmentKind::Battery
            | EquipmentKind::StaticVarCompensator
            | EquipmentKind::BoundaryLine
            | EquipmentKind::Line
            | EquipmentKind::VscConverterStation
            | EquipmentKind::LccConverterStation => {}
        }
    }
    Ok(())
}

fn build_network(parsed: &ParsedXiidm, diagnostics: &mut Diagnostics) -> Result<BalancedNetwork> {
    let has_dc_equipment = !parsed.dc_nodes.is_empty()
        || !parsed.dc_grounds.is_empty()
        || !parsed.dc_lines.is_empty()
        || !parsed.dc_switches.is_empty();
    if parsed.voltage_levels.is_empty() && !has_dc_equipment {
        return Err(format_error("network has no voltage levels"));
    }
    validate_dc_references(parsed)?;
    report_unmapped_equipment_attributes(parsed, diagnostics)?;
    let voltage_levels: HashMap<&str, &RawVoltageLevel> = parsed
        .voltage_levels
        .iter()
        .map(|level| (level.id.as_str(), level))
        .collect();
    for level in &parsed.voltage_levels {
        if let Some(substation) = &level.substation
            && !parsed
                .substations
                .iter()
                .any(|value| value.id == *substation)
        {
            return Err(format_error(format!(
                "voltage level `{}` references missing substation `{substation}`",
                level.id
            )));
        }
        if level.nominal_v <= 0.0 {
            return Err(format_error(format!(
                "voltage level `{}` has nonpositive nominalV",
                level.id
            )));
        }
    }

    let mut bus_builder = BusBuilder::new(parsed);
    bus_builder.build(diagnostics)?;
    let mut buses = bus_builder.buses.clone();
    apply_psse_bus_properties(parsed, &mut buses, diagnostics)?;
    let areas = map_areas(parsed, &bus_builder, &mut buses, diagnostics)?;
    let missing_assignments = collect_missing_assignments(parsed);
    report_missing_assignment_summaries(&missing_assignments, diagnostics);
    let inverted_curve_count = parsed
        .equipment
        .iter()
        .filter(|equipment| {
            matches!(
                equipment.reactive_limits.as_ref(),
                Some(ReactiveLimits::CapabilityCurve(curve))
                    if curve.points.iter().any(|point| {
                        point.minimum_reactive_power_mvar
                            > point.maximum_reactive_power_mvar
                    })
            )
        })
        .count();
    if inverted_curve_count > 0 {
        diagnostics.push(
            &codes::READ_XIIDM_CALCULATION_VIEW,
            format!(
                "{inverted_curve_count} reactive capability curves contain minQ greater than maxQ; exact curve points are retained, and an evaluated inverted range collapses to its midpoint in the balanced calculation view"
            ),
        );
    }
    let unset_tap_positions = parsed
        .equipment
        .iter()
        .flat_map(|equipment| {
            equipment
                .ratio_tap
                .iter()
                .chain(equipment.phase_tap.iter())
                .chain(equipment.winding_ratio_taps.iter().flatten())
                .chain(equipment.winding_phase_taps.iter().flatten())
                .filter(move |tap| tap.tap_position.is_none())
                .map(move |_| equipment.id.as_str())
        })
        .collect::<Vec<_>>();
    if !unset_tap_positions.is_empty() {
        let samples = unset_tap_positions
            .iter()
            .take(ASSIGNMENT_DIAGNOSTIC_SAMPLE_LIMIT)
            .map(|id| format!("`{id}`"))
            .collect::<Vec<_>>()
            .join(", ");
        diagnostics.push(
            &codes::READ_XIIDM_VALUE_DEFAULTED,
            format!(
                "{} XIIDM tap changers have no assigned tap position; the balanced calculation view uses the neutral step when present and the low step otherwise (sample transformer IDs: {samples})",
                unset_tap_positions.len()
            ),
        );
    }

    let mut loads = Vec::new();
    let mut generators = Vec::new();
    let mut storage = Vec::new();
    let mut shunts = Vec::new();
    let mut static_var_compensators = Vec::new();
    let mut branches = Vec::new();
    let mut transformers_3w = Vec::new();
    let mut terminals = Vec::new();
    let mut converters = HashMap::new();
    let mut generator_bus_by_id = HashMap::new();
    let mut boundary_bus_by_id = HashMap::new();
    for equipment in &parsed.equipment {
        let terminal_records = equipment_terminals(equipment, &bus_builder, &voltage_levels)?;
        terminals.extend(
            terminal_records
                .iter()
                .map(|(_, terminal)| terminal.clone()),
        );
        let bus1 = terminal_records[0].0;
        let connected1 = terminal_records[0].1.connected;
        match equipment.kind {
            EquipmentKind::Load => {
                let p = assigned_power_or_zero(
                    parsed,
                    equipment,
                    "p0",
                    &missing_assignments,
                    diagnostics,
                )?;
                let q = assigned_power_or_zero(
                    parsed,
                    equipment,
                    "q0",
                    &missing_assignments,
                    diagnostics,
                )?;
                let mut load = Load::new(bus1, p, q);
                load.uid = Some(equipment.id.clone());
                load.in_service = connected1;
                if let Some(RawLoadModel::Zip {
                    c0p,
                    c1p,
                    c2p,
                    c0q,
                    c1q,
                    c2q,
                }) = equipment.load_model.as_ref()
                {
                    if p.abs() <= f64::EPSILON
                        && [*c0p, *c1p, *c2p]
                            .iter()
                            .any(|value| value.abs() > f64::EPSILON)
                    {
                        diagnostics.push(
                            &codes::READ_XIIDM_FIELD_UNMAPPED,
                            format!(
                                "XIIDM load `{}` has zero p0 with nonzero active power ZIP coefficients; the balanced load stores zero active power components and fresh XIIDM output uses zero active coefficients",
                                equipment.id
                            ),
                        );
                    }
                    if q.abs() <= f64::EPSILON
                        && [*c0q, *c1q, *c2q]
                            .iter()
                            .any(|value| value.abs() > f64::EPSILON)
                    {
                        diagnostics.push(
                            &codes::READ_XIIDM_FIELD_UNMAPPED,
                            format!(
                                "XIIDM load `{}` has zero q0 with nonzero reactive power ZIP coefficients; the balanced load stores zero reactive power components and fresh XIIDM output uses zero reactive coefficients",
                                equipment.id
                            ),
                        );
                    }
                }
                load.voltage_model = equipment.load_model.as_ref().map(|model| match model {
                    RawLoadModel::Zip {
                        c0p,
                        c1p,
                        c2p,
                        c0q,
                        c1q,
                        c2q,
                    } => LoadVoltageModel::Zip {
                        p_constant_power: p * c0p,
                        q_constant_power: q * c0q,
                        p_constant_current: p * c1p,
                        q_constant_current: q * c1q,
                        p_constant_impedance: p * c2p,
                        q_constant_impedance: q * c2q,
                        v_nom: None,
                        load_type: None,
                        scaling: None,
                    },
                    RawLoadModel::Exponential { np, nq } => LoadVoltageModel::Exponential {
                        p,
                        q,
                        v_nom: None,
                        gamma_p: *np,
                        gamma_q: *nq,
                    },
                });
                loads.push(load);
            }
            EquipmentKind::Generator => {
                let mut generator = Generator::new(bus1);
                generator.uid = Some(equipment.id.clone());
                generator.energy_source = parse_generator_energy_source(&equipment.attrs)?;
                generator.pg = assigned_power_or_zero(
                    parsed,
                    equipment,
                    "targetP",
                    &missing_assignments,
                    diagnostics,
                )?;
                generator.qg = optional_f64(&equipment.attrs, "targetQ")?.unwrap_or(0.0);
                generator.pmin = required_f64(&equipment.attrs, "minP")?;
                generator.pmax = required_f64(&equipment.attrs, "maxP")?;
                let (qmin, qmax) = if let Some(limits) = &equipment.reactive_limits {
                    reactive_limits_at_active_power(
                        &format!("generator `{}`", equipment.id),
                        limits,
                        generator.pg,
                    )?
                } else {
                    diagnostics.push(
                        &codes::READ_XIIDM_VALUE_DEFAULTED,
                        format!(
                            "generator `{}` has no reactive limits; both default to targetQ",
                            equipment.id
                        ),
                    );
                    (generator.qg, generator.qg)
                };
                generator.qmin = qmin;
                generator.qmax = qmax;
                generator.voltage_regulation_on =
                    required_bool(&equipment.attrs, "voltageRegulatorOn")?;
                generator.regulating_terminal = equipment
                    .regulating_terminal
                    .as_ref()
                    .map(|reference| resolve_terminal_reference(parsed, reference))
                    .transpose()?;
                let regulated_bus = equipment
                    .regulating_terminal
                    .as_ref()
                    .map(|reference| {
                        resolve_regulating_bus(parsed, reference, &bus_builder, &voltage_levels)
                    })
                    .transpose()?
                    .flatten();
                generator.regulated_bus = regulated_bus.filter(|bus| *bus != generator.bus);
                let nominal = regulated_bus
                    .and_then(|bus| {
                        bus_builder
                            .buses
                            .iter()
                            .find(|candidate| candidate.id == bus)
                            .map(|candidate| candidate.base_kv)
                    })
                    .unwrap_or(
                        voltage_levels[terminal_records[0].1.voltage_level.local_id()].nominal_v,
                    );
                generator.vg = optional_f64(&equipment.attrs, "targetV")?
                    .map_or(1.0, |target| target / nominal);
                generator.mbase =
                    optional_f64(&equipment.attrs, "ratedS")?.unwrap_or(DEFAULT_BASE_MVA);
                generator.in_service = connected1;
                generator
                    .active_power_control
                    .clone_from(&equipment.active_power_control);
                generator_bus_by_id.insert(equipment.id.as_str(), bus1);
                generators.push(generator);
            }
            EquipmentKind::Battery => {
                let mut item = Storage::new(bus1);
                item.uid = Some(equipment.id.clone());
                // An IIDM battery states its targets and reactive limits as
                // generation, positive into the network; PowerIO storage
                // states power withdrawn from the network, positive when
                // charging (#700).
                let target_p = assigned_power_or_zero(
                    parsed,
                    equipment,
                    "targetP",
                    &missing_assignments,
                    diagnostics,
                )?;
                let target_q = assigned_power_or_zero(
                    parsed,
                    equipment,
                    "targetQ",
                    &missing_assignments,
                    diagnostics,
                )?;
                item.ps = -target_p;
                item.qs = -target_q;
                item.charge_rating = (-required_f64(&equipment.attrs, "minP")?).max(0.0);
                item.discharge_rating = required_f64(&equipment.attrs, "maxP")?.max(0.0);
                if let Some(limits) = &equipment.reactive_limits {
                    let (min_q, max_q) = reactive_limits_at_active_power(
                        &format!("battery `{}`", equipment.id),
                        limits,
                        target_p,
                    )?;
                    item.qmin = -max_q;
                    item.qmax = -min_q;
                }
                item.in_service = connected1;
                item.active_power_control
                    .clone_from(&equipment.active_power_control);
                storage.push(item);
            }
            EquipmentKind::BoundaryLine => {
                boundary_bus_by_id.insert(equipment.id.as_str(), (bus1, connected1));
            }
            EquipmentKind::Shunt => {
                let nominal =
                    voltage_levels[terminal_records[0].1.voltage_level.local_id()].nominal_v;
                let assigned_section_count = assigned_section_count_or_zero(
                    parsed,
                    equipment,
                    &missing_assignments,
                    diagnostics,
                )?;
                let section_count = assigned_section_count.unwrap_or(0) as usize;
                let (g_si, b_si, blocks) = if let Some((g, b, maximum)) = equipment.shunt_linear {
                    if section_count > maximum as usize {
                        return Err(format_error(format!(
                            "shunt `{}` sectionCount exceeds maximumSectionCount",
                            equipment.id
                        )));
                    }
                    (
                        g * section_count as f64,
                        b * section_count as f64,
                        vec![ShuntBlock::with_admittance(
                            maximum,
                            powerio_core::electrical::calc_rated_power(g, nominal),
                            powerio_core::electrical::calc_rated_power(b, nominal),
                        )],
                    )
                } else if !equipment.shunt_sections.is_empty() {
                    if section_count > equipment.shunt_sections.len() {
                        return Err(format_error(format!(
                            "shunt `{}` sectionCount exceeds its nonlinear section count",
                            equipment.id
                        )));
                    }
                    // IIDM states each section as the accumulated g and b with it and all
                    // previous sections active. Blocks hold the per section increments.
                    let (g_si, b_si) = section_count
                        .checked_sub(1)
                        .map_or((0.0, 0.0), |last| equipment.shunt_sections[last]);
                    let blocks = equipment
                        .shunt_sections
                        .iter()
                        .scan((0.0, 0.0), |previous, &(g, b)| {
                            let (previous_g, previous_b) = std::mem::replace(previous, (g, b));
                            Some(ShuntBlock::with_admittance(
                                1,
                                powerio_core::electrical::calc_rated_power(g - previous_g, nominal),
                                powerio_core::electrical::calc_rated_power(b - previous_b, nominal),
                            ))
                        })
                        .collect();
                    (g_si, b_si, blocks)
                } else {
                    return Err(format_error(format!(
                        "shunt `{}` has no shunt model",
                        equipment.id
                    )));
                };
                let mut shunt = Shunt::new(
                    bus1,
                    powerio_core::electrical::calc_rated_power(g_si, nominal),
                    powerio_core::electrical::calc_rated_power(b_si, nominal),
                );
                shunt.uid = Some(equipment.id.clone());
                shunt.in_service = connected1;
                shunt.section_count = assigned_section_count;
                let regulating = required_bool(&equipment.attrs, "voltageRegulatorOn")?;
                if blocks
                    .iter()
                    .map(|block| block.steps as usize)
                    .sum::<usize>()
                    > 1
                    || regulating
                    || section_count == 0
                {
                    let target = optional_f64(&equipment.attrs, "targetV")?
                        .map_or(1.0, |value| value / nominal);
                    let deadband =
                        optional_f64(&equipment.attrs, "targetDeadband")?.unwrap_or(0.0) / nominal;
                    let control_bus = equipment
                        .regulating_terminal
                        .as_ref()
                        .map(|reference| {
                            resolve_regulating_bus(parsed, reference, &bus_builder, &voltage_levels)
                        })
                        .transpose()?
                        .flatten();
                    shunt.control = Some(SwitchedShuntControl {
                        mode: if regulating {
                            SwitchedShuntMode::Discrete
                        } else {
                            SwitchedShuntMode::Locked
                        },
                        vhigh: target + deadband / 2.0,
                        vlow: target - deadband / 2.0,
                        control_bus,
                        regulating_terminal: equipment
                            .regulating_terminal
                            .as_ref()
                            .map(|reference| resolve_terminal_reference(parsed, reference))
                            .transpose()?,
                        rmpct: 100.0,
                        blocks,
                    });
                }
                shunts.push(shunt);
            }
            EquipmentKind::StaticVarCompensator => {
                let (mode, legacy_off) = match equipment
                    .attrs
                    .get("regulationMode")
                    .map(String::as_str)
                {
                    Some("VOLTAGE") => (StaticVarCompensatorRegulationMode::Voltage, false),
                    Some("REACTIVE_POWER") => {
                        (StaticVarCompensatorRegulationMode::ReactivePower, false)
                    }
                    Some("OFF")
                        if parsed
                            .namespace
                            .is_some_and(|namespace| namespace.version <= XiidmVersion::V1_13) =>
                    {
                        (StaticVarCompensatorRegulationMode::Voltage, true)
                    }
                    Some(other) => {
                        return Err(format_error(format!(
                            "static VAR compensator `{}` has unknown regulationMode `{other}`",
                            equipment.id
                        )));
                    }
                    None => {
                        diagnostics.push(
                            &codes::READ_XIIDM_VALUE_DEFAULTED,
                            format!(
                                "static VAR compensator `{}` has no regulationMode; it defaults to VOLTAGE with regulation disabled",
                                equipment.id
                            ),
                        );
                        (StaticVarCompensatorRegulationMode::Voltage, false)
                    }
                };
                let mut svc = StaticVarCompensator::new(
                    bus1,
                    required_f64(&equipment.attrs, "bMin")?,
                    required_f64(&equipment.attrs, "bMax")?,
                );
                svc.uid = Some(equipment.id.clone());
                svc.voltage_setpoint_kv =
                    optional_f64(&equipment.attrs, "voltageSetpoint")?.unwrap_or(0.0);
                svc.reactive_power_setpoint_mvar =
                    optional_f64(&equipment.attrs, "reactivePowerSetpoint")?.unwrap_or(0.0);
                svc.regulation_mode = mode;
                svc.regulating = if parsed
                    .namespace
                    .is_some_and(|namespace| namespace.version <= XiidmVersion::V1_13)
                {
                    !legacy_off && equipment.attrs.contains_key("regulationMode")
                } else {
                    optional_bool(&equipment.attrs, "regulating")?.unwrap_or(false)
                };
                svc.regulating_terminal = equipment
                    .regulating_terminal
                    .as_ref()
                    .map(|reference| resolve_terminal_reference(parsed, reference))
                    .transpose()?;
                svc.p = optional_f64(&equipment.attrs, "p")?.unwrap_or(0.0);
                svc.q = optional_f64(&equipment.attrs, "q")?.unwrap_or(0.0);
                svc.in_service = connected1;
                static_var_compensators.push(svc);
            }
            EquipmentKind::Line | EquipmentKind::Transformer => {
                let bus2 = terminal_records[1].0;
                let level1 = voltage_levels[terminal_records[0].1.voltage_level.local_id()];
                let level2 = voltage_levels[terminal_records[1].1.voltage_level.local_id()];
                let mut branch = if equipment.kind == EquipmentKind::Line {
                    read_line(equipment, bus1, bus2, level1.nominal_v, level2.nominal_v)?
                } else {
                    read_transformer(
                        equipment,
                        bus1,
                        bus2,
                        level1.nominal_v,
                        level2.nominal_v,
                        diagnostics,
                    )?
                };
                branch.uid = Some(equipment.id.clone());
                branch.in_service = connected1 && terminal_records[1].1.connected;
                if equipment.kind == EquipmentKind::Transformer {
                    let rated_u1 = required_f64(&equipment.attrs, "ratedU1")?;
                    let rated_u2 = required_f64(&equipment.attrs, "ratedU2")?;
                    let rho0 = (rated_u2 / level2.nominal_v) / (rated_u1 / level1.nominal_v);
                    branch.control = winding_tap_control(
                        parsed,
                        equipment.ratio_tap.as_ref(),
                        equipment.phase_tap.as_ref(),
                        |rho| 1.0 / (rho0 * rho),
                        &bus_builder,
                        &voltage_levels,
                    )?;
                }
                apply_branch_operational_limits(equipment, &mut branch, diagnostics)?;
                branches.push(branch);
            }
            EquipmentKind::ThreeWindingTransformer => {
                let mut transformer = read_three_winding_transformer(
                    equipment,
                    &terminal_records,
                    &voltage_levels,
                    diagnostics,
                )?;
                if let Some((v, angle)) = parsed
                    .metadata
                    .get(&component_id("transformer_3w", &equipment.id)?)
                    .and_then(star_voltage_properties)
                {
                    transformer.star_vm = v / required_f64(&equipment.attrs, "ratedU0")?;
                    transformer.star_va = angle;
                }
                for side in 0..3 {
                    let rated_u = required_f64(&equipment.attrs, &format!("ratedU{}", side + 1))?;
                    let level = voltage_levels[terminal_records[side].1.voltage_level.local_id()];
                    let base_ratio = rated_u / level.nominal_v;
                    transformer.windings[side].control = winding_tap_control(
                        parsed,
                        equipment.winding_ratio_taps[side].as_ref(),
                        equipment.winding_phase_taps[side].as_ref(),
                        |rho| base_ratio / rho,
                        &bus_builder,
                        &voltage_levels,
                    )?;
                }
                transformers_3w.push(transformer);
            }
            EquipmentKind::VscConverterStation | EquipmentKind::LccConverterStation => {
                converters.insert(equipment.id.as_str(), (bus1, connected1, equipment));
            }
        }
    }

    let boundary_mapping = map_boundary_lines(
        parsed,
        &boundary_bus_by_id,
        &voltage_levels,
        &missing_assignments,
        &mut loads,
        &mut generators,
        &mut branches,
        diagnostics,
    )?;

    for converter in &parsed.voltage_source_converters {
        terminals.extend(ac_dc_converter_terminals(
            &converter.common,
            "voltage_source_converter",
            &bus_builder,
            &voltage_levels,
        )?);
    }
    for converter in &parsed.line_commutated_converters {
        terminals.extend(ac_dc_converter_terminals(
            &converter.common,
            "line_commutated_converter",
            &bus_builder,
            &voltage_levels,
        )?);
    }

    let hvdc = parsed
        .hvdc_lines
        .iter()
        .map(|line| read_hvdc_line(line, &converters, &voltage_levels, parsed, diagnostics))
        .collect::<Result<Vec<_>>>()?;

    let mut switches = Vec::new();
    for raw in &parsed.switches {
        let from = bus_builder.endpoint_bus(&raw.voltage_level, &raw.endpoint1)?;
        let to = bus_builder.endpoint_bus(&raw.voltage_level, &raw.endpoint2)?;
        if from != to {
            let mut switch = Switch::new(from, to, !raw.open);
            switch.uid = Some(raw.id.clone());
            switches.push(switch);
        }
    }

    // A SlackTerminal extension names the power flow reference of one voltage
    // level, so a network with several synchronous components declares one per
    // component. The balanced calculation view states a single reference bus:
    // the first resolvable terminal becomes it and the rest are reported.
    let mut reference_bus = None;
    for slack in &parsed.slack_terminals {
        let resolved =
            resolve_regulating_bus(parsed, &slack.reference, &bus_builder, &voltage_levels)?;
        let Some(bus) = resolved else {
            diagnostics.push(
                &codes::READ_XIIDM_FIELD_UNMAPPED,
                format!(
                    "slackTerminal on voltage level `{}` names terminal `{}`, which is not a mapped equipment terminal",
                    slack.voltage_level, slack.reference.id
                ),
            );
            continue;
        };
        match reference_bus {
            None => {
                reference_bus = Some(bus);
                set_bus_kind(&mut buses, bus, BusType::Ref);
            }
            Some(reference) if reference != bus => diagnostics.push(
                &codes::READ_XIIDM_VALUE_DEFAULTED,
                format!(
                    "slackTerminal on voltage level `{}` names a second reference bus {bus}; the balanced calculation view states one reference bus and keeps bus {reference}",
                    slack.voltage_level,
                ),
            ),
            Some(_) => {}
        }
    }
    for generator in &generators {
        if buses
            .iter()
            .find(|bus| bus.id == generator.bus)
            .is_some_and(|bus| bus.kind != BusType::Ref)
        {
            set_bus_kind(&mut buses, generator.bus, BusType::Pv);
        }
    }
    if !buses.is_empty() && !buses.iter().any(|bus| bus.kind == BusType::Ref) {
        let reference = generators
            .iter()
            .find(|generator| generator.in_service)
            .map_or(buses[0].id, |generator| generator.bus);
        set_bus_kind(&mut buses, reference, BusType::Ref);
        diagnostics.push(
            &codes::READ_XIIDM_VALUE_DEFAULTED,
            format!(
                "XIIDM declares no mapped slack terminal; bus {reference} is the calculation reference"
            ),
        );
    }
    let detailed = build_detailed_connectivity(
        parsed,
        &bus_builder,
        terminals,
        boundary_mapping.boundary_lines,
        boundary_mapping.tie_lines,
    )?;
    let mut network = BalancedNetwork::new(
        parsed.id.clone().unwrap_or_else(|| "network".to_owned()),
        DEFAULT_BASE_MVA,
    );
    *network.case_metadata_mut() = parsed.case_metadata.clone();
    *network.source_format_mut() = match parsed.encoding {
        IidmEncoding::Xml => SourceFormat::Xiidm,
        IidmEncoding::Json => SourceFormat::Jiidm,
    };
    *network.buses_mut() = buses;
    *network.loads_mut() = loads;
    *network.shunts_mut() = shunts;
    *network.static_var_compensators_mut() = static_var_compensators;
    *network.branches_mut() = branches;
    *network.transformers_3w_mut() = transformers_3w;
    *network.switches_mut() = switches;
    *network.generators_mut() = generators;
    *network.storage_mut() = storage;
    *network.hvdc_mut() = hvdc;
    *network.areas_mut() = areas;
    *network.detailed_connectivity_mut() = Some(std::sync::Arc::new(detailed));
    network.assign_missing_component_ids();
    network.check_references(FORMAT)?;
    Ok(network)
}

fn reactive_limits_at_active_power(
    owner: &str,
    limits: &ReactiveLimits,
    active_power_mw: f64,
) -> Result<(f64, f64)> {
    crate::network::calc_reactive_limits_at_active_power(owner, limits, active_power_mw)
        .map_err(format_error)
}

struct BoundaryMapping {
    boundary_lines: Vec<BoundaryLine>,
    tie_lines: Vec<TieLine>,
}

#[allow(clippy::too_many_arguments)]
fn map_boundary_lines(
    parsed: &ParsedXiidm,
    boundary_bus_by_id: &HashMap<&str, (BusId, bool)>,
    voltage_levels: &HashMap<&str, &RawVoltageLevel>,
    missing_assignments: &MissingAssignmentGroups,
    loads: &mut Vec<Load>,
    generators: &mut Vec<Generator>,
    branches: &mut Vec<Branch>,
    diagnostics: &mut Diagnostics,
) -> Result<BoundaryMapping> {
    let by_id = parsed
        .equipment
        .iter()
        .filter(|equipment| equipment.kind == EquipmentKind::BoundaryLine)
        .map(|equipment| (equipment.id.as_str(), equipment))
        .collect::<HashMap<_, _>>();
    let mut paired = HashSet::new();
    for tie in &parsed.tie_lines {
        if tie.boundary_line1 == tie.boundary_line2 {
            return Err(format_error(format!(
                "tie line `{}` references the same boundary line twice",
                tie.id
            )));
        }
        for id in [&tie.boundary_line1, &tie.boundary_line2] {
            if !by_id.contains_key(id.as_str()) {
                return Err(format_error(format!(
                    "tie line `{}` references missing boundary line `{id}`",
                    tie.id
                )));
            }
            if !paired.insert(id.as_str()) {
                return Err(format_error(format!(
                    "boundary line `{id}` belongs to more than one tie line"
                )));
            }
        }
    }

    let mut boundary_lines = Vec::with_capacity(by_id.len());
    let mut unpaired_count = 0_usize;
    for equipment in parsed
        .equipment
        .iter()
        .filter(|equipment| equipment.kind == EquipmentKind::BoundaryLine)
    {
        let voltage_level_id = equipment
            .voltage_level
            .as_deref()
            .ok_or_else(|| format_error("boundary line has no voltage level"))?;
        let level = voltage_levels
            .get(voltage_level_id)
            .copied()
            .ok_or_else(|| {
                format_error(format!(
                    "boundary line `{}` references missing voltage level `{voltage_level_id}`",
                    equipment.id
                ))
            })?;
        let (bus, connected) = boundary_bus_by_id
            .get(equipment.id.as_str())
            .copied()
            .ok_or_else(|| format_error("boundary line has no calculated terminal bus"))?;
        let p0 = assigned_power_or_zero(parsed, equipment, "p0", missing_assignments, diagnostics)?;
        let q0 = assigned_power_or_zero(parsed, equipment, "q0", missing_assignments, diagnostics)?;
        let has_generation = [
            "generationVoltageRegulationOn",
            "generationMinP",
            "generationMaxP",
            "generationTargetP",
            "generationTargetQ",
            "generationTargetV",
        ]
        .iter()
        .any(|attribute| equipment.attrs.contains_key(*attribute))
            || equipment.reactive_limits.is_some();
        let generation = if has_generation {
            Some(BoundaryLineGeneration {
                voltage_regulation_on: optional_bool(
                    &equipment.attrs,
                    "generationVoltageRegulationOn",
                )?
                .unwrap_or(false),
                minimum_active_power_mw: optional_f64(&equipment.attrs, "generationMinP")?,
                maximum_active_power_mw: optional_f64(&equipment.attrs, "generationMaxP")?,
                target_active_power_mw: optional_f64(&equipment.attrs, "generationTargetP")?,
                target_reactive_power_mvar: optional_f64(&equipment.attrs, "generationTargetQ")?,
                target_voltage_kv: optional_f64(&equipment.attrs, "generationTargetV")?,
                reactive_limits: equipment.reactive_limits.clone(),
            })
        } else {
            if equipment.reactive_limits.is_some() {
                return Err(format_error(format!(
                    "boundary line `{}` has reactive limits without generation",
                    equipment.id
                )));
            }
            None
        };
        let is_paired = paired.contains(equipment.id.as_str());
        let calculation_load = (!is_paired)
            .then(|| component_id("load", &equipment.id))
            .transpose()?;
        let calculation_generator = (!is_paired && generation.is_some())
            .then(|| component_id("generator", &equipment.id))
            .transpose()?;
        if !is_paired {
            unpaired_count += 1;
            let mut load = Load::new(bus, p0, q0);
            load.uid = Some(equipment.id.clone());
            load.in_service = connected;
            loads.push(load);
            if let Some(generation) = &generation {
                let mut generator = Generator::new(bus);
                generator.uid = Some(equipment.id.clone());
                generator.pg = generation.target_active_power_mw.unwrap_or(0.0);
                generator.qg = generation.target_reactive_power_mvar.unwrap_or(0.0);
                generator.pmin = generation.minimum_active_power_mw.unwrap_or(generator.pg);
                generator.pmax = generation.maximum_active_power_mw.unwrap_or(generator.pg);
                if let Some(limits) = &generation.reactive_limits {
                    let (qmin, qmax) = reactive_limits_at_active_power(
                        &format!("boundary line `{}` generation", equipment.id),
                        limits,
                        generator.pg,
                    )?;
                    generator.qmin = qmin;
                    generator.qmax = qmax;
                } else {
                    generator.qmin = generator.qg;
                    generator.qmax = generator.qg;
                }
                generator.vg = generation
                    .target_voltage_kv
                    .map_or(1.0, |voltage| voltage / level.nominal_v);
                generator.mbase = DEFAULT_BASE_MVA;
                generator.in_service = connected;
                generators.push(generator);
            }
        }
        boundary_lines.push(BoundaryLine {
            component: component_id("boundary_line", &equipment.id)?,
            voltage_level: component_id("voltage_level", voltage_level_id)?,
            active_power_setpoint_mw: p0,
            reactive_power_setpoint_mvar: q0,
            resistance_ohm: required_f64(&equipment.attrs, "r")?,
            reactance_ohm: required_f64(&equipment.attrs, "x")?,
            conductance_siemens: optional_f64(&equipment.attrs, "g")?.unwrap_or(0.0),
            susceptance_siemens: optional_f64(&equipment.attrs, "b")?.unwrap_or(0.0),
            pairing_key: equipment.attrs.get("pairingKey").cloned(),
            generation,
            calculation_load,
            calculation_generator,
        });
    }
    if unpaired_count > 0 {
        diagnostics.push(
            &codes::READ_XIIDM_CALCULATION_VIEW,
            format!(
                "{unpaired_count} unpaired boundary lines use their p0/q0 and optional generation in the balanced calculation view; their line impedance is retained in detailed connectivity"
            ),
        );
    }

    let records = boundary_lines
        .iter()
        .map(|line| (line.component.local_id(), line))
        .collect::<HashMap<_, _>>();
    let mut tie_lines = Vec::with_capacity(parsed.tie_lines.len());
    let mut ignored_boundary_assignments = 0_usize;
    for tie in &parsed.tie_lines {
        let first_raw = by_id[tie.boundary_line1.as_str()];
        let second_raw = by_id[tie.boundary_line2.as_str()];
        let first = records[tie.boundary_line1.as_str()];
        let second = records[tie.boundary_line2.as_str()];
        let (from, connected1) = boundary_bus_by_id[tie.boundary_line1.as_str()];
        let (to, connected2) = boundary_bus_by_id[tie.boundary_line2.as_str()];
        let nominal_v1 = voltage_levels[first_raw
            .voltage_level
            .as_deref()
            .expect("boundary voltage level")]
        .nominal_v;
        let nominal_v2 = voltage_levels[second_raw
            .voltage_level
            .as_deref()
            .expect("boundary voltage level")]
        .nominal_v;
        let mut attrs = Attrs::new();
        for (name, value) in [
            ("r", first.resistance_ohm + second.resistance_ohm),
            ("x", first.reactance_ohm + second.reactance_ohm),
            ("g1", first.conductance_siemens),
            ("b1", first.susceptance_siemens),
            ("g2", second.conductance_siemens),
            ("b2", second.susceptance_siemens),
        ] {
            attrs.insert(name.to_owned(), value.to_string());
        }
        for (source, target) in [
            ((first_raw, "p"), "p1"),
            ((first_raw, "q"), "q1"),
            ((second_raw, "p"), "p2"),
            ((second_raw, "q"), "q2"),
        ] {
            if let Some(value) = source.0.attrs.get(source.1) {
                attrs.insert(target.to_owned(), value.clone());
            }
        }
        let mut branch = read_line_attributes(&attrs, from, to, nominal_v1, nominal_v2)?;
        branch.uid = Some(tie.id.clone());
        branch.in_service = connected1 && connected2;
        apply_tie_line_operational_limits(
            first_raw,
            second_raw,
            &tie.id,
            &mut branch,
            diagnostics,
        )?;
        branches.push(branch);
        if first.active_power_setpoint_mw != 0.0
            || first.reactive_power_setpoint_mvar != 0.0
            || first.generation.is_some()
            || second.active_power_setpoint_mw != 0.0
            || second.reactive_power_setpoint_mvar != 0.0
            || second.generation.is_some()
        {
            ignored_boundary_assignments += 1;
        }
        tie_lines.push(TieLine {
            component: component_id("tie_line", &tie.id)?,
            boundary_line1: first.component.clone(),
            boundary_line2: second.component.clone(),
            calculation_branch: Some(component_id("branch", &tie.id)?),
        });
    }
    if ignored_boundary_assignments > 0 {
        diagnostics.push(
            &codes::READ_XIIDM_CALCULATION_VIEW,
            format!(
                "{ignored_boundary_assignments} tie lines have boundary p0/q0 or generation assignments; the balanced calculation branch omits those assignments while detailed connectivity retains them"
            ),
        );
    }
    Ok(BoundaryMapping {
        boundary_lines,
        tie_lines,
    })
}

fn apply_tie_line_operational_limits(
    first: &RawEquipment,
    second: &RawEquipment,
    tie_id: &str,
    branch: &mut Branch,
    diagnostics: &mut Diagnostics,
) -> Result<()> {
    let mut combined = first.clone();
    combined.kind = EquipmentKind::Line;
    tie_id.clone_into(&mut combined.id);
    combined.attrs.clear();
    combined.operational_limits.clear();
    for group in &first.operational_limits {
        let mut group = group.clone();
        group.side = 1;
        combined.operational_limits.push(group);
    }
    for group in &second.operational_limits {
        let mut group = group.clone();
        group.side = 2;
        combined.operational_limits.push(group);
    }
    for (equipment, side) in [(first, 1_u8), (second, 2_u8)] {
        let ids = selected_operational_limit_group_ids(equipment, 1)?;
        if !ids.is_empty() {
            let ids = ids.iter().map(String::as_str).collect::<Vec<_>>();
            combined.attrs.insert(
                format!("selectedOperationalLimitsGroupIds{side}"),
                format_string_array(&ids),
            );
        }
    }
    apply_branch_operational_limits(&combined, branch, diagnostics)
}

fn map_areas(
    parsed: &ParsedXiidm,
    bus_builder: &BusBuilder<'_>,
    buses: &mut [Bus],
    diagnostics: &mut Diagnostics,
) -> Result<Vec<Area>> {
    let voltage_levels = parsed
        .voltage_levels
        .iter()
        .map(|level| level.id.as_str())
        .collect::<HashSet<_>>();
    let mut used_numbers = HashSet::new();
    let mut assigned = HashMap::<BusId, (usize, &str)>::new();
    let mut next_number = 1_usize;
    let mut areas = Vec::with_capacity(parsed.areas.len());

    for raw in &parsed.areas {
        let preferred = raw
            .id
            .strip_prefix('A')
            .or_else(|| {
                raw.id
                    .chars()
                    .all(|value| value.is_ascii_digit())
                    .then_some(raw.id.as_str())
            })
            .and_then(|value| value.parse::<usize>().ok())
            .filter(|value| *value != 0 && !used_numbers.contains(value));
        let number = preferred.unwrap_or_else(|| {
            while used_numbers.contains(&next_number) {
                next_number += 1;
            }
            next_number
        });
        used_numbers.insert(number);
        next_number = next_number.max(number.saturating_add(1));

        for voltage_level in &raw.voltage_levels {
            if !voltage_levels.contains(voltage_level.as_str()) {
                return Err(format_error(format!(
                    "area `{}` references missing voltage level `{voltage_level}`",
                    raw.id
                )));
            }
            let mut members = bus_builder
                .bus_map
                .iter()
                .filter_map(|((level, _), bus)| (level == voltage_level).then_some(*bus))
                .chain(
                    bus_builder
                        .node_map
                        .iter()
                        .filter_map(|((level, _), bus)| (level == voltage_level).then_some(*bus)),
                )
                .collect::<BTreeSet<_>>();
            for bus_id in &members {
                if let Some((existing, existing_type)) = assigned.get(bus_id).copied()
                    && existing != number
                {
                    diagnostics.push(
                        &codes::READ_XIIDM_FIELD_UNMAPPED,
                        format!(
                            "bus {bus_id} belongs to both XIIDM `{existing_type}` and `{}` areas; the balanced bus table keeps one area number",
                            raw.area_type
                        ),
                    );
                    if raw.area_type != "ControlArea" || existing_type == "ControlArea" {
                        continue;
                    }
                }
                assigned.insert(*bus_id, (number, raw.area_type.as_str()));
                if let Some(bus) = buses.iter_mut().find(|bus| bus.id == *bus_id) {
                    bus.area = number;
                }
            }
            members.clear();
        }

        let mut area = Area {
            number,
            slack_bus: None,
            net_interchange: raw.interchange_target.unwrap_or(0.0),
            tolerance: 0.0,
            name: raw.name.clone(),
            uid: Some(raw.id.clone()),
            area_type: Some(raw.area_type.clone()),
        };
        if let Some(metadata) = parsed.metadata.get(&component_id("area", &raw.id)?) {
            apply_psse_area_properties(metadata, &mut area, buses, diagnostics);
        }
        areas.push(area);
    }
    Ok(areas)
}

/// The IIDM property that states a PSS/E bus zone, which IIDM has no field for.
/// PowSybl's PSS/E importer drops the zone; PowerIO states it as a property,
/// as it states other PSS/E fields IIDM does not name (`psse_rmpct` on a
/// generator), and the reader takes it back.
const PSSE_ZONE_PROPERTY: &str = "psse_zone";
/// The IIDM area property that states a PSS/E area swing bus (`ISW`).
const PSSE_ISW_PROPERTY: &str = "psse_isw";
/// The IIDM area property that states a PSS/E interchange tolerance (`PTOL`).
const PSSE_PTOL_PROPERTY: &str = "psse_ptol";

/// The PSS/E area fields IIDM has no field for, as IIDM properties.
fn psse_area_properties(area: &Area) -> Vec<(&'static str, String)> {
    let mut properties = Vec::new();
    if let Some(bus) = area.slack_bus {
        properties.push((PSSE_ISW_PROPERTY, bus.0.to_string()));
    }
    if area.tolerance != 0.0 {
        properties.push((PSSE_PTOL_PROPERTY, number(area.tolerance)));
    }
    properties
}

/// Read back what [`psse_area_properties`] states, with a diagnostic for a
/// value that names no bus or no finite tolerance.
fn apply_psse_area_properties(
    metadata: &ComponentMetadata,
    area: &mut Area,
    buses: &[Bus],
    diagnostics: &mut Diagnostics,
) {
    if let Some(value) = metadata.properties.get(PSSE_ISW_PROPERTY) {
        match value.trim().parse::<usize>() {
            Ok(number) if buses.iter().any(|bus| bus.id.0 == number) => {
                area.slack_bus = Some(BusId::new(number));
            }
            _ => diagnostics.push(
                &codes::READ_XIIDM_FIELD_UNMAPPED,
                format!(
                    "area `{}` property `{PSSE_ISW_PROPERTY}={value}` names no bus of the case; the area keeps no swing bus",
                    metadata.component.local_id()
                ),
            ),
        }
    }
    if let Some(value) = metadata.properties.get(PSSE_PTOL_PROPERTY) {
        match value.trim().parse::<f64>() {
            Ok(tolerance) if tolerance.is_finite() => area.tolerance = tolerance,
            _ => diagnostics.push(
                &codes::READ_XIIDM_FIELD_UNMAPPED,
                format!(
                    "area `{}` property `{PSSE_PTOL_PROPERTY}={value}` is not a finite number; the area keeps no interchange tolerance",
                    metadata.component.local_id()
                ),
            ),
        }
    }
}
/// The IIDM property that states a PSS/E bus owner.
const PSSE_OWNER_PROPERTY: &str = "psse_owner";
/// The remote bus a PSS/E FACTS device regulates, which the PSS/E reader
/// retains when it has no regulating terminal for it.
const PSSE_FACTS_REGULATED_BUS_EXTRA: &str = "psse_fcreg";

/// The PSS/E bus fields IIDM has no field for, as IIDM properties: the zone
/// when it is not PSS/E's default 1, and the owner a PSS/E source stated.
fn psse_bus_properties(bus: &Bus) -> BTreeMap<String, String> {
    let mut properties = BTreeMap::new();
    if bus.zone != 1 {
        properties.insert(PSSE_ZONE_PROPERTY.to_owned(), bus.zone.to_string());
    }
    if let Some(owner) = bus
        .extras
        .get(PSSE_OWNER_PROPERTY)
        .and_then(serde_json::Value::as_i64)
    {
        properties.insert(PSSE_OWNER_PROPERTY.to_owned(), owner.to_string());
    }
    properties
}

/// Read back what [`psse_bus_properties`] states.
fn apply_psse_bus_properties(
    parsed: &ParsedXiidm,
    buses: &mut [Bus],
    diagnostics: &mut Diagnostics,
) -> Result<()> {
    for bus in buses {
        let Some(uid) = bus.uid.as_deref() else {
            continue;
        };
        let Some(metadata) = parsed.metadata.get(&component_id("bus", uid)?) else {
            continue;
        };
        for (property, value) in &metadata.properties {
            if property != PSSE_ZONE_PROPERTY && property != PSSE_OWNER_PROPERTY {
                continue;
            }
            let Ok(number) = value.trim().parse::<usize>() else {
                diagnostics.push(
                    &codes::READ_XIIDM_FIELD_UNMAPPED,
                    format!(
                        "bus `{uid}` property `{property}={value}` is not a PSS/E number; the bus keeps its default"
                    ),
                );
                continue;
            };
            if property == PSSE_ZONE_PROPERTY {
                bus.zone = number;
            } else {
                bus.extras.insert(
                    PSSE_OWNER_PROPERTY.to_owned(),
                    serde_json::Value::from(number),
                );
            }
        }
    }
    Ok(())
}

/// The PSS/E bus number a configured bus id states: `B<n>`, as PowSybl writes
/// it (psse-converter `AbstractConverter.extractBusNumber` accepts
/// `B[1-9][0-9]*`), or `powerio-bus-<n>`, as PowerIO wrote it before.
fn stated_bus_number(id: &str) -> Option<usize> {
    let digits = id
        .strip_prefix('B')
        .or_else(|| id.strip_prefix("powerio-bus-"))?;
    if digits.starts_with('0') || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    digits.parse().ok().filter(|number| *number > 0)
}

fn set_bus_kind(buses: &mut [Bus], id: BusId, kind: BusType) {
    if let Some(bus) = buses.iter_mut().find(|bus| bus.id == id) {
        bus.kind = kind;
    }
}

#[derive(Clone)]
struct BusBuilder<'a> {
    parsed: &'a ParsedXiidm,
    buses: Vec<Bus>,
    /// The PSS/E bus number each bus breaker bus states in its IIDM id, in
    /// `buses` order.
    stated_numbers: Vec<Option<usize>>,
    bus_map: HashMap<(String, String), BusId>,
    node_map: HashMap<(String, i32), BusId>,
    empty_node_breaker_levels: Vec<String>,
    derived_node_breaker_levels: Vec<String>,
    joined_bus_breaker_levels: Vec<(String, usize)>,
}

struct TerminalConnection {
    bus_id: BusId,
    connected: bool,
    bus: Option<ComponentId>,
    connectable_bus: Option<ComponentId>,
    node: Option<ComponentId>,
}

fn report_voltage_level_group(
    diagnostics: &mut Diagnostics,
    levels: &[String],
    singular: &str,
    plural: &str,
) {
    if levels.len() <= EXACT_ASSIGNMENT_DIAGNOSTIC_LIMIT {
        for level in levels {
            diagnostics.push(
                &codes::READ_XIIDM_VALUE_DEFAULTED,
                format!("node breaker voltage level `{level}` {singular}"),
            );
        }
    } else {
        let samples = levels
            .iter()
            .take(ASSIGNMENT_DIAGNOSTIC_SAMPLE_LIMIT)
            .map(|level| format!("`{level}`"))
            .collect::<Vec<_>>()
            .join(", ");
        diagnostics.push(
            &codes::READ_XIIDM_VALUE_DEFAULTED,
            format!(
                "{} node breaker voltage levels {plural} (sample IDs: {samples})",
                levels.len()
            ),
        );
    }
}

/// The records of one voltage level, grouped once so the per level bus
/// builders read their own records instead of scanning every table.
#[derive(Default)]
struct LevelRecords<'a> {
    buses: Vec<&'a RawBus>,
    switches: Vec<&'a RawSwitch>,
    busbar_sections: Vec<&'a RawBusbarSection>,
    internal_connections: Vec<&'a RawInternalConnection>,
    /// Equipment terminal nodes, collected only for node breaker levels.
    equipment_nodes: Vec<i32>,
}

impl<'a> LevelRecords<'a> {
    fn group(parsed: &'a ParsedXiidm) -> Result<HashMap<&'a str, Self>> {
        let mut records: HashMap<&str, Self> = HashMap::new();
        for bus in &parsed.buses {
            records
                .entry(bus.voltage_level.as_str())
                .or_default()
                .buses
                .push(bus);
        }
        for switch in &parsed.switches {
            records
                .entry(switch.voltage_level.as_str())
                .or_default()
                .switches
                .push(switch);
        }
        for busbar in &parsed.busbar_sections {
            records
                .entry(busbar.voltage_level.as_str())
                .or_default()
                .busbar_sections
                .push(busbar);
        }
        for connection in &parsed.internal_connections {
            records
                .entry(connection.voltage_level.as_str())
                .or_default()
                .internal_connections
                .push(connection);
        }
        let node_breaker: HashSet<&str> = parsed
            .voltage_levels
            .iter()
            .filter(|level| level.topology == RawTopologyKind::NodeBreaker)
            .map(|level| level.id.as_str())
            .collect();
        if node_breaker.is_empty() {
            return Ok(records);
        }
        for equipment in &parsed.equipment {
            for side in 1..=equipment.kind.terminal_count() {
                let level = equipment_voltage_level(equipment, side)?;
                let Some(level) = node_breaker.get(level.as_str()) else {
                    continue;
                };
                if let Some(node) = terminal_i32(&equipment.attrs, "node", side)? {
                    records.entry(level).or_default().equipment_nodes.push(node);
                }
            }
        }
        Ok(records)
    }
}

impl<'a> BusBuilder<'a> {
    fn new(parsed: &'a ParsedXiidm) -> Self {
        Self {
            parsed,
            buses: Vec::new(),
            stated_numbers: Vec::new(),
            bus_map: HashMap::new(),
            node_map: HashMap::new(),
            empty_node_breaker_levels: Vec::new(),
            derived_node_breaker_levels: Vec::new(),
            joined_bus_breaker_levels: Vec::new(),
        }
    }

    fn build(&mut self, diagnostics: &mut Diagnostics) -> Result<()> {
        let records = LevelRecords::group(self.parsed)?;
        let empty = LevelRecords::default();
        for level in &self.parsed.voltage_levels {
            let records = records.get(level.id.as_str()).unwrap_or(&empty);
            match level.topology {
                RawTopologyKind::BusBreaker => self.build_bus_breaker(level, records)?,
                RawTopologyKind::NodeBreaker => self.build_node_breaker(level, records)?,
            }
        }
        self.number_buses_from_ids(diagnostics);
        self.report_topology_summaries(diagnostics);
        Ok(())
    }

    /// Give each bus the PSS/E number its IIDM id states. PowSybl's PSS/E
    /// importer names bus `n` `B<n>` (psse-converter
    /// `AbstractConverter.getBusId`) and its exporter reads the number back
    /// (`AbstractConverter.extractBusNumber`); PowerIO's own writer also
    /// stated `powerio-bus-<n>` before it followed that convention. A case
    /// whose ids state no number keeps its buses numbered in document order.
    /// When only some ids state one, or two state the same, the rest are
    /// numbered after the recovered numbers and a diagnostic says so.
    fn number_buses_from_ids(&mut self, diagnostics: &mut Diagnostics) {
        if self.stated_numbers.iter().all(Option::is_none) {
            return;
        }
        let mut used = HashSet::new();
        let mut numbers = self
            .stated_numbers
            .iter()
            .map(|stated| stated.filter(|number| used.insert(*number)))
            .collect::<Vec<_>>();
        let recovered = numbers.iter().flatten().count();
        let mut next = 1;
        let mut unnumbered = 0usize;
        for number in &mut numbers {
            if number.is_none() {
                while used.contains(&next) {
                    next += 1;
                }
                used.insert(next);
                *number = Some(next);
                unnumbered += 1;
            }
        }
        let renumbered = |id: BusId| BusId::new(numbers[id.0 - 1].expect("every bus is numbered"));
        for bus in &mut self.buses {
            bus.id = renumbered(bus.id);
        }
        for id in self.bus_map.values_mut().chain(self.node_map.values_mut()) {
            *id = renumbered(*id);
        }
        if unnumbered > 0 {
            diagnostics.push(
                &codes::READ_XIIDM_VALUE_DEFAULTED,
                format!(
                    "{unnumbered} bus(es) state no PSS/E bus number in their IIDM id (`B<n>`), or repeat one; they were numbered after the {recovered} recovered number(s)"
                ),
            );
        }
    }

    fn report_topology_summaries(&self, diagnostics: &mut Diagnostics) {
        report_voltage_level_group(
            diagnostics,
            &self.empty_node_breaker_levels,
            "is empty and has no calculated bus",
            "are empty and have no calculated bus",
        );
        report_voltage_level_group(
            diagnostics,
            &self.derived_node_breaker_levels,
            "has no calculated bus records; buses were derived from closed switches and internal connections",
            "have no calculated bus records; buses were derived from closed switches and internal connections",
        );
        if self.joined_bus_breaker_levels.len() <= EXACT_ASSIGNMENT_DIAGNOSTIC_LIMIT {
            for (level, count) in &self.joined_bus_breaker_levels {
                diagnostics.push(
                    &codes::READ_XIIDM_FIELD_UNMAPPED,
                    format!(
                        "{count} configured buses in voltage level `{level}` form one energized calculation bus"
                    ),
                );
            }
        } else {
            let samples = self
                .joined_bus_breaker_levels
                .iter()
                .take(ASSIGNMENT_DIAGNOSTIC_SAMPLE_LIMIT)
                .map(|(level, _)| format!("`{level}`"))
                .collect::<Vec<_>>()
                .join(", ");
            diagnostics.push(
                &codes::READ_XIIDM_FIELD_UNMAPPED,
                format!(
                    "{} bus breaker voltage levels join configured buses into energized calculation buses (sample IDs: {samples})",
                    self.joined_bus_breaker_levels.len()
                ),
            );
        }
    }

    fn build_bus_breaker(
        &mut self,
        level: &RawVoltageLevel,
        records: &LevelRecords<'_>,
    ) -> Result<()> {
        let raw_buses = &records.buses;
        if raw_buses.is_empty() {
            return Err(format_error(format!(
                "bus breaker voltage level `{}` has no buses",
                level.id
            )));
        }
        let ids: Vec<String> = raw_buses
            .iter()
            .map(|bus| bus.id.clone().expect("bus breaker bus has id"))
            .collect();
        let index: HashMap<&str, usize> = ids
            .iter()
            .enumerate()
            .map(|(position, id)| (id.as_str(), position))
            .collect();
        let mut union = UnionFind::new(ids.len());
        for switch in records.switches.iter().filter(|switch| !switch.open) {
            let (RawEndpoint::Bus(first), RawEndpoint::Bus(second)) =
                (&switch.endpoint1, &switch.endpoint2)
            else {
                return Err(format_error(format!(
                    "bus breaker switch `{}` does not name bus endpoints",
                    switch.id
                )));
            };
            let first = *index.get(first.as_str()).ok_or_else(|| {
                format_error(format!(
                    "switch `{}` references missing bus `{first}`",
                    switch.id
                ))
            })?;
            let second = *index.get(second.as_str()).ok_or_else(|| {
                format_error(format!(
                    "switch `{}` references missing bus `{second}`",
                    switch.id
                ))
            })?;
            union.union(first, second);
        }
        let mut groups = BTreeMap::<usize, Vec<usize>>::new();
        for position in 0..ids.len() {
            groups
                .entry(union.find(position))
                .or_default()
                .push(position);
        }
        for positions in groups.values() {
            let raw = raw_buses[positions[0]];
            let id = self.push_bus(level, raw, raw.id.clone());
            for position in positions {
                self.bus_map
                    .insert((level.id.clone(), ids[*position].clone()), id);
            }
            if positions.len() > 1 {
                self.joined_bus_breaker_levels
                    .push((level.id.clone(), positions.len()));
            }
        }
        Ok(())
    }

    fn build_node_breaker(
        &mut self,
        level: &RawVoltageLevel,
        records: &LevelRecords<'_>,
    ) -> Result<()> {
        let mut nodes = BTreeSet::new();
        for bus in &records.buses {
            nodes.extend(bus.nodes.iter().copied());
        }
        for busbar in &records.busbar_sections {
            nodes.insert(busbar.node);
        }
        for connection in &records.internal_connections {
            nodes.insert(connection.node1);
            nodes.insert(connection.node2);
        }
        for switch in &records.switches {
            if let RawEndpoint::Node(node) = switch.endpoint1 {
                nodes.insert(node);
            }
            if let RawEndpoint::Node(node) = switch.endpoint2 {
                nodes.insert(node);
            }
        }
        nodes.extend(records.equipment_nodes.iter().copied());
        if nodes.is_empty() {
            self.empty_node_breaker_levels.push(level.id.clone());
            return Ok(());
        }
        let values: Vec<_> = nodes.into_iter().collect();
        let index: HashMap<_, _> = values
            .iter()
            .enumerate()
            .map(|(position, node)| (*node, position))
            .collect();
        let mut union = UnionFind::new(values.len());
        for connection in &records.internal_connections {
            union.union(index[&connection.node1], index[&connection.node2]);
        }
        for switch in records.switches.iter().filter(|value| !value.open) {
            let (RawEndpoint::Node(first), RawEndpoint::Node(second)) =
                (&switch.endpoint1, &switch.endpoint2)
            else {
                return Err(format_error(format!(
                    "node breaker switch `{}` does not name node endpoints",
                    switch.id
                )));
            };
            union.union(index[first], index[second]);
        }
        let mut calculated_buses = HashMap::<usize, &RawBus>::new();
        for bus in records.buses.iter().copied() {
            let Some(first) = bus.nodes.first() else {
                return Err(format_error(format!(
                    "calculated bus in voltage level `{}` has no nodes",
                    level.id
                )));
            };
            let root = union.find(index[first]);
            if bus
                .nodes
                .iter()
                .skip(1)
                .any(|node| union.find(index[node]) != root)
            {
                return Err(format_error(format!(
                    "calculated bus in voltage level `{}` lists nodes from distinct connected components",
                    level.id
                )));
            }
            if calculated_buses.insert(root, bus).is_some() {
                return Err(format_error(format!(
                    "voltage level `{}` has more than one calculated bus for the same connected component",
                    level.id
                )));
            }
        }
        let mut groups = BTreeMap::<usize, Vec<i32>>::new();
        for (position, node) in values.iter().enumerate() {
            groups.entry(union.find(position)).or_default().push(*node);
        }
        for (root, group) in &groups {
            let raw = calculated_buses
                .get(root)
                .copied()
                .cloned()
                .unwrap_or_else(|| {
                    // IIDM 1.0 states the calculated bus voltage on its
                    // busbar sections; every section of one bus states the
                    // same value.
                    let legacy_voltage = records
                        .busbar_sections
                        .iter()
                        .filter(|value| group.contains(&value.node))
                        .find_map(|value| value.legacy_voltage);
                    RawBus {
                        id: None,
                        name: None,
                        voltage_level: level.id.clone(),
                        nodes: group.clone(),
                        v: legacy_voltage.map(|(v, _)| v),
                        angle: legacy_voltage.map(|(_, angle)| angle),
                    }
                });
            let local_id = records
                .busbar_sections
                .iter()
                .find(|value| group.contains(&value.node))
                .map_or_else(
                    || format!("{}/{}", level.id, group[0]),
                    |value| value.id.clone(),
                );
            let id = self.push_bus(level, &raw, Some(local_id));
            for node in group {
                self.node_map.insert((level.id.clone(), *node), id);
            }
        }
        if records.buses.is_empty() {
            self.derived_node_breaker_levels.push(level.id.clone());
        }
        Ok(())
    }

    fn push_bus(
        &mut self,
        level: &RawVoltageLevel,
        raw: &RawBus,
        local_id: Option<String>,
    ) -> BusId {
        let id = BusId::new(self.buses.len() + 1);
        let mut bus = Bus::new(id, BusType::Pq, level.nominal_v);
        bus.uid.clone_from(&local_id);
        // PowSybl's PSS/E importer states the PSS/E bus name as the IIDM name
        // (psse-converter `BusConverter.create`).
        bus.name = raw.name.clone().or(local_id);
        self.stated_numbers
            .push(raw.id.as_deref().and_then(stated_bus_number));
        bus.vm = raw.v.map_or(1.0, |value| value / level.nominal_v);
        bus.va = raw.angle.unwrap_or(0.0);
        bus.vmin = level
            .low_voltage_limit
            .map_or(0.9, |value| value / level.nominal_v);
        bus.vmax = level
            .high_voltage_limit
            .map_or(1.1, |value| value / level.nominal_v);
        self.buses.push(bus);
        id
    }

    fn endpoint_bus(&self, voltage_level: &str, endpoint: &RawEndpoint) -> Result<BusId> {
        match endpoint {
            RawEndpoint::Bus(bus) => self
                .bus_map
                .get(&(voltage_level.to_owned(), bus.clone()))
                .copied()
                .ok_or_else(|| {
                    format_error(format!(
                        "voltage level `{voltage_level}` references missing bus `{bus}`"
                    ))
                }),
            RawEndpoint::Node(node) => self
                .node_map
                .get(&(voltage_level.to_owned(), *node))
                .copied()
                .ok_or_else(|| {
                    format_error(format!(
                        "voltage level `{voltage_level}` references missing node `{node}`"
                    ))
                }),
        }
    }

    fn terminal_bus(
        &self,
        voltage_level: &str,
        attrs: &Attrs,
        side: u8,
    ) -> Result<TerminalConnection> {
        let bus = terminal_text(attrs, "bus", side);
        let connectable = terminal_text(attrs, "connectableBus", side);
        let node = terminal_i32(attrs, "node", side)?;
        if let Some(bus) = bus {
            return Ok(TerminalConnection {
                bus_id: self.endpoint_bus(voltage_level, &RawEndpoint::Bus(bus.to_owned()))?,
                connected: true,
                bus: Some(component_id("bus", bus)?),
                connectable_bus: connectable
                    .map(|value| component_id("bus", value))
                    .transpose()?,
                node: None,
            });
        }
        if let Some(node) = node {
            return Ok(TerminalConnection {
                bus_id: self.endpoint_bus(voltage_level, &RawEndpoint::Node(node))?,
                connected: true,
                bus: None,
                connectable_bus: None,
                node: Some(node_component_id(voltage_level, node)?),
            });
        }
        if let Some(connectable) = connectable {
            return Ok(TerminalConnection {
                bus_id: self
                    .endpoint_bus(voltage_level, &RawEndpoint::Bus(connectable.to_owned()))?,
                connected: false,
                bus: None,
                connectable_bus: Some(component_id("bus", connectable)?),
                node: None,
            });
        }
        Err(format_error(format!(
            "terminal {side} has no bus, connectableBus, or node"
        )))
    }
}

fn equipment_terminals(
    equipment: &RawEquipment,
    buses: &BusBuilder<'_>,
    voltage_levels: &HashMap<&str, &RawVoltageLevel>,
) -> Result<Vec<(BusId, Terminal)>> {
    let mut terminals = Vec::with_capacity(equipment.kind.terminal_count() as usize);
    for side in 1..=equipment.kind.terminal_count() {
        let voltage_level = equipment_voltage_level(equipment, side)?;
        if !voltage_levels.contains_key(voltage_level.as_str()) {
            return Err(format_error(format!(
                "equipment `{}` terminal {side} references missing voltage level `{voltage_level}`",
                equipment.id
            )));
        }
        let connection = buses.terminal_bus(&voltage_level, &equipment.attrs, side)?;
        terminals.push((
            connection.bus_id,
            Terminal {
                component: None,
                equipment: component_id(equipment.kind.component_type(), &equipment.id)?,
                terminal: side,
                voltage_level: component_id("voltage_level", &voltage_level)?,
                bus: connection.bus,
                connectable_bus: connection.connectable_bus,
                node: connection.node,
                connected: connection.connected,
                active_power_mw: terminal_f64(&equipment.attrs, "p", side)?,
                reactive_power_mvar: terminal_f64(&equipment.attrs, "q", side)?,
            },
        ));
    }
    Ok(terminals)
}

fn equipment_voltage_level(equipment: &RawEquipment, side: u8) -> Result<String> {
    if equipment.kind.terminal_count() == 1 {
        return equipment
            .voltage_level
            .clone()
            .ok_or_else(|| format_error("single terminal equipment has no voltage level"));
    }
    Ok(required_text(&equipment.attrs, &format!("voltageLevelId{side}"))?.to_owned())
}

fn validate_dc_references(parsed: &ParsedXiidm) -> Result<()> {
    let nodes = parsed
        .dc_nodes
        .iter()
        .map(|node| &node.component)
        .collect::<HashSet<_>>();
    let require_node = |equipment: &ComponentId, node: &ComponentId| -> Result<()> {
        if nodes.contains(node) {
            Ok(())
        } else {
            Err(format_error(format!(
                "DC equipment `{}` references missing DC node `{}`",
                equipment.local_id(),
                node.local_id()
            )))
        }
    };
    let require_terminal_node = |equipment: &ComponentId, terminal: &DcTerminal| -> Result<()> {
        let node = terminal.dc_node.as_ref().ok_or_else(|| {
            format_error(format!(
                "DC equipment `{}` has no physical DC node",
                equipment.local_id()
            ))
        })?;
        require_node(equipment, node)
    };
    for ground in &parsed.dc_grounds {
        require_terminal_node(&ground.component, &ground.dc_terminal)?;
    }
    for line in &parsed.dc_lines {
        require_terminal_node(&line.component, &line.dc_terminal1)?;
        require_terminal_node(&line.component, &line.dc_terminal2)?;
    }
    for switch in &parsed.dc_switches {
        require_terminal_node(&switch.component, &switch.dc_terminal1)?;
        require_terminal_node(&switch.component, &switch.dc_terminal2)?;
    }
    for converter in &parsed.voltage_source_converters {
        let component = component_id("voltage_source_converter", &converter.common.id)?;
        require_terminal_node(&component, &converter_dc_terminal(&converter.common, 1)?)?;
        require_terminal_node(&component, &converter_dc_terminal(&converter.common, 2)?)?;
    }
    for converter in &parsed.line_commutated_converters {
        let component = component_id("line_commutated_converter", &converter.common.id)?;
        require_terminal_node(&component, &converter_dc_terminal(&converter.common, 1)?)?;
        require_terminal_node(&component, &converter_dc_terminal(&converter.common, 2)?)?;
    }
    Ok(())
}

fn converter_dc_terminal(converter: &RawAcDcConverter, side: u8) -> Result<DcTerminal> {
    Ok(DcTerminal {
        component: None,
        sequence_number: None,
        dc_node: Some(component_id(
            "dc_node",
            required_text(&converter.attrs, &format!("dcNode{side}"))?,
        )?),
        dc_topological_node: None,
        polarity: None,
        connected: Some(required_bool(
            &converter.attrs,
            &format!("dcConnected{side}"),
        )?),
        active_power_mw: optional_f64(&converter.attrs, &format!("dcP{side}"))?,
        current_a: optional_f64(&converter.attrs, &format!("dcI{side}"))?,
    })
}

fn ac_dc_converter_control_mode(converter: &RawAcDcConverter) -> Result<AcDcConverterControlMode> {
    let mode = match required_text(&converter.attrs, "controlMode")? {
        "P_PCC" => AcDcConverterControlMode::ActivePowerAtPcc,
        "V_DC" => AcDcConverterControlMode::DcVoltage,
        "P_PCC_DROOP" => AcDcConverterControlMode::ActivePowerAtPccAndDcVoltageDroopCurve,
        other => {
            return Err(format_error(format!(
                "AC/DC converter `{}` has unknown controlMode `{other}`",
                converter.id
            )));
        }
    };
    match mode {
        AcDcConverterControlMode::ActivePowerAtPcc if !converter.attrs.contains_key("targetP") => {
            return Err(format_error(format!(
                "AC/DC converter `{}` uses P_PCC control without targetP",
                converter.id
            )));
        }
        AcDcConverterControlMode::DcVoltage if !converter.attrs.contains_key("targetVdc") => {
            return Err(format_error(format!(
                "AC/DC converter `{}` uses V_DC control without targetVdc",
                converter.id
            )));
        }
        _ => {}
    }
    Ok(mode)
}

fn validate_ac_dc_converter(converter: &RawAcDcConverter) -> Result<()> {
    for (name, value) in [
        ("idleLoss", required_f64(&converter.attrs, "idleLoss")?),
        (
            "switchingLoss",
            required_f64(&converter.attrs, "switchingLoss")?,
        ),
        (
            "resistiveLoss",
            required_f64(&converter.attrs, "resistiveLoss")?,
        ),
    ] {
        if value < 0.0 {
            return Err(format_error(format!(
                "AC/DC converter `{}` has negative {name}",
                converter.id
            )));
        }
    }
    ac_dc_converter_control_mode(converter)?;
    if converter.pcc_terminal.is_none() {
        return Err(format_error(format!(
            "AC/DC converter `{}` has no pccTerminal",
            converter.id
        )));
    }
    if converter
        .droop_curve
        .as_ref()
        .is_some_and(|curve| curve.segments.is_empty())
    {
        return Err(format_error(format!(
            "AC/DC converter `{}` has an empty droopCurve",
            converter.id
        )));
    }
    if converter.droop_curve.as_ref().is_some_and(|curve| {
        curve
            .segments
            .iter()
            .any(|segment| segment.minimum_voltage_kv > segment.maximum_voltage_kv)
    }) {
        return Err(format_error(format!(
            "AC/DC converter `{}` has a droop segment with minV greater than maxV",
            converter.id
        )));
    }
    Ok(())
}

fn ac_dc_converter_terminals(
    converter: &RawAcDcConverter,
    component_type: &str,
    buses: &BusBuilder<'_>,
    voltage_levels: &HashMap<&str, &RawVoltageLevel>,
) -> Result<Vec<Terminal>> {
    if !voltage_levels.contains_key(converter.voltage_level.as_str()) {
        return Err(format_error(format!(
            "AC/DC converter `{}` references missing voltage level `{}`",
            converter.id, converter.voltage_level
        )));
    }
    let component = component_id(component_type, &converter.id)?;
    let mut terminals = Vec::with_capacity(2);
    for side in 1..=2 {
        let present = terminal_text(&converter.attrs, "bus", side).is_some()
            || terminal_text(&converter.attrs, "connectableBus", side).is_some()
            || terminal_i32(&converter.attrs, "node", side)?.is_some();
        if !present {
            if side == 1 {
                return Err(format_error(format!(
                    "AC/DC converter `{}` has no AC terminal 1",
                    converter.id
                )));
            }
            continue;
        }
        let connection = buses.terminal_bus(&converter.voltage_level, &converter.attrs, side)?;
        terminals.push(Terminal {
            component: None,
            equipment: component.clone(),
            terminal: side,
            voltage_level: component_id("voltage_level", &converter.voltage_level)?,
            bus: connection.bus,
            connectable_bus: connection.connectable_bus,
            node: connection.node,
            connected: connection.connected,
            active_power_mw: terminal_f64(&converter.attrs, "p", side)?,
            reactive_power_mvar: terminal_f64(&converter.attrs, "q", side)?,
        });
    }
    Ok(terminals)
}

fn map_voltage_source_converter(
    parsed: &ParsedXiidm,
    converter: &RawVoltageSourceConverter,
) -> Result<VoltageSourceConverter> {
    validate_ac_dc_converter(&converter.common)?;
    let reactive_limits = converter.reactive_limits.clone().ok_or_else(|| {
        format_error(format!(
            "voltageSourceConverter `{}` has no reactive limits",
            converter.common.id
        ))
    })?;
    match &reactive_limits {
        ReactiveLimits::MinMax(limits)
            if limits.minimum_reactive_power_mvar > limits.maximum_reactive_power_mvar =>
        {
            return Err(format_error(format!(
                "voltageSourceConverter `{}` has minQ greater than maxQ",
                converter.common.id
            )));
        }
        ReactiveLimits::CapabilityCurve(curve) if curve.points.len() < 2 => {
            return Err(format_error(format!(
                "voltageSourceConverter `{}` reactiveCapabilityCurve has fewer than two points",
                converter.common.id
            )));
        }
        ReactiveLimits::CapabilityCurve(curve)
            if curve.points.iter().any(|point| {
                point.minimum_reactive_power_mvar > point.maximum_reactive_power_mvar
            }) =>
        {
            return Err(format_error(format!(
                "voltageSourceConverter `{}` reactiveCapabilityCurve has minQ greater than maxQ",
                converter.common.id
            )));
        }
        _ => {}
    }
    let voltage_regulator_on = required_bool(&converter.common.attrs, "voltageRegulatorOn")?;
    let voltage_setpoint_kv = optional_f64(&converter.common.attrs, "voltageSetpoint")?;
    let reactive_power_setpoint_mvar =
        optional_f64(&converter.common.attrs, "reactivePowerSetpoint")?;
    if voltage_regulator_on && voltage_setpoint_kv.is_none() {
        return Err(format_error(format!(
            "voltageSourceConverter `{}` regulates voltage without voltageSetpoint",
            converter.common.id
        )));
    }
    if !voltage_regulator_on && reactive_power_setpoint_mvar.is_none() {
        return Err(format_error(format!(
            "voltageSourceConverter `{}` regulates reactive power without reactivePowerSetpoint",
            converter.common.id
        )));
    }
    Ok(VoltageSourceConverter {
        component: component_id("voltage_source_converter", &converter.common.id)?,
        dc_converter_unit: None,
        dc_terminal1: converter_dc_terminal(&converter.common, 1)?,
        dc_terminal2: converter_dc_terminal(&converter.common, 2)?,
        base_apparent_power_mva: None,
        minimum_active_power_mw: None,
        maximum_active_power_mw: None,
        minimum_dc_voltage_kv: None,
        maximum_dc_voltage_kv: None,
        rated_dc_voltage_kv: None,
        valve_u0_kv: None,
        number_of_valves: None,
        idle_loss_mw: Some(required_f64(&converter.common.attrs, "idleLoss")?),
        switching_loss_mw_per_ampere: Some(required_f64(&converter.common.attrs, "switchingLoss")?),
        resistive_loss_ohm: Some(required_f64(&converter.common.attrs, "resistiveLoss")?),
        control_mode: Some(ac_dc_converter_control_mode(&converter.common)?),
        active_power_at_pcc_mw: None,
        reactive_power_at_pcc_mvar: None,
        target_active_power_mw: optional_f64(&converter.common.attrs, "targetP")?,
        target_dc_voltage_kv: optional_f64(&converter.common.attrs, "targetVdc")?,
        pcc_terminal: Some(resolve_terminal_reference(
            parsed,
            converter
                .common
                .pcc_terminal
                .as_ref()
                .expect("validated pccTerminal"),
        )?),
        droop_curve: converter.common.droop_curve.clone(),
        droop: None,
        droop_compensation: None,
        q_share: None,
        maximum_modulation_index: None,
        maximum_valve_current_a: None,
        voltage_regulator_on: Some(voltage_regulator_on),
        voltage_setpoint_kv,
        reactive_power_setpoint_mvar,
        reactive_limits: Some(reactive_limits),
        pole_loss_active_power_mw: None,
        dc_current_a: None,
        ac_voltage_kv: None,
        dc_voltage_kv: None,
        delta_degrees: None,
        uf_kv: None,
        uv_kv: None,
    })
}

fn map_line_commutated_converter(
    parsed: &ParsedXiidm,
    converter: &RawLineCommutatedConverter,
) -> Result<LineCommutatedConverter> {
    validate_ac_dc_converter(&converter.common)?;
    let reactive_model = match required_text(&converter.common.attrs, "reactiveModel")? {
        "FIXED_POWER_FACTOR" => LineCommutatedConverterReactiveModel::FixedPowerFactor,
        "CALCULATED_POWER_FACTOR" => LineCommutatedConverterReactiveModel::CalculatedPowerFactor,
        other => {
            return Err(format_error(format!(
                "lineCommutatedConverter `{}` has unknown reactiveModel `{other}`",
                converter.common.id
            )));
        }
    };
    let power_factor = required_f64(&converter.common.attrs, "powerFactor")?;
    if !(0.0..=1.0).contains(&power_factor) {
        return Err(format_error(format!(
            "lineCommutatedConverter `{}` has powerFactor outside [0, 1]",
            converter.common.id
        )));
    }
    Ok(LineCommutatedConverter {
        component: component_id("line_commutated_converter", &converter.common.id)?,
        dc_converter_unit: None,
        dc_terminal1: converter_dc_terminal(&converter.common, 1)?,
        dc_terminal2: converter_dc_terminal(&converter.common, 2)?,
        base_apparent_power_mva: None,
        minimum_active_power_mw: None,
        maximum_active_power_mw: None,
        minimum_dc_voltage_kv: None,
        maximum_dc_voltage_kv: None,
        rated_dc_voltage_kv: None,
        valve_u0_kv: None,
        number_of_valves: None,
        idle_loss_mw: Some(required_f64(&converter.common.attrs, "idleLoss")?),
        switching_loss_mw_per_ampere: Some(required_f64(&converter.common.attrs, "switchingLoss")?),
        resistive_loss_ohm: Some(required_f64(&converter.common.attrs, "resistiveLoss")?),
        control_mode: Some(ac_dc_converter_control_mode(&converter.common)?),
        active_power_at_pcc_mw: None,
        reactive_power_at_pcc_mvar: None,
        target_active_power_mw: optional_f64(&converter.common.attrs, "targetP")?,
        target_dc_voltage_kv: optional_f64(&converter.common.attrs, "targetVdc")?,
        pcc_terminal: Some(resolve_terminal_reference(
            parsed,
            converter
                .common
                .pcc_terminal
                .as_ref()
                .expect("validated pccTerminal"),
        )?),
        droop_curve: converter.common.droop_curve.clone(),
        reactive_model: Some(reactive_model),
        power_factor: Some(power_factor),
        operating_mode: None,
        rated_dc_current_a: None,
        minimum_alpha_degrees: None,
        maximum_alpha_degrees: None,
        minimum_gamma_degrees: None,
        maximum_gamma_degrees: None,
        target_alpha_degrees: None,
        target_gamma_degrees: None,
        target_dc_current_a: None,
        pole_loss_active_power_mw: None,
        dc_current_a: None,
        ac_voltage_kv: None,
        dc_voltage_kv: None,
        alpha_degrees: None,
        gamma_degrees: None,
    })
}

fn read_line(
    equipment: &RawEquipment,
    from: BusId,
    to: BusId,
    nominal_v1: f64,
    nominal_v2: f64,
) -> Result<Branch> {
    read_line_attributes(&equipment.attrs, from, to, nominal_v1, nominal_v2)
}

fn read_line_attributes(
    attrs: &Attrs,
    from: BusId,
    to: BusId,
    nominal_v1: f64,
    nominal_v2: f64,
) -> Result<Branch> {
    let r = required_f64(attrs, "r")?;
    let x = required_f64(attrs, "x")?;
    let zbase = powerio_core::electrical::calc_branch_impedance_base(
        nominal_v1,
        nominal_v2,
        DEFAULT_BASE_MVA,
    )
    .unwrap_or(f64::NAN);
    let mut branch = Branch::new(from, to, r / zbase, x / zbase);
    let denominator = r * r + x * x;
    let y_real = if denominator == 0.0 {
        0.0
    } else {
        r / denominator
    };
    let y_imag = if denominator == 0.0 {
        0.0
    } else {
        -x / denominator
    };
    let convert = |shunt: f64, at: f64, other: f64, transmission: f64| {
        (shunt * at * at + (at - other) * at * transmission) / DEFAULT_BASE_MVA
    };
    branch.charging = Some(BranchCharging::new(
        convert(
            optional_f64(attrs, "g1")?.unwrap_or(0.0),
            nominal_v1,
            nominal_v2,
            y_real,
        ),
        convert(
            optional_f64(attrs, "b1")?.unwrap_or(0.0),
            nominal_v1,
            nominal_v2,
            y_imag,
        ),
        convert(
            optional_f64(attrs, "g2")?.unwrap_or(0.0),
            nominal_v2,
            nominal_v1,
            y_real,
        ),
        convert(
            optional_f64(attrs, "b2")?.unwrap_or(0.0),
            nominal_v2,
            nominal_v1,
            y_imag,
        ),
    ));
    branch.b = branch.charging.expect("assigned").calc_total_b();
    branch.solution = branch_solution(attrs)?;
    Ok(branch)
}

fn read_transformer(
    equipment: &RawEquipment,
    from: BusId,
    to: BusId,
    nominal_v1: f64,
    nominal_v2: f64,
    diagnostics: &mut Diagnostics,
) -> Result<Branch> {
    let rated_u1 = required_f64(&equipment.attrs, "ratedU1")?;
    let rated_u2 = required_f64(&equipment.attrs, "ratedU2")?;
    if (rated_u2 - nominal_v2).abs() > f64::EPSILON {
        diagnostics.push(
            &codes::READ_XIIDM_FIELD_UNMAPPED,
            format!(
                "XIIDM two winding transformer `{}` has ratedU1={rated_u1} kV and ratedU2={rated_u2} kV while terminal 2 has nominal voltage {nominal_v2} kV; fresh XIIDM output preserves the ratio but normalizes ratedU2 to the terminal voltage level",
                equipment.id
            ),
        );
    }
    let mut r = required_f64(&equipment.attrs, "r")?;
    let mut x = required_f64(&equipment.attrs, "x")?;
    let mut g = optional_f64(&equipment.attrs, "g")?.unwrap_or(0.0);
    let mut b = optional_f64(&equipment.attrs, "b")?.unwrap_or(0.0);
    let mut rho = (rated_u2 / nominal_v2) / (rated_u1 / nominal_v1);
    let mut alpha = 0.0;
    for (name, kind, tap) in [
        ("ratio", TapKind::Ratio, equipment.ratio_tap.as_ref()),
        ("phase", TapKind::Phase, equipment.phase_tap.as_ref()),
    ] {
        if let Some(tap) = tap {
            if let Some(step) = tap.calculation_step(kind) {
                rho *= step.rho;
                r *= 1.0 + step.r_percent / 100.0;
                x *= 1.0 + step.x_percent / 100.0;
                g *= 1.0 + step.g_percent / 100.0;
                b *= 1.0 + step.b_percent / 100.0;
                if name == "phase" {
                    alpha = step.alpha;
                }
            } else {
                diagnostics.push(
                    &codes::READ_XIIDM_FIELD_UNMAPPED,
                    format!(
                        "transformer `{}` {name} tap position is outside its step table",
                        equipment.id
                    ),
                );
            }
        }
    }
    if rho == 0.0 {
        return Err(format_error(format!(
            "transformer `{}` has zero effective voltage ratio",
            equipment.id
        )));
    }
    let zbase = powerio_core::electrical::calc_impedance_base(nominal_v2, DEFAULT_BASE_MVA)
        .unwrap_or(f64::NAN);
    let mut branch = Branch::new(from, to, r / zbase, x / zbase);
    branch.tap = 1.0 / rho;
    branch.shift = -alpha;
    branch.b = b * zbase;
    branch.charging = Some(BranchCharging::new(g * zbase, branch.b, 0.0, 0.0));
    branch.solution = branch_solution(&equipment.attrs)?;
    Ok(branch)
}

#[derive(Default)]
struct LoadingLimitProjection {
    permanent: Option<f64>,
    temporary: Vec<(i32, String, f64)>,
}

fn selected_operational_limits_groups(
    equipment: &RawEquipment,
    side: u8,
) -> Result<Vec<&RawOperationalLimitsGroup>> {
    let selected = selected_operational_limit_group_ids(equipment, side)?;
    let selected = (!selected.is_empty()).then(|| selected.into_iter().collect::<HashSet<_>>());
    let candidates = equipment
        .operational_limits
        .iter()
        .filter(|group| group.side == side);
    Ok(selected.map_or_else(Vec::new, |selected| {
        candidates
            .filter(|group| selected.contains(group.id.as_str()))
            .collect()
    }))
}

fn selected_operational_limit_group_ids(equipment: &RawEquipment, side: u8) -> Result<Vec<String>> {
    let (plural_key, singular_key) = if equipment.kind == EquipmentKind::BoundaryLine && side == 1 {
        (
            "selectedOperationalLimitsGroupIds".to_owned(),
            "selectedOperationalLimitsGroupId".to_owned(),
        )
    } else {
        (
            format!("selectedOperationalLimitsGroupIds{side}"),
            format!("selectedOperationalLimitsGroupId{side}"),
        )
    };
    if let Some(value) = equipment.attrs.get(&plural_key) {
        return parse_operational_limits_group_ids(value);
    }
    if let Some(value) = equipment.attrs.get(&singular_key) {
        return Ok(vec![value.clone()]);
    }
    // Limits stated directly on the equipment are the selected limits of
    // their side.
    Ok(equipment
        .operational_limits
        .iter()
        .filter(|group| group.implicit && group.side == side)
        .map(|group| group.id.clone())
        .collect())
}

fn parse_operational_limits_group_ids(value: &str) -> Result<Vec<String>> {
    let mut values = Vec::new();
    let mut current = String::new();
    let mut characters = value.chars().peekable();
    let mut quoted = false;
    let mut at_field_start = true;
    while let Some(character) = characters.next() {
        if quoted {
            if character == '"' {
                if characters.peek() == Some(&'"') {
                    characters.next();
                    current.push('"');
                } else {
                    quoted = false;
                }
            } else {
                current.push(character);
            }
            continue;
        }
        match character {
            ',' => {
                values.push(std::mem::take(&mut current));
                at_field_start = true;
            }
            '"' if at_field_start => {
                quoted = true;
                at_field_start = false;
            }
            '"' => {
                return Err(format_error(
                    "selected operational limits group list contains an unexpected quote",
                ));
            }
            _ => {
                current.push(character);
                at_field_start = false;
            }
        }
    }
    if quoted {
        return Err(format_error(
            "selected operational limits group list contains an unclosed quote",
        ));
    }
    values.push(current);
    Ok(values)
}

fn validate_selected_operational_limits_groups(equipment: &RawEquipment, side: u8) -> Result<()> {
    for selected in selected_operational_limit_group_ids(equipment, side)? {
        if !equipment
            .operational_limits
            .iter()
            .any(|group| group.side == side && group.id == selected)
        {
            return Err(format_error(format!(
                "equipment `{}` selects missing operational limits group `{selected}` on side {side}",
                equipment.id
            )));
        }
    }
    Ok(())
}

fn calc_loading_limit_projection(
    equipment: &RawEquipment,
    side: u8,
    select: impl Fn(&RawOperationalLimitsGroup) -> Option<&RawLoadingLimits>,
) -> Result<LoadingLimitProjection> {
    validate_selected_operational_limits_groups(equipment, side)?;
    let groups = selected_operational_limits_groups(equipment, side)?;
    let mut permanent = Vec::new();
    let mut temporary = BTreeMap::<i32, (String, f64)>::new();
    for group in groups {
        let Some(limits) = select(group) else {
            continue;
        };
        if let Some(value) = limits.permanent_limit {
            if value < 0.0 {
                return Err(format_error(format!(
                    "equipment `{}` has a negative permanent loading limit",
                    equipment.id
                )));
            }
            permanent.push(value);
        }
        for limit in &limits.temporary_limits {
            let duration = limit.acceptable_duration.unwrap_or(i32::MAX);
            if duration < 0 {
                return Err(format_error(format!(
                    "equipment `{}` temporary limit `{}` has a negative acceptableDuration",
                    equipment.id, limit.name
                )));
            }
            let Some(value) = limit.value else {
                continue;
            };
            if value < 0.0 {
                return Err(format_error(format!(
                    "equipment `{}` temporary limit `{}` has a negative value",
                    equipment.id, limit.name
                )));
            }
            temporary
                .entry(duration)
                .and_modify(|(_, existing)| *existing = existing.min(value))
                .or_insert_with(|| (limit.name.clone(), value));
        }
    }
    let mut temporary = temporary
        .into_iter()
        .map(|(duration, (name, value))| (duration, name, value))
        .collect::<Vec<_>>();
    temporary.sort_by_key(|(duration, _, _)| std::cmp::Reverse(*duration));
    Ok(LoadingLimitProjection {
        permanent: permanent.into_iter().reduce(f64::min),
        temporary,
    })
}

fn combined_temporary_limits(projections: &[LoadingLimitProjection]) -> Vec<(i32, f64)> {
    let mut by_duration = BTreeMap::<i32, f64>::new();
    for (duration, _, value) in projections
        .iter()
        .flat_map(|projection| projection.temporary.iter())
    {
        by_duration
            .entry(*duration)
            .and_modify(|existing| *existing = existing.min(*value))
            .or_insert(*value);
    }
    let mut limits = by_duration.into_iter().collect::<Vec<_>>();
    limits.sort_by_key(|(duration, _)| std::cmp::Reverse(*duration));
    limits
}

fn apply_branch_operational_limits(
    equipment: &RawEquipment,
    branch: &mut Branch,
    diagnostics: &mut Diagnostics,
) -> Result<()> {
    let mut apparent_by_side = Vec::new();
    let mut current_by_side = Vec::new();
    let mut named_apparent_ratings = BTreeMap::<String, f64>::new();
    for side in 1..=2 {
        let apparent =
            calc_loading_limit_projection(equipment, side, |group| group.apparent_power.as_ref())?;
        let current =
            calc_loading_limit_projection(equipment, side, |group| group.current.as_ref())?;
        if apparent.permanent.is_some() || !apparent.temporary.is_empty() {
            apparent_by_side.push(apparent);
        }
        if current.permanent.is_some() || !current.temporary.is_empty() {
            current_by_side.push(current);
        }
        if selected_operational_limits_groups(equipment, side)?
            .iter()
            .any(|group| group.active_power.is_some())
        {
            diagnostics.push(
                &codes::READ_XIIDM_FIELD_UNMAPPED,
                format!(
                    "branch `{}` side {side} active power limits have no source neutral branch field",
                    equipment.id
                ),
            );
        }
        add_unselected_apparent_ratings(equipment, side, &mut named_apparent_ratings)?;
    }
    for (name, value) in named_apparent_ratings {
        branch.rating_sets.push(BranchRatingSet::new(
            name,
            crate::thermal_limit::finite(value)?,
        ));
    }
    branch.rate_a = crate::thermal_limit::from_option(
        apparent_by_side
            .iter()
            .filter_map(|limits| limits.permanent)
            .reduce(f64::min),
    )?;
    let apparent_temporary = combined_temporary_limits(&apparent_by_side);
    branch.rate_b =
        crate::thermal_limit::from_option(apparent_temporary.first().map(|(_, value)| *value))?;
    branch.rate_c =
        crate::thermal_limit::from_option(apparent_temporary.get(1).map(|(_, value)| *value))?;

    if !current_by_side.is_empty() {
        let permanent = current_by_side
            .iter()
            .filter_map(|limits| limits.permanent)
            .filter(|value| *value > 0.0)
            .reduce(f64::min)
            .unwrap_or(0.0);
        let temporary = combined_temporary_limits(&current_by_side);
        branch.current_ratings = Some(BranchCurrentRatings::new(
            permanent,
            temporary.first().map_or(0.0, |(_, value)| *value),
            temporary.get(1).map_or(0.0, |(_, value)| *value),
        ));
    }
    Ok(())
}

/// The apparent power limits of the operational limit groups a terminal does
/// not select, as named MVA rating sets: a permanent limit under its name or
/// its group id, a temporary limit under its group, name, and duration.
fn add_unselected_apparent_ratings(
    equipment: &RawEquipment,
    side: u8,
    named_apparent_ratings: &mut BTreeMap<String, f64>,
) -> Result<()> {
    let selected_ids = selected_operational_limit_group_ids(equipment, side)?;
    let selected =
        (!selected_ids.is_empty()).then(|| selected_ids.into_iter().collect::<HashSet<_>>());
    for group in equipment.operational_limits.iter().filter(|group| {
        group.side == side
            && !selected
                .as_ref()
                .is_some_and(|selected| selected.contains(group.id.as_str()))
    }) {
        if let Some(limits) = &group.apparent_power {
            if let Some(value) = limits.permanent_limit {
                let name = limits
                    .permanent_name
                    .clone()
                    .unwrap_or_else(|| group.id.clone());
                named_apparent_ratings
                    .entry(name)
                    .and_modify(|existing| *existing = existing.min(value))
                    .or_insert(value);
            }
            for limit in &limits.temporary_limits {
                if let Some(value) = limit.value {
                    let name = format!(
                        "{} {} ({} s)",
                        group.id,
                        limit.name,
                        limit.acceptable_duration.unwrap_or(i32::MAX)
                    );
                    named_apparent_ratings
                        .entry(name)
                        .and_modify(|existing| *existing = existing.min(value))
                        .or_insert(value);
                }
            }
        }
    }
    Ok(())
}

/// The star point voltage a three winding transformer states as the
/// properties `v` (kV) and `angle` (degrees), as PowSybl's PSS/E importer
/// states `VMSTAR` and `ANSTAR` (psse-converter `TransformerConverter.create`
/// for three windings). Both must be finite numbers.
fn star_voltage_properties(metadata: &ComponentMetadata) -> Option<(f64, f64)> {
    let value = |name: &str| {
        metadata
            .properties
            .get(name)?
            .trim()
            .parse::<f64>()
            .ok()
            .filter(|value| value.is_finite())
    };
    Some((value("v")?, value("angle")?))
}

fn read_three_winding_transformer(
    equipment: &RawEquipment,
    terminals: &[(BusId, Terminal)],
    voltage_levels: &HashMap<&str, &RawVoltageLevel>,
    diagnostics: &mut Diagnostics,
) -> Result<Transformer3W> {
    let rated_u0 = required_f64(&equipment.attrs, "ratedU0")?;
    if rated_u0 <= 0.0 {
        return Err(format_error(format!(
            "three winding transformer `{}` has nonpositive ratedU0",
            equipment.id
        )));
    }
    let zbase = powerio_core::electrical::calc_impedance_base(rated_u0, DEFAULT_BASE_MVA)
        .unwrap_or(f64::NAN);
    let mut star_r = [0.0; 3];
    let mut star_x = [0.0; 3];
    let mut star_g = [0.0; 3];
    let mut star_b = [0.0; 3];
    let mut rated_u = [0.0; 3];
    let mut windings = std::array::from_fn(|side| Winding::new(terminals[side].0));
    let mut winding_rating_sets: [Vec<BranchRatingSet>; 3] = Default::default();
    for side in 0..3 {
        let suffix = side + 1;
        star_r[side] = required_f64(&equipment.attrs, &format!("r{suffix}"))?;
        star_x[side] = required_f64(&equipment.attrs, &format!("x{suffix}"))?;
        star_g[side] = optional_f64(&equipment.attrs, &format!("g{suffix}"))?.unwrap_or(0.0);
        star_b[side] = optional_f64(&equipment.attrs, &format!("b{suffix}"))?.unwrap_or(0.0);
        let winding_rated_u = required_f64(&equipment.attrs, &format!("ratedU{suffix}"))?;
        rated_u[side] = winding_rated_u;
        let level = voltage_levels[terminals[side].1.voltage_level.local_id()];
        let mut rho = 1.0;
        let mut alpha = 0.0;
        for (kind, tap) in [
            (TapKind::Ratio, equipment.winding_ratio_taps[side].as_ref()),
            (TapKind::Phase, equipment.winding_phase_taps[side].as_ref()),
        ] {
            if let Some(tap) = tap {
                if let Some(step) = tap.calculation_step(kind) {
                    rho *= step.rho;
                    star_r[side] *= 1.0 + step.r_percent / 100.0;
                    star_x[side] *= 1.0 + step.x_percent / 100.0;
                    star_g[side] *= 1.0 + step.g_percent / 100.0;
                    star_b[side] *= 1.0 + step.b_percent / 100.0;
                    if kind == TapKind::Phase {
                        alpha = step.alpha;
                    }
                } else {
                    diagnostics.push(
                        &codes::READ_XIIDM_FIELD_UNMAPPED,
                        format!(
                            "three winding transformer `{}` winding {suffix} tap position is outside its step table",
                            equipment.id
                        ),
                    );
                }
            }
        }
        windings[side].tap = winding_rated_u / (level.nominal_v * rho);
        windings[side].shift = -alpha;
        windings[side].nominal_kv = winding_rated_u;
        let apparent = calc_loading_limit_projection(equipment, suffix as u8, |group| {
            group.apparent_power.as_ref()
        })?;
        let states_apparent = apparent.permanent.is_some() || !apparent.temporary.is_empty();
        // A leg that states current limits and no apparent power limits is
        // rated in MVA at its terminal's nominal voltage, as PowSybl's PSS/E
        // exporter rates it (psse-converter `TransformerConverter.createRates(Leg)`
        // through `AbstractConverter.convertToMva`). The selected groups stay
        // in the detailed connectivity, so XIIDM output restates the amperes.
        let (ratings, factor) = if states_apparent {
            (apparent, 1.0)
        } else {
            let current = calc_loading_limit_projection(equipment, suffix as u8, |group| {
                group.current.as_ref()
            })?;
            let factor = super::powsybl_psse::current_limit_mva(1.0, level.nominal_v);
            (current, factor)
        };
        let stated = |value: Option<f64>| {
            crate::thermal_limit::scaled(crate::thermal_limit::from_option(value)?, factor)
        };
        windings[side].rate_a = stated(ratings.permanent)?;
        windings[side].rate_b = stated(ratings.temporary.first().map(|(_, _, value)| *value))?;
        windings[side].rate_c = stated(ratings.temporary.get(1).map(|(_, _, value)| *value))?;
        // Unselected groups are the winding's further rating sets, as they
        // are a branch's.
        let mut named = BTreeMap::new();
        add_unselected_apparent_ratings(equipment, suffix as u8, &mut named)?;
        winding_rating_sets[side] = named
            .into_iter()
            .map(|(name, value)| {
                Ok(BranchRatingSet::new(
                    name,
                    crate::thermal_limit::finite(value)?,
                ))
            })
            .collect::<Result<_>>()?;
        let selected = selected_operational_limits_groups(equipment, suffix as u8)?;
        let unmapped_current =
            states_apparent && selected.iter().any(|group| group.current.is_some());
        if unmapped_current || selected.iter().any(|group| group.active_power.is_some()) {
            diagnostics.push(
                &codes::READ_XIIDM_FIELD_UNMAPPED,
                format!(
                    "three winding transformer `{}` winding {suffix} current or active power limits have no Transformer3W field",
                    equipment.id
                ),
            );
        }
    }
    let pair = |first: usize, second: usize| {
        Impedance::new(
            (star_r[first] + star_r[second]) / zbase,
            (star_x[first] + star_x[second]) / zbase,
            DEFAULT_BASE_MVA,
        )
    };
    let connected = terminals
        .iter()
        .filter(|(_, terminal)| terminal.connected)
        .count();
    // Two connected legs keep the transformer in service with the third
    // winding out, as PSS/E `STAT` 2, 3, and 4 state it (psse-converter
    // `TransformerConverter.getStatus` for three windings); one connected
    // leg is out of service, as `STAT` 0.
    if connected == 1 {
        diagnostics.push(
            &codes::READ_XIIDM_FIELD_UNMAPPED,
            format!(
                "three winding transformer `{}` has {connected} connected terminals; its calculation record is out of service while detailed terminals retain each connection",
                equipment.id
            ),
        );
    }
    // `ratedU0` is the voltage base the leg impedances are stated on and has
    // no electrical meaning once they are per unit. Fresh output derives it
    // from winding one, so only a differing source base is retained, and the
    // writer restates the legs on it.
    let mut extras = BTreeMap::new();
    if (rated_u0 - rated_u[0]).abs() > f64::EPSILON {
        extras.insert(
            XIIDM_RATED_U0_EXTRA.to_string(),
            serde_json::Value::from(rated_u0),
        );
    }
    if star_g[1] != 0.0 || star_g[2] != 0.0 || star_b[1] != 0.0 || star_b[2] != 0.0 {
        diagnostics.push(
            &codes::READ_XIIDM_FIELD_UNMAPPED,
            format!(
                "three winding transformer `{}` leg shunt admittances were combined at the star point",
                equipment.id
            ),
        );
    }
    let mut transformer = Transformer3W {
        windings,
        z: [pair(0, 1), pair(1, 2), pair(2, 0)],
        star_vm: 1.0,
        star_va: 0.0,
        mag_g: star_g.iter().sum::<f64>() * zbase,
        mag_b: star_b.iter().sum::<f64>() * zbase,
        magnetizing_connection: crate::network::MagnetizingConnection::StarPoint,
        in_service: connected >= 2,
        name: equipment.attrs.get("name").cloned(),
        uid: Some(equipment.id.clone()),
        extras,
    };
    if connected == 2 {
        transformer.set_winding_in_service(std::array::from_fn(|side| terminals[side].1.connected));
    }
    for (side, rating_sets) in winding_rating_sets.into_iter().enumerate() {
        if !rating_sets.is_empty() {
            transformer.set_winding_rating_sets(side, rating_sets);
        }
    }
    Ok(transformer)
}

fn read_hvdc_line(
    line: &RawHvdcLine,
    converters: &HashMap<&str, (BusId, bool, &RawEquipment)>,
    voltage_levels: &HashMap<&str, &RawVoltageLevel>,
    parsed: &ParsedXiidm,
    diagnostics: &mut Diagnostics,
) -> Result<Hvdc> {
    let first_id = required_text(&line.attrs, "converterStation1")?;
    let second_id = required_text(&line.attrs, "converterStation2")?;
    let first = converters.get(first_id).ok_or_else(|| {
        format_error(format!(
            "HVDC line `{}` references missing converter station `{first_id}`",
            line.id
        ))
    })?;
    let second = converters.get(second_id).ok_or_else(|| {
        format_error(format!(
            "HVDC line `{}` references missing converter station `{second_id}`",
            line.id
        ))
    })?;
    let mode = required_text(&line.attrs, "convertersMode")?;
    let (from, to) = match mode {
        "SIDE_1_RECTIFIER_SIDE_2_INVERTER" => (first, second),
        "SIDE_1_INVERTER_SIDE_2_RECTIFIER" => (second, first),
        other => {
            return Err(format_error(format!(
                "HVDC line `{}` has unknown convertersMode `{other}`",
                line.id
            )));
        }
    };
    let setpoint = if let Some(value) = optional_f64(&line.attrs, "activePowerSetpoint")? {
        value
    } else if parsed.namespace.is_some_and(XiidmNamespace::is_equipment) {
        diagnostics.push(
            &codes::READ_XIIDM_VALUE_DEFAULTED,
            format!(
                "XIIDM equipment-mode HVDC line `{}` has no `activePowerSetpoint`; the balanced calculation view uses 0",
                line.id
            ),
        );
        0.0
    } else {
        return Err(format_error(format!(
            "HVDC line `{}` is missing required numeric attribute `activePowerSetpoint`",
            line.id
        )));
    };
    let max_p = required_f64(&line.attrs, "maxP")?;
    let nominal_v = required_f64(&line.attrs, "nominalV")?;
    let resistance = required_f64(&line.attrs, "r")?;
    if setpoint < 0.0 || max_p < 0.0 || nominal_v <= 0.0 || resistance < 0.0 {
        return Err(format_error(format!(
            "HVDC line `{}` has a negative power/resistance or nonpositive nominal voltage",
            line.id
        )));
    }
    let loss_factor = |equipment: &RawEquipment| required_f64(&equipment.attrs, "lossFactor");
    let loss1 = (loss_factor(from.2)? + loss_factor(to.2)?) / 100.0;
    let current_ka = setpoint / nominal_v;
    let loss0 = resistance * current_ka * current_ka;
    if resistance != 0.0 && (max_p - setpoint).abs() > f64::EPSILON {
        diagnostics.push(
            &codes::READ_XIIDM_FIELD_UNMAPPED,
            format!(
                "HVDC line `{}` resistance is retained for XIIDM emission; its typed affine loss matches I²R loss at the active power setpoint only",
                line.id
            ),
        );
    }
    let level = |equipment: &RawEquipment| -> Result<&RawVoltageLevel> {
        let id = equipment
            .voltage_level
            .as_deref()
            .ok_or_else(|| format_error("converter station has no voltage level"))?;
        voltage_levels.get(id).copied().ok_or_else(|| {
            format_error(format!(
                "converter station references missing voltage level `{id}`"
            ))
        })
    };
    let converter_voltage = |equipment: &RawEquipment| -> Result<f64> {
        Ok(
            optional_f64(&equipment.attrs, "voltageSetpoint")?.map_or(1.0, |value| {
                value / level(equipment).expect("checked voltage level").nominal_v
            }),
        )
    };
    // `Hvdc::qf` and `qt` are injected into the bus. A terminal `q` is the
    // flow from the bus into the station, and a `reactivePowerSetpoint` is
    // already an injection (#700).
    let converter_q = |equipment: &RawEquipment| -> Result<(f64, f64, f64)> {
        let q = optional_f64(&equipment.attrs, "q")?
            .map(|terminal| -terminal)
            .or(optional_f64(&equipment.attrs, "reactivePowerSetpoint")?)
            .unwrap_or(0.0);
        let (qmin, qmax) = equipment
            .reactive_limits
            .as_ref()
            .map(|limits| {
                reactive_limits_at_active_power(
                    &format!("converter station `{}`", equipment.id),
                    limits,
                    optional_f64(&equipment.attrs, "p")?.unwrap_or(0.0),
                )
            })
            .transpose()?
            .unwrap_or((q, q));
        Ok((q, qmin, qmax))
    };
    let (qf, qminf, qmaxf) = converter_q(from.2)?;
    let (qt, qmint, qmaxt) = converter_q(to.2)?;
    let mut hvdc = Hvdc::new(from.0, to.0);
    hvdc.uid = Some(line.id.clone());
    hvdc.in_service = from.1 && to.1;
    hvdc.pf = setpoint;
    hvdc.pt = Hvdc::calc_delivered_power(setpoint, loss0, loss1);
    hvdc.qf = qf;
    hvdc.qt = qt;
    hvdc.vf = converter_voltage(from.2)?;
    hvdc.vt = converter_voltage(to.2)?;
    hvdc.pmin = 0.0;
    hvdc.pmax = max_p;
    hvdc.qminf = qminf;
    hvdc.qmaxf = qmaxf;
    hvdc.qmint = qmint;
    hvdc.qmaxt = qmaxt;
    hvdc.loss0 = loss0;
    hvdc.loss1 = loss1;
    hvdc.resistance_ohm = Some(resistance);
    hvdc.nominal_voltage_kv = Some(nominal_v);
    hvdc.converters_mode = Some(match mode {
        "SIDE_1_RECTIFIER_SIDE_2_INVERTER" => HvdcConvertersMode::Side1RectifierSide2Inverter,
        "SIDE_1_INVERTER_SIDE_2_RECTIFIER" => HvdcConvertersMode::Side1InverterSide2Rectifier,
        _ => unreachable!("mode was checked above"),
    });
    hvdc.converter1 = Some(read_hvdc_converter(first.2, parsed)?);
    hvdc.converter2 = Some(read_hvdc_converter(second.2, parsed)?);
    Ok(hvdc)
}

fn read_hvdc_converter(equipment: &RawEquipment, parsed: &ParsedXiidm) -> Result<HvdcConverter> {
    let kind = match equipment.kind {
        EquipmentKind::VscConverterStation => HvdcConverterKind::Vsc,
        EquipmentKind::LccConverterStation => HvdcConverterKind::Lcc,
        _ => {
            return Err(format_error(
                "HVDC line references a non-converter equipment",
            ));
        }
    };
    Ok(HvdcConverter {
        component: component_id("hvdc_converter", &equipment.id)?,
        kind,
        loss_factor_percent: required_f64(&equipment.attrs, "lossFactor")?,
        voltage_regulator_on: (kind == HvdcConverterKind::Vsc)
            .then(|| required_bool(&equipment.attrs, "voltageRegulatorOn"))
            .transpose()?,
        voltage_setpoint_kv: optional_f64(&equipment.attrs, "voltageSetpoint")?,
        reactive_power_setpoint_mvar: optional_f64(&equipment.attrs, "reactivePowerSetpoint")?,
        power_factor: if kind == HvdcConverterKind::Lcc {
            Some(required_f64(&equipment.attrs, "powerFactor")?)
        } else {
            None
        },
        regulating_terminal: equipment
            .regulating_terminal
            .as_ref()
            .map(|reference| resolve_terminal_reference(parsed, reference))
            .transpose()?,
    })
}

fn branch_solution(attrs: &Attrs) -> Result<Option<BranchSolution>> {
    let values = [
        optional_f64(attrs, "p1")?,
        optional_f64(attrs, "q1")?,
        optional_f64(attrs, "p2")?,
        optional_f64(attrs, "q2")?,
    ];
    if values.iter().all(Option::is_none) {
        return Ok(None);
    }
    let [Some(pf), Some(qf), Some(pt), Some(qt)] = values else {
        return Ok(None);
    };
    Ok(Some(BranchSolution::new(pf, qf, pt, qt)))
}

fn map_loading_limits(raw: &RawLoadingLimits) -> Result<LoadingLimits> {
    let temporary_limits = raw
        .temporary_limits
        .iter()
        .map(|limit| {
            let duration = limit.acceptable_duration.unwrap_or(i32::MAX);
            if duration < 0 {
                return Err(format_error(format!(
                    "temporary limit `{}` has a negative acceptableDuration",
                    limit.name
                )));
            }
            let value = limit.value.unwrap_or(f64::MAX);
            if value < 0.0 {
                return Err(format_error(format!(
                    "temporary limit `{}` has a negative value",
                    limit.name
                )));
            }
            Ok(TemporaryLimit {
                name: limit.name.clone(),
                value,
                acceptable_duration_seconds: duration as u64,
                fictitious: limit.fictitious,
            })
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(LoadingLimits {
        permanent_limit: raw.permanent_limit,
        permanent_limit_name: raw.permanent_name.clone(),
        temporary_limits,
    })
}

fn map_operational_limit_groups(parsed: &ParsedXiidm) -> Result<Vec<OperationalLimitGroup>> {
    let mut result = Vec::new();
    for equipment in &parsed.equipment {
        let component = component_id(equipment.kind.component_type(), &equipment.id)?;
        for group in &equipment.operational_limits {
            let selected = selected_operational_limit_group_ids(equipment, group.side)?
                .iter()
                .any(|candidate| candidate == &group.id);
            result.push(OperationalLimitGroup {
                equipment: component.clone(),
                terminal: group.side,
                id: group.id.clone(),
                properties: group.properties.clone(),
                selected,
                current_limits: group.current.as_ref().map(map_loading_limits).transpose()?,
                active_power_limits: group
                    .active_power
                    .as_ref()
                    .map(map_loading_limits)
                    .transpose()?,
                apparent_power_limits: group
                    .apparent_power
                    .as_ref()
                    .map(map_loading_limits)
                    .transpose()?,
            });
        }
    }
    Ok(result)
}

fn map_tap_changer(
    parsed: &ParsedXiidm,
    equipment: &RawEquipment,
    raw: &TapChanger,
    winding: u8,
    kind: TapChangerKind,
) -> Result<NetworkTapChanger> {
    if raw.steps.is_empty() {
        return Err(format_error(format!(
            "transformer `{}` tap changer has no step",
            equipment.id
        )));
    }
    let steps = raw
        .steps
        .iter()
        .enumerate()
        .map(|(offset, step)| {
            let offset = i32::try_from(offset)
                .map_err(|_| format_error("tap changer has too many steps"))?;
            let position = raw
                .low_tap_position
                .checked_add(offset)
                .ok_or_else(|| format_error("tap changer step position overflows i32"))?;
            Ok(NetworkTapChangerStep {
                position,
                rho: step.rho,
                alpha_degrees: step.alpha,
                resistance_deviation_percent: step.r_percent,
                reactance_deviation_percent: step.x_percent,
                conductance_deviation_percent: step.g_percent,
                susceptance_deviation_percent: step.b_percent,
            })
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(NetworkTapChanger {
        component: None,
        transformer: component_id(equipment.kind.component_type(), &equipment.id)?,
        winding,
        kind,
        tap_position: raw.tap_position,
        solved_tap_position: raw.solved_tap_position,
        low_tap_position: raw.low_tap_position,
        neutral_tap_position: Some(raw.low_tap_position),
        normal_tap_position: raw.tap_position,
        voltage_step_increment_percent: None,
        load_tap_changing_capabilities: raw.load_tap_changing_capabilities,
        regulating: raw.regulating,
        regulation_mode: raw.regulation_mode,
        regulation_value: raw.regulation_value,
        target_deadband: raw.target_deadband,
        regulation_terminal: raw
            .regulation_terminal
            .as_ref()
            .map(|reference| resolve_terminal_reference(parsed, reference))
            .transpose()?,
        steps,
    })
}

fn map_tap_changers(parsed: &ParsedXiidm) -> Result<Vec<NetworkTapChanger>> {
    let mut result = Vec::new();
    for equipment in &parsed.equipment {
        if let Some(tap) = &equipment.ratio_tap {
            result.push(map_tap_changer(
                parsed,
                equipment,
                tap,
                1,
                TapChangerKind::Ratio,
            )?);
        }
        if let Some(tap) = &equipment.phase_tap {
            result.push(map_tap_changer(
                parsed,
                equipment,
                tap,
                1,
                TapChangerKind::Phase,
            )?);
        }
        for winding in 0..3 {
            if let Some(tap) = &equipment.winding_ratio_taps[winding] {
                result.push(map_tap_changer(
                    parsed,
                    equipment,
                    tap,
                    winding as u8 + 1,
                    TapChangerKind::Ratio,
                )?);
            }
            if let Some(tap) = &equipment.winding_phase_taps[winding] {
                result.push(map_tap_changer(
                    parsed,
                    equipment,
                    tap,
                    winding as u8 + 1,
                    TapChangerKind::Phase,
                )?);
            }
        }
    }
    Ok(result)
}

fn build_detailed_connectivity(
    parsed: &ParsedXiidm,
    buses: &BusBuilder<'_>,
    mut terminals: Vec<Terminal>,
    boundary_lines: Vec<BoundaryLine>,
    tie_lines: Vec<TieLine>,
) -> Result<DetailedConnectivity> {
    let substations = parsed
        .substations
        .iter()
        .map(|value| {
            Ok(Substation {
                component: component_id("substation", &value.id)?,
                country: value.country.clone(),
                operator: value.operator.clone(),
                geographical_tags: value.geographical_tags.clone(),
            })
        })
        .collect::<Result<Vec<_>>>()?;
    let mut buses_by_level: HashMap<&str, Vec<BusId>> = HashMap::new();
    for ((level, _), bus) in &buses.bus_map {
        buses_by_level.entry(level.as_str()).or_default().push(*bus);
    }
    for ((level, _), bus) in &buses.node_map {
        buses_by_level.entry(level.as_str()).or_default().push(*bus);
    }
    let voltage_levels = parsed
        .voltage_levels
        .iter()
        .map(|level| {
            let mut level_buses = buses_by_level
                .get(level.id.as_str())
                .cloned()
                .unwrap_or_default();
            level_buses.sort_unstable();
            level_buses.dedup();
            Ok(VoltageLevel {
                component: component_id("voltage_level", &level.id)?,
                substation: level
                    .substation
                    .as_deref()
                    .map(|id| component_id("substation", id))
                    .transpose()?,
                nominal_kv: level.nominal_v,
                low_voltage_limit_kv: level.low_voltage_limit,
                high_voltage_limit_kv: level.high_voltage_limit,
                topology_kind: match level.topology {
                    RawTopologyKind::BusBreaker => TopologyKind::BusBreaker,
                    RawTopologyKind::NodeBreaker => TopologyKind::NodeBreaker,
                },
                buses: level_buses,
            })
        })
        .collect::<Result<Vec<_>>>()?;
    // Voltage level then node number: the table order does not depend on
    // the map's iteration order, so the same network reads the same way from
    // either encoding and on every run.
    let mut node_entries = buses.node_map.iter().collect::<Vec<_>>();
    node_entries.sort_by_key(|(key, _)| *key);
    let connectivity_nodes = node_entries
        .into_iter()
        .map(|((voltage_level, node), bus)| {
            Ok(ConnectivityNode {
                component: node_component_id(voltage_level, *node)?,
                voltage_level: component_id("voltage_level", voltage_level)?,
                node_number: Some(*node),
                calculated_bus: Some(*bus),
            })
        })
        .collect::<Result<Vec<_>>>()?;
    let source_buses: HashMap<(&str, &str), &RawBus> = parsed
        .buses
        .iter()
        .filter_map(|source_bus| {
            source_bus
                .id
                .as_deref()
                .map(|id| ((source_bus.voltage_level.as_str(), id), source_bus))
        })
        .collect();
    let mut bus_breaker_buses = buses
        .bus_map
        .iter()
        .map(|((voltage_level, bus), calculated_bus)| {
            let source_bus = source_buses
                .get(&(voltage_level.as_str(), bus.as_str()))
                .copied();
            Ok(BusBreakerBus {
                component: component_id("bus", bus)?,
                voltage_level: component_id("voltage_level", voltage_level)?,
                calculated_bus: Some(*calculated_bus),
                voltage_kv: source_bus.and_then(|source_bus| source_bus.v),
                angle_degrees: source_bus.and_then(|source_bus| source_bus.angle),
            })
        })
        .collect::<Result<Vec<_>>>()?;
    bus_breaker_buses.sort_by(|first, second| first.component.cmp(&second.component));
    let calculated_buses = parsed
        .buses
        .iter()
        .filter(|bus| bus.id.is_none())
        .map(|bus| {
            let first_node = *bus
                .nodes
                .first()
                .ok_or_else(|| format_error("calculated bus has no nodes"))?;
            let calculated_bus = buses
                .node_map
                .get(&(bus.voltage_level.clone(), first_node))
                .copied()
                .ok_or_else(|| format_error("calculated bus references an unknown node"))?;
            Ok(CalculatedBus {
                voltage_level: component_id("voltage_level", &bus.voltage_level)?,
                calculated_bus,
                nodes: bus
                    .nodes
                    .iter()
                    .map(|node| node_component_id(&bus.voltage_level, *node))
                    .collect::<Result<Vec<_>>>()?,
                voltage_kv: bus.v,
                angle_degrees: bus.angle,
            })
        })
        .collect::<Result<Vec<_>>>()?;
    let busbar_sections = parsed
        .busbar_sections
        .iter()
        .map(|value| {
            Ok(BusbarSection {
                component: component_id("busbar_section", &value.id)?,
                voltage_level: component_id("voltage_level", &value.voltage_level)?,
                node: node_component_id(&value.voltage_level, value.node)?,
            })
        })
        .collect::<Result<Vec<_>>>()?;
    terminals.extend(busbar_sections.iter().map(|busbar| Terminal {
        component: None,
        equipment: busbar.component.clone(),
        terminal: 1,
        voltage_level: busbar.voltage_level.clone(),
        bus: None,
        connectable_bus: None,
        node: Some(busbar.node.clone()),
        connected: true,
        active_power_mw: None,
        reactive_power_mvar: None,
    }));
    let switches = parsed
        .switches
        .iter()
        .map(|value| {
            Ok(TopologySwitch {
                component: component_id("switch", &value.id)?,
                voltage_level: component_id("voltage_level", &value.voltage_level)?,
                kind: value.kind,
                endpoint1: detailed_endpoint(&value.voltage_level, &value.endpoint1)?,
                endpoint2: detailed_endpoint(&value.voltage_level, &value.endpoint2)?,
                open: value.open,
                retained: value.retained,
            })
        })
        .collect::<Result<Vec<_>>>()?;
    let internal_connections = parsed
        .internal_connections
        .iter()
        .map(|value| {
            Ok(InternalConnection {
                voltage_level: component_id("voltage_level", &value.voltage_level)?,
                node1: node_component_id(&value.voltage_level, value.node1)?,
                node2: node_component_id(&value.voltage_level, value.node2)?,
            })
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(DetailedConnectivity {
        omitted_fields: collect_omitted_fields(parsed)?,
        // The star voltage properties are typed on the transformer.
        component_metadata: parsed
            .metadata
            .values()
            .map(|metadata| {
                let mut metadata = metadata.clone();
                if metadata.component.component_type() == "transformer_3w"
                    && star_voltage_properties(&metadata).is_some()
                {
                    metadata.properties.remove("v");
                    metadata.properties.remove("angle");
                }
                // The area swing bus and tolerance are typed on the area,
                // and the writer states them again from there.
                if metadata.component.component_type() == "area" {
                    metadata.properties.remove(PSSE_ISW_PROPERTY);
                    metadata.properties.remove(PSSE_PTOL_PROPERTY);
                }
                metadata
            })
            .collect(),
        subnetworks: parsed
            .subnetworks
            .iter()
            .map(|value| Subnetwork {
                component: value.component.clone(),
                parent: value.parent.clone(),
                case_metadata: value.case_metadata.clone(),
                components: value.components.clone(),
            })
            .collect(),
        substations,
        voltage_levels,
        bus_breaker_buses,
        calculated_buses,
        connectivity_nodes,
        busbar_sections,
        junctions: Vec::new(),
        terminals,
        switches,
        internal_connections,
        operational_limit_groups: map_operational_limit_groups(parsed)?,
        tap_changers: map_tap_changers(parsed)?,
        equipment_reactive_limits: parsed
            .equipment
            .iter()
            .filter_map(|equipment| {
                equipment.reactive_limits.as_ref().map(|limits| {
                    Ok(EquipmentReactiveLimits {
                        equipment: component_id(equipment.kind.component_type(), &equipment.id)?,
                        limits: limits.clone(),
                    })
                })
            })
            .collect::<Result<Vec<_>>>()?,
        boundary_lines,
        tie_lines,
        dc_converter_units: Vec::new(),
        dc_topological_nodes: Vec::new(),
        dc_nodes: parsed.dc_nodes.clone(),
        dc_busbars: Vec::new(),
        dc_grounds: parsed.dc_grounds.clone(),
        dc_series_devices: Vec::new(),
        dc_lines: parsed.dc_lines.clone(),
        dc_switches: parsed.dc_switches.clone(),
        voltage_source_converters: parsed
            .voltage_source_converters
            .iter()
            .map(|converter| map_voltage_source_converter(parsed, converter))
            .collect::<Result<Vec<_>>>()?,
        line_commutated_converters: parsed
            .line_commutated_converters
            .iter()
            .map(|converter| map_line_commutated_converter(parsed, converter))
            .collect::<Result<Vec<_>>>()?,
    })
}

fn detailed_endpoint(voltage_level: &str, endpoint: &RawEndpoint) -> Result<TopologyEndpoint> {
    match endpoint {
        RawEndpoint::Bus(bus) => Ok(TopologyEndpoint::Bus(component_id("bus", bus)?)),
        RawEndpoint::Node(node) => Ok(TopologyEndpoint::Node(node_component_id(
            voltage_level,
            *node,
        )?)),
    }
}

fn attributes(element: &BytesStart<'_>) -> Result<Attrs> {
    let mut values = Attrs::new();
    for attribute in element.attributes().with_checks(true) {
        let attribute = attribute.map_err(|error| format_error(error.to_string()))?;
        let key = attribute.key.as_ref().to_owned();
        let value = super::xml::attribute_value(&attribute)
            .map_err(|error| format_error(error.to_string()))?
            .into_owned();
        if values.insert(key.clone(), value).is_some() {
            return Err(format_error(format!("duplicate XML attribute `{key}`")));
        }
    }
    Ok(values)
}

fn local_name(name: &str) -> &str {
    name.rsplit_once(':').map_or(name, |(_, local)| local)
}

fn resolved_namespace(resolved: ResolveResult<'_>) -> Result<Option<String>> {
    match resolved {
        ResolveResult::Unbound => Ok(None),
        ResolveResult::Bound(namespace) => Ok(Some(namespace.as_ref().to_owned())),
        ResolveResult::Unknown(prefix) => Err(format_error(format!(
            "XML namespace prefix `{prefix}` is not declared"
        ))),
    }
}

fn required_text<'a>(attrs: &'a Attrs, name: &str) -> Result<&'a str> {
    attrs
        .get(name)
        .map(String::as_str)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| format_error(format!("missing required attribute `{name}`")))
}

fn required_f64(attrs: &Attrs, name: &str) -> Result<f64> {
    optional_f64(attrs, name)?
        .ok_or_else(|| format_error(format!("missing required numeric attribute `{name}`")))
}

fn optional_f64(attrs: &Attrs, name: &str) -> Result<Option<f64>> {
    attrs
        .get(name)
        .map(|value| {
            let parsed = value.parse::<f64>().map_err(|_| {
                format_error(format!("attribute `{name}` is not a number: `{value}`"))
            })?;
            if !parsed.is_finite() {
                return Err(format_error(format!(
                    "attribute `{name}` is not finite: `{value}`"
                )));
            }
            Ok(parsed)
        })
        .transpose()
}

fn validate_active_power_control_target_limits(
    equipment: &str,
    minimum: Option<f64>,
    maximum: Option<f64>,
    equipment_minimum: f64,
    equipment_maximum: f64,
) -> Result<()> {
    for (name, value) in [("minTargetP", minimum), ("maxTargetP", maximum)] {
        if let Some(value) = value {
            if !value.is_finite() {
                return Err(format_error(format!(
                    "activePowerControl `{name}` on `{equipment}` is not finite"
                )));
            }
            if value < equipment_minimum || value > equipment_maximum {
                return Err(format_error(format!(
                    "activePowerControl `{name}` on `{equipment}` is outside equipment minP/maxP [{equipment_minimum}, {equipment_maximum}]"
                )));
            }
        }
    }
    if minimum.zip(maximum).is_some_and(|(min, max)| min > max) {
        return Err(format_error(format!(
            "activePowerControl on `{equipment}` has minTargetP greater than maxTargetP"
        )));
    }
    Ok(())
}

fn required_i32(attrs: &Attrs, name: &str) -> Result<i32> {
    optional_i32(attrs, name)?
        .ok_or_else(|| format_error(format!("missing required integer attribute `{name}`")))
}

fn optional_i32(attrs: &Attrs, name: &str) -> Result<Option<i32>> {
    attrs
        .get(name)
        .map(|value| {
            value.parse::<i32>().map_err(|_| {
                format_error(format!("attribute `{name}` is not an integer: `{value}`"))
            })
        })
        .transpose()
}

fn required_u32(attrs: &Attrs, name: &str) -> Result<u32> {
    let value = required_text(attrs, name)?;
    value.parse::<u32>().map_err(|_| {
        format_error(format!(
            "attribute `{name}` is not a nonnegative integer: `{value}`"
        ))
    })
}

fn optional_u32(attrs: &Attrs, name: &str) -> Result<Option<u32>> {
    attrs
        .get(name)
        .map(|value| {
            value.parse::<u32>().map_err(|_| {
                format_error(format!(
                    "attribute `{name}` is not a nonnegative integer: `{value}`"
                ))
            })
        })
        .transpose()
}

fn optional_bool(attrs: &Attrs, name: &str) -> Result<Option<bool>> {
    attrs
        .get(name)
        .map(|value| match value.as_str() {
            "true" | "1" => Ok(true),
            "false" | "0" => Ok(false),
            _ => Err(format_error(format!(
                "attribute `{name}` is not a boolean: `{value}`"
            ))),
        })
        .transpose()
}

fn required_bool(attrs: &Attrs, name: &str) -> Result<bool> {
    optional_bool(attrs, name)?
        .ok_or_else(|| format_error(format!("missing required `{name}` attribute")))
}

fn parse_tap_regulation_mode(kind: TapKind, value: &str) -> Result<TapChangerRegulationMode> {
    match (kind, value) {
        (TapKind::Ratio, "VOLTAGE") => Ok(TapChangerRegulationMode::Voltage),
        (TapKind::Ratio, "REACTIVE_POWER") => Ok(TapChangerRegulationMode::ReactivePower),
        (TapKind::Phase, "ACTIVE_POWER_CONTROL") => Ok(TapChangerRegulationMode::ActivePower),
        (TapKind::Phase, "CURRENT_LIMITER") => Ok(TapChangerRegulationMode::Current),
        _ => Err(format_error(format!(
            "unknown XIIDM tap changer regulation mode `{value}`"
        ))),
    }
}

fn parse_terminal_reference(attrs: &Attrs) -> Result<RawTerminalReference> {
    let side = attrs
        .get("side")
        .map(|value| parse_terminal_number("side", value))
        .transpose()?;
    let number = attrs
        .get("number")
        .map(|value| parse_terminal_number("number", value))
        .transpose()?;
    if side.is_some() && number.is_some() {
        return Err(format_error(
            "an XIIDM terminal reference cannot specify both `side` and `number`",
        ));
    }
    Ok(RawTerminalReference {
        id: required_text(attrs, "id")?.to_owned(),
        terminal: side.or(number).unwrap_or(1),
    })
}

fn parse_terminal_number(attribute: &str, value: &str) -> Result<u8> {
    match value {
        "ONE" => Ok(1),
        "TWO" => Ok(2),
        "THREE" if attribute == "side" => Ok(3),
        _ => Err(format_error(format!(
            "unknown XIIDM terminal {attribute} `{value}`"
        ))),
    }
}

fn parse_nodes(value: &str) -> Result<Vec<i32>> {
    let nodes = value
        .split(',')
        .map(str::trim)
        .map(|node| {
            node.parse::<i32>()
                .map_err(|_| format_error(format!("invalid node `{node}` in `nodes`")))
        })
        .collect::<Result<Vec<_>>>()?;
    if nodes.is_empty() {
        return Err(format_error("calculated bus has an empty node list"));
    }
    Ok(nodes)
}

fn terminal_text<'a>(attrs: &'a Attrs, name: &str, side: u8) -> Option<&'a str> {
    let sided = format!("{name}{side}");
    if side == 1 && !attrs.contains_key(&sided) {
        attrs.get(name).map(String::as_str)
    } else {
        attrs.get(&sided).map(String::as_str)
    }
}

fn terminal_i32(attrs: &Attrs, name: &str, side: u8) -> Result<Option<i32>> {
    let sided = format!("{name}{side}");
    let key = if side == 1 && !attrs.contains_key(&sided) {
        name
    } else {
        &sided
    };
    optional_i32(attrs, key)
}

fn terminal_f64(attrs: &Attrs, name: &str, side: u8) -> Result<Option<f64>> {
    let sided = format!("{name}{side}");
    let key = if side == 1 && !attrs.contains_key(&sided) {
        name
    } else {
        &sided
    };
    optional_f64(attrs, key)
}

fn component_id(kind: &str, id: &str) -> Result<ComponentId> {
    ComponentId::new(kind, id).map_err(|error| format_error(error.to_string()))
}

fn resolve_terminal_reference(
    parsed: &ParsedXiidm,
    reference: &RawTerminalReference,
) -> Result<TerminalReference> {
    if let Some(equipment) = parsed
        .equipment
        .iter()
        .find(|equipment| equipment.id == reference.id)
    {
        if reference.terminal == 0 || reference.terminal > equipment.kind.terminal_count() {
            return Err(format_error(format!(
                "terminal reference `{}` names terminal {} but the equipment has {} terminal(s)",
                reference.id,
                reference.terminal,
                equipment.kind.terminal_count()
            )));
        }
        return Ok(TerminalReference {
            equipment: component_id(equipment.kind.component_type(), &reference.id)?,
            terminal: reference.terminal,
        });
    }
    if let Some(converter) = parsed
        .voltage_source_converters
        .iter()
        .find(|converter| converter.common.id == reference.id)
    {
        let terminal_count = ac_dc_converter_ac_terminal_count(&converter.common)?;
        if reference.terminal == 0 || reference.terminal > terminal_count {
            return Err(format_error(format!(
                "terminal reference `{}` names terminal {} but the converter has {terminal_count} terminal(s)",
                reference.id, reference.terminal
            )));
        }
        return Ok(TerminalReference {
            equipment: component_id("voltage_source_converter", &reference.id)?,
            terminal: reference.terminal,
        });
    }
    if let Some(converter) = parsed
        .line_commutated_converters
        .iter()
        .find(|converter| converter.common.id == reference.id)
    {
        let terminal_count = ac_dc_converter_ac_terminal_count(&converter.common)?;
        if reference.terminal == 0 || reference.terminal > terminal_count {
            return Err(format_error(format!(
                "terminal reference `{}` names terminal {} but the converter has {terminal_count} terminal(s)",
                reference.id, reference.terminal
            )));
        }
        return Ok(TerminalReference {
            equipment: component_id("line_commutated_converter", &reference.id)?,
            terminal: reference.terminal,
        });
    }
    if parsed
        .busbar_sections
        .iter()
        .any(|busbar| busbar.id == reference.id)
        && reference.terminal == 1
    {
        return Ok(TerminalReference {
            equipment: component_id("busbar_section", &reference.id)?,
            terminal: 1,
        });
    }
    Err(format_error(format!(
        "terminal reference names unsupported or missing equipment `{}`",
        reference.id
    )))
}

/// The PSS/E style control a winding's IIDM tap changers state, as PowSybl's
/// PSS/E exporter reads it ([`super::powsybl_psse::psse_control_from_tap`]).
/// When both tap changers are present, the phase tap changer's control is
/// stated only when it alone regulates (psse-converter
/// `TransformerConverter.findRatioDataRtcAndPtc`). `tap_of_rho` turns a
/// ratio step's combined `rho` into the winding's tap ratio.
fn winding_tap_control(
    parsed: &ParsedXiidm,
    ratio: Option<&TapChanger>,
    phase: Option<&TapChanger>,
    tap_of_rho: impl Fn(f64) -> f64,
    bus_builder: &BusBuilder<'_>,
    voltage_levels: &HashMap<&str, &RawVoltageLevel>,
) -> Result<Option<crate::network::TransformerControl>> {
    let (kind, tap, other, other_kind) = match (ratio, phase) {
        (Some(ratio), Some(phase)) if phase.regulating && !ratio.regulating => {
            (TapChangerKind::Phase, phase, Some(ratio), TapKind::Ratio)
        }
        (Some(ratio), phase) => (TapChangerKind::Ratio, ratio, phase, TapKind::Phase),
        (None, Some(phase)) => (TapChangerKind::Phase, phase, None, TapKind::Ratio),
        (None, None) => return Ok(None),
    };
    let other_rho = other
        .and_then(|other| other.calculation_step(other_kind))
        .map_or(1.0, |step| step.rho);
    let steps = tap
        .steps
        .iter()
        .map(|step| match kind {
            TapChangerKind::Ratio => tap_of_rho(step.rho * other_rho),
            TapChangerKind::Phase => -step.alpha,
        })
        .collect::<Vec<_>>();
    let position = tap
        .tap_position
        .and_then(|position| usize::try_from(position.checked_sub(tap.low_tap_position)?).ok())
        .unwrap_or(0);
    let regulated = match &tap.regulation_terminal {
        Some(reference) => resolve_regulating_bus(parsed, reference, bus_builder, voltage_levels)?,
        None => None,
    };
    let regulated_kv = regulated
        .and_then(|bus| bus_builder.buses.iter().find(|value| value.id == bus))
        .map_or(0.0, |bus| bus.base_kv);
    Ok(super::powsybl_psse::psse_control_from_tap(
        &super::powsybl_psse::TapControl {
            kind,
            steps,
            position,
            inserted_present: false,
            regulation_mode: tap.regulation_mode,
            regulating: tap.regulating,
            regulation_value: tap.regulation_value,
            target_deadband: tap.target_deadband,
        },
        regulated,
        regulated_kv,
    ))
}

fn resolve_regulating_bus(
    parsed: &ParsedXiidm,
    reference: &RawTerminalReference,
    buses: &BusBuilder<'_>,
    voltage_levels: &HashMap<&str, &RawVoltageLevel>,
) -> Result<Option<BusId>> {
    let resolved = resolve_terminal_reference(parsed, reference)?;
    if resolved.equipment.component_type() == "busbar_section" {
        let busbar = parsed
            .busbar_sections
            .iter()
            .find(|busbar| busbar.id == reference.id)
            .expect("resolved busbar section exists");
        return Ok(buses
            .node_map
            .get(&(busbar.voltage_level.clone(), busbar.node))
            .copied());
    }
    let Some(equipment) = parsed.equipment.iter().find(|equipment| {
        equipment.id == reference.id
            && equipment.kind.component_type() == resolved.equipment.component_type()
    }) else {
        return Ok(None);
    };
    let terminals = equipment_terminals(equipment, buses, voltage_levels)?;
    Ok(terminals
        .get(reference.terminal.saturating_sub(1) as usize)
        .map(|(bus, _)| *bus))
}

fn ac_dc_converter_ac_terminal_count(converter: &RawAcDcConverter) -> Result<u8> {
    let second = terminal_text(&converter.attrs, "bus", 2).is_some()
        || terminal_text(&converter.attrs, "connectableBus", 2).is_some()
        || terminal_i32(&converter.attrs, "node", 2)?.is_some();
    Ok(if second { 2 } else { 1 })
}

fn node_component_id(voltage_level: &str, node: i32) -> Result<ComponentId> {
    component_id("connectivity_node", &format!("{voltage_level}/{node}"))
}

fn format_error(message: impl Into<String>) -> Error {
    Error::FormatRead {
        format: FORMAT,
        message: message.into(),
    }
}

/// Name the element, its `id` when it states one, and the byte offset the
/// element starts at in a read failure, so the record at fault can be found
/// in a document of any size.
fn locate(error: Error, tag: &str, id: Option<&str>, offset: u64) -> Error {
    match error {
        Error::FormatRead { format, message } => Error::FormatRead {
            format,
            message: match id {
                Some(id) => format!("{message} (element `{tag}` `{id}` at byte {offset})"),
                None => format!("{message} (element `{tag}` at byte {offset})"),
            },
        },
        other => other,
    }
}

/// Whether a DC line states the converter model XIIDM requires.
fn states_converter_model(line: &Hvdc) -> bool {
    line.resistance_ohm.is_some()
        && line.nominal_voltage_kv.is_some()
        && line.converters_mode.is_some()
        && line.converter1.is_some()
        && line.converter2.is_some()
}

/// Project the PSS/E two-terminal record at its stated AC terminal powers.
/// Its RDC and VSCHD are retained independently of the generic affine loss
/// law. Never restore them over an edited model or typed IIDM stations.
fn project_psse_lcc(line: &mut Hvdc, id: &str, messages: &mut Vec<String>) -> Option<[f64; 2]> {
    if !line.extras.keys().any(|key| key.starts_with("psse_dc_")) {
        return None;
    }
    let voltage = line
        .extras
        .get("psse_dc_vschd")
        .and_then(serde_json::Value::as_f64);
    let rdc = line
        .extras
        .get("psse_dc_rdc")
        .and_then(serde_json::Value::as_f64)
        .unwrap_or(0.0);
    let fallback = |messages: &mut Vec<String>| {
        messages.push(format!(
            "DC line `{id}` has a PSS/E LCC schedule that cannot supply the missing IIDM circuit fields at these terminal powers. The generic projection uses VSC defaults for missing stations and omits the LCC controls"
        ));
        None
    };
    let Some(v) = voltage.filter(|v| v.is_finite() && *v > 0.0) else {
        return fallback(messages);
    };
    if line.converter1.is_some()
        || line.converter2.is_some()
        || line.converters_mode.is_some()
        || line.nominal_voltage_kv.is_some()
        || line.resistance_ohm.is_some()
        || line.loss0 != 0.0
        || line.loss1 != 0.0
        || line.pf < line.pt
        || line.pt < 0.0
        || line.qf > 0.0
        || line.qt > 0.0
    {
        return fallback(messages);
    }
    let factor = |p: f64, q: f64| {
        if q == 0.0 { 1.0 } else { p / p.hypot(q) }
    };
    let factors = [factor(line.pf, line.qf), factor(line.pt, line.qt)];
    if factors.iter().any(|&f| !f.is_finite() || f <= 0.0) {
        return fallback(messages);
    }
    // At a fixed setpoint PowSyBl uses the sending-end current P / V.
    // An inverter-side schedule or a terminal edit may price the loss at
    // another current. Preserve both powers in that case, and say why the
    // resistance is only an equivalent at this point.
    let i = line.pf / v;
    let loss = line.pf - line.pt;
    // MDC=0 carries a dormant schedule. The reader prices no loss
    // while disconnected, which does not make the circuit lossless.
    let dormant = !line.in_service && loss == 0.0;
    let r = if rdc.is_finite() && rdc >= 0.0 && (dormant || (rdc * i * i - loss).abs() <= 1e-9) {
        rdc
    } else {
        let equivalent = loss / i / i;
        if !equivalent.is_finite() || (equivalent * i * i - loss).abs() > 1e-9 {
            return fallback(messages);
        }
        messages.push(format!(
            "DC line `{id}` uses {equivalent} ohm at this setpoint to preserve both terminal powers. The PSS/E RDC of {rdc} ohm would change the delivered power at {v} kV"
        ));
        equivalent
    };
    if !(r * i * i).is_finite() {
        return fallback(messages);
    }
    line.nominal_voltage_kv = Some(v);
    line.resistance_ohm = Some(r);
    line.loss0 = loss;
    messages.push(format!(
        "DC line `{id}` uses PSS/E VSCHD as the IIDM nominal voltage and fixed LCC power factors from the terminal powers (unity for absent or zero reactive demand). The DC schedule and bridge controls are not preserved"
    ));
    Some(factors)
}

/// Build the DC circuit XIIDM states for a DC line that states a loss model
/// instead.
///
/// A MATPOWER `mpc.dcline` row states the delivered power as
/// `pt = pf - loss0 - loss1 * pf`; IIDM states a DC line resistance, a DC
/// nominal voltage, and one converter station per end, and derives the
/// delivered power from them. The two agree at the stated setpoint: `loss1` is
/// a fraction of the sending end power, which is what a converter station's
/// `lossFactor` states as a percentage, and `loss0` is the `r * I²` loss at the
/// setpoint current, so a resistance of `loss0 / I²` reproduces it. That fixes
/// the resistance from the DC voltage, which the source never states, so the
/// terminal's own nominal voltage is used.
///
/// Returns one message per line whose loss model does not survive.
fn substitute_converter_model(network: &mut BalancedNetwork) -> Vec<String> {
    let nominal_voltage = network
        .buses()
        .iter()
        .map(|bus| (bus.id, bus.base_kv))
        .collect::<HashMap<_, _>>();
    // A station identity shares the network's identity space, which XIIDM
    // indexes as one namespace.
    let mut used = network.component_ids_in_use();
    let mut messages = Vec::new();
    for line in network.hvdc_mut() {
        if states_converter_model(line) {
            continue;
        }
        let id = line.uid.clone().unwrap_or_else(|| "hvdc".to_owned());
        let lcc = project_psse_lcc(line, &id, &mut messages);
        let nominal_v = line.nominal_voltage_kv.unwrap_or_else(|| {
            nominal_voltage
                .get(&line.from)
                .copied()
                .filter(|value| value.is_finite() && *value > 0.0)
                .unwrap_or(super::SUBSTITUTE_NOMINAL_KV)
        });
        let current_ka = line.pf / nominal_v;
        if line.resistance_ohm.is_none() {
            line.resistance_ohm = Some(if current_ka == 0.0 {
                if line.loss0 != 0.0 {
                    messages.push(format!(
                        "DC line `{id}` states a constant loss of {} MW at a zero power setpoint; an XIIDM DC line states loss as resistance times current squared, which is zero at zero current",
                        line.loss0
                    ));
                }
                0.0
            } else {
                line.loss0 / (current_ka * current_ka)
            });
        }
        let mut loss_factor_percent = line.loss1 * 100.0;
        if !(0.0..=100.0).contains(&loss_factor_percent) {
            messages.push(format!(
                "DC line `{id}` states a proportional loss of {}; an XIIDM converter station `lossFactor` is a percentage between 0 and 100, so it was written as {}",
                line.loss1,
                loss_factor_percent.clamp(0.0, 100.0)
            ));
            loss_factor_percent = loss_factor_percent.clamp(0.0, 100.0);
        }
        if !line.pt_matches_loss_model(1e-9) {
            messages.push(format!(
                "DC line `{id}` states a delivered power of {} MW that its own loss model does not produce; an XIIDM DC line has no field for the receiving end, which PowSybl derives from the converter loss factors and the line resistance",
                line.pt
            ));
        }
        line.nominal_voltage_kv = Some(nominal_v);
        line.converters_mode = Some(if line.pf < 0.0 {
            HvdcConvertersMode::Side1InverterSide2Rectifier
        } else {
            HvdcConvertersMode::Side1RectifierSide2Inverter
        });
        let mut station_identity =
            |side: u8| -> String { unused_id(&mut used, &format!("{id}-converter{side}")) };
        let station = |identity: &str,
                       loss_factor_percent: f64,
                       setpoint_kv: f64,
                       power_factor: Option<f64>|
         -> Result<HvdcConverter> {
            Ok(HvdcConverter {
                component: component_id("hvdc_converter", identity)?,
                kind: if power_factor.is_some() {
                    HvdcConverterKind::Lcc
                } else {
                    HvdcConverterKind::Vsc
                },
                loss_factor_percent,
                voltage_regulator_on: power_factor.is_none().then_some(true),
                voltage_setpoint_kv: power_factor.is_none().then_some(setpoint_kv),
                reactive_power_setpoint_mvar: None,
                power_factor,
                regulating_terminal: None,
            })
        };
        let from_kv = nominal_voltage.get(&line.from).copied().unwrap_or(1.0);
        let to_kv = nominal_voltage.get(&line.to).copied().unwrap_or(1.0);
        if line.converter1.is_none() {
            let identity = station_identity(1);
            line.converter1 = station(
                &identity,
                loss_factor_percent,
                line.vf * from_kv,
                lcc.map(|f| f[0]),
            )
            .ok();
        }
        if line.converter2.is_none() {
            let identity = station_identity(2);
            line.converter2 = station(&identity, 0.0, line.vt * to_kv, lcc.map(|f| f[1])).ok();
        }
    }
    messages
}

fn unused_id(used: &mut HashSet<String>, stem: &str) -> String {
    let mut candidate = stem.to_owned();
    let mut suffix = 2;
    while !used.insert(candidate.clone()) {
        candidate = format!("{stem}-{suffix}");
        suffix += 1;
    }
    candidate
}

fn has_missing_component_ids(network: &BalancedNetwork) -> bool {
    network.buses().iter().any(|value| value.uid.is_none())
        || network.loads().iter().any(|value| value.uid.is_none())
        || network.shunts().iter().any(|value| value.uid.is_none())
        || network.branches().iter().any(|value| value.uid.is_none())
        || network.switches().iter().any(|value| value.uid.is_none())
        || network.generators().iter().any(|value| value.uid.is_none())
        || network.storage().iter().any(|value| value.uid.is_none())
        || network.hvdc().iter().any(|value| value.uid.is_none())
        || network
            .static_var_compensators()
            .iter()
            .any(|value| value.uid.is_none())
        || network
            .transformers_3w()
            .iter()
            .any(|value| value.uid.is_none())
}

fn push_derived_terminal(
    detailed: &mut DetailedConnectivity,
    bus_connections: &HashMap<BusId, (ComponentId, ComponentId)>,
    equipment: ComponentId,
    terminal: u8,
    bus: BusId,
    connected: bool,
) {
    let (voltage_level, configured_bus) = bus_connections.get(&bus).expect("checked bus reference");
    detailed.terminals.push(Terminal {
        component: None,
        equipment,
        terminal,
        voltage_level: voltage_level.clone(),
        bus: Some(configured_bus.clone()),
        connectable_bus: Some(configured_bus.clone()),
        node: None,
        connected,
        active_power_mw: None,
        reactive_power_mvar: None,
    });
}

fn bus_group_root(parent: &mut [usize], mut index: usize) -> usize {
    let mut root = index;
    while parent[root] != root {
        root = parent[root];
    }
    while parent[index] != index {
        let next = parent[index];
        parent[index] = root;
        index = next;
    }
    root
}

fn join_bus_groups(parent: &mut [usize], first: usize, second: usize) {
    let first = bus_group_root(parent, first);
    let second = bus_group_root(parent, second);
    if first != second {
        let (root, child) = if first < second {
            (first, second)
        } else {
            (second, first)
        };
        parent[child] = root;
    }
}

fn derive_detailed_connectivity(
    network: &BalancedNetwork,
    diagnostics: &mut Diagnostics,
) -> Result<DetailedConnectivity> {
    let substation =
        component_id("substation", "powerio-substation").expect("static component identity");
    let mut detailed = DetailedConnectivity::default();
    detailed.substations.push(Substation {
        component: substation.clone(),
        country: None,
        operator: None,
        geographical_tags: Vec::new(),
    });
    let bus_positions = network
        .buses()
        .iter()
        .enumerate()
        .map(|(index, bus)| (bus.id, index))
        .collect::<HashMap<_, _>>();
    let mut bus_groups = (0..network.buses().len()).collect::<Vec<_>>();
    for switch in network.switches() {
        let from = *bus_positions
            .get(&switch.from)
            .expect("network validation checked the switch bus");
        let to = *bus_positions
            .get(&switch.to)
            .expect("network validation checked the switch bus");
        let from_kv = network.buses()[from].base_kv;
        let to_kv = network.buses()[to].base_kv;
        if from_kv.to_bits() != to_kv.to_bits() {
            return Err(Error::Emit {
                format: FORMAT,
                message: format!(
                    "switch `{}` joins buses {} ({from_kv} kV) and {} ({to_kv} kV); one XIIDM switch cannot join different voltage levels",
                    switch.uid.as_deref().expect("prepared identity"),
                    switch.from,
                    switch.to,
                ),
            });
        }
        join_bus_groups(&mut bus_groups, from, to);
    }
    let mut grouped_buses = BTreeMap::<usize, Vec<&Bus>>::new();
    for (index, bus) in network.buses().iter().enumerate() {
        let root = bus_group_root(&mut bus_groups, index);
        grouped_buses.entry(root).or_default().push(bus);
    }
    let mut bus_connections = HashMap::new();
    for buses in grouped_buses.values() {
        let first_bus = buses.first().expect("a bus group is not empty");
        let voltage_level = component_id("voltage_level", &format!("powerio-vl-{}", first_bus.id))
            .expect("derived voltage level identity");
        let low_voltage_limit_kv = buses
            .iter()
            .map(|bus| bus.vmin * bus.base_kv)
            .reduce(f64::max)
            .expect("a bus group is not empty");
        let high_voltage_limit_kv = buses
            .iter()
            .map(|bus| bus.vmax * bus.base_kv)
            .reduce(f64::min)
            .expect("a bus group is not empty");
        if low_voltage_limit_kv > high_voltage_limit_kv {
            return Err(Error::Emit {
                format: FORMAT,
                message: format!(
                    "switch-connected buses {} have no common voltage limit range for XIIDM voltage level `{}`",
                    buses
                        .iter()
                        .map(|bus| bus.id.to_string())
                        .collect::<Vec<_>>()
                        .join(", "),
                    voltage_level.local_id(),
                ),
            });
        }
        if buses.len() > 1
            && buses.iter().any(|bus| {
                (bus.vmin * bus.base_kv).to_bits() != low_voltage_limit_kv.to_bits()
                    || (bus.vmax * bus.base_kv).to_bits() != high_voltage_limit_kv.to_bits()
            })
        {
            diagnostics.push(
                &codes::EMIT_XIIDM.value_collapsed,
                format!(
                    "switch-connected buses {} have distinct voltage limits; XIIDM voltage level `{}` uses their common range [{low_voltage_limit_kv}, {high_voltage_limit_kv}] kV",
                    buses
                        .iter()
                        .map(|bus| bus.id.to_string())
                        .collect::<Vec<_>>()
                        .join(", "),
                    voltage_level.local_id(),
                ),
            );
        }
        detailed.voltage_levels.push(VoltageLevel {
            component: voltage_level.clone(),
            substation: Some(substation.clone()),
            nominal_kv: first_bus.base_kv,
            low_voltage_limit_kv: Some(low_voltage_limit_kv),
            high_voltage_limit_kv: Some(high_voltage_limit_kv),
            topology_kind: TopologyKind::BusBreaker,
            buses: buses.iter().map(|bus| bus.id).collect(),
        });
        for bus in buses {
            // PowSybl's PSS/E importer names bus `n` `B<n>` and states the
            // PSS/E name as the IIDM name (psse-converter
            // `AbstractConverter.getBusId`, `BusConverter.create`), which the
            // reader turns back into the bus number and name.
            let configured_bus =
                component_id("bus", &format!("B{}", bus.id)).expect("derived bus identity");
            add_configured_bus(
                &mut detailed,
                bus,
                &voltage_level,
                &configured_bus,
                diagnostics,
            );
            bus_connections.insert(bus.id, (voltage_level.clone(), configured_bus));
        }
    }
    for load in network.loads() {
        push_derived_terminal(
            &mut detailed,
            &bus_connections,
            component_id("load", load.uid.as_deref().expect("prepared identity"))
                .expect("valid stored identity"),
            1,
            load.bus,
            load.in_service,
        );
    }
    for generator in network.generators() {
        push_derived_terminal(
            &mut detailed,
            &bus_connections,
            component_id(
                "generator",
                generator.uid.as_deref().expect("prepared identity"),
            )
            .expect("valid stored identity"),
            1,
            generator.bus,
            generator.in_service,
        );
    }
    for storage in network.storage() {
        push_derived_terminal(
            &mut detailed,
            &bus_connections,
            component_id(
                "storage",
                storage.uid.as_deref().expect("prepared identity"),
            )
            .expect("valid stored identity"),
            1,
            storage.bus,
            storage.in_service,
        );
    }
    for shunt in network.shunts() {
        push_derived_terminal(
            &mut detailed,
            &bus_connections,
            component_id("shunt", shunt.uid.as_deref().expect("prepared identity"))
                .expect("valid stored identity"),
            1,
            shunt.bus,
            shunt.in_service,
        );
    }
    for svc in network.static_var_compensators() {
        push_derived_terminal(
            &mut detailed,
            &bus_connections,
            component_id(
                "static_var_compensator",
                svc.uid.as_deref().expect("prepared identity"),
            )
            .expect("valid stored identity"),
            1,
            svc.bus,
            svc.in_service,
        );
    }
    for branch in network.branches() {
        let component = component_id("branch", branch.uid.as_deref().expect("prepared identity"))
            .expect("valid stored identity");
        push_derived_terminal(
            &mut detailed,
            &bus_connections,
            component.clone(),
            1,
            branch.from,
            branch.in_service,
        );
        push_derived_terminal(
            &mut detailed,
            &bus_connections,
            component,
            2,
            branch.to,
            branch.in_service,
        );
    }
    if !network.switches().is_empty() {
        diagnostics.push(
            &codes::EMIT_XIIDM.value_defaulted,
            format!(
                "{} balanced switch record(s) carry no physical switch kind; fresh XIIDM emits them as breakers",
                network.switches().len()
            ),
        );
    }
    for switch in network.switches() {
        let component = component_id("switch", switch.uid.as_deref().expect("prepared identity"))
            .expect("valid stored identity");
        let (voltage_level, first_bus) = bus_connections
            .get(&switch.from)
            .expect("network validation checked the switch bus");
        let (second_voltage_level, second_bus) = bus_connections
            .get(&switch.to)
            .expect("network validation checked the switch bus");
        debug_assert_eq!(voltage_level, second_voltage_level);
        detailed.switches.push(TopologySwitch {
            component: component.clone(),
            voltage_level: voltage_level.clone(),
            kind: SwitchKind::Breaker,
            endpoint1: TopologyEndpoint::Bus(first_bus.clone()),
            endpoint2: TopologyEndpoint::Bus(second_bus.clone()),
            open: !switch.closed,
            retained: true,
        });
        let fields = [
            switch.thermal_rating.map(|_| "thermal rating"),
            switch.current_rating.map(|_| "current rating"),
            switch.pf.map(|_| "from-side active power"),
            switch.qf.map(|_| "from-side reactive power"),
            switch.pt.map(|_| "to-side active power"),
            switch.qt.map(|_| "to-side reactive power"),
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>();
        diagnose_xiidm_dropped_fields(&component, &fields, diagnostics);
    }
    for transformer in network.transformers_3w() {
        let component = component_id(
            "transformer_3w",
            transformer.uid.as_deref().expect("prepared identity"),
        )
        .expect("valid stored identity");
        let winding_in_service = transformer.winding_in_service();
        for (index, winding) in transformer.windings.iter().enumerate() {
            push_derived_terminal(
                &mut detailed,
                &bus_connections,
                component.clone(),
                u8::try_from(index + 1).expect("three windings"),
                winding.bus,
                transformer.in_service && winding_in_service[index],
            );
        }
    }
    for line in network.hvdc() {
        for original_side in 1..=2 {
            let is_from = hvdc_original_side_is_from(line, original_side);
            let bus = if is_from { line.from } else { line.to };
            push_derived_terminal(
                &mut detailed,
                &bus_connections,
                component_id("hvdc_converter", &hvdc_station_id(line, original_side))
                    .expect("valid converter identity"),
                1,
                bus,
                line.in_service,
            );
        }
    }
    Ok(detailed)
}

fn validate_derived_xiidm_bus_equipment_ids(network: &BalancedNetwork) -> Result<()> {
    let mut equipment_ids = HashMap::<String, &'static str>::new();
    macro_rules! register_ids {
        ($records:expr, $kind:literal) => {
            for record in $records {
                if let Some(uid) = record.uid.as_deref() {
                    equipment_ids.entry(uid.to_owned()).or_insert($kind);
                }
            }
        };
    }
    register_ids!(network.loads(), "load");
    register_ids!(network.generators(), "generator");
    register_ids!(network.storage(), "storage");
    register_ids!(network.shunts(), "shunt");
    register_ids!(network.static_var_compensators(), "static var compensator");
    register_ids!(network.branches(), "branch");
    register_ids!(network.switches(), "switch");
    register_ids!(network.hvdc(), "HVDC line");
    for line in network.hvdc() {
        for converter in [line.converter1.as_ref(), line.converter2.as_ref()]
            .into_iter()
            .flatten()
        {
            equipment_ids
                .entry(converter.component.local_id().to_owned())
                .or_insert("HVDC converter station");
        }
    }
    register_ids!(network.transformers_3w(), "three-winding transformer");

    for bus in network.buses() {
        let id = format!("B{}", bus.id);
        if let Some(kind) = equipment_ids.get(&id) {
            return Err(Error::Emit {
                format: FORMAT,
                message: format!(
                    "derived XIIDM bus id `{id}` collides with {kind} id `{id}`; rename the equipment uid before emission"
                ),
            });
        }
    }
    Ok(())
}

fn add_configured_bus(
    detailed: &mut DetailedConnectivity,
    bus: &Bus,
    voltage_level: &ComponentId,
    configured_bus: &ComponentId,
    diagnostics: &mut Diagnostics,
) {
    if let Some(uid) = bus.uid.as_deref()
        && uid != configured_bus.local_id()
    {
        diagnostics.push(
            &codes::EMIT_XIIDM.value_substituted,
            format!(
                "bus {} uid `{uid}` is replaced by configured bus id `{}`",
                bus.id,
                configured_bus.local_id()
            ),
        );
    }
    let properties = psse_bus_properties(bus);
    if bus.name.is_some() || !properties.is_empty() {
        detailed.component_metadata.push(ComponentMetadata {
            component: configured_bus.clone(),
            name: bus.name.clone(),
            equipment_container: None,
            aliases: Vec::new(),
            external_identifiers: Vec::new(),
            properties,
            fictitious: false,
        });
    }
    detailed.bus_breaker_buses.push(BusBreakerBus {
        component: configured_bus.clone(),
        voltage_level: voltage_level.clone(),
        calculated_bus: Some(bus.id),
        voltage_kv: Some(bus.vm * bus.base_kv),
        angle_degrees: Some(bus.va),
    });
}

/// Preserve all stated nodes and voltage levels. Each uncovered bus starts
/// in a separate derived substation so two otherwise unrelated substations
/// do not become connected through a common synthetic transformer container.
fn complete_voltage_levels(
    network: &BalancedNetwork,
    detailed: &DetailedConnectivity,
    equipment_ids: &HashMap<&str, &'static str>,
    diagnostics: &mut Diagnostics,
) -> Result<Option<DetailedConnectivity>> {
    let covered: HashSet<_> = detailed
        .voltage_levels
        .iter()
        .flat_map(|level| level.buses.iter().copied())
        .collect();
    let mut missing = network
        .buses()
        .iter()
        .filter(|bus| !covered.contains(&bus.id))
        .peekable();
    if missing.peek().is_none() {
        return Ok(None);
    }
    // All IIDM identifiers share one namespace, including aliases and the
    // equipment whose terminals will be completed in the next pass.
    let mut used: HashSet<_> = equipment_ids.keys().map(|id| (*id).to_owned()).collect();
    used.insert(network.name().to_owned());
    macro_rules! reserve {
        ($($table:ident),+) => {
            $(used.extend(detailed.$table.iter().map(|row| row.component.local_id().to_owned()));)+
        };
    }
    reserve!(
        subnetworks,
        substations,
        voltage_levels,
        bus_breaker_buses,
        busbar_sections,
        switches,
        component_metadata
    );
    for meta in &detailed.component_metadata {
        used.extend(meta.aliases.iter().map(|alias| alias.value.clone()));
    }
    let mut completed = detailed.clone();
    for bus in missing {
        let substation = component_id(
            "substation",
            &unused_id(&mut used, &format!("powerio-substation-{}", bus.id)),
        )?;
        let level = component_id(
            "voltage_level",
            &unused_id(&mut used, &format!("powerio-vl-{}", bus.id)),
        )?;
        let configured = component_id("bus", &unused_id(&mut used, &format!("B{}", bus.id)))?;
        completed.substations.push(Substation {
            component: substation.clone(),
            country: None,
            operator: None,
            geographical_tags: Vec::new(),
        });
        completed.voltage_levels.push(VoltageLevel {
            component: level.clone(),
            substation: Some(substation),
            nominal_kv: bus.base_kv,
            low_voltage_limit_kv: Some(bus.vmin * bus.base_kv),
            high_voltage_limit_kv: Some(bus.vmax * bus.base_kv),
            topology_kind: TopologyKind::BusBreaker,
            buses: vec![bus.id],
        });
        add_configured_bus(&mut completed, bus, &level, &configured, diagnostics);
        diagnostics.push(
            &codes::EMIT_XIIDM.value_defaulted,
            format!(
                "derived voltage level `{}` and configured bus `{}` for uncovered bus {}",
                level.local_id(),
                configured.local_id(),
                bus.id
            ),
        );
    }
    Ok(Some(completed))
}

/// Attach each equipment terminal the stated hierarchy leaves out to its bus
/// in that hierarchy, so the equipment is written with a terminal.
///
/// A source can state a hierarchy for part of a network, as PSS/E substation
/// data does when it names only some equipment terminals. The writer groups
/// injections by bus, so an injection without a stated terminal still lands
/// in its bus's voltage level and needs a terminal there. A bus breaker level
/// takes the terminal on the bus's configured bus. A node breaker level takes
/// it on a new node, joined to the bus's node by an internal connection,
/// because an XIIDM node holds at most one equipment terminal. The preceding
/// pass supplies voltage levels for uncovered buses. Returns `None` when
/// nothing changes.
fn complete_stated_terminals(
    network: &BalancedNetwork,
    detailed: &DetailedConnectivity,
    diagnostics: &mut Diagnostics,
) -> Option<DetailedConnectivity> {
    let stated = detailed
        .terminals
        .iter()
        .map(|terminal| (&terminal.equipment, terminal.terminal))
        .collect::<HashSet<_>>();
    // The first voltage level, configured bus, and connectivity node stated
    // for each bus, looked up once per missing terminal; a linear search per
    // terminal is quadratic on a large partial hierarchy.
    let mut level_by_bus: HashMap<BusId, &VoltageLevel> = HashMap::new();
    for level in &detailed.voltage_levels {
        for bus in &level.buses {
            level_by_bus.entry(*bus).or_insert(level);
        }
    }
    let mut configured_by_bus: HashMap<(&ComponentId, BusId), &BusBreakerBus> = HashMap::new();
    for value in &detailed.bus_breaker_buses {
        if let Some(bus) = value.calculated_bus {
            configured_by_bus
                .entry((&value.voltage_level, bus))
                .or_insert(value);
        }
    }
    let mut node_by_bus: HashMap<(&ComponentId, BusId), &ConnectivityNode> = HashMap::new();
    for value in &detailed.connectivity_nodes {
        if let Some(bus) = value.calculated_bus {
            node_by_bus
                .entry((&value.voltage_level, bus))
                .or_insert(value);
        }
    }
    // Tie line and boundary line calculation records are written through
    // their tie or boundary line, which states its own terminal.
    let calculation_records = detailed
        .tie_lines
        .iter()
        .filter_map(|value| value.calculation_branch.as_ref())
        .chain(detailed.boundary_lines.iter().flat_map(|value| {
            value
                .calculation_load
                .iter()
                .chain(value.calculation_generator.iter())
        }))
        .collect::<HashSet<_>>();
    let mut missing = Vec::new();
    let mut unplaced_injections = Vec::new();
    // Each side is (terminal, bus, connected). A branch gains terminals only
    // when every side it lacks can be placed; the writer reports one it
    // cannot place whole.
    let mut want = |kind: &str, uid: Option<&str>, sides: &[(u8, BusId, bool)]| {
        let Some(component) = uid.and_then(|uid| ComponentId::new(kind, uid).ok()) else {
            return;
        };
        if calculation_records.contains(&component) {
            return;
        }
        let lacking = sides
            .iter()
            .filter(|(side, _, _)| !stated.contains(&(&component, *side)))
            .collect::<Vec<_>>();
        if lacking
            .iter()
            .all(|(_, bus, _)| level_by_bus.contains_key(bus))
        {
            missing.extend(
                lacking
                    .into_iter()
                    .map(|&(side, bus, connected)| (component.clone(), side, bus, connected)),
            );
        } else if sides.len() == 1 {
            unplaced_injections.push(format!("`{component}` at bus {}", sides[0].1));
        }
    };
    for value in network.loads() {
        want(
            "load",
            value.uid.as_deref(),
            &[(1, value.bus, value.in_service)],
        );
    }
    for value in network.generators() {
        want(
            "generator",
            value.uid.as_deref(),
            &[(1, value.bus, value.in_service)],
        );
    }
    for value in network.storage() {
        want(
            "storage",
            value.uid.as_deref(),
            &[(1, value.bus, value.in_service)],
        );
    }
    for value in network.shunts() {
        want(
            "shunt",
            value.uid.as_deref(),
            &[(1, value.bus, value.in_service)],
        );
    }
    for value in network.static_var_compensators() {
        want(
            "static_var_compensator",
            value.uid.as_deref(),
            &[(1, value.bus, value.in_service)],
        );
    }
    for value in network.branches() {
        want(
            "branch",
            value.uid.as_deref(),
            &[
                (1, value.from, value.in_service),
                (2, value.to, value.in_service),
            ],
        );
    }
    for value in network.transformers_3w() {
        let winding_in_service = value.winding_in_service();
        let sides = std::array::from_fn::<_, 3, _>(|index| {
            (
                u8::try_from(index + 1).expect("three windings"),
                value.windings[index].bus,
                value.in_service && winding_in_service[index],
            )
        });
        want("transformer_3w", value.uid.as_deref(), &sides);
    }
    if !unplaced_injections.is_empty() {
        diagnostics.push(
            &codes::EMIT_XIIDM.record_dropped,
            format!(
                "{} injection(s) sit at buses that no voltage level of the stated hierarchy contains and were not written: {}",
                unplaced_injections.len(),
                unplaced_injections.join(", "),
            ),
        );
    }
    if missing.is_empty() {
        return None;
    }
    let mut completed = detailed.clone();
    let mut attached = Vec::new();
    let mut connected_anyway = Vec::new();
    for (equipment, side, bus, connected) in missing {
        let Some(&level) = level_by_bus.get(&bus) else {
            continue;
        };
        let terminal = match level.topology_kind {
            TopologyKind::BusBreaker => {
                let Some(configured) = configured_by_bus.get(&(&level.component, bus)) else {
                    continue;
                };
                Terminal {
                    component: None,
                    equipment: equipment.clone(),
                    terminal: side,
                    voltage_level: level.component.clone(),
                    bus: connected.then(|| configured.component.clone()),
                    connectable_bus: Some(configured.component.clone()),
                    node: None,
                    connected,
                    active_power_mw: None,
                    reactive_power_mvar: None,
                }
            }
            TopologyKind::NodeBreaker => {
                let Some(existing) = node_by_bus.get(&(&level.component, bus)) else {
                    continue;
                };
                let Ok(node) = ComponentId::new(
                    "connectivity_node",
                    format!("powerio-terminal/{equipment}/{side}"),
                ) else {
                    continue;
                };
                completed.connectivity_nodes.push(ConnectivityNode {
                    component: node.clone(),
                    voltage_level: level.component.clone(),
                    node_number: None,
                    calculated_bus: Some(bus),
                });
                completed.internal_connections.push(InternalConnection {
                    voltage_level: level.component.clone(),
                    node1: existing.component.clone(),
                    node2: node.clone(),
                });
                if !connected {
                    connected_anyway.push(format!("`{equipment}` terminal {side}"));
                }
                Terminal {
                    component: None,
                    equipment: equipment.clone(),
                    terminal: side,
                    voltage_level: level.component.clone(),
                    bus: None,
                    connectable_bus: None,
                    node: Some(node),
                    connected: true,
                    active_power_mw: None,
                    reactive_power_mvar: None,
                }
            }
        };
        attached.push(format!(
            "`{equipment}` terminal {side} in `{}`",
            level.component.local_id()
        ));
        completed.terminals.push(terminal);
    }
    if attached.is_empty() {
        return None;
    }
    diagnostics.push(
        &codes::EMIT_XIIDM.value_defaulted,
        format!(
            "{} equipment terminal(s) the stated hierarchy leaves out were attached to their bus in it: {}",
            attached.len(),
            attached.join(", "),
        ),
    );
    if !connected_anyway.is_empty() {
        diagnostics.push(
            &codes::EMIT_XIIDM.field_dropped,
            format!(
                "{} out of service terminal(s) were attached to a node breaker voltage level through an internal connection and were emitted connected: {}",
                connected_anyway.len(),
                connected_anyway.join(", "),
            ),
        );
    }
    Some(completed)
}

/// Lookup tables used only while writing XIIDM. The parsed model keeps source
/// order in its vectors; each grouped vector below is filled in that same
/// order so indexing does not change emitted XML ordering.
struct XiidmWriteIndex<'a> {
    network: &'a BalancedNetwork,
    /// `true` when the caller supplied detailed terminals. In that case an
    /// absent terminal power value stays absent instead of being filled from
    /// the balanced calculation view.
    supplied_detailed_connectivity: bool,
    base_mva: f64,
    omitted_fields: HashSet<(ComponentId, OmittedFieldName)>,
    metadata: HashMap<ComponentId, &'a ComponentMetadata>,
    terminals: HashMap<(ComponentId, u8), &'a Terminal>,
    node_numbers: HashMap<ComponentId, i32>,
    voltage_levels: HashMap<ComponentId, &'a VoltageLevel>,
    buses: HashMap<BusId, &'a Bus>,
    levels_by_substation: HashMap<ComponentId, Vec<&'a VoltageLevel>>,
    bus_breaker_buses_by_level: HashMap<ComponentId, Vec<&'a BusBreakerBus>>,
    bus_breaker_bus_by_calculated_bus: HashMap<(ComponentId, BusId), &'a BusBreakerBus>,
    connectivity_node_by_calculated_bus: HashMap<(ComponentId, BusId), &'a ConnectivityNode>,
    calculated_buses_by_level: HashMap<ComponentId, Vec<&'a CalculatedBus>>,
    busbars_by_level: HashMap<ComponentId, Vec<&'a BusbarSection>>,
    switches_by_level: HashMap<ComponentId, Vec<&'a TopologySwitch>>,
    internal_connections_by_level: HashMap<ComponentId, Vec<&'a InternalConnection>>,
    loads_by_level: HashMap<ComponentId, Vec<&'a Load>>,
    generators_by_level: HashMap<ComponentId, Vec<&'a Generator>>,
    storage_by_level: HashMap<ComponentId, Vec<&'a Storage>>,
    shunts_by_level: HashMap<ComponentId, Vec<&'a Shunt>>,
    svcs_by_level: HashMap<ComponentId, Vec<&'a StaticVarCompensator>>,
    boundaries_by_level: HashMap<ComponentId, Vec<&'a BoundaryLine>>,
    vscs_by_level: HashMap<ComponentId, Vec<&'a VoltageSourceConverter>>,
    lccs_by_level: HashMap<ComponentId, Vec<&'a LineCommutatedConverter>>,
    converter_dc_terminals: HashMap<ComponentId, (&'a DcTerminal, &'a DcTerminal)>,
    hvdc_converters_by_level: HashMap<ComponentId, Vec<(&'a Hvdc, u8)>>,
    transformers_by_substation: HashMap<ComponentId, Vec<&'a Branch>>,
    transformers_3w_by_substation: HashMap<ComponentId, Vec<&'a Transformer3W>>,
    transformer_substations: HashMap<ComponentId, ComponentId>,
    transformer_3w_substations: HashMap<ComponentId, ComponentId>,
    tap_changers: HashMap<(ComponentId, u8), Vec<&'a NetworkTapChanger>>,
    operational_limits: HashMap<ComponentId, Vec<&'a OperationalLimitGroup>>,
    reactive_limits: HashMap<ComponentId, &'a EquipmentReactiveLimits>,
    terminal_solution: HashSet<ComponentId>,
    tie_calculation_branches: HashSet<ComponentId>,
    boundary_calculation_loads: HashSet<ComponentId>,
    boundary_calculation_generators: HashSet<ComponentId>,
    // Track only connectables named by extensions. A terminal in the input
    // is insufficient: its equipment or containing hierarchy may be omitted.
    extension_targets: HashMap<ComponentId, Cell<bool>>,
    /// The SlackTerminal candidates, computed once per write.
    slack_terminal: Vec<TerminalReference>,
}

impl<'a> XiidmWriteIndex<'a> {
    fn new(
        network: &'a BalancedNetwork,
        detailed: &'a DetailedConnectivity,
        slack_terminal: &[TerminalReference],
    ) -> Result<Self> {
        let metadata = detailed
            .component_metadata
            .iter()
            .map(|value| (value.component.clone(), value))
            .collect();
        let terminals = detailed
            .terminals
            .iter()
            .map(|value| ((value.equipment.clone(), value.terminal), value))
            .collect::<HashMap<_, _>>();
        let mut node_numbers = HashMap::new();
        let mut used_node_numbers: HashMap<ComponentId, HashSet<i32>> = HashMap::new();
        for value in &detailed.connectivity_nodes {
            let Some(number) = value.node_number else {
                continue;
            };
            if !used_node_numbers
                .entry(value.voltage_level.clone())
                .or_default()
                .insert(number)
            {
                return Err(Error::Emit {
                    format: FORMAT,
                    message: format!(
                        "node breaker voltage level `{}` repeats node number {number}",
                        value.voltage_level
                    ),
                });
            }
            node_numbers.insert(value.component.clone(), number);
        }
        let mut next_node_number: HashMap<ComponentId, i32> = HashMap::new();
        for value in &detailed.connectivity_nodes {
            if value.node_number.is_some() {
                continue;
            }
            let used = used_node_numbers
                .entry(value.voltage_level.clone())
                .or_default();
            let next = next_node_number
                .entry(value.voltage_level.clone())
                .or_insert(0);
            while used.contains(next) {
                *next = next.checked_add(1).ok_or_else(|| Error::Emit {
                    format: FORMAT,
                    message: format!(
                        "node breaker voltage level `{}` has no available XIIDM node number",
                        value.voltage_level
                    ),
                })?;
            }
            let number = *next;
            used.insert(number);
            node_numbers.insert(value.component.clone(), number);
            *next = next.checked_add(1).unwrap_or(i32::MAX);
        }
        let voltage_levels = detailed
            .voltage_levels
            .iter()
            .map(|value| (value.component.clone(), value))
            .collect::<HashMap<_, _>>();
        let buses = network
            .buses()
            .iter()
            .map(|value| (value.id, value))
            .collect();
        let fallback_substation =
            component_id("substation", "powerio-substation").expect("static component identity");
        let mut levels_by_substation: HashMap<ComponentId, Vec<&VoltageLevel>> = HashMap::new();
        let mut levels_by_bus: HashMap<BusId, Vec<ComponentId>> = HashMap::new();
        for level in &detailed.voltage_levels {
            levels_by_substation
                .entry(
                    level
                        .substation
                        .clone()
                        .unwrap_or_else(|| fallback_substation.clone()),
                )
                .or_default()
                .push(level);
            for bus in &level.buses {
                levels_by_bus
                    .entry(*bus)
                    .or_default()
                    .push(level.component.clone());
            }
        }

        let mut index = Self {
            network,
            supplied_detailed_connectivity: network.detailed_connectivity().is_some(),
            base_mva: network.base_mva(),
            omitted_fields: detailed
                .omitted_fields
                .iter()
                .map(|value| (value.component.clone(), value.field))
                .collect(),
            metadata,
            terminals,
            node_numbers,
            voltage_levels,
            buses,
            levels_by_substation,
            bus_breaker_buses_by_level: HashMap::new(),
            bus_breaker_bus_by_calculated_bus: HashMap::new(),
            connectivity_node_by_calculated_bus: HashMap::new(),
            calculated_buses_by_level: HashMap::new(),
            busbars_by_level: HashMap::new(),
            switches_by_level: HashMap::new(),
            internal_connections_by_level: HashMap::new(),
            loads_by_level: HashMap::new(),
            generators_by_level: HashMap::new(),
            storage_by_level: HashMap::new(),
            shunts_by_level: HashMap::new(),
            svcs_by_level: HashMap::new(),
            boundaries_by_level: HashMap::new(),
            vscs_by_level: HashMap::new(),
            lccs_by_level: HashMap::new(),
            converter_dc_terminals: HashMap::new(),
            hvdc_converters_by_level: HashMap::new(),
            transformers_by_substation: HashMap::new(),
            transformers_3w_by_substation: HashMap::new(),
            transformer_substations: HashMap::new(),
            transformer_3w_substations: HashMap::new(),
            tap_changers: HashMap::new(),
            operational_limits: HashMap::new(),
            reactive_limits: HashMap::new(),
            terminal_solution: HashSet::new(),
            tie_calculation_branches: HashSet::new(),
            boundary_calculation_loads: HashSet::new(),
            boundary_calculation_generators: HashSet::new(),
            extension_targets: HashMap::new(),
            slack_terminal: slack_terminal.to_vec(),
        };

        for generator in network.generators() {
            if generator.active_power_control.is_some() {
                let id = generator.uid.as_deref().expect("prepared identity");
                index
                    .extension_targets
                    .insert(component_id("generator", id)?, Cell::new(false));
            }
        }
        for storage in network.storage() {
            if storage.active_power_control.is_some() {
                let id = storage.uid.as_deref().expect("prepared identity");
                index
                    .extension_targets
                    .insert(component_id("storage", id)?, Cell::new(false));
            }
        }
        for reference in slack_terminal {
            index
                .extension_targets
                .insert(reference.equipment.clone(), Cell::new(false));
        }

        for value in &detailed.bus_breaker_buses {
            index
                .bus_breaker_buses_by_level
                .entry(value.voltage_level.clone())
                .or_default()
                .push(value);
            if let Some(bus) = value.calculated_bus {
                index
                    .bus_breaker_bus_by_calculated_bus
                    .entry((value.voltage_level.clone(), bus))
                    .or_insert(value);
            }
        }
        for value in &detailed.connectivity_nodes {
            if let Some(bus) = value.calculated_bus {
                index
                    .connectivity_node_by_calculated_bus
                    .entry((value.voltage_level.clone(), bus))
                    .or_insert(value);
            }
        }
        for value in &detailed.calculated_buses {
            index
                .calculated_buses_by_level
                .entry(value.voltage_level.clone())
                .or_default()
                .push(value);
        }
        for value in &detailed.busbar_sections {
            index
                .busbars_by_level
                .entry(value.voltage_level.clone())
                .or_default()
                .push(value);
        }
        for value in &detailed.switches {
            index
                .switches_by_level
                .entry(value.voltage_level.clone())
                .or_default()
                .push(value);
        }
        for value in &detailed.internal_connections {
            index
                .internal_connections_by_level
                .entry(value.voltage_level.clone())
                .or_default()
                .push(value);
        }
        for value in &detailed.boundary_lines {
            index
                .boundaries_by_level
                .entry(value.voltage_level.clone())
                .or_default()
                .push(value);
            if let Some(component) = &value.calculation_load {
                index.boundary_calculation_loads.insert(component.clone());
            }
            if let Some(component) = &value.calculation_generator {
                index
                    .boundary_calculation_generators
                    .insert(component.clone());
            }
        }
        for value in &detailed.voltage_source_converters {
            index.converter_dc_terminals.insert(
                value.component.clone(),
                (&value.dc_terminal1, &value.dc_terminal2),
            );
            if let Some(terminal) = index.terminal(&value.component, 1) {
                index
                    .vscs_by_level
                    .entry(terminal.voltage_level.clone())
                    .or_default()
                    .push(value);
            }
        }
        for value in &detailed.line_commutated_converters {
            index.converter_dc_terminals.insert(
                value.component.clone(),
                (&value.dc_terminal1, &value.dc_terminal2),
            );
            if let Some(terminal) = index.terminal(&value.component, 1) {
                index
                    .lccs_by_level
                    .entry(terminal.voltage_level.clone())
                    .or_default()
                    .push(value);
            }
        }
        for value in &detailed.tap_changers {
            index
                .tap_changers
                .entry((value.transformer.clone(), value.winding))
                .or_default()
                .push(value);
        }
        for value in &detailed.operational_limit_groups {
            index
                .operational_limits
                .entry(value.equipment.clone())
                .or_default()
                .push(value);
        }
        for value in &detailed.equipment_reactive_limits {
            index
                .reactive_limits
                .entry(value.equipment.clone())
                .or_insert(value);
        }
        for value in &detailed.terminals {
            if value.active_power_mw.is_some() || value.reactive_power_mvar.is_some() {
                index.terminal_solution.insert(value.equipment.clone());
            }
        }
        for value in &detailed.tie_lines {
            if let Some(component) = &value.calculation_branch {
                index.tie_calculation_branches.insert(component.clone());
            }
        }

        macro_rules! group_by_bus {
            ($values:expr, $field:ident) => {
                for value in $values {
                    if let Some(levels) = levels_by_bus.get(&value.bus) {
                        for level in levels {
                            index.$field.entry(level.clone()).or_default().push(value);
                        }
                    }
                }
            };
        }
        group_by_bus!(network.loads(), loads_by_level);
        group_by_bus!(network.generators(), generators_by_level);
        group_by_bus!(network.storage(), storage_by_level);
        group_by_bus!(network.shunts(), shunts_by_level);
        group_by_bus!(network.static_var_compensators(), svcs_by_level);

        for line in network.hvdc() {
            for side in 1..=2 {
                let bus = if hvdc_original_side_is_from(line, side) {
                    line.from
                } else {
                    line.to
                };
                if let Some(levels) = levels_by_bus.get(&bus) {
                    for level in levels {
                        index
                            .hvdc_converters_by_level
                            .entry(level.clone())
                            .or_default()
                            .push((line, side));
                    }
                }
            }
        }

        for branch in network
            .branches()
            .iter()
            .filter(|value| value.is_transformer())
        {
            let Some(id) = branch.uid.as_deref() else {
                continue;
            };
            let component = component_id("branch", id).expect("prepared identity");
            if let Some(substation) = index.common_substation(&component, 2) {
                index
                    .transformer_substations
                    .insert(component, substation.clone());
                index
                    .transformers_by_substation
                    .entry(substation)
                    .or_default()
                    .push(branch);
            }
        }
        for transformer in network.transformers_3w() {
            let Some(id) = transformer.uid.as_deref() else {
                continue;
            };
            let component = component_id("transformer_3w", id).expect("prepared identity");
            if let Some(substation) = index.common_substation(&component, 3) {
                index
                    .transformer_3w_substations
                    .insert(component, substation.clone());
                index
                    .transformers_3w_by_substation
                    .entry(substation)
                    .or_default()
                    .push(transformer);
            }
        }
        Ok(index)
    }

    fn metadata(&self, component: &ComponentId) -> Option<&'a ComponentMetadata> {
        self.metadata.get(component).copied()
    }

    fn extension_target_was_emitted(&self, component: &ComponentId) -> bool {
        self.extension_targets.get(component).is_some_and(Cell::get)
    }

    fn is_omitted(&self, component: &ComponentId, field: OmittedFieldName) -> bool {
        self.omitted_fields.contains(&(component.clone(), field))
    }

    fn terminal(&self, component: &ComponentId, side: u8) -> Option<&'a Terminal> {
        self.terminals.get(&(component.clone(), side)).copied()
    }

    fn node_number(&self, component: &ComponentId) -> Option<i32> {
        self.node_numbers.get(component).copied()
    }

    fn bus(&self, id: BusId) -> &'a Bus {
        self.buses.get(&id).copied().expect("checked bus reference")
    }

    fn common_substation(&self, component: &ComponentId, sides: u8) -> Option<ComponentId> {
        let first_level = &self.terminal(component, 1)?.voltage_level;
        let first = self.voltage_levels.get(first_level)?.substation.clone()?;
        (2..=sides)
            .all(|side| {
                self.terminal(component, side)
                    .and_then(|terminal| self.voltage_levels.get(&terminal.voltage_level))
                    .and_then(|level| level.substation.as_ref())
                    == Some(&first)
            })
            .then_some(first)
    }
}

/// Project transformers whose terminal voltage levels belong to different
/// substations into IIDM's single-substation transformer hierarchy. The
/// balanced transformer remains unchanged; only its output containers join.
fn collapse_cross_substation_transformers(
    network: &BalancedNetwork,
    detailed: &DetailedConnectivity,
    diagnostics: &mut Diagnostics,
) -> Option<DetailedConnectivity> {
    let substation_indices = detailed
        .substations
        .iter()
        .enumerate()
        .map(|(index, substation)| (substation.component.clone(), index))
        .collect::<HashMap<_, _>>();
    let level_substations = detailed
        .voltage_levels
        .iter()
        .filter_map(|level| {
            level
                .substation
                .as_ref()
                .map(|substation| (level.component.clone(), substation.clone()))
        })
        .collect::<HashMap<_, _>>();
    let terminal_substations = detailed
        .terminals
        .iter()
        .filter_map(|terminal| {
            let substation = level_substations.get(&terminal.voltage_level)?;
            Some((
                (terminal.equipment.clone(), terminal.terminal),
                substation.clone(),
            ))
        })
        .collect::<HashMap<_, _>>();
    let mut union = UnionFind::new(detailed.substations.len());
    let mut joined_transformers = 0usize;
    {
        let mut join = |component: &ComponentId, sides: u8| {
            let substations = (1..=sides)
                .filter_map(|side| terminal_substations.get(&(component.clone(), side)))
                .filter_map(|substation| substation_indices.get(substation).copied())
                .collect::<BTreeSet<_>>();
            if substations.len() <= 1 {
                return false;
            }
            joined_transformers += 1;
            let first = *substations
                .first()
                .expect("a nonempty set has a first item");
            for other in substations.into_iter().skip(1) {
                union.union(first, other);
            }
            true
        };
        for branch in network
            .branches()
            .iter()
            .filter(|branch| branch.is_transformer())
        {
            if let Some(uid) = branch.uid.as_deref() {
                for component_type in ["branch", "transformer"] {
                    if component_id(component_type, uid).is_ok_and(|component| join(&component, 2))
                    {
                        break;
                    }
                }
            }
        }
        for transformer in network.transformers_3w() {
            if let Some(uid) = transformer.uid.as_deref() {
                for component_type in ["transformer_3w", "branch", "transformer"] {
                    if component_id(component_type, uid).is_ok_and(|component| join(&component, 3))
                    {
                        break;
                    }
                }
            }
        }
    }
    if joined_transformers == 0 {
        return None;
    }

    let mut groups = HashMap::<usize, Vec<ComponentId>>::new();
    for (index, substation) in detailed.substations.iter().enumerate() {
        groups
            .entry(union.find(index))
            .or_default()
            .push(substation.component.clone());
    }
    let mut replacements = HashMap::new();
    let mut joined_substations = 0usize;
    let mut joined_groups = 0usize;
    for group in groups.values().filter(|group| group.len() > 1) {
        let representative = group
            .iter()
            .min()
            .expect("a nonempty group has a representative")
            .clone();
        joined_groups += 1;
        joined_substations += group.len();
        for substation in group {
            replacements.insert(substation.clone(), representative.clone());
        }
    }

    let mut projected = detailed.clone();
    projected.substations.retain(|substation| {
        replacements
            .get(&substation.component)
            .is_none_or(|representative| representative == &substation.component)
    });
    for level in &mut projected.voltage_levels {
        if let Some(substation) = &level.substation
            && let Some(representative) = replacements.get(substation)
        {
            level.substation = Some(representative.clone());
        }
    }
    for subnetwork in &mut projected.subnetworks {
        for component in &mut subnetwork.components {
            if let Some(representative) = replacements.get(component) {
                component.clone_from(representative);
            }
        }
        subnetwork.components.sort();
        subnetwork.components.dedup();
    }
    diagnostics.push(
        &codes::EMIT_XIIDM.value_collapsed,
        format!(
            "{joined_transformers} transformer(s) connect voltage levels in different substations; IIDM requires one containing substation per transformer, so {joined_substations} source substation records were joined into {joined_groups} output group(s), and each group retains one substation's fields and metadata"
        ),
    );
    Some(projected)
}

fn register_xiidm_document_id<'a>(
    ids: &mut HashMap<&'a str, &'static str>,
    id: &'a str,
    kind: &'static str,
) -> Result<()> {
    if let Some(previous_kind) = ids.insert(id, kind) {
        return Err(Error::Emit {
            format: FORMAT,
            message: format!(
                "document id `{id}` is used by both {previous_kind} and {kind}; XIIDM document ids must be unique"
            ),
        });
    }
    Ok(())
}

fn validate_xiidm_equipment_uid_uniqueness(
    network: &BalancedNetwork,
    emit_detailed_connectivity: bool,
) -> Result<HashMap<&str, &'static str>> {
    let mut omitted_calculation_ids = HashSet::<(&str, &str)>::new();
    if emit_detailed_connectivity && let Some(detailed) = network.detailed_connectivity() {
        for boundary in &detailed.boundary_lines {
            if let Some(id) = &boundary.calculation_load {
                omitted_calculation_ids.insert(("load", id.local_id()));
            }
            if let Some(id) = &boundary.calculation_generator {
                omitted_calculation_ids.insert(("generator", id.local_id()));
            }
        }
        for tie in &detailed.tie_lines {
            if let Some(id) = &tie.calculation_branch {
                omitted_calculation_ids.insert(("branch", id.local_id()));
            }
        }
    }

    let mut equipment_ids = HashMap::<&str, &'static str>::new();
    if emit_detailed_connectivity && let Some(detailed) = network.detailed_connectivity() {
        for boundary in &detailed.boundary_lines {
            register_xiidm_document_id(
                &mut equipment_ids,
                boundary.component.local_id(),
                "boundary line",
            )?;
        }
        for tie in &detailed.tie_lines {
            register_xiidm_document_id(&mut equipment_ids, tie.component.local_id(), "tie line")?;
        }
    }

    macro_rules! register_ids {
        ($records:expr, $kind:literal) => {
            let mut observed_calculation_ids = HashSet::<&str>::new();
            for record in $records {
                if let Some(uid) = record.uid.as_deref() {
                    if omitted_calculation_ids.contains(&($kind, uid)) {
                        if !observed_calculation_ids.insert(uid) {
                            return Err(Error::Emit {
                                format: FORMAT,
                                message: format!(
                                    "calculation-only {} uid `{uid}` occurs in multiple records; XIIDM emission would omit duplicate equipment",
                                    $kind
                                ),
                            });
                        }
                        continue;
                    }
                    register_xiidm_document_id(&mut equipment_ids, uid, $kind)?;
                }
            }
        };
    }
    register_ids!(network.loads(), "load");
    register_ids!(network.generators(), "generator");
    register_ids!(network.storage(), "storage");
    register_ids!(network.shunts(), "shunt");
    register_ids!(network.static_var_compensators(), "static var compensator");
    register_ids!(network.branches(), "branch");
    register_ids!(network.switches(), "switch");
    register_ids!(network.hvdc(), "HVDC line");

    let mut detailed_vsc_ids = HashSet::new();
    let mut detailed_lcc_ids = HashSet::new();
    if emit_detailed_connectivity && let Some(detailed) = network.detailed_connectivity() {
        for node in &detailed.dc_nodes {
            register_xiidm_document_id(&mut equipment_ids, node.component.local_id(), "DC node")?;
        }
        for ground in &detailed.dc_grounds {
            register_xiidm_document_id(
                &mut equipment_ids,
                ground.component.local_id(),
                "DC ground",
            )?;
        }
        for line in &detailed.dc_lines {
            register_xiidm_document_id(&mut equipment_ids, line.component.local_id(), "DC line")?;
        }
        for switch in &detailed.dc_switches {
            register_xiidm_document_id(
                &mut equipment_ids,
                switch.component.local_id(),
                "DC switch",
            )?;
        }
        for converter in &detailed.voltage_source_converters {
            let id = converter.component.local_id();
            register_xiidm_document_id(&mut equipment_ids, id, "VSC converter station")?;
            detailed_vsc_ids.insert(id);
        }
        for converter in &detailed.line_commutated_converters {
            let id = converter.component.local_id();
            register_xiidm_document_id(&mut equipment_ids, id, "LCC converter station")?;
            detailed_lcc_ids.insert(id);
        }
    }
    for line in network.hvdc() {
        for converter in [line.converter1.as_ref(), line.converter2.as_ref()]
            .into_iter()
            .flatten()
        {
            let id = converter.component.local_id();
            let already_emitted = match converter.kind {
                crate::network::HvdcConverterKind::Vsc => detailed_vsc_ids.contains(id),
                crate::network::HvdcConverterKind::Lcc => detailed_lcc_ids.contains(id),
            };
            if !already_emitted {
                register_xiidm_document_id(&mut equipment_ids, id, "HVDC converter station")?;
            }
        }
    }
    register_ids!(network.transformers_3w(), "three-winding transformer");
    Ok(equipment_ids)
}

/// The emission order is hierarchical. Count each tag across all voltage
/// levels and subnetworks. Only rows actually written occupy a position.
struct IidmRows<'a> {
    map: ElementMapBuilder,
    branches: HashMap<&'a str, usize>,
    generators: HashMap<&'a str, usize>,
    bus_rows: HashMap<BusId, Option<RowRef>>,
    next_bus: usize,
    next_generator: usize,
    next_line: usize,
    next_transformer: usize,
}

impl<'a> IidmRows<'a> {
    fn new(network: &'a BalancedNetwork, target: TargetFormat) -> Self {
        Self {
            map: element_map::builder(network, target),
            branches: network
                .branches()
                .iter()
                .enumerate()
                .filter_map(|(i, b)| Some((b.uid.as_deref()?, i)))
                .collect(),
            generators: network
                .generators()
                .iter()
                .enumerate()
                .filter_map(|(i, g)| Some((g.uid.as_deref()?, i)))
                .collect(),
            bus_rows: HashMap::new(),
            next_bus: 0,
            next_generator: 0,
            next_line: 0,
            next_transformer: 0,
        }
    }

    fn bus(&mut self, calculated: Option<BusId>, key: Option<&str>) {
        let mut row = RowRef::new("bus", self.next_bus);
        self.next_bus += 1;
        if let Some(key) = key {
            row = row.with_key(key);
        }
        if let Some(bus) = calculated {
            // A closed switch can merge several configured buses into one
            // calculation bus. No single emitted row identifies that bus.
            self.bus_rows
                .entry(bus)
                .and_modify(|entry| *entry = None)
                .or_insert(Some(row));
        }
    }

    fn generator(&mut self, id: &str) {
        let row = RowRef::new("generator", self.next_generator).with_key(id);
        self.next_generator += 1;
        if let Some(&position) = self.generators.get(id) {
            self.map.generator(position, row);
        }
    }

    fn branch(&mut self, id: &str, transformer: bool) {
        let (tag, next) = if transformer {
            ("twoWindingsTransformer", &mut self.next_transformer)
        } else {
            ("line", &mut self.next_line)
        };
        let row = RowRef::new(tag, *next).with_key(id);
        *next += 1;
        if let Some(&position) = self.branches.get(id) {
            // Both tags preserve the order of the two terminals.
            self.map.branch(position, row, false);
        }
    }

    fn finish(mut self, network: &BalancedNetwork) -> ElementMapBuilder {
        for (position, bus) in network.buses().iter().enumerate() {
            if let Some(Some(row)) = self.bus_rows.remove(&bus.id) {
                self.map.bus(position, row);
            }
        }
        self.map
    }
}

pub(crate) fn write_xiidm(network: &BalancedNetwork) -> Result<TextEmission> {
    write_iidm(network, TargetFormat::Xiidm)
}

fn write_iidm(network: &BalancedNetwork, target: TargetFormat) -> Result<TextEmission> {
    // Every ohm and siemens value is a per unit value times a base over the
    // system base; refuse a base none can be formed over.
    network.check_base_mva()?;
    let unstated_nominal_voltage = super::unstated_nominal_voltage(network);
    let unbounded_reactive_limits = super::unbounded_reactive_limits(network);
    let mut prepared_network = None;
    let mut converter_model_losses = Vec::new();
    if has_missing_component_ids(network)
        || unstated_nominal_voltage.is_some()
        || unbounded_reactive_limits > 0
        || !network.hvdc().iter().all(states_converter_model)
    {
        let mut prepared = network.clone();
        prepared.assign_missing_component_ids();
        for bus in prepared.buses_mut() {
            if !super::states_nominal_voltage(bus) {
                bus.base_kv = super::SUBSTITUTE_NOMINAL_KV;
            }
        }
        super::substitute_unbounded_reactive_limits(&mut prepared);
        converter_model_losses = substitute_converter_model(&mut prepared);
        prepared_network = Some(prepared);
    }
    let network = prepared_network.as_ref().unwrap_or(network);
    network.validate().map_err(|error| Error::Emit {
        format: FORMAT,
        message: format!("network validation failed before XIIDM emission: {error}"),
    })?;
    let emit_detailed_connectivity = network
        .detailed_connectivity()
        .as_deref()
        .is_some_and(|detailed| network.buses().is_empty() || !detailed.voltage_levels.is_empty());
    let equipment_ids =
        validate_xiidm_equipment_uid_uniqueness(network, emit_detailed_connectivity)?;
    let mut rows = IidmRows::new(network, target);
    let mut diagnostics = Diagnostics::new();
    diagnose_unwritten_bus_areas(network, &mut diagnostics);
    if (network.base_mva() - DEFAULT_BASE_MVA).abs() > 1e-9 {
        diagnostics.push(
            &codes::EMIT_XIIDM.value_substituted,
            format!(
                "system base {} MVA: XIIDM carries no MVA base, so a reparse lands per-unit values on {DEFAULT_BASE_MVA} MVA",
                network.base_mva()
            ),
        );
    }
    if unbounded_reactive_limits > 0 {
        diagnostics.push(
            &codes::EMIT_XIIDM.value_substituted,
            format!(
                "{unbounded_reactive_limits} unbounded reactive limit(s) written as the largest finite double: an XIIDM `minMaxReactiveLimits` states minQ and maxQ as numbers and has no spelling for an absent bound, which is how PowSybl states one"
            ),
        );
    }
    if let Some((count, buses)) = &unstated_nominal_voltage {
        diagnostics.push(
            &codes::EMIT_XIIDM.value_substituted,
            format!(
                "{count} bus(es) state no nominal voltage; an XIIDM voltage level requires one, so each was written at {} kV, on which the ohm, siemens, and kV values are computed: bus {buses}",
                super::SUBSTITUTE_NOMINAL_KV,
            ),
        );
    }
    for message in converter_model_losses {
        diagnostics.push(&codes::EMIT_XIIDM.field_dropped, message);
    }
    // A winding status and the rating sets beyond rate_a, rate_b, and
    // rate_c are written as each terminal's connection and further limit
    // groups when the writer derives the hierarchy; a supplied hierarchy
    // states its own terminals and limit groups.
    if emit_detailed_connectivity {
        super::warn_winding_rating_sets(&codes::EMIT_XIIDM, "XIIDM", network, &mut diagnostics);
        super::warn_winding_status_collapsed(
            &codes::EMIT_XIIDM,
            "XIIDM",
            network,
            &mut diagnostics,
        );
    }
    validate_xiidm_hvdc_emission(network)?;
    let metadata = network.case_metadata();
    let case_date = metadata.case_date.as_deref().unwrap_or_else(|| {
        diagnostics.push(
            &codes::EMIT_XIIDM.value_defaulted,
            format!("XIIDM requires `case_date`; emitted `{DEFAULT_CASE_DATE}`"),
        );
        DEFAULT_CASE_DATE
    });
    let forecast_distance = metadata.forecast_distance.unwrap_or_else(|| {
        diagnostics.push(
            &codes::EMIT_XIIDM.value_defaulted,
            "XIIDM requires `forecast_distance`; emitted `0`",
        );
        0
    });
    let source_model_format = metadata.source_model_format.as_deref().unwrap_or_else(|| {
        diagnostics.push(
            &codes::EMIT_XIIDM.value_defaulted,
            format!(
                "XIIDM requires `source_model_format`; emitted `{DEFAULT_SOURCE_MODEL_FORMAT}`"
            ),
        );
        DEFAULT_SOURCE_MODEL_FORMAT
    });
    let declared_validation = metadata
        .minimum_validation_level
        .as_deref()
        .unwrap_or_else(|| {
            diagnostics.push(
                &codes::EMIT_XIIDM.value_defaulted,
                format!(
                    "XIIDM requires `minimum_validation_level`; emitted `{DEFAULT_VALIDATION_LEVEL}`"
                ),
            );
            DEFAULT_VALIDATION_LEVEL
        });
    let detailed = network.detailed_connectivity().as_deref();
    let has_omitted_required_fields = detailed.is_some_and(|value| {
        value
            .omitted_fields
            .iter()
            .any(|omitted| omission_requires_equipment_validation(network, omitted))
    });
    let equipment_mode = declared_validation == "EQUIPMENT"
        || has_omitted_required_fields
        || detailed.is_some_and(|value| {
            value.subnetworks.iter().any(|subnetwork| {
                subnetwork.case_metadata.minimum_validation_level.as_deref() == Some("EQUIPMENT")
            })
        });
    if has_omitted_required_fields && declared_validation != "EQUIPMENT" {
        diagnostics.push(
            &codes::EMIT_XIIDM.value_defaulted,
            "XIIDM fields recorded as omitted require equipment validation; emitted `minimumValidationLevel=\"EQUIPMENT\"`",
        );
    }
    let validation = if equipment_mode {
        "EQUIPMENT"
    } else {
        declared_validation
    };
    let namespace = if equipment_mode {
        EQUIPMENT_NAMESPACE
    } else {
        NAMESPACE
    };
    let active_power_control_namespace = network
        .generators()
        .iter()
        .any(|value| value.active_power_control.is_some())
        || network
            .storage()
            .iter()
            .any(|value| value.active_power_control.is_some());
    let active_power_control_namespace = active_power_control_namespace.then_some(format!(
        " xmlns:apc=\"{ACTIVE_POWER_CONTROL_NAMESPACE_V1_2}\""
    ));
    let slack_terminal = slack_terminal_candidates(network);
    let slack_terminal_namespace = (!slack_terminal.is_empty())
        .then_some(format!(" xmlns:slt=\"{SLACK_TERMINAL_NAMESPACE}\""));
    let mut output = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<iidm:network xmlns:iidm=\"{namespace}\"{}{} id=\"{}\" caseDate=\"{}\" forecastDistance=\"{forecast_distance}\" sourceFormat=\"{}\" minimumValidationLevel=\"{}\">\n",
        active_power_control_namespace.as_deref().unwrap_or(""),
        slack_terminal_namespace.as_deref().unwrap_or(""),
        xml(network.name()),
        xml(case_date),
        xml(source_model_format),
        xml(validation),
    );
    if let Some(detailed) = network
        .detailed_connectivity()
        .as_deref()
        .filter(|detailed| network.buses().is_empty() || !detailed.voltage_levels.is_empty())
    {
        diagnose_xiidm_projection(detailed, &mut diagnostics)?;
        let levels = complete_voltage_levels(network, detailed, &equipment_ids, &mut diagnostics)?;
        let detailed = levels.as_ref().unwrap_or(detailed);
        let completed = complete_stated_terminals(network, detailed, &mut diagnostics);
        let detailed = completed.as_ref().unwrap_or(detailed);
        let projected = collapse_cross_substation_transformers(network, detailed, &mut diagnostics);
        let detailed = projected.as_ref().unwrap_or(detailed);
        validate_xiidm_tap_changers(detailed)?;
        validate_xiidm_reactive_limits(detailed)?;
        validate_xiidm_dc_emission(detailed)?;
        let index = XiidmWriteIndex::new(network, detailed, &slack_terminal)?;
        let network_component = component_id("balanced_network", network.name())?;
        write_identifiable_children_at(index.metadata(&network_component), 2, &mut output);
        let mut contained = HashSet::new();
        for subnetwork in &detailed.subnetworks {
            if subnetwork.parent != network_component {
                return Err(Error::Emit {
                    format: FORMAT,
                    message: format!(
                        "subnetwork `{}` is not contained directly by `{network_component}`",
                        subnetwork.component.local_id()
                    ),
                });
            }
            for component in &subnetwork.components {
                if !contained.insert(component.clone()) {
                    return Err(Error::Emit {
                        format: FORMAT,
                        message: format!(
                            "component `{component}` belongs to more than one XIIDM subnetwork"
                        ),
                    });
                }
            }
            write_subnetwork(
                network,
                detailed,
                &index,
                subnetwork,
                &mut output,
                &mut diagnostics,
                &mut rows,
            )?;
        }
        let root_components = |component: &ComponentId| !contained.contains(component);
        write_detailed_body(
            network,
            detailed,
            &index,
            &root_components,
            &mut output,
            &mut diagnostics,
            &mut rows,
        );
        write_active_power_control_extensions(
            network,
            &index,
            &root_components,
            2,
            &mut output,
            &mut diagnostics,
        )?;
        write_slack_terminal_extension(
            &slack_terminal,
            &index,
            &root_components,
            2,
            &mut output,
            &mut diagnostics,
        );
        output.push_str("</iidm:network>\n");
        return Ok(TextEmission::new(output, diagnostics).with_element_map(rows.finish(network)));
    }
    diagnostics.push(
        &codes::EMIT_XIIDM.value_defaulted,
        "the network has no complete substation or voltage level hierarchy; XIIDM hierarchy was derived from buses",
    );
    let mut detailed = derive_detailed_connectivity(network, &mut diagnostics)?;
    validate_derived_xiidm_bus_equipment_ids(network)?;
    if let Some(supplied) = network.detailed_connectivity() {
        detailed.omitted_fields.clone_from(&supplied.omitted_fields);
        // Supplied metadata wins; the derived bus names fill in the rest.
        let derived = std::mem::take(&mut detailed.component_metadata);
        detailed
            .component_metadata
            .clone_from(&supplied.component_metadata);
        for metadata in derived {
            if !supplied
                .component_metadata
                .iter()
                .any(|value| value.component == metadata.component)
            {
                detailed.component_metadata.push(metadata);
            }
        }
    }
    validate_xiidm_tap_changers(&detailed)?;
    validate_xiidm_reactive_limits(&detailed)?;
    validate_xiidm_dc_emission(&detailed)?;
    let index = XiidmWriteIndex::new(network, &detailed, &slack_terminal)?;
    write_detailed_body(
        network,
        &detailed,
        &index,
        &|_| true,
        &mut output,
        &mut diagnostics,
        &mut rows,
    );
    write_active_power_control_extensions(
        network,
        &index,
        &|_| true,
        2,
        &mut output,
        &mut diagnostics,
    )?;
    write_slack_terminal_extension(
        &slack_terminal,
        &index,
        &|_| true,
        2,
        &mut output,
        &mut diagnostics,
    );
    output.push_str("</iidm:network>\n");
    Ok(TextEmission::new(output, diagnostics).with_element_map(rows.finish(network)))
}

/// Write the network as PowSybl JIIDM 1.17: the fresh XIIDM 1.17 tree in
/// PowSybl's JSON layout. Repeated elements become arrays under PowSybl's
/// plural field names, attributes become typed scalars, and each element's
/// attributes follow the order PowSybl's sequential JSON reader consumes
/// them in.
pub(crate) fn write_jiidm(network: &BalancedNetwork) -> Result<TextEmission> {
    let emission = write_iidm(network, TargetFormat::Jiidm)?;
    let text = xiidm_to_jiidm(&emission.text)?;
    // The findings are the XIIDM writer's, and JIIDM is that output in JSON,
    // so each takes the JIIDM code of the same reason.
    let xiidm = codes::EMIT_XIIDM.entries();
    let jiidm = codes::EMIT_JIIDM.entries();
    let diagnostics = emission
        .diagnostics
        .into_iter()
        .map(
            |diagnostic| match xiidm.iter().position(|info| info.code == diagnostic.code()) {
                Some(at) => diagnostic.with_code(jiidm[at]),
                None => diagnostic,
            },
        )
        .collect();
    Ok(TextEmission {
        text,
        diagnostics,
        fidelity: emission.fidelity,
        element_map: emission.element_map,
    })
}

/// One value of the JIIDM output tree. Scalars are stored as their rendered
/// JSON token.
enum JsonOut {
    Scalar(String),
    Array(Vec<JsonOut>),
    Object(Vec<(String, JsonOut)>),
}

/// An XML element under construction while its children are read.
struct OpenElement {
    tag: String,
    attrs: Vec<(String, String)>,
    namespaces: Vec<String>,
    content: Option<String>,
    children: Vec<(String, JsonOut)>,
}

fn jiidm_emission_error(message: impl Into<String>) -> Error {
    Error::Emit {
        format: JSON_FORMAT,
        message: message.into(),
    }
}

fn xiidm_to_jiidm(xml: &str) -> Result<String> {
    let mut reader = NsReader::from_str(xml);
    reader.config_mut().trim_text(true);
    let mut stack: Vec<OpenElement> = Vec::new();
    let mut root = None;
    loop {
        let event = reader
            .read_event()
            .map_err(|error| jiidm_emission_error(format!("fresh XIIDM is malformed: {error}")))?;
        match event {
            Event::Start(element) => stack.push(open_element(&element)?),
            Event::Empty(element) => {
                let open = open_element(&element)?;
                close_element(open, &mut stack, &mut root)?;
            }
            Event::End(_) => {
                let open = stack.pop().ok_or_else(|| {
                    jiidm_emission_error("fresh XIIDM closes an unopened element")
                })?;
                close_element(open, &mut stack, &mut root)?;
            }
            Event::Text(text) => {
                let open = stack.last_mut().ok_or_else(|| {
                    jiidm_emission_error("fresh XIIDM has text outside an element")
                })?;
                open.content.get_or_insert_with(String::new).push_str(&text);
            }
            Event::CData(text) => {
                let open = stack.last_mut().ok_or_else(|| {
                    jiidm_emission_error("fresh XIIDM has text outside an element")
                })?;
                open.content.get_or_insert_with(String::new).push_str(&text);
            }
            Event::GeneralRef(reference) => {
                let open = stack.last_mut().ok_or_else(|| {
                    jiidm_emission_error("fresh XIIDM has text outside an element")
                })?;
                let text =
                    crate::format::xml::resolve_general_ref(&reference).ok_or_else(|| {
                        jiidm_emission_error(
                            "fresh XIIDM carries an entity reference outside the predefined set",
                        )
                    })?;
                open.content.get_or_insert_with(String::new).push_str(&text);
            }
            Event::Decl(_) | Event::Comment(_) | Event::PI(_) => {}
            Event::DocType(_) => {
                return Err(jiidm_emission_error("fresh XIIDM carries a DTD"));
            }
            Event::Eof => break,
        }
    }
    let root = root.ok_or_else(|| jiidm_emission_error("fresh XIIDM has no root element"))?;
    let mut output = String::new();
    render_json(&root, 0, &mut output);
    output.push('\n');
    Ok(output)
}

fn open_element(element: &BytesStart<'_>) -> Result<OpenElement> {
    let tag = local_name(element.name().into_inner()).to_owned();
    let mut attrs = Vec::new();
    let mut namespaces = Vec::new();
    for attribute in element.attributes() {
        let attribute = attribute.map_err(|error| jiidm_emission_error(error.to_string()))?;
        let key: &str = attribute.key.as_ref();
        let value = super::xml::attribute_value(&attribute)
            .map_err(|error| jiidm_emission_error(error.to_string()))?
            .into_owned();
        if key == "xmlns" || key.starts_with("xmlns:") {
            namespaces.push(value);
        } else {
            attrs.push((local_name(key).to_owned(), value));
        }
    }
    Ok(OpenElement {
        tag,
        attrs,
        namespaces,
        content: None,
        children: Vec::new(),
    })
}

/// Turn a finished element into its JSON object and attach it to its parent:
/// as one entry of the parent's plural array when PowSybl lists the element,
/// otherwise as a field named after the element.
fn close_element(
    open: OpenElement,
    stack: &mut [OpenElement],
    root: &mut Option<JsonOut>,
) -> Result<()> {
    let is_root = stack.is_empty();
    let mut entries = Vec::new();
    if is_root {
        entries.push(("version".to_owned(), JsonOut::Scalar(json_string("1.17"))));
        let extension_versions = open
            .namespaces
            .iter()
            .filter_map(|declared| {
                let (name, version, _) = MAPPED_EXTENSION_NAMESPACES
                    .iter()
                    .find(|(_, _, namespace)| *namespace == declared.as_str())?;
                Some(JsonOut::Object(vec![
                    (
                        "extensionName".to_owned(),
                        JsonOut::Scalar(json_string(name)),
                    ),
                    ("version".to_owned(), JsonOut::Scalar(json_string(version))),
                ]))
            })
            .collect::<Vec<_>>();
        if !extension_versions.is_empty() {
            entries.push((
                "extensionVersions".to_owned(),
                JsonOut::Array(extension_versions),
            ));
        }
    }
    let order = jiidm_attribute_order(&open.tag);
    let rank = |name: &str| {
        order
            .iter()
            .position(|candidate| *candidate == name)
            .unwrap_or(order.len())
    };
    let mut attrs = open.attrs;
    attrs.sort_by_key(|(name, _)| rank(name));
    for (name, value) in attrs {
        let value = jiidm_attribute_value(&open.tag, &name, &value)?;
        entries.push((name, value));
    }
    if let Some(content) = open.content {
        entries.push(("content".to_owned(), JsonOut::Scalar(json_string(&content))));
    }
    entries.extend(open.children);
    let object = JsonOut::Object(entries);
    let Some(parent) = stack.last_mut() else {
        *root = Some(object);
        return Ok(());
    };
    if let Some(array_name) = jiidm_array_name(&open.tag) {
        if let Some((_, JsonOut::Array(values))) = parent
            .children
            .iter_mut()
            .find(|(name, _)| name == array_name)
        {
            values.push(object);
        } else {
            parent
                .children
                .push((array_name.to_owned(), JsonOut::Array(vec![object])));
        }
    } else {
        parent.children.push((open.tag, object));
    }
    Ok(())
}

const IDENTIFIABLE_ATTRIBUTES: [&str; 3] = ["id", "name", "fictitious"];

/// The attribute order PowSybl's sequential JSON reader consumes for each
/// element. Attributes the table does not name follow the named ones in
/// document order.
fn jiidm_attribute_order(tag: &str) -> &'static [&'static str] {
    match tag {
        "network" => &[
            "id",
            "caseDate",
            "forecastDistance",
            "sourceFormat",
            "minimumValidationLevel",
        ],
        "substation" => &[
            "id",
            "name",
            "fictitious",
            "country",
            "tso",
            "geographicalTags",
        ],
        "voltageLevel" => &[
            "id",
            "name",
            "fictitious",
            "nominalV",
            "lowVoltageLimit",
            "highVoltageLimit",
            "topologyKind",
        ],
        "bus" => &[
            "id",
            "name",
            "fictitious",
            "v",
            "angle",
            "fictitiousP0",
            "fictitiousQ0",
            "nodes",
        ],
        "busbarSection" => &["id", "name", "fictitious", "node"],
        "switch" => &[
            "id",
            "name",
            "fictitious",
            "kind",
            "retained",
            "open",
            "node1",
            "node2",
            "bus1",
            "bus2",
        ],
        "internalConnection" => &["node1", "node2"],
        "inj" => &["node", "fictitiousP0", "fictitiousQ0"],
        "load" => &[
            "id",
            "name",
            "fictitious",
            "loadType",
            "p0",
            "q0",
            "node",
            "bus",
            "connectableBus",
            "p",
            "q",
        ],
        "generator" => &[
            "id",
            "name",
            "fictitious",
            "energySource",
            "minP",
            "maxP",
            "ratedS",
            "voltageRegulatorOn",
            "targetP",
            "targetV",
            "targetQ",
            "isCondenser",
            "equivalentLocalTargetV",
            "node",
            "bus",
            "connectableBus",
            "p",
            "q",
        ],
        "battery" => &[
            "id",
            "name",
            "fictitious",
            "targetP",
            "targetQ",
            "minP",
            "maxP",
            "node",
            "bus",
            "connectableBus",
            "p",
            "q",
        ],
        "shuntCompensator" => &[
            "id",
            "name",
            "fictitious",
            "sectionCount",
            "solvedSectionCount",
            "voltageRegulatorOn",
            "targetV",
            "targetDeadband",
            "node",
            "bus",
            "connectableBus",
            "p",
            "q",
        ],
        "staticVarCompensator" => &[
            "id",
            "name",
            "fictitious",
            "bMin",
            "bMax",
            "voltageSetpoint",
            "reactivePowerSetpoint",
            "regulationMode",
            "regulating",
            "node",
            "bus",
            "connectableBus",
            "p",
            "q",
        ],
        "boundaryLine" => &[
            "id",
            "name",
            "fictitious",
            "p0",
            "q0",
            "r",
            "x",
            "g",
            "b",
            "generationVoltageRegulationOn",
            "generationMinP",
            "generationMaxP",
            "generationTargetP",
            "generationTargetV",
            "generationTargetQ",
            "node",
            "bus",
            "connectableBus",
            "pairingKey",
            "p",
            "q",
            "selectedOperationalLimitsGroupIds",
        ],
        "line" => &[
            "id",
            "name",
            "fictitious",
            "r",
            "x",
            "g1",
            "b1",
            "g2",
            "b2",
            "voltageLevelId1",
            "node1",
            "bus1",
            "connectableBus1",
            "voltageLevelId2",
            "node2",
            "bus2",
            "connectableBus2",
            "p1",
            "q1",
            "p2",
            "q2",
            "selectedOperationalLimitsGroupIds1",
            "selectedOperationalLimitsGroupIds2",
        ],
        "twoWindingsTransformer" => &[
            "id",
            "name",
            "fictitious",
            "r",
            "x",
            "g",
            "b",
            "ratedU1",
            "ratedU2",
            "ratedS",
            "voltageLevelId1",
            "node1",
            "bus1",
            "connectableBus1",
            "voltageLevelId2",
            "node2",
            "bus2",
            "connectableBus2",
            "p1",
            "q1",
            "p2",
            "q2",
            "selectedOperationalLimitsGroupIds1",
            "selectedOperationalLimitsGroupIds2",
        ],
        "threeWindingsTransformer" => &[
            "id",
            "name",
            "fictitious",
            "r1",
            "x1",
            "g1",
            "b1",
            "ratedU1",
            "ratedS1",
            "r2",
            "x2",
            "g2",
            "b2",
            "ratedU2",
            "ratedS2",
            "r3",
            "x3",
            "g3",
            "b3",
            "ratedU3",
            "ratedS3",
            "ratedU0",
            "voltageLevelId1",
            "node1",
            "bus1",
            "connectableBus1",
            "voltageLevelId2",
            "node2",
            "bus2",
            "connectableBus2",
            "voltageLevelId3",
            "node3",
            "bus3",
            "connectableBus3",
            "p1",
            "q1",
            "p2",
            "q2",
            "p3",
            "q3",
            "selectedOperationalLimitsGroupIds1",
            "selectedOperationalLimitsGroupIds2",
            "selectedOperationalLimitsGroupIds3",
        ],
        "ratioTapChanger" | "ratioTapChanger1" | "ratioTapChanger2" | "ratioTapChanger3"
        | "phaseTapChanger" | "phaseTapChanger1" | "phaseTapChanger2" | "phaseTapChanger3" => &[
            "regulating",
            "lowTapPosition",
            "tapPosition",
            "solvedTapPosition",
            "targetDeadband",
            "loadTapChangingCapabilities",
            "regulationMode",
            "regulationValue",
        ],
        "step" => &["r", "x", "g", "b", "rho", "alpha"],
        "terminalRef" | "regulatingTerminal" | "pccTerminal" => &["id", "side", "number"],
        "minMaxReactiveLimits" => &["minQ", "maxQ"],
        "point" => &["p", "minQ", "maxQ"],
        "shuntLinearModel" => &["bPerSection", "gPerSection", "maximumSectionCount"],
        "section" => &["b", "g"],
        "exponentialModel" => &["np", "nq"],
        "zipModel" => &["c0p", "c1p", "c2p", "c0q", "c1q", "c2q"],
        "operationalLimitsGroup"
        | "operationalLimitsGroup1"
        | "operationalLimitsGroup2"
        | "operationalLimitsGroup3"
        | "voltageLevelRef"
        | "boundaryRef"
        | "extension" => &["id"],
        "currentLimits" | "activePowerLimits" | "apparentPowerLimits" => {
            &["permanentLimitName", "permanentLimit"]
        }
        "temporaryLimit" => &["name", "acceptableDuration", "value", "fictitious"],
        "property" => &["name", "value"],
        "alias" => &["type"],
        "hvdcLine" => &[
            "id",
            "name",
            "fictitious",
            "r",
            "nominalV",
            "convertersMode",
            "activePowerSetpoint",
            "maxP",
            "converterStation1",
            "converterStation2",
        ],
        "vscConverterStation" => &[
            "id",
            "name",
            "fictitious",
            "voltageRegulatorOn",
            "lossFactor",
            "voltageSetpoint",
            "reactivePowerSetpoint",
            "node",
            "bus",
            "connectableBus",
            "p",
            "q",
        ],
        "lccConverterStation" => &[
            "id",
            "name",
            "fictitious",
            "lossFactor",
            "powerFactor",
            "node",
            "bus",
            "connectableBus",
            "p",
            "q",
        ],
        "area" => &["id", "name", "fictitious", "areaType", "interchangeTarget"],
        "areaBoundary" => &["ac", "type"],
        "dcNode" => &["id", "name", "fictitious", "nominalV", "v"],
        "dcGround" => &[
            "id",
            "name",
            "fictitious",
            "dcNode",
            "r",
            "connected",
            "dcP",
            "dcI",
        ],
        "dcLine" => &[
            "id",
            "name",
            "fictitious",
            "dcNode1",
            "dcNode2",
            "r",
            "connected1",
            "connected2",
            "dcP1",
            "dcI1",
            "dcP2",
            "dcI2",
        ],
        "dcSwitch" => &[
            "id",
            "name",
            "fictitious",
            "dcNode1",
            "dcNode2",
            "kind",
            "open",
            "r",
        ],
        "voltageSourceConverter" => &[
            "id",
            "name",
            "fictitious",
            "dcNode1",
            "dcConnected1",
            "dcNode2",
            "dcConnected2",
            "idleLoss",
            "switchingLoss",
            "resistiveLoss",
            "controlMode",
            "targetP",
            "targetVdc",
            "node1",
            "node2",
            "bus1",
            "connectableBus1",
            "bus2",
            "connectableBus2",
            "voltageRegulatorOn",
            "voltageSetpoint",
            "reactivePowerSetpoint",
            "p1",
            "q1",
            "p2",
            "q2",
            "dcP1",
            "dcI1",
            "dcP2",
            "dcI2",
        ],
        "lineCommutatedConverter" => &[
            "id",
            "name",
            "fictitious",
            "dcNode1",
            "dcConnected1",
            "dcNode2",
            "dcConnected2",
            "idleLoss",
            "switchingLoss",
            "resistiveLoss",
            "controlMode",
            "targetP",
            "targetVdc",
            "node1",
            "node2",
            "bus1",
            "connectableBus1",
            "bus2",
            "connectableBus2",
            "reactiveModel",
            "powerFactor",
            "p1",
            "q1",
            "p2",
            "q2",
            "dcP1",
            "dcI1",
            "dcP2",
            "dcI2",
        ],
        "activePowerControl" => &[
            "participate",
            "droop",
            "participationFactor",
            "maxTargetP",
            "minTargetP",
        ],
        "tieLine" => &[
            "id",
            "name",
            "fictitious",
            "boundaryLineId1",
            "boundaryLineId2",
        ],
        "segment" => &["minV", "maxV", "k"],
        _ => &IDENTIFIABLE_ATTRIBUTES,
    }
}

/// The JSON token for one XML attribute, typed the way PowSybl's JSON
/// reader consumes that attribute: strings, booleans, integers, integer
/// arrays, string arrays, or numbers. An attribute the table does not know
/// refuses emission rather than guessing a type PowSybl would reject.
fn jiidm_attribute_value(tag: &str, name: &str, text: &str) -> Result<JsonOut> {
    let scalar = |token: String| Ok(JsonOut::Scalar(token));
    match name {
        "value" if tag == "property" => return scalar(json_string(text)),
        "id"
        | "name"
        | "country"
        | "tso"
        | "kind"
        | "bus"
        | "bus1"
        | "bus2"
        | "bus3"
        | "connectableBus"
        | "connectableBus1"
        | "connectableBus2"
        | "connectableBus3"
        | "voltageLevelId1"
        | "voltageLevelId2"
        | "voltageLevelId3"
        | "topologyKind"
        | "energySource"
        | "loadType"
        | "regulationMode"
        | "caseDate"
        | "sourceFormat"
        | "minimumValidationLevel"
        | "areaType"
        | "dcNode"
        | "dcNode1"
        | "dcNode2"
        | "boundaryLineId1"
        | "boundaryLineId2"
        | "converterStation1"
        | "converterStation2"
        | "convertersMode"
        | "side"
        | "number"
        | "type"
        | "permanentLimitName"
        | "pairingKey"
        | "controlMode"
        | "reactiveModel" => return scalar(json_string(text)),
        "open"
        | "retained"
        | "fictitious"
        | "voltageRegulatorOn"
        | "regulating"
        | "loadTapChangingCapabilities"
        | "connected"
        | "connected1"
        | "connected2"
        | "dcConnected1"
        | "dcConnected2"
        | "participate"
        | "generationVoltageRegulationOn"
        | "isCondenser"
        | "ac" => {
            return match text {
                "true" | "false" => scalar(text.to_owned()),
                _ => Err(jiidm_emission_error(format!(
                    "attribute `{name}` on `{tag}` is not a boolean: `{text}`"
                ))),
            };
        }
        "node"
        | "node1"
        | "node2"
        | "node3"
        | "forecastDistance"
        | "tapPosition"
        | "lowTapPosition"
        | "solvedTapPosition"
        | "sectionCount"
        | "maximumSectionCount"
        | "acceptableDuration"
        | "solvedSectionCount" => {
            return text
                .parse::<i64>()
                .map(|value| JsonOut::Scalar(value.to_string()))
                .map_err(|_| {
                    jiidm_emission_error(format!(
                        "attribute `{name}` on `{tag}` is not an integer: `{text}`"
                    ))
                });
        }
        "nodes" => {
            let values = text
                .split(',')
                .map(|value| {
                    value
                        .trim()
                        .parse::<i64>()
                        .map(|value| JsonOut::Scalar(value.to_string()))
                        .map_err(|_| {
                            jiidm_emission_error(format!(
                                "attribute `nodes` on `{tag}` is not an integer list: `{text}`"
                            ))
                        })
                })
                .collect::<Result<Vec<_>>>()?;
            return Ok(JsonOut::Array(values));
        }
        "geographicalTags"
        | "selectedOperationalLimitsGroupIds"
        | "selectedOperationalLimitsGroupIds1"
        | "selectedOperationalLimitsGroupIds2"
        | "selectedOperationalLimitsGroupIds3" => {
            let values = parse_operational_limits_group_ids(text)?
                .into_iter()
                .map(|value| JsonOut::Scalar(json_string(&value)))
                .collect();
            return Ok(JsonOut::Array(values));
        }
        "r"
        | "x"
        | "g"
        | "b"
        | "g1"
        | "b1"
        | "g2"
        | "b2"
        | "g3"
        | "b3"
        | "r1"
        | "x1"
        | "r2"
        | "x2"
        | "r3"
        | "x3"
        | "ratedU0"
        | "ratedU1"
        | "ratedU2"
        | "ratedU3"
        | "ratedS"
        | "ratedS1"
        | "ratedS2"
        | "ratedS3"
        | "nominalV"
        | "lowVoltageLimit"
        | "highVoltageLimit"
        | "v"
        | "angle"
        | "p"
        | "q"
        | "p1"
        | "q1"
        | "p2"
        | "q2"
        | "p3"
        | "q3"
        | "p0"
        | "q0"
        | "targetP"
        | "targetQ"
        | "targetV"
        | "targetDeadband"
        | "minP"
        | "maxP"
        | "minQ"
        | "maxQ"
        | "bMin"
        | "bMax"
        | "voltageSetpoint"
        | "reactivePowerSetpoint"
        | "activePowerSetpoint"
        | "permanentLimit"
        | "rho"
        | "alpha"
        | "bPerSection"
        | "gPerSection"
        | "np"
        | "nq"
        | "c0p"
        | "c1p"
        | "c2p"
        | "c0q"
        | "c1q"
        | "c2q"
        | "interchangeTarget"
        | "regulationValue"
        | "lossFactor"
        | "powerFactor"
        | "idleLoss"
        | "switchingLoss"
        | "resistiveLoss"
        | "targetVdc"
        | "dcP"
        | "dcI"
        | "dcP1"
        | "dcI1"
        | "dcP2"
        | "dcI2"
        | "k"
        | "minV"
        | "maxV"
        | "droop"
        | "participationFactor"
        | "minTargetP"
        | "maxTargetP"
        | "generationMinP"
        | "generationMaxP"
        | "generationTargetP"
        | "generationTargetQ"
        | "generationTargetV"
        | "fictitiousP0"
        | "fictitiousQ0"
        | "equivalentLocalTargetV"
        | "value" => {}
        _ => {
            return Err(jiidm_emission_error(format!(
                "attribute `{name}` on `{tag}` has no JIIDM type"
            )));
        }
    }
    json_number(text).map(JsonOut::Scalar).ok_or_else(|| {
        jiidm_emission_error(format!(
            "attribute `{name}` on `{tag}` is not a finite number: `{text}`"
        ))
    })
}

/// The JSON number token for XML attribute text: the text itself when it is
/// already a JSON number literal, otherwise the shortest decimal that names
/// the same finite value.
fn json_number(text: &str) -> Option<String> {
    let value: f64 = text.parse().ok()?;
    if !value.is_finite() {
        return None;
    }
    let mut rest = text.strip_prefix('-').unwrap_or(text);
    let integer = rest.len() - rest.trim_start_matches(|c: char| c.is_ascii_digit()).len();
    if integer == 0 || (integer > 1 && rest.starts_with('0')) {
        return Some(value.to_string());
    }
    rest = &rest[integer..];
    if let Some(fraction) = rest.strip_prefix('.') {
        let digits = fraction.len()
            - fraction
                .trim_start_matches(|c: char| c.is_ascii_digit())
                .len();
        if digits == 0 {
            return Some(value.to_string());
        }
        rest = &fraction[digits..];
    }
    if let Some(exponent) = rest.strip_prefix(['e', 'E']) {
        let exponent = exponent.strip_prefix(['+', '-']).unwrap_or(exponent);
        if exponent.is_empty() || !exponent.bytes().all(|byte| byte.is_ascii_digit()) {
            return Some(value.to_string());
        }
        rest = "";
    }
    Some(if rest.is_empty() {
        text.to_owned()
    } else {
        value.to_string()
    })
}

fn json_string(text: &str) -> String {
    let mut output = String::with_capacity(text.len() + 2);
    output.push('"');
    for character in text.chars() {
        match character {
            '"' => output.push_str("\\\""),
            '\\' => output.push_str("\\\\"),
            '\n' => output.push_str("\\n"),
            '\r' => output.push_str("\\r"),
            '\t' => output.push_str("\\t"),
            control if (control as u32) < 0x20 => {
                output.push_str(&format!("\\u{:04x}", control as u32));
            }
            other => output.push(other),
        }
    }
    output.push('"');
    output
}

/// Render a value the way PowSybl's pretty printer lays JIIDM out: two space
/// indentation, `"key" : value`, and arrays inline as `[ a, b ]`.
fn render_json(value: &JsonOut, indent: usize, output: &mut String) {
    match value {
        JsonOut::Scalar(token) => output.push_str(token),
        JsonOut::Array(values) => {
            if values.is_empty() {
                output.push_str("[ ]");
                return;
            }
            output.push_str("[ ");
            for (position, value) in values.iter().enumerate() {
                if position > 0 {
                    output.push_str(", ");
                }
                render_json(value, indent, output);
            }
            output.push_str(" ]");
        }
        JsonOut::Object(entries) => {
            if entries.is_empty() {
                output.push_str("{ }");
                return;
            }
            output.push_str("{\n");
            for (position, (key, value)) in entries.iter().enumerate() {
                if position > 0 {
                    output.push_str(",\n");
                }
                for _ in 0..indent + 2 {
                    output.push(' ');
                }
                output.push_str(&json_string(key));
                output.push_str(" : ");
                render_json(value, indent + 2, output);
            }
            output.push('\n');
            for _ in 0..indent {
                output.push(' ');
            }
            output.push('}');
        }
    }
}

fn write_subnetwork(
    network: &BalancedNetwork,
    detailed: &DetailedConnectivity,
    index: &XiidmWriteIndex<'_>,
    subnetwork: &Subnetwork,
    output: &mut String,
    diagnostics: &mut Diagnostics,
    rows: &mut IidmRows<'_>,
) -> Result<()> {
    let metadata = index.metadata(&subnetwork.component);
    let case_date = subnetwork
        .case_metadata
        .case_date
        .as_deref()
        .unwrap_or(DEFAULT_CASE_DATE);
    let forecast_distance = subnetwork.case_metadata.forecast_distance.unwrap_or(0);
    let source_model_format = subnetwork
        .case_metadata
        .source_model_format
        .as_deref()
        .unwrap_or(DEFAULT_SOURCE_MODEL_FORMAT);
    let validation = subnetwork
        .case_metadata
        .minimum_validation_level
        .as_deref()
        .unwrap_or(DEFAULT_VALIDATION_LEVEL);
    output.push_str(&format!(
        "  <iidm:network id=\"{}\"{} caseDate=\"{}\" forecastDistance=\"{forecast_distance}\" sourceFormat=\"{}\" minimumValidationLevel=\"{}\">\n",
        xml(subnetwork.component.local_id()),
        identifiable_attributes(metadata),
        xml(case_date),
        xml(source_model_format),
        xml(validation),
    ));
    write_identifiable_children_at(metadata, 4, output);
    let members = subnetwork.components.iter().collect::<HashSet<_>>();
    write_detailed_body(
        network,
        detailed,
        index,
        &|component| members.contains(component),
        output,
        diagnostics,
        rows,
    );
    write_active_power_control_extensions(
        network,
        index,
        &|component| members.contains(component),
        4,
        output,
        diagnostics,
    )?;
    write_slack_terminal_extension(
        &index.slack_terminal,
        index,
        &|component| members.contains(component),
        4,
        output,
        diagnostics,
    );
    output.push_str("  </iidm:network>\n");
    Ok(())
}

fn write_active_power_control_extensions(
    network: &BalancedNetwork,
    index: &XiidmWriteIndex<'_>,
    included: &dyn Fn(&ComponentId) -> bool,
    indent: usize,
    output: &mut String,
    diagnostics: &mut Diagnostics,
) -> Result<()> {
    let parent_indent = " ".repeat(indent);
    let child_indent = " ".repeat(indent + 2);
    let generators = network.generators().iter().filter_map(|g| {
        Some((
            "generator",
            g.uid.as_deref().unwrap_or("generator"),
            g.active_power_control.as_ref()?,
            g.pmin,
            g.pmax,
        ))
    });
    let batteries = network.storage().iter().filter_map(|s| {
        Some((
            "storage",
            s.uid.as_deref().unwrap_or("battery"),
            s.active_power_control.as_ref()?,
            -s.charge_rating,
            s.discharge_rating,
        ))
    });
    for (kind, id, control, min_p, max_p) in generators.chain(batteries) {
        let component = component_id(kind, id)?;
        if !included(&component) {
            continue;
        }
        if !index.extension_target_was_emitted(&component) {
            warn_missing_extension_target(&component, "activePowerControl", diagnostics);
            continue;
        }
        validate_active_power_control_for_emission(id, control, min_p, max_p)?;
        write_active_power_control_extension(id, control, &parent_indent, &child_indent, output);
    }
    Ok(())
}

/// Every equipment terminal at the reference bus, in the order the
/// SlackTerminal extension prefers them. The writer references the first one
/// it actually wrote.
///
/// IIDM has no bus type, so `BusType::Ref` rides PowSybl's SlackTerminal
/// extension. PowSybl's load flow resolves that terminal's bus, so any
/// connectable at the reference bus states the same fact. An injection is
/// preferred (generators first, because a reference bus regulates through
/// one), then a branch or three winding transformer terminal, in service
/// before out of service. A reference bus that hosts only branches still names
/// one of their terminals, as PowSybl's PSS/E importer attaches the slack
/// terminal to any terminal connected at the swing bus (psse-converter
/// `SlackConverter.create`), so the reference does not move on readback.
fn slack_terminal_candidates(network: &BalancedNetwork) -> Vec<TerminalReference> {
    let Some(reference) = network
        .buses()
        .iter()
        .find(|bus| bus.kind == BusType::Ref)
        .map(|bus| bus.id)
    else {
        return Vec::new();
    };
    let mut terminals: Vec<_> = terminals_at_bus(network, reference).collect();
    // A stable sort keeps the equipment order within each service state.
    terminals.sort_by_key(|(_, in_service)| !*in_service);
    terminals
        .into_iter()
        .map(|(terminal, _)| terminal)
        .collect()
}

/// An equipment terminal at `reference`: an injection before a branch or
/// three winding transformer terminal, in service before out of service.
fn terminal_at_bus(network: &BalancedNetwork, reference: BusId) -> Option<TerminalReference> {
    // `min_by_key` keeps the first of equal keys, so this is the first in
    // service terminal, else the first out of service one.
    terminals_at_bus(network, reference)
        .min_by_key(|(_, in_service)| !*in_service)
        .map(|(terminal, _)| terminal)
}

/// The equipment terminals at `reference`, injections before branch and
/// three winding transformer terminals, each with its service status.
fn terminals_at_bus<'a>(
    network: &'a BalancedNetwork,
    reference: BusId,
) -> impl Iterator<Item = (TerminalReference, bool)> + 'a {
    let one = |kind: &'static str, uid: Option<&'a str>, bus: BusId, in_service: bool| {
        (kind, uid, 1_u8, bus, in_service)
    };
    let generators = network.generators().iter().map(move |value| {
        one(
            "generator",
            value.uid.as_deref(),
            value.bus,
            value.in_service,
        )
    });
    let storage = network
        .storage()
        .iter()
        .map(move |value| one("storage", value.uid.as_deref(), value.bus, value.in_service));
    let loads = network
        .loads()
        .iter()
        .map(move |value| one("load", value.uid.as_deref(), value.bus, value.in_service));
    let shunts = network
        .shunts()
        .iter()
        .map(move |value| one("shunt", value.uid.as_deref(), value.bus, value.in_service));
    let branches = network.branches().iter().flat_map(|value| {
        [(1, value.from), (2, value.to)]
            .map(|(side, bus)| ("branch", value.uid.as_deref(), side, bus, value.in_service))
    });
    let transformers = network.transformers_3w().iter().flat_map(|value| {
        let in_service = value.in_service;
        value
            .windings
            .each_ref()
            .map(|winding| winding.bus)
            .into_iter()
            .zip(1_u8..)
            .map(move |(bus, side)| {
                (
                    "transformer_3w",
                    value.uid.as_deref(),
                    side,
                    bus,
                    in_service,
                )
            })
    });
    generators
        .chain(storage)
        .chain(loads)
        .chain(shunts)
        .chain(branches)
        .chain(transformers)
        .filter_map(move |(kind, uid, terminal, bus, in_service)| {
            // Filter by bus before the identifier is allocated.
            let uid = uid.filter(|_| bus == reference)?;
            let equipment = component_id(kind, uid).ok()?;
            Some((
                TerminalReference {
                    equipment,
                    terminal,
                },
                in_service,
            ))
        })
}

/// Write the SlackTerminal extension for the network's reference bus. Nothing
/// is written when the reference bus hosts no emitted connectable, because the
/// extension states a terminal.
fn write_slack_terminal_extension(
    candidates: &[TerminalReference],
    index: &XiidmWriteIndex<'_>,
    included: &dyn Fn(&ComponentId) -> bool,
    indent: usize,
    output: &mut String,
    diagnostics: &mut Diagnostics,
) {
    let mut included_candidates = candidates
        .iter()
        .filter(|reference| included(&reference.equipment));
    let Some(preferred) = included_candidates.clone().next() else {
        return;
    };
    // Equipment the writer omitted cannot carry the extension; another
    // written terminal at the reference bus can.
    let Some(reference) = included_candidates
        .find(|reference| index.extension_target_was_emitted(&reference.equipment))
    else {
        warn_missing_extension_target(&preferred.equipment, "slackTerminal", diagnostics);
        return;
    };
    let Some(terminal) = index.terminal(&reference.equipment, reference.terminal) else {
        return;
    };
    // A branch or transformer terminal names its side, as PowSybl writes it.
    let side = match (reference.equipment.component_type(), reference.terminal) {
        ("branch" | "transformer_3w", 1) => " side=\"ONE\"",
        (_, 2) => " side=\"TWO\"",
        (_, 3) => " side=\"THREE\"",
        _ => "",
    };
    let parent_indent = " ".repeat(indent);
    let child_indent = " ".repeat(indent + 2);
    output.push_str(&format!(
        "{parent_indent}<iidm:extension id=\"{}\">\n{child_indent}<slt:slackTerminal id=\"{}\"{side}/>\n{parent_indent}</iidm:extension>\n",
        xml(terminal.voltage_level.local_id()),
        xml(reference.equipment.local_id()),
    ));
}

fn warn_missing_extension_target(
    component: &ComponentId,
    extension: &str,
    diagnostics: &mut Diagnostics,
) {
    diagnostics.push(
        &codes::EMIT_XIIDM.field_dropped,
        format!("`{component}` was not written; its {extension} extension cannot reference omitted equipment"),
    );
}

fn validate_active_power_control_for_emission(
    equipment: &str,
    control: &ActivePowerControl,
    equipment_minimum: f64,
    equipment_maximum: f64,
) -> Result<()> {
    for (name, value) in [
        ("droop", control.droop_percent),
        ("participationFactor", control.participation_factor),
        ("minTargetP", control.minimum_target_active_power_mw),
        ("maxTargetP", control.maximum_target_active_power_mw),
    ] {
        if value.is_some_and(|value| !value.is_finite()) {
            return Err(Error::Emit {
                format: FORMAT,
                message: format!(
                    "cannot emit activePowerControl on `{equipment}`: `{name}` is not finite"
                ),
            });
        }
    }
    if control
        .participation_factor
        .is_some_and(|value| value < 0.0)
    {
        return Err(Error::Emit {
            format: FORMAT,
            message: format!(
                "cannot emit activePowerControl on `{equipment}`: participationFactor is negative"
            ),
        });
    }
    for (name, value) in [
        ("minTargetP", control.minimum_target_active_power_mw),
        ("maxTargetP", control.maximum_target_active_power_mw),
    ] {
        if value.is_some_and(|value| value < equipment_minimum || value > equipment_maximum) {
            return Err(Error::Emit {
                format: FORMAT,
                message: format!(
                    "cannot emit activePowerControl on `{equipment}`: `{name}` is outside equipment minP/maxP [{equipment_minimum}, {equipment_maximum}]"
                ),
            });
        }
    }
    if control
        .minimum_target_active_power_mw
        .zip(control.maximum_target_active_power_mw)
        .is_some_and(|(minimum, maximum)| minimum > maximum)
    {
        return Err(Error::Emit {
            format: FORMAT,
            message: format!(
                "cannot emit activePowerControl on `{equipment}`: minTargetP is greater than maxTargetP"
            ),
        });
    }
    Ok(())
}

fn write_active_power_control_extension(
    equipment: &str,
    control: &ActivePowerControl,
    parent_indent: &str,
    child_indent: &str,
    output: &mut String,
) {
    output.push_str(&format!(
        "{parent_indent}<iidm:extension id=\"{}\">\n{child_indent}<apc:activePowerControl participate=\"{}\"{}{}{}{}/>\n{parent_indent}</iidm:extension>\n",
        xml(equipment),
        control.participate,
        optional_number_attribute("droop", control.droop_percent),
        optional_number_attribute("participationFactor", control.participation_factor),
        optional_number_attribute("maxTargetP", control.maximum_target_active_power_mw),
        optional_number_attribute("minTargetP", control.minimum_target_active_power_mw),
    ));
}

fn xiidm_hvdc_emission_error(line: &Hvdc, field: &str) -> Error {
    Error::Emit {
        format: FORMAT,
        message: format!(
            "cannot emit HVDC line `{}`: XIIDM requires `{field}`",
            line.uid.as_deref().unwrap_or("<unnamed>")
        ),
    }
}

fn validate_xiidm_hvdc_emission(network: &BalancedNetwork) -> Result<()> {
    for line in network.hvdc() {
        if line.resistance_ohm.is_none() {
            return Err(xiidm_hvdc_emission_error(line, "r"));
        }
        if line.nominal_voltage_kv.is_none() {
            return Err(xiidm_hvdc_emission_error(line, "nominalV"));
        }
        if line.converters_mode.is_none() {
            return Err(xiidm_hvdc_emission_error(line, "convertersMode"));
        }
        for (side, converter) in [(1, line.converter1.as_ref()), (2, line.converter2.as_ref())] {
            let Some(converter) = converter else {
                return Err(xiidm_hvdc_emission_error(
                    line,
                    &format!("converterStation{side}"),
                ));
            };
            match converter.kind {
                HvdcConverterKind::Vsc if converter.voltage_regulator_on.is_none() => {
                    return Err(xiidm_hvdc_emission_error(
                        line,
                        &format!("converterStation{side}.voltageRegulatorOn"),
                    ));
                }
                HvdcConverterKind::Lcc if converter.power_factor.is_none() => {
                    return Err(xiidm_hvdc_emission_error(
                        line,
                        &format!("converterStation{side}.powerFactor"),
                    ));
                }
                _ => {}
            }
        }
    }
    Ok(())
}

fn xiidm_emission_error(component: &ComponentId, field: &str) -> Error {
    Error::Emit {
        format: FORMAT,
        message: format!("cannot emit `{component}`: XIIDM requires `{field}`"),
    }
}

fn ordered_xiidm_tap_steps(tap: &NetworkTapChanger) -> Result<Vec<&NetworkTapChangerStep>> {
    let mut steps = tap.steps.iter().collect::<Vec<_>>();
    steps.sort_unstable_by_key(|step| step.position);
    for (offset, step) in steps.iter().enumerate() {
        let offset = i32::try_from(offset).map_err(|_| Error::Emit {
            format: FORMAT,
            message: format!(
                "cannot emit transformer `{}` tap changer on winding {}: too many tap steps",
                tap.transformer.local_id(),
                tap.winding
            ),
        })?;
        let expected = tap
            .low_tap_position
            .checked_add(offset)
            .ok_or_else(|| Error::Emit {
                format: FORMAT,
                message: format!(
                    "cannot emit transformer `{}` tap changer on winding {}: tap step position overflows i32",
                    tap.transformer.local_id(),
                    tap.winding
                ),
            })?;
        if step.position != expected {
            return Err(Error::Emit {
                format: FORMAT,
                message: format!(
                    "cannot emit transformer `{}` tap changer on winding {}: XIIDM assigns consecutive step positions from lowTapPosition {}, but found position {} where {} was required",
                    tap.transformer.local_id(),
                    tap.winding,
                    tap.low_tap_position,
                    step.position,
                    expected
                ),
            });
        }
    }
    for (field, position) in [
        ("tapPosition", tap.tap_position),
        ("solvedTapPosition", tap.solved_tap_position),
    ] {
        if let Some(position) = position
            && !steps.iter().any(|step| step.position == position)
        {
            return Err(Error::Emit {
                format: FORMAT,
                message: format!(
                    "cannot emit transformer `{}` tap changer on winding {}: {field} {position} has no matching step",
                    tap.transformer.local_id(),
                    tap.winding
                ),
            });
        }
    }
    Ok(steps)
}

fn validate_xiidm_tap_changers(detailed: &DetailedConnectivity) -> Result<()> {
    for tap in &detailed.tap_changers {
        if !tap.steps.is_empty() {
            ordered_xiidm_tap_steps(tap)?;
        }
    }
    Ok(())
}

fn validate_xiidm_reactive_limits(detailed: &DetailedConnectivity) -> Result<()> {
    let validate = |component: &ComponentId, limits: &ReactiveLimits| -> Result<()> {
        if matches!(
            limits,
            ReactiveLimits::CapabilityCurve(ReactiveCapabilityCurve {
                curve_style: CurveStyle::ConstantYValue,
                ..
            })
        ) {
            return Err(Error::Emit {
                format: FORMAT,
                message: format!(
                    "cannot emit `{component}`: XIIDM reactiveCapabilityCurve uses CurveStyle.straightLineYValues, not CurveStyle.constantYValue"
                ),
            });
        }
        Ok(())
    };
    for record in &detailed.equipment_reactive_limits {
        validate(&record.equipment, &record.limits)?;
    }
    for boundary in &detailed.boundary_lines {
        if let Some(limits) = boundary
            .generation
            .as_ref()
            .and_then(|generation| generation.reactive_limits.as_ref())
        {
            validate(&boundary.component, limits)?;
        }
    }
    for converter in &detailed.voltage_source_converters {
        if let Some(limits) = converter.reactive_limits.as_ref() {
            validate(&converter.component, limits)?;
        }
    }
    Ok(())
}

fn diagnose_xiidm_dropped_fields(
    component: &ComponentId,
    fields: &[&str],
    diagnostics: &mut Diagnostics,
) {
    if fields.is_empty() {
        return;
    }
    diagnostics.push(
        &codes::EMIT_XIIDM.field_dropped,
        format!(
            "`{component}` has no XIIDM 1.17 representation for: {}",
            fields.join(", ")
        ),
    );
}

fn diagnose_xiidm_dc_terminal(
    equipment: &ComponentId,
    side: &str,
    terminal: &DcTerminal,
    diagnostics: &mut Diagnostics,
) {
    let fields = [
        terminal.component.as_ref().map(|_| "terminal identity"),
        terminal.sequence_number.map(|_| "terminal sequence number"),
        terminal
            .dc_topological_node
            .as_ref()
            .map(|_| "DC topological node"),
        terminal.polarity.map(|_| "terminal polarity"),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>();
    if !fields.is_empty() {
        diagnostics.push(
            &codes::EMIT_XIIDM.field_dropped,
            format!(
                "`{equipment}` {side} has no XIIDM 1.17 representation for: {}",
                fields.join(", ")
            ),
        );
    }
}

#[allow(clippy::too_many_lines)]
/// The components a repeated loss applies to, as a diagnostic spells them: at
/// most five, then an ellipsis. One finding per lost field reads; one finding
/// per element buries the field under the inventory.
fn diagnosed_components(components: &[String]) -> String {
    let shown = components
        .iter()
        .take(EXACT_ASSIGNMENT_DIAGNOSTIC_LIMIT)
        .map(String::as_str)
        .collect::<Vec<_>>()
        .join(", ");
    if components.len() > EXACT_ASSIGNMENT_DIAGNOSTIC_LIMIT {
        format!("{shown}, ...")
    } else {
        shown
    }
}

fn diagnose_xiidm_projection(
    detailed: &DetailedConnectivity,
    diagnostics: &mut Diagnostics,
) -> Result<()> {
    // A node breaker voltage level states connectivity through switch
    // positions: a disconnected terminal is one whose switches to the busbar
    // are open. A level with no switch has no position to open, so a terminal
    // recorded as disconnected there is emitted at its node like any other.
    let node_breaker_levels_with_switches = detailed
        .switches
        .iter()
        .map(|switch| &switch.voltage_level)
        .collect::<HashSet<_>>();
    let unstated_disconnections = detailed
        .terminals
        .iter()
        .filter(|terminal| {
            terminal.node.is_some()
                && !terminal.connected
                && !node_breaker_levels_with_switches.contains(&terminal.voltage_level)
        })
        .count();
    if unstated_disconnections > 0 {
        diagnostics.push(
            &codes::EMIT_XIIDM.field_dropped,
            format!(
                "{unstated_disconnections} disconnected terminal(s) sit in a node breaker voltage level with no switch; XIIDM states a node breaker disconnection as an open switch position, so they were emitted connected"
            ),
        );
    }
    let metadata_by_component = detailed
        .component_metadata
        .iter()
        .map(|metadata| (&metadata.component, metadata))
        .collect::<HashMap<_, _>>();
    let states_metadata = |component: &ComponentId| {
        metadata_by_component
            .get(component)
            .is_some_and(|metadata| {
                metadata.name.is_some()
                    || metadata.equipment_container.is_some()
                    || !metadata.aliases.is_empty()
                    || !metadata.external_identifiers.is_empty()
                    || !metadata.properties.is_empty()
                    || metadata.fictitious
            })
    };
    let mut terminal_identities = Vec::new();
    let mut terminals_with_metadata = 0;
    for terminal in &detailed.terminals {
        let Some(component) = terminal.component.as_ref() else {
            continue;
        };
        if states_metadata(component) {
            terminals_with_metadata += 1;
        }
        terminal_identities.push(format!(
            "`{component}` on `{}` terminal {}",
            terminal.equipment, terminal.terminal
        ));
    }
    if !terminal_identities.is_empty() {
        diagnostics.push(
            &codes::EMIT_XIIDM.field_dropped,
            format!(
                "{} terminal identit(ies) have no XIIDM 1.17 representation, {terminals_with_metadata} of them with attached metadata: {}",
                terminal_identities.len(),
                diagnosed_components(&terminal_identities),
            ),
        );
    }
    let mut node_identities = Vec::new();
    let mut allocated_node_numbers = 0;
    let mut nodes_with_metadata = 0;
    for node in &detailed.connectivity_nodes {
        let xiidm_identity = node
            .node_number
            .and_then(|number| node_component_id(node.voltage_level.local_id(), number).ok());
        let has_unrepresentable_metadata = states_metadata(&node.component);
        if xiidm_identity.as_ref() != Some(&node.component) || has_unrepresentable_metadata {
            if node.node_number.is_none() {
                allocated_node_numbers += 1;
            }
            if has_unrepresentable_metadata {
                nodes_with_metadata += 1;
            }
            node_identities.push(format!("`{}`", node.component));
        }
    }
    if !node_identities.is_empty() {
        diagnostics.push(
            &codes::EMIT_XIIDM.field_dropped,
            format!(
                "{} connectivity node identit(ies) are emitted as XIIDM local node numbers alone, {allocated_node_numbers} of them under an allocated number and {nodes_with_metadata} with attached metadata: {}",
                node_identities.len(),
                diagnosed_components(&node_identities),
            ),
        );
    }
    for tap in &detailed.tap_changers {
        let mut fields = Vec::new();
        if tap.component.is_some() {
            fields.push("tap changer identity");
        }
        if tap.neutral_tap_position != Some(tap.low_tap_position) {
            fields.push("neutral tap position distinct from low tap position");
        }
        if tap.normal_tap_position != tap.tap_position {
            fields.push("normal tap position distinct from assigned tap position");
        }
        if tap.voltage_step_increment_percent.is_some() {
            fields.push("voltage step increment");
        }
        diagnose_xiidm_dropped_fields(&tap.transformer, &fields, diagnostics);
    }
    let with_external_identifiers = detailed
        .component_metadata
        .iter()
        .filter(|metadata| !metadata.external_identifiers.is_empty())
        .map(|metadata| format!("`{}`", metadata.component))
        .collect::<Vec<_>>();
    if !with_external_identifiers.is_empty() {
        diagnostics.push(
            &codes::EMIT_XIIDM.value_collapsed,
            format!(
                "{} component(s) state external identifiers, emitted as XIIDM aliases: XIIDM has no attribute that tells an alias from an external identifier: {}",
                with_external_identifiers.len(),
                diagnosed_components(&with_external_identifiers),
            ),
        );
    }
    let with_containers = detailed
        .component_metadata
        .iter()
        .filter_map(|metadata| {
            metadata
                .equipment_container
                .as_ref()
                .map(|container| format!("`{}` in `{container}`", metadata.component))
        })
        .collect::<Vec<_>>();
    if !with_containers.is_empty() {
        diagnostics.push(
            &codes::EMIT_XIIDM.field_dropped,
            format!(
                "{} component(s) state an explicit equipment container, expressed through XIIDM nesting where the hierarchy allows it: XIIDM has no container attribute to state the relationship itself: {}",
                with_containers.len(),
                diagnosed_components(&with_containers),
            ),
        );
    }
    for (kind, components) in [
        (
            "DC busbar",
            detailed
                .dc_busbars
                .iter()
                .map(|value| &value.component)
                .collect::<Vec<_>>(),
        ),
        (
            "DC series device",
            detailed
                .dc_series_devices
                .iter()
                .map(|value| &value.component)
                .collect::<Vec<_>>(),
        ),
        (
            "junction",
            detailed
                .junctions
                .iter()
                .map(|value| &value.component)
                .collect::<Vec<_>>(),
        ),
    ] {
        if !components.is_empty() {
            return Err(Error::Emit {
                format: FORMAT,
                message: format!(
                    "cannot emit {kind} records as XIIDM 1.17 without changing connectivity: {}",
                    components
                        .iter()
                        .map(std::string::ToString::to_string)
                        .collect::<Vec<_>>()
                        .join(", ")
                ),
            });
        }
    }
    for (kind, components) in [
        (
            "DC converter unit",
            detailed
                .dc_converter_units
                .iter()
                .map(|value| &value.component)
                .collect::<Vec<_>>(),
        ),
        (
            "DC topological node",
            detailed
                .dc_topological_nodes
                .iter()
                .map(|value| &value.component)
                .collect::<Vec<_>>(),
        ),
    ] {
        if !components.is_empty() {
            diagnostics.push(
                &codes::EMIT_XIIDM.field_dropped,
                format!(
                    "XIIDM 1.17 has no {kind} record; omitted {}",
                    components
                        .iter()
                        .map(std::string::ToString::to_string)
                        .collect::<Vec<_>>()
                        .join(", ")
                ),
            );
        }
    }
    for node in &detailed.dc_nodes {
        diagnose_xiidm_dropped_fields(
            &node.component,
            &[
                node.dc_converter_unit
                    .as_ref()
                    .map(|_| "DC converter unit")
                    .into_iter(),
                node.dc_topological_node
                    .as_ref()
                    .map(|_| "DC topological node")
                    .into_iter(),
            ]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>(),
            diagnostics,
        );
    }
    for ground in &detailed.dc_grounds {
        let fields = [
            ground
                .equipment_container
                .as_ref()
                .map(|_| "equipment container"),
            ground.rated_dc_voltage_kv.map(|_| "rated DC voltage"),
            ground.inductance_h.map(|_| "inductance"),
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>();
        diagnose_xiidm_dropped_fields(&ground.component, &fields, diagnostics);
        diagnose_xiidm_dc_terminal(
            &ground.component,
            "DC terminal",
            &ground.dc_terminal,
            diagnostics,
        );
    }
    for line in &detailed.dc_lines {
        let fields = [
            line.equipment_container
                .as_ref()
                .map(|_| "equipment container"),
            line.rated_dc_voltage_kv.map(|_| "rated DC voltage"),
            line.inductance_h.map(|_| "inductance"),
            line.capacitance_f.map(|_| "capacitance"),
            line.length_km.map(|_| "length"),
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>();
        diagnose_xiidm_dropped_fields(&line.component, &fields, diagnostics);
        diagnose_xiidm_dc_terminal(
            &line.component,
            "first DC terminal",
            &line.dc_terminal1,
            diagnostics,
        );
        diagnose_xiidm_dc_terminal(
            &line.component,
            "second DC terminal",
            &line.dc_terminal2,
            diagnostics,
        );
    }
    for switch in &detailed.dc_switches {
        let fields = [
            switch
                .equipment_container
                .as_ref()
                .map(|_| "equipment container"),
            switch.rated_dc_voltage_kv.map(|_| "rated DC voltage"),
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>();
        diagnose_xiidm_dropped_fields(&switch.component, &fields, diagnostics);
        diagnose_xiidm_dc_terminal(
            &switch.component,
            "first DC terminal",
            &switch.dc_terminal1,
            diagnostics,
        );
        diagnose_xiidm_dc_terminal(
            &switch.component,
            "second DC terminal",
            &switch.dc_terminal2,
            diagnostics,
        );
    }
    for converter in &detailed.voltage_source_converters {
        let fields = [
            converter
                .dc_converter_unit
                .as_ref()
                .map(|_| "DC converter unit"),
            converter
                .base_apparent_power_mva
                .map(|_| "base apparent power"),
            converter
                .minimum_dc_voltage_kv
                .map(|_| "minimum DC voltage"),
            converter
                .maximum_dc_voltage_kv
                .map(|_| "maximum DC voltage"),
            converter.rated_dc_voltage_kv.map(|_| "rated DC voltage"),
            converter.valve_u0_kv.map(|_| "valve threshold voltage"),
            converter.number_of_valves.map(|_| "number of valves"),
            converter.active_power_at_pcc_mw.map(|_| "PCC active power"),
            converter
                .reactive_power_at_pcc_mvar
                .map(|_| "PCC reactive power"),
            converter.droop.map(|_| "scalar droop"),
            converter.droop_compensation.map(|_| "droop compensation"),
            converter.q_share.map(|_| "reactive power sharing factor"),
            converter
                .maximum_modulation_index
                .map(|_| "maximum modulation index"),
            converter
                .maximum_valve_current_a
                .map(|_| "maximum valve current"),
            converter
                .pole_loss_active_power_mw
                .map(|_| "pole loss active power"),
            converter.dc_current_a.map(|_| "solved DC current"),
            converter.ac_voltage_kv.map(|_| "solved AC voltage"),
            converter.dc_voltage_kv.map(|_| "solved DC voltage"),
            converter.delta_degrees.map(|_| "solved converter angle"),
            converter.uf_kv.map(|_| "solved filter voltage"),
            converter.uv_kv.map(|_| "solved valve voltage"),
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>();
        diagnose_xiidm_dropped_fields(&converter.component, &fields, diagnostics);
        diagnose_xiidm_dc_terminal(
            &converter.component,
            "first DC terminal",
            &converter.dc_terminal1,
            diagnostics,
        );
        diagnose_xiidm_dc_terminal(
            &converter.component,
            "second DC terminal",
            &converter.dc_terminal2,
            diagnostics,
        );
    }
    for converter in &detailed.line_commutated_converters {
        let fields = [
            converter
                .dc_converter_unit
                .as_ref()
                .map(|_| "DC converter unit"),
            converter
                .base_apparent_power_mva
                .map(|_| "base apparent power"),
            converter
                .minimum_dc_voltage_kv
                .map(|_| "minimum DC voltage"),
            converter
                .maximum_dc_voltage_kv
                .map(|_| "maximum DC voltage"),
            converter.rated_dc_voltage_kv.map(|_| "rated DC voltage"),
            converter.valve_u0_kv.map(|_| "valve threshold voltage"),
            converter.number_of_valves.map(|_| "number of valves"),
            converter.active_power_at_pcc_mw.map(|_| "PCC active power"),
            converter
                .reactive_power_at_pcc_mvar
                .map(|_| "PCC reactive power"),
            converter.operating_mode.map(|_| "operating mode"),
            converter.rated_dc_current_a.map(|_| "rated DC current"),
            converter.minimum_alpha_degrees.map(|_| "minimum alpha"),
            converter.maximum_alpha_degrees.map(|_| "maximum alpha"),
            converter.minimum_gamma_degrees.map(|_| "minimum gamma"),
            converter.maximum_gamma_degrees.map(|_| "maximum gamma"),
            converter.target_alpha_degrees.map(|_| "target alpha"),
            converter.target_gamma_degrees.map(|_| "target gamma"),
            converter.target_dc_current_a.map(|_| "target DC current"),
            converter
                .pole_loss_active_power_mw
                .map(|_| "pole loss active power"),
            converter.dc_current_a.map(|_| "solved DC current"),
            converter.ac_voltage_kv.map(|_| "solved AC voltage"),
            converter.dc_voltage_kv.map(|_| "solved DC voltage"),
            converter.alpha_degrees.map(|_| "solved alpha"),
            converter.gamma_degrees.map(|_| "solved gamma"),
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>();
        diagnose_xiidm_dropped_fields(&converter.component, &fields, diagnostics);
        diagnose_xiidm_dc_terminal(
            &converter.component,
            "first DC terminal",
            &converter.dc_terminal1,
            diagnostics,
        );
        diagnose_xiidm_dc_terminal(
            &converter.component,
            "second DC terminal",
            &converter.dc_terminal2,
            diagnostics,
        );
    }
    Ok(())
}

fn validate_xiidm_dc_terminal(
    equipment: &ComponentId,
    terminal: &DcTerminal,
    connected_required: bool,
) -> Result<()> {
    if terminal.dc_node.is_none() {
        return Err(xiidm_emission_error(equipment, "dcNode"));
    }
    if connected_required && terminal.connected.is_none() {
        return Err(xiidm_emission_error(equipment, "connected"));
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn validate_xiidm_ac_dc_converter(
    component: &ComponentId,
    dc_terminal1: &DcTerminal,
    dc_terminal2: &DcTerminal,
    idle_loss_mw: Option<f64>,
    switching_loss_mw_per_ampere: Option<f64>,
    resistive_loss_ohm: Option<f64>,
    control_mode: Option<AcDcConverterControlMode>,
    pcc_terminal: Option<&TerminalReference>,
) -> Result<()> {
    validate_xiidm_dc_terminal(component, dc_terminal1, true)?;
    validate_xiidm_dc_terminal(component, dc_terminal2, true)?;
    for (name, present) in [
        ("idleLoss", idle_loss_mw.is_some()),
        ("switchingLoss", switching_loss_mw_per_ampere.is_some()),
        ("resistiveLoss", resistive_loss_ohm.is_some()),
        ("controlMode", control_mode.is_some()),
        ("pccTerminal", pcc_terminal.is_some()),
    ] {
        if !present {
            return Err(xiidm_emission_error(component, name));
        }
    }
    match control_mode {
        Some(AcDcConverterControlMode::DcCurrent) => {
            return Err(Error::Emit {
                format: FORMAT,
                message: format!(
                    "cannot emit `{component}`: XIIDM has no DC current converter control mode"
                ),
            });
        }
        Some(
            AcDcConverterControlMode::ActivePowerAtPccAndDcVoltageDroop
            | AcDcConverterControlMode::ActivePowerAtPccAndDcVoltageDroopWithCompensation
            | AcDcConverterControlMode::ActivePowerAtPccAndDcVoltageDroopPilot,
        ) => {
            return Err(Error::Emit {
                format: FORMAT,
                message: format!(
                    "cannot emit `{component}`: CGMES scalar droop control is not XIIDM P_PCC_DROOP"
                ),
            });
        }
        _ => {}
    }
    Ok(())
}

fn validate_xiidm_dc_emission(detailed: &DetailedConnectivity) -> Result<()> {
    for node in &detailed.dc_nodes {
        if node.nominal_voltage_kv.is_none() {
            return Err(xiidm_emission_error(&node.component, "nominalV"));
        }
    }
    for ground in &detailed.dc_grounds {
        validate_xiidm_dc_terminal(&ground.component, &ground.dc_terminal, true)?;
        if ground.resistance_ohm.is_none() {
            return Err(xiidm_emission_error(&ground.component, "r"));
        }
    }
    for line in &detailed.dc_lines {
        validate_xiidm_dc_terminal(&line.component, &line.dc_terminal1, true)?;
        validate_xiidm_dc_terminal(&line.component, &line.dc_terminal2, true)?;
        if line.resistance_ohm.is_none() {
            return Err(xiidm_emission_error(&line.component, "r"));
        }
    }
    for switch in &detailed.dc_switches {
        validate_xiidm_dc_terminal(&switch.component, &switch.dc_terminal1, false)?;
        validate_xiidm_dc_terminal(&switch.component, &switch.dc_terminal2, false)?;
        if switch.kind == DcSwitchKind::Switch {
            return Err(Error::Emit {
                format: FORMAT,
                message: format!(
                    "cannot emit `{}`: XIIDM supports only breaker and disconnector DC switch kinds",
                    switch.component
                ),
            });
        }
        if switch.open.is_none() {
            return Err(xiidm_emission_error(&switch.component, "open"));
        }
        if switch.resistance_ohm.is_none() {
            return Err(xiidm_emission_error(&switch.component, "r"));
        }
    }
    for converter in &detailed.voltage_source_converters {
        validate_xiidm_ac_dc_converter(
            &converter.component,
            &converter.dc_terminal1,
            &converter.dc_terminal2,
            converter.idle_loss_mw,
            converter.switching_loss_mw_per_ampere,
            converter.resistive_loss_ohm,
            converter.control_mode,
            converter.pcc_terminal.as_ref(),
        )?;
        if converter.voltage_regulator_on.is_none() {
            return Err(xiidm_emission_error(
                &converter.component,
                "voltageRegulatorOn",
            ));
        }
        if converter.reactive_limits.is_none() {
            return Err(xiidm_emission_error(
                &converter.component,
                "reactive limits",
            ));
        }
        if matches!(
            converter.reactive_limits.as_ref(),
            Some(ReactiveLimits::CapabilityCurve(ReactiveCapabilityCurve {
                curve_style: CurveStyle::ConstantYValue,
                ..
            }))
        ) {
            return Err(Error::Emit {
                format: FORMAT,
                message: format!(
                    "cannot emit `{}`: XIIDM reactiveCapabilityCurve uses CurveStyle.straightLineYValues, not CurveStyle.constantYValue",
                    converter.component
                ),
            });
        }
    }
    for converter in &detailed.line_commutated_converters {
        validate_xiidm_ac_dc_converter(
            &converter.component,
            &converter.dc_terminal1,
            &converter.dc_terminal2,
            converter.idle_loss_mw,
            converter.switching_loss_mw_per_ampere,
            converter.resistive_loss_ohm,
            converter.control_mode,
            converter.pcc_terminal.as_ref(),
        )?;
        if converter.reactive_model.is_none() {
            return Err(xiidm_emission_error(&converter.component, "reactiveModel"));
        }
        if converter.power_factor.is_none() {
            return Err(xiidm_emission_error(&converter.component, "powerFactor"));
        }
    }
    Ok(())
}

fn write_dc_equipment(
    detailed: &DetailedConnectivity,
    index: &XiidmWriteIndex<'_>,
    included: &dyn Fn(&ComponentId) -> bool,
    output: &mut String,
) {
    for node in detailed
        .dc_nodes
        .iter()
        .filter(|node| included(&node.component))
    {
        let metadata = index.metadata(&node.component);
        let children = has_identifiable_children(metadata);
        output.push_str(&format!(
            "  <iidm:dcNode id=\"{}\"{} nominalV=\"{}\"{}{}>\n",
            xml(node.component.local_id()),
            identifiable_attributes(metadata),
            number(node.nominal_voltage_kv.expect("validated XIIDM nominalV")),
            optional_number_attribute("v", node.voltage_kv),
            if children { "" } else { "/" },
        ));
        if children {
            write_identifiable_children(metadata, output);
            output.push_str("  </iidm:dcNode>\n");
        }
    }
    for switch in detailed
        .dc_switches
        .iter()
        .filter(|switch| included(&switch.component))
    {
        let metadata = index.metadata(&switch.component);
        let children = has_identifiable_children(metadata);
        output.push_str(&format!(
            "  <iidm:dcSwitch id=\"{}\"{} dcNode1=\"{}\" dcNode2=\"{}\" kind=\"{}\" open=\"{}\" r=\"{}\"{}>\n",
            xml(switch.component.local_id()),
            identifiable_attributes(metadata),
            xml(switch
                .dc_terminal1
                .dc_node
                .as_ref()
                .expect("validated XIIDM dcNode1")
                .local_id()),
            xml(switch
                .dc_terminal2
                .dc_node
                .as_ref()
                .expect("validated XIIDM dcNode2")
                .local_id()),
            match switch.kind {
                DcSwitchKind::Switch => unreachable!("validated XIIDM switch kind"),
                DcSwitchKind::Breaker => "BREAKER",
                DcSwitchKind::Disconnector => "DISCONNECTOR",
            },
            switch.open.expect("validated XIIDM open"),
            number(switch.resistance_ohm.expect("validated XIIDM r")),
            if children { "" } else { "/" },
        ));
        if children {
            write_identifiable_children(metadata, output);
            output.push_str("  </iidm:dcSwitch>\n");
        }
    }
    for ground in detailed
        .dc_grounds
        .iter()
        .filter(|ground| included(&ground.component))
    {
        let metadata = index.metadata(&ground.component);
        let children = has_identifiable_children(metadata);
        output.push_str(&format!(
            "  <iidm:dcGround id=\"{}\"{} dcNode=\"{}\" r=\"{}\" connected=\"{}\"{}{}{}>\n",
            xml(ground.component.local_id()),
            identifiable_attributes(metadata),
            xml(ground
                .dc_terminal
                .dc_node
                .as_ref()
                .expect("validated XIIDM dcNode")
                .local_id()),
            number(ground.resistance_ohm.expect("validated XIIDM r")),
            ground
                .dc_terminal
                .connected
                .expect("validated XIIDM connected"),
            optional_number_attribute("dcP", ground.dc_terminal.active_power_mw),
            optional_number_attribute("dcI", ground.dc_terminal.current_a),
            if children { "" } else { "/" },
        ));
        if children {
            write_identifiable_children(metadata, output);
            output.push_str("  </iidm:dcGround>\n");
        }
    }
    for line in detailed
        .dc_lines
        .iter()
        .filter(|line| included(&line.component))
    {
        let metadata = index.metadata(&line.component);
        let children = has_identifiable_children(metadata);
        output.push_str(&format!(
            "  <iidm:dcLine id=\"{}\"{} dcNode1=\"{}\" dcNode2=\"{}\" r=\"{}\" connected1=\"{}\" connected2=\"{}\"{}{}{}{}{}>\n",
            xml(line.component.local_id()),
            identifiable_attributes(metadata),
            xml(line
                .dc_terminal1
                .dc_node
                .as_ref()
                .expect("validated XIIDM dcNode1")
                .local_id()),
            xml(line
                .dc_terminal2
                .dc_node
                .as_ref()
                .expect("validated XIIDM dcNode2")
                .local_id()),
            number(line.resistance_ohm.expect("validated XIIDM r")),
            line.dc_terminal1
                .connected
                .expect("validated XIIDM connected1"),
            line.dc_terminal2
                .connected
                .expect("validated XIIDM connected2"),
            optional_number_attribute("dcP1", line.dc_terminal1.active_power_mw),
            optional_number_attribute("dcI1", line.dc_terminal1.current_a),
            optional_number_attribute("dcP2", line.dc_terminal2.active_power_mw),
            optional_number_attribute("dcI2", line.dc_terminal2.current_a),
            if children { "" } else { "/" },
        ));
        if children {
            write_identifiable_children(metadata, output);
            output.push_str("  </iidm:dcLine>\n");
        }
    }
}

fn write_ac_dc_converters(
    index: &XiidmWriteIndex<'_>,
    level: &VoltageLevel,
    included: &dyn Fn(&ComponentId) -> bool,
    output: &mut String,
    diagnostics: &mut Diagnostics,
) {
    for converter in index
        .vscs_by_level
        .get(&level.component)
        .into_iter()
        .flatten()
        .copied()
        .filter(|converter| included(&converter.component))
    {
        let metadata = index.metadata(&converter.component);
        diagnose_converter_active_power_limits(
            &converter.component,
            converter.minimum_active_power_mw,
            converter.maximum_active_power_mw,
            diagnostics,
        );
        output.push_str(&format!(
            "      <iidm:voltageSourceConverter id=\"{}\"{} dcNode1=\"{}\" dcConnected1=\"{}\" dcNode2=\"{}\" dcConnected2=\"{}\" idleLoss=\"{}\" switchingLoss=\"{}\" resistiveLoss=\"{}\" controlMode=\"{}\"{}{}{} voltageRegulatorOn=\"{}\"{}{}>\n",
            xml(converter.component.local_id()),
            identifiable_attributes(metadata),
            xml(converter
                .dc_terminal1
                .dc_node
                .as_ref()
                .expect("validated XIIDM dcNode1")
                .local_id()),
            converter.dc_terminal1
                .connected
                .expect("validated XIIDM dcConnected1"),
            xml(converter
                .dc_terminal2
                .dc_node
                .as_ref()
                .expect("validated XIIDM dcNode2")
                .local_id()),
            converter.dc_terminal2
                .connected
                .expect("validated XIIDM dcConnected2"),
            number(converter.idle_loss_mw.expect("validated XIIDM idleLoss")),
            number(converter
                .switching_loss_mw_per_ampere
                .expect("validated XIIDM switchingLoss")),
            number(converter
                .resistive_loss_ohm
                .expect("validated XIIDM resistiveLoss")),
            ac_dc_control_mode_name(converter
                .control_mode
                .expect("validated XIIDM controlMode")),
            optional_number_attribute("targetP", converter.target_active_power_mw),
            optional_number_attribute("targetVdc", converter.target_dc_voltage_kv),
            ac_dc_terminal_attributes(index, &converter.component),
            converter
                .voltage_regulator_on
                .expect("validated XIIDM voltageRegulatorOn"),
            optional_number_attribute("voltageSetpoint", converter.voltage_setpoint_kv),
            optional_number_attribute(
                "reactivePowerSetpoint",
                converter.reactive_power_setpoint_mvar,
            ),
        ));
        write_identifiable_children(metadata, output);
        write_pcc_terminal(
            &converter.component,
            converter
                .pcc_terminal
                .as_ref()
                .expect("validated XIIDM pccTerminal"),
            output,
        );
        write_droop_curve(converter.droop_curve.as_ref(), output);
        write_reactive_limits(
            converter
                .reactive_limits
                .as_ref()
                .expect("validated XIIDM reactive limits"),
            output,
        );
        output.push_str("      </iidm:voltageSourceConverter>\n");
    }
    for converter in index
        .lccs_by_level
        .get(&level.component)
        .into_iter()
        .flatten()
        .copied()
        .filter(|converter| included(&converter.component))
    {
        let metadata = index.metadata(&converter.component);
        diagnose_converter_active_power_limits(
            &converter.component,
            converter.minimum_active_power_mw,
            converter.maximum_active_power_mw,
            diagnostics,
        );
        output.push_str(&format!(
            "      <iidm:lineCommutatedConverter id=\"{}\"{} dcNode1=\"{}\" dcConnected1=\"{}\" dcNode2=\"{}\" dcConnected2=\"{}\" idleLoss=\"{}\" switchingLoss=\"{}\" resistiveLoss=\"{}\" controlMode=\"{}\"{}{}{} reactiveModel=\"{}\" powerFactor=\"{}\">\n",
            xml(converter.component.local_id()),
            identifiable_attributes(metadata),
            xml(converter
                .dc_terminal1
                .dc_node
                .as_ref()
                .expect("validated XIIDM dcNode1")
                .local_id()),
            converter.dc_terminal1
                .connected
                .expect("validated XIIDM dcConnected1"),
            xml(converter
                .dc_terminal2
                .dc_node
                .as_ref()
                .expect("validated XIIDM dcNode2")
                .local_id()),
            converter.dc_terminal2
                .connected
                .expect("validated XIIDM dcConnected2"),
            number(converter.idle_loss_mw.expect("validated XIIDM idleLoss")),
            number(converter
                .switching_loss_mw_per_ampere
                .expect("validated XIIDM switchingLoss")),
            number(converter
                .resistive_loss_ohm
                .expect("validated XIIDM resistiveLoss")),
            ac_dc_control_mode_name(converter
                .control_mode
                .expect("validated XIIDM controlMode")),
            optional_number_attribute("targetP", converter.target_active_power_mw),
            optional_number_attribute("targetVdc", converter.target_dc_voltage_kv),
            ac_dc_terminal_attributes(index, &converter.component),
            match converter
                .reactive_model
                .expect("validated XIIDM reactiveModel")
            {
                LineCommutatedConverterReactiveModel::FixedPowerFactor => "FIXED_POWER_FACTOR",
                LineCommutatedConverterReactiveModel::CalculatedPowerFactor => {
                    "CALCULATED_POWER_FACTOR"
                }
            },
            number(converter.power_factor.expect("validated XIIDM powerFactor")),
        ));
        write_identifiable_children(metadata, output);
        write_pcc_terminal(
            &converter.component,
            converter
                .pcc_terminal
                .as_ref()
                .expect("validated XIIDM pccTerminal"),
            output,
        );
        write_droop_curve(converter.droop_curve.as_ref(), output);
        output.push_str("      </iidm:lineCommutatedConverter>\n");
    }
}

fn diagnose_converter_active_power_limits(
    component: &ComponentId,
    minimum_active_power_mw: Option<f64>,
    maximum_active_power_mw: Option<f64>,
    diagnostics: &mut Diagnostics,
) {
    let fields = [
        minimum_active_power_mw.map(|_| "minimum active power"),
        maximum_active_power_mw.map(|_| "maximum active power"),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>();
    if !fields.is_empty() {
        diagnostics.push(
            &codes::EMIT_XIIDM.field_dropped,
            format!(
                "converter `{}` {} {} no XIIDM 1.17 field",
                component.local_id(),
                fields.join(" and "),
                if fields.len() == 1 {
                    "limit has"
                } else {
                    "limits have"
                },
            ),
        );
    }
}

fn ac_dc_control_mode_name(mode: AcDcConverterControlMode) -> &'static str {
    match mode {
        AcDcConverterControlMode::ActivePowerAtPcc => "P_PCC",
        AcDcConverterControlMode::DcVoltage => "V_DC",
        AcDcConverterControlMode::DcCurrent => unreachable!("validated XIIDM control mode"),
        AcDcConverterControlMode::ActivePowerAtPccAndDcVoltageDroopCurve => "P_PCC_DROOP",
        AcDcConverterControlMode::ActivePowerAtPccAndDcVoltageDroop
        | AcDcConverterControlMode::ActivePowerAtPccAndDcVoltageDroopWithCompensation
        | AcDcConverterControlMode::ActivePowerAtPccAndDcVoltageDroopPilot => {
            unreachable!("CGMES converter control mode cannot be emitted as XIIDM")
        }
    }
}

fn ac_dc_terminal_attributes(index: &XiidmWriteIndex<'_>, component: &ComponentId) -> String {
    let mut attributes = String::new();
    for side in 1..=2 {
        let Some(terminal) = index.terminal(component, side) else {
            continue;
        };
        if let Some(node) = terminal
            .node
            .as_ref()
            .and_then(|node| index.node_number(node))
        {
            attributes.push_str(&format!(" node{side}=\"{node}\""));
        } else {
            if terminal.connected
                && let Some(bus) = terminal.bus.as_ref()
            {
                attributes.push_str(&format!(" bus{side}=\"{}\"", xml(bus.local_id())));
            }
            if let Some(bus) = terminal.connectable_bus.as_ref().or(terminal.bus.as_ref()) {
                attributes.push_str(&format!(
                    " connectableBus{side}=\"{}\"",
                    xml(bus.local_id())
                ));
            }
        }
        attributes.push_str(&optional_number_attribute(
            &format!("p{side}"),
            terminal.active_power_mw,
        ));
        attributes.push_str(&optional_number_attribute(
            &format!("q{side}"),
            terminal.reactive_power_mvar,
        ));
    }
    if let Some((first, second)) = index.converter_dc_terminals.get(component).copied() {
        attributes.push_str(&optional_number_attribute("dcP1", first.active_power_mw));
        attributes.push_str(&optional_number_attribute("dcI1", first.current_a));
        attributes.push_str(&optional_number_attribute("dcP2", second.active_power_mw));
        attributes.push_str(&optional_number_attribute("dcI2", second.current_a));
    }
    attributes
}

fn write_pcc_terminal(converter: &ComponentId, reference: &TerminalReference, output: &mut String) {
    let (attribute, terminal) = if reference.equipment == *converter {
        (
            "number",
            match reference.terminal {
                2 => "TWO",
                _ => "ONE",
            },
        )
    } else {
        (
            "side",
            match reference.terminal {
                2 => "TWO",
                3 => "THREE",
                _ => "ONE",
            },
        )
    };
    output.push_str(&format!(
        "        <iidm:pccTerminal id=\"{}\" {attribute}=\"{terminal}\"/>\n",
        xml(reference.equipment.local_id())
    ));
}

fn write_droop_curve(curve: Option<&DroopCurve>, output: &mut String) {
    let Some(curve) = curve else {
        return;
    };
    output.push_str("        <iidm:droopCurve>\n");
    for segment in &curve.segments {
        output.push_str(&format!(
            "          <iidm:segment minV=\"{}\" maxV=\"{}\" k=\"{}\"/>\n",
            number(segment.minimum_voltage_kv),
            number(segment.maximum_voltage_kv),
            number(segment.k),
        ));
    }
    output.push_str("        </iidm:droopCurve>\n");
}

fn write_reactive_limits(limits: &ReactiveLimits, output: &mut String) {
    match limits {
        ReactiveLimits::MinMax(limits) => {
            if limits.properties.is_empty() {
                output.push_str(&format!(
                    "        <iidm:minMaxReactiveLimits minQ=\"{}\" maxQ=\"{}\"/>\n",
                    number(limits.minimum_reactive_power_mvar),
                    number(limits.maximum_reactive_power_mvar),
                ));
            } else {
                output.push_str(&format!(
                    "        <iidm:minMaxReactiveLimits minQ=\"{}\" maxQ=\"{}\">\n",
                    number(limits.minimum_reactive_power_mvar),
                    number(limits.maximum_reactive_power_mvar),
                ));
                write_properties(&limits.properties, 10, output);
                output.push_str("        </iidm:minMaxReactiveLimits>\n");
            }
        }
        ReactiveLimits::CapabilityCurve(curve) => {
            output.push_str("        <iidm:reactiveCapabilityCurve>\n");
            write_properties(&curve.properties, 10, output);
            for point in &curve.points {
                if point.properties.is_empty() {
                    output.push_str(&format!(
                        "          <iidm:point p=\"{}\" minQ=\"{}\" maxQ=\"{}\"/>\n",
                        number(point.active_power_mw),
                        number(point.minimum_reactive_power_mvar),
                        number(point.maximum_reactive_power_mvar),
                    ));
                } else {
                    output.push_str(&format!(
                        "          <iidm:point p=\"{}\" minQ=\"{}\" maxQ=\"{}\">\n",
                        number(point.active_power_mw),
                        number(point.minimum_reactive_power_mvar),
                        number(point.maximum_reactive_power_mvar),
                    ));
                    write_properties(&point.properties, 12, output);
                    output.push_str("          </iidm:point>\n");
                }
            }
            output.push_str("        </iidm:reactiveCapabilityCurve>\n");
        }
    }
}

fn write_properties(
    properties: &BTreeMap<String, String>,
    indentation: usize,
    output: &mut String,
) {
    let indentation = " ".repeat(indentation);
    for (name, value) in properties {
        output.push_str(&format!(
            "{indentation}<iidm:property name=\"{}\" value=\"{}\"/>\n",
            xml(name),
            xml(value),
        ));
    }
}

fn write_detailed_body(
    network: &BalancedNetwork,
    detailed: &DetailedConnectivity,
    index: &XiidmWriteIndex<'_>,
    included: &dyn Fn(&ComponentId) -> bool,
    output: &mut String,
    diagnostics: &mut Diagnostics,
    rows: &mut IidmRows<'_>,
) {
    write_dc_equipment(detailed, index, included, output);
    let mut substations = detailed
        .substations
        .iter()
        .filter(|substation| included(&substation.component))
        .cloned()
        .collect::<Vec<_>>();
    let fallback_substation =
        component_id("substation", "powerio-substation").expect("static component identity");
    if detailed
        .voltage_levels
        .iter()
        .any(|level| included(&level.component) && level.substation.is_none())
        && !substations
            .iter()
            .any(|value| value.component == fallback_substation)
    {
        substations.push(Substation {
            component: fallback_substation.clone(),
            country: None,
            operator: None,
            geographical_tags: Vec::new(),
        });
        diagnostics.push(
            &codes::EMIT_XIIDM.value_defaulted,
            "voltage levels without a substation were placed in `powerio-substation`",
        );
    }
    for substation in &substations {
        let metadata = index.metadata(&substation.component);
        output.push_str(&format!(
            "  <iidm:substation id=\"{}\"{}{}{}{}>\n",
            xml(substation.component.local_id()),
            identifiable_attributes(metadata),
            optional_text_attribute("country", substation.country.as_deref()),
            optional_text_attribute("tso", substation.operator.as_deref()),
            optional_text_attribute(
                "geographicalTags",
                (!substation.geographical_tags.is_empty())
                    .then(|| substation.geographical_tags.join(","))
                    .as_deref(),
            ),
        ));
        write_identifiable_children(metadata, output);
        for level in index
            .levels_by_substation
            .get(&substation.component)
            .into_iter()
            .flatten()
            .filter(|level| included(&level.component))
        {
            write_detailed_voltage_level(index, level, included, output, diagnostics, rows);
        }
        for branch in index
            .transformers_by_substation
            .get(&substation.component)
            .into_iter()
            .flatten()
            .filter(|branch| component_is_included(included, "branch", branch.uid.as_deref()))
        {
            write_transformer(index, branch, output, diagnostics, rows);
        }
        for transformer in index
            .transformers_3w_by_substation
            .get(&substation.component)
            .into_iter()
            .flatten()
            .filter(|transformer| {
                component_is_included(included, "transformer_3w", transformer.uid.as_deref())
            })
        {
            write_three_winding_transformer(index, transformer, output, diagnostics);
        }
        output.push_str("  </iidm:substation>\n");
    }
    for branch in network.branches() {
        if is_tie_calculation_branch(index, branch)
            || !component_is_included(included, "branch", branch.uid.as_deref())
        {
            continue;
        }
        let component = branch
            .uid
            .as_deref()
            .and_then(|id| component_id("branch", id).ok());
        if !branch.is_transformer()
            || component
                .as_ref()
                .is_none_or(|component| !index.transformer_substations.contains_key(component))
        {
            if branch.is_transformer() {
                diagnostics.push(
                    &codes::EMIT_XIIDM.element_relabeled,
                    format!(
                        "transformer `{}` is not contained by one substation and was emitted as a line",
                        branch.uid.as_deref().unwrap_or("branch")
                    ),
                );
            }
            write_line(index, branch, output, diagnostics, rows);
        }
    }
    write_tie_lines(detailed, index, included, output);
    for transformer in network.transformers_3w() {
        if !component_is_included(included, "transformer_3w", transformer.uid.as_deref()) {
            continue;
        }
        let component = transformer
            .uid
            .as_deref()
            .and_then(|id| component_id("transformer_3w", id).ok());
        if component
            .as_ref()
            .is_none_or(|component| !index.transformer_3w_substations.contains_key(component))
        {
            diagnostics.push(
                &codes::EMIT_XIIDM.record_dropped,
                format!(
                    "three winding transformer `{}` is not contained by one substation",
                    transformer.uid.as_deref().unwrap_or("transformer")
                ),
            );
        }
    }
    write_hvdc_lines(network, index, included, output, diagnostics);
    write_areas(network, detailed, index, included, output);
}

fn component_is_included(
    included: &dyn Fn(&ComponentId) -> bool,
    component_type: &str,
    local_id: Option<&str>,
) -> bool {
    local_id
        .and_then(|local_id| component_id(component_type, local_id).ok())
        .is_some_and(|component| included(&component))
}

fn is_tie_calculation_branch(index: &XiidmWriteIndex<'_>, branch: &Branch) -> bool {
    let Some(local_id) = branch.uid.as_deref() else {
        return false;
    };
    component_id("branch", local_id)
        .is_ok_and(|component| index.tie_calculation_branches.contains(&component))
}

fn write_tie_lines(
    detailed: &DetailedConnectivity,
    index: &XiidmWriteIndex<'_>,
    included: &dyn Fn(&ComponentId) -> bool,
    output: &mut String,
) {
    for tie in detailed
        .tie_lines
        .iter()
        .filter(|tie| included(&tie.component))
    {
        let metadata = index.metadata(&tie.component);
        let children = has_identifiable_children(metadata);
        output.push_str(&format!(
            "  <iidm:tieLine id=\"{}\"{} boundaryLineId1=\"{}\" boundaryLineId2=\"{}\"{}>\n",
            xml(tie.component.local_id()),
            identifiable_attributes(metadata),
            xml(tie.boundary_line1.local_id()),
            xml(tie.boundary_line2.local_id()),
            if children { "" } else { "/" },
        ));
        if children {
            write_identifiable_children(metadata, output);
            output.push_str("  </iidm:tieLine>\n");
        }
    }
}

fn diagnose_unwritten_bus_areas(network: &BalancedNetwork, diagnostics: &mut Diagnostics) {
    let areas: BTreeSet<_> = network.areas().iter().map(|area| area.number).collect();
    let unrepresented = network
        .buses()
        .iter()
        .filter(|bus| bus.area != 1 && !areas.contains(&bus.area))
        .count();
    if unrepresented > 0 {
        diagnostics.push(&codes::EMIT_XIIDM.field_dropped, format!(
            "{unrepresented} bus area assignment(s) have no matching area record and are omitted: this writer emits IIDM membership only for areas in the area table"
        ));
    }
}

fn write_areas(
    network: &BalancedNetwork,
    detailed: &DetailedConnectivity,
    index: &XiidmWriteIndex<'_>,
    included: &dyn Fn(&ComponentId) -> bool,
    output: &mut String,
) {
    for area in network.areas().iter().filter(|area| {
        let fallback_id = format!("A{}", area.number);
        component_is_included(
            included,
            "area",
            Some(area.uid.as_deref().unwrap_or(&fallback_id)),
        )
    }) {
        let fallback_id = format!("A{}", area.number);
        let id = area.uid.as_deref().unwrap_or(&fallback_id);
        let component = component_id("area", id).expect("valid stored area identity");
        let metadata = index.metadata(&component);
        let name = area
            .name
            .as_deref()
            .or_else(|| metadata.and_then(|value| value.name.as_deref()));
        let fictitious = metadata.is_some_and(|value| value.fictitious);
        output.push_str(&format!(
            "  <iidm:area id=\"{}\"{} areaType=\"{}\" interchangeTarget=\"{}\"{}>\n",
            xml(id),
            optional_text_attribute("name", name),
            xml(area.area_type.as_deref().unwrap_or("ControlArea")),
            number(area.net_interchange),
            if fictitious {
                " fictitious=\"true\""
            } else {
                ""
            },
        ));
        write_identifiable_children(metadata, output);
        // IIDM has no area swing bus or interchange tolerance, and PowSybl's
        // PSS/E importer drops both (psse-converter `AreaConverter.create`
        // states only the interchange target and name); PowerIO states them
        // as properties the reader takes back.
        for (property, value) in psse_area_properties(area) {
            output.push_str(&format!(
                "    <iidm:property name=\"{property}\" value=\"{}\"/>\n",
                xml(&value)
            ));
        }
        for level in &detailed.voltage_levels {
            if level.buses.iter().any(|bus_id| {
                index
                    .buses
                    .get(bus_id)
                    .is_some_and(|bus| bus.area == area.number)
            }) {
                output.push_str(&format!(
                    "    <iidm:voltageLevelRef id=\"{}\"/>\n",
                    xml(level.component.local_id())
                ));
            }
        }
        output.push_str("  </iidm:area>\n");
    }
}

fn write_detailed_voltage_level(
    index: &XiidmWriteIndex<'_>,
    level: &VoltageLevel,
    included: &dyn Fn(&ComponentId) -> bool,
    output: &mut String,
    diagnostics: &mut Diagnostics,
    rows: &mut IidmRows<'_>,
) {
    let metadata = index.metadata(&level.component);
    output.push_str(&format!(
        "    <iidm:voltageLevel id=\"{}\"{} nominalV=\"{}\" topologyKind=\"{}\"{}{}>\n",
        xml(level.component.local_id()),
        identifiable_attributes(metadata),
        number(level.nominal_kv),
        match level.topology_kind {
            TopologyKind::BusBreaker => "BUS_BREAKER",
            TopologyKind::NodeBreaker => "NODE_BREAKER",
        },
        optional_number_attribute("lowVoltageLimit", level.low_voltage_limit_kv),
        optional_number_attribute("highVoltageLimit", level.high_voltage_limit_kv),
    ));
    write_identifiable_children(metadata, output);
    match level.topology_kind {
        TopologyKind::BusBreaker => {
            output.push_str("      <iidm:busBreakerTopology>\n");
            for configured in index
                .bus_breaker_buses_by_level
                .get(&level.component)
                .into_iter()
                .flatten()
                .copied()
                .filter(|bus| included(&bus.component))
            {
                let metadata = index.metadata(&configured.component);
                let values = format!(
                    "{}{}",
                    optional_number_attribute("v", configured.voltage_kv),
                    optional_number_attribute("angle", configured.angle_degrees),
                );
                let children = has_identifiable_children(metadata);
                rows.bus(
                    configured.calculated_bus,
                    Some(configured.component.local_id()),
                );
                output.push_str(&format!(
                    "        <iidm:bus id=\"{}\"{}{}{}>\n",
                    xml(configured.component.local_id()),
                    identifiable_attributes(metadata),
                    values,
                    if children { "" } else { "/" },
                ));
                if children {
                    write_identifiable_children(metadata, output);
                    output.push_str("        </iidm:bus>\n");
                }
            }
            for switch in index
                .switches_by_level
                .get(&level.component)
                .into_iter()
                .flatten()
                .copied()
                .filter(|switch| included(&switch.component))
            {
                if let (TopologyEndpoint::Bus(first), TopologyEndpoint::Bus(second)) =
                    (&switch.endpoint1, &switch.endpoint2)
                {
                    let metadata = index.metadata(&switch.component);
                    let children = has_identifiable_children(metadata);
                    output.push_str(&format!(
                        "        <iidm:switch id=\"{}\"{} kind=\"{}\" open=\"{}\" retained=\"{}\" bus1=\"{}\" bus2=\"{}\"{}>\n",
                        xml(switch.component.local_id()), identifiable_attributes(metadata),
                        switch_kind(switch.kind), switch.open, switch.retained,
                        xml(first.local_id()), xml(second.local_id()),
                        if children { "" } else { "/" },
                    ));
                    if children {
                        write_identifiable_children(metadata, output);
                        output.push_str("        </iidm:switch>\n");
                    }
                }
            }
            output.push_str("      </iidm:busBreakerTopology>\n");
        }
        TopologyKind::NodeBreaker => {
            output.push_str("      <iidm:nodeBreakerTopology>\n");
            for busbar in index
                .busbars_by_level
                .get(&level.component)
                .into_iter()
                .flatten()
                .copied()
                .filter(|busbar| included(&busbar.component))
            {
                if let Some(node) = index.node_number(&busbar.node) {
                    let metadata = index.metadata(&busbar.component);
                    let children = has_identifiable_children(metadata);
                    output.push_str(&format!(
                        "        <iidm:busbarSection id=\"{}\"{} node=\"{node}\"{}>\n",
                        xml(busbar.component.local_id()),
                        identifiable_attributes(metadata),
                        if children { "" } else { "/" },
                    ));
                    if children {
                        write_identifiable_children(metadata, output);
                        output.push_str("        </iidm:busbarSection>\n");
                    }
                }
            }
            for switch in index
                .switches_by_level
                .get(&level.component)
                .into_iter()
                .flatten()
                .copied()
                .filter(|switch| included(&switch.component))
            {
                if let (TopologyEndpoint::Node(first), TopologyEndpoint::Node(second)) =
                    (&switch.endpoint1, &switch.endpoint2)
                    && let (Some(first), Some(second)) =
                        (index.node_number(first), index.node_number(second))
                {
                    let metadata = index.metadata(&switch.component);
                    let children = has_identifiable_children(metadata);
                    output.push_str(&format!(
                        "        <iidm:switch id=\"{}\"{} kind=\"{}\" open=\"{}\" retained=\"{}\" node1=\"{first}\" node2=\"{second}\"{}>\n",
                        xml(switch.component.local_id()), identifiable_attributes(metadata),
                        switch_kind(switch.kind), switch.open, switch.retained,
                        if children { "" } else { "/" },
                    ));
                    if children {
                        write_identifiable_children(metadata, output);
                        output.push_str("        </iidm:switch>\n");
                    }
                }
            }
            for connection in index
                .internal_connections_by_level
                .get(&level.component)
                .into_iter()
                .flatten()
                .copied()
            {
                if let (Some(first), Some(second)) = (
                    index.node_number(&connection.node1),
                    index.node_number(&connection.node2),
                ) {
                    output.push_str(&format!(
                        "        <iidm:internalConnection node1=\"{first}\" node2=\"{second}\"/>\n"
                    ));
                }
            }
            for calculated in index
                .calculated_buses_by_level
                .get(&level.component)
                .into_iter()
                .flatten()
                .copied()
            {
                let mut nodes = calculated
                    .nodes
                    .iter()
                    .filter_map(|node| index.node_number(node))
                    .collect::<Vec<_>>();
                nodes.sort_unstable();
                rows.bus(Some(calculated.calculated_bus), None);
                output.push_str(&format!(
                    "        <iidm:bus nodes=\"{}\"{}{} />\n",
                    nodes
                        .iter()
                        .map(i32::to_string)
                        .collect::<Vec<_>>()
                        .join(","),
                    optional_number_attribute("v", calculated.voltage_kv),
                    optional_number_attribute("angle", calculated.angle_degrees),
                ));
            }
            output.push_str("      </iidm:nodeBreakerTopology>\n");
        }
    }
    for load in index
        .loads_by_level
        .get(&level.component)
        .into_iter()
        .flatten()
        .copied()
        .filter(|value| {
            component_is_included(included, "load", value.uid.as_deref())
                && !is_boundary_calculation_component(
                    &index.boundary_calculation_loads,
                    "load",
                    value.uid.as_deref(),
                )
        })
    {
        write_load(index, load, output, diagnostics);
    }
    for generator in index
        .generators_by_level
        .get(&level.component)
        .into_iter()
        .flatten()
        .copied()
        .filter(|value| {
            component_is_included(included, "generator", value.uid.as_deref())
                && !is_boundary_calculation_component(
                    &index.boundary_calculation_generators,
                    "generator",
                    value.uid.as_deref(),
                )
        })
    {
        write_generator(index, level, generator, output, diagnostics, rows);
    }
    for storage in index
        .storage_by_level
        .get(&level.component)
        .into_iter()
        .flatten()
        .copied()
        .filter(|value| component_is_included(included, "storage", value.uid.as_deref()))
    {
        write_storage(index, storage, output, diagnostics);
    }
    for shunt in index
        .shunts_by_level
        .get(&level.component)
        .into_iter()
        .flatten()
        .copied()
        .filter(|value| component_is_included(included, "shunt", value.uid.as_deref()))
    {
        write_shunt(index, level, shunt, output, diagnostics);
    }
    for svc in index
        .svcs_by_level
        .get(&level.component)
        .into_iter()
        .flatten()
        .copied()
        .filter(|value| {
            component_is_included(included, "static_var_compensator", value.uid.as_deref())
        })
    {
        write_static_var_compensator(index, svc, output, diagnostics);
    }
    write_hvdc_converter_stations(index, level, included, output, diagnostics);
    write_ac_dc_converters(index, level, included, output, diagnostics);
    for boundary in index
        .boundaries_by_level
        .get(&level.component)
        .into_iter()
        .flatten()
        .copied()
        .filter(|boundary| included(&boundary.component))
    {
        write_boundary_line(index, boundary, output, diagnostics);
    }
    output.push_str("    </iidm:voltageLevel>\n");
}

fn is_boundary_calculation_component(
    calculations: &HashSet<ComponentId>,
    component_type: &str,
    local_id: Option<&str>,
) -> bool {
    let Some(local_id) = local_id else {
        return false;
    };
    component_id(component_type, local_id).is_ok_and(|component| calculations.contains(&component))
}

fn assignment_attribute(
    index: &XiidmWriteIndex<'_>,
    component: &ComponentId,
    field: OmittedFieldName,
    name: &str,
    value: f64,
) -> String {
    if index.is_omitted(component, field) {
        String::new()
    } else {
        format!(" {name}=\"{}\"", number(value))
    }
}

fn write_boundary_line(
    index: &XiidmWriteIndex<'_>,
    boundary: &BoundaryLine,
    output: &mut String,
    diagnostics: &mut Diagnostics,
) {
    let metadata = index.metadata(&boundary.component);
    let terminal = terminal_attributes(index, &boundary.component, 1, false, true);
    let selected = selected_boundary_operational_limits_attribute(index, &boundary.component);
    let active_power = assignment_attribute(
        index,
        &boundary.component,
        OmittedFieldName::ActivePower,
        "p0",
        boundary.active_power_setpoint_mw,
    );
    let reactive_power = assignment_attribute(
        index,
        &boundary.component,
        OmittedFieldName::ReactivePower,
        "q0",
        boundary.reactive_power_setpoint_mvar,
    );
    let generation = boundary
        .generation
        .as_ref()
        .map_or_else(String::new, |value| {
            format!(
                " generationVoltageRegulationOn=\"{}\"{}{}{}{}{}",
                value.voltage_regulation_on,
                optional_number_attribute("generationMinP", value.minimum_active_power_mw),
                optional_number_attribute("generationMaxP", value.maximum_active_power_mw),
                optional_number_attribute("generationTargetP", value.target_active_power_mw),
                optional_number_attribute("generationTargetQ", value.target_reactive_power_mvar),
                optional_number_attribute("generationTargetV", value.target_voltage_kv),
            )
        });
    output.push_str(&format!(
        "      <iidm:boundaryLine id=\"{}\"{}{active_power}{reactive_power} r=\"{}\" x=\"{}\" g=\"{}\" b=\"{}\"{}{}{terminal}{selected}>\n",
        xml(boundary.component.local_id()),
        identifiable_attributes(metadata),
        number(boundary.resistance_ohm),
        number(boundary.reactance_ohm),
        number(boundary.conductance_siemens),
        number(boundary.susceptance_siemens),
        optional_text_attribute(
            "pairingKey",
            boundary
                .pairing_key
                .as_deref()
                .filter(|value| !value.is_empty()),
        ),
        generation,
    ));
    write_identifiable_children(metadata, output);
    if let Some(limits) = boundary
        .generation
        .as_ref()
        .and_then(|generation| generation.reactive_limits.as_ref())
    {
        write_reactive_limits(limits, output);
    }
    write_boundary_operational_limit_groups(index, &boundary.component, output, diagnostics);
    output.push_str("      </iidm:boundaryLine>\n");
}

fn write_load(
    index: &XiidmWriteIndex<'_>,
    load: &Load,
    output: &mut String,
    diagnostics: &mut Diagnostics,
) {
    let id = load.uid.as_deref().unwrap_or("load");
    let component = component_id("load", id).expect("valid stored identity");
    if !equipment_terminals_connect(index, &component, 1, diagnostics) {
        return;
    }
    let terminal = terminal_attributes(index, &component, 1, false, load.in_service);
    let metadata = index.metadata(&component);
    let active_power = assignment_attribute(
        index,
        &component,
        OmittedFieldName::ActivePower,
        "p0",
        load.p,
    );
    let reactive_power = assignment_attribute(
        index,
        &component,
        OmittedFieldName::ReactivePower,
        "q0",
        load.q,
    );
    let model = match &load.voltage_model {
        None | Some(LoadVoltageModel::ConstantPower) => None,
        Some(LoadVoltageModel::Zip {
            p_constant_power,
            q_constant_power,
            p_constant_current,
            q_constant_current,
            p_constant_impedance,
            q_constant_impedance,
            ..
        }) => Some(format!(
            "        <iidm:zipModel c0p=\"{}\" c1p=\"{}\" c2p=\"{}\" c0q=\"{}\" c1q=\"{}\" c2q=\"{}\"/>\n",
            number(safe_ratio(*p_constant_power, load.p)),
            number(safe_ratio(*p_constant_current, load.p)),
            number(safe_ratio(*p_constant_impedance, load.p)),
            number(safe_ratio(*q_constant_power, load.q)),
            number(safe_ratio(*q_constant_current, load.q)),
            number(safe_ratio(*q_constant_impedance, load.q)),
        )),
        Some(LoadVoltageModel::Exponential {
            gamma_p, gamma_q, ..
        }) => Some(format!(
            "        <iidm:exponentialModel np=\"{}\" nq=\"{}\"/>\n",
            number(*gamma_p),
            number(*gamma_q),
        )),
    };
    let children = model.is_some() || has_identifiable_children(metadata);
    if children {
        output.push_str(&format!(
            "      <iidm:load id=\"{}\"{} loadType=\"UNDEFINED\"{active_power}{reactive_power}{terminal}>\n",
            xml(id),
            identifiable_attributes(metadata),
        ));
        write_identifiable_children(metadata, output);
        if let Some(model) = model {
            output.push_str(&model);
        }
        output.push_str("      </iidm:load>\n");
    } else {
        output.push_str(&format!(
            "      <iidm:load id=\"{}\"{} loadType=\"UNDEFINED\"{active_power}{reactive_power}{terminal}/>\n",
            xml(id),
            identifiable_attributes(metadata),
        ));
    }
}

fn write_generator(
    index: &XiidmWriteIndex<'_>,
    level: &VoltageLevel,
    generator: &Generator,
    output: &mut String,
    diagnostics: &mut Diagnostics,
    rows: &mut IidmRows<'_>,
) {
    let id = generator.uid.as_deref().unwrap_or("generator");
    let component = component_id("generator", id).expect("valid stored identity");
    if !equipment_terminals_connect(index, &component, 1, diagnostics) {
        return;
    }
    let terminal = terminal_attributes(index, &component, 1, false, generator.in_service);
    let metadata = index.metadata(&component);
    let target_base_kv = generator
        .regulated_bus
        .and_then(|bus| index.buses.get(&bus).map(|bus| bus.base_kv))
        .unwrap_or(level.nominal_kv);
    let target_active_power = assignment_attribute(
        index,
        &component,
        OmittedFieldName::ActivePower,
        "targetP",
        generator.pg,
    );
    let target_reactive_power = assignment_attribute(
        index,
        &component,
        OmittedFieldName::ReactivePower,
        "targetQ",
        generator.qg,
    );
    let target_voltage = assignment_attribute(
        index,
        &component,
        OmittedFieldName::VoltageSetpoint,
        "targetV",
        generator.vg * target_base_kv,
    );
    let rated_apparent_power = assignment_attribute(
        index,
        &component,
        OmittedFieldName::RatedApparentPower,
        "ratedS",
        generator.mbase,
    );
    rows.generator(id);
    output.push_str(&format!(
        "      <iidm:generator id=\"{}\"{} energySource=\"{}\" minP=\"{}\" maxP=\"{}\" voltageRegulatorOn=\"{}\"{rated_apparent_power}{target_active_power}{target_reactive_power}{target_voltage}{terminal}>\n",
        xml(id), identifiable_attributes(metadata),
        generator_energy_source_text(generator.energy_source), number(generator.pmin),
        number(generator.pmax), generator.voltage_regulation_on,
    ));
    write_identifiable_children(metadata, output);
    if let Some(reference) = &generator.regulating_terminal {
        output.push_str(&write_terminal_reference(
            "regulatingTerminal",
            reference,
            8,
        ));
    } else if generator
        .regulated_bus
        .is_some_and(|bus| bus != generator.bus)
    {
        diagnostics.push(
            &codes::EMIT_XIIDM.field_dropped,
            format!(
                "generator `{id}` names remote regulated bus {} without an exact regulating terminal; XIIDM output uses the generator terminal",
                generator.regulated_bus.expect("checked present")
            ),
        );
    }
    if let Some(record) = index.reactive_limits.get(&component).copied() {
        write_reactive_limits(&record.limits, output);
    } else {
        output.push_str(&format!(
            "        <iidm:minMaxReactiveLimits minQ=\"{}\" maxQ=\"{}\"/>\n",
            number(generator.qmin),
            number(generator.qmax),
        ));
    }
    output.push_str("      </iidm:generator>\n");
    if generator.cost.is_some() {
        diagnostics.push(
            &codes::EMIT_XIIDM.field_dropped,
            format!("generator `{id}` dispatch cost has no XIIDM field"),
        );
    }
}

fn write_storage(
    index: &XiidmWriteIndex<'_>,
    storage: &Storage,
    output: &mut String,
    diagnostics: &mut Diagnostics,
) {
    let id = storage.uid.as_deref().unwrap_or("battery");
    let component = component_id("storage", id).expect("valid stored identity");
    if !equipment_terminals_connect(index, &component, 1, diagnostics) {
        return;
    }
    let terminal = terminal_attributes(index, &component, 1, false, storage.in_service);
    let metadata = index.metadata(&component);
    // The battery targets and reactive limits are generation, the negated
    // storage withdrawal (#700).
    let target_active_power = assignment_attribute(
        index,
        &component,
        OmittedFieldName::ActivePower,
        "targetP",
        -storage.ps,
    );
    let target_reactive_power = assignment_attribute(
        index,
        &component,
        OmittedFieldName::ReactivePower,
        "targetQ",
        -storage.qs,
    );
    output.push_str(&format!(
        "      <iidm:battery id=\"{}\"{}{target_active_power}{target_reactive_power} minP=\"{}\" maxP=\"{}\"{terminal}>\n",
        xml(id), identifiable_attributes(metadata), number(-storage.charge_rating),
        number(storage.discharge_rating),
    ));
    write_identifiable_children(metadata, output);
    if let Some(record) = index.reactive_limits.get(&component).copied() {
        write_reactive_limits(&record.limits, output);
    } else {
        output.push_str(&format!(
            "        <iidm:minMaxReactiveLimits minQ=\"{}\" maxQ=\"{}\"/>\n",
            number(-storage.qmax),
            number(-storage.qmin),
        ));
    }
    output.push_str("      </iidm:battery>\n");
    if storage.energy != 0.0 || storage.energy_rating != 0.0 {
        diagnostics.push(
            &codes::EMIT_XIIDM.field_dropped,
            format!("storage `{id}` energy fields have no XIIDM battery field"),
        );
    }
}

fn write_shunt(
    index: &XiidmWriteIndex<'_>,
    level: &VoltageLevel,
    shunt: &Shunt,
    output: &mut String,
    diagnostics: &mut Diagnostics,
) {
    let id = shunt.uid.as_deref().unwrap_or("shunt");
    let component = component_id("shunt", id).expect("valid stored identity");
    if !equipment_terminals_connect(index, &component, 1, diagnostics) {
        return;
    }
    let terminal = terminal_attributes(index, &component, 1, false, shunt.in_service);
    let metadata = index.metadata(&component);
    let conductance_omitted =
        index.is_omitted(&component, OmittedFieldName::ShuntConductancePerSection);
    let kv = level.nominal_kv;
    let Some(control) = &shunt.control else {
        let assigned_section_count = shunt
            .section_count
            .or_else(|| metadata.is_none().then_some(1));
        let section_count = assigned_section_count
            .map_or(String::new(), |value| format!(" sectionCount=\"{value}\""));
        output.push_str(&format!(
            "      <iidm:shuntCompensator id=\"{}\"{}{section_count} voltageRegulatorOn=\"false\"{terminal}>\n",
            xml(id), identifiable_attributes(metadata),
        ));
        write_identifiable_children(metadata, output);
        let conductance = if conductance_omitted {
            String::new()
        } else {
            format!(
                " gPerSection=\"{}\"",
                number(powerio_core::electrical::calc_rated_admittance(shunt.g, kv))
            )
        };
        output.push_str(&format!(
            "        <iidm:shuntLinearModel{conductance} bPerSection=\"{}\" maximumSectionCount=\"1\"/>\n      </iidm:shuntCompensator>\n",
            number(powerio_core::electrical::calc_rated_admittance(shunt.b, kv)),
        ));
        return;
    };
    let Some(calculated_section_count) = matching_shunt_section_count(shunt) else {
        output.push_str(&format!(
            "      <iidm:shuntCompensator id=\"{}\"{} sectionCount=\"1\" voltageRegulatorOn=\"false\"{terminal}>\n",
            xml(id), identifiable_attributes(metadata),
        ));
        write_identifiable_children(metadata, output);
        let conductance = if conductance_omitted {
            String::new()
        } else {
            format!(
                " gPerSection=\"{}\"",
                number(powerio_core::electrical::calc_rated_admittance(shunt.g, kv))
            )
        };
        output.push_str(&format!(
            "        <iidm:shuntLinearModel{conductance} bPerSection=\"{}\" maximumSectionCount=\"1\"/>\n      </iidm:shuntCompensator>\n",
            number(powerio_core::electrical::calc_rated_admittance(shunt.b, kv)),
        ));
        diagnostics.push(
            &codes::EMIT_XIIDM.field_dropped,
            format!(
                "shunt `{id}` initial admittance does not match its section blocks; it was emitted as a fixed shunt"
            ),
        );
        return;
    };
    let assigned_section_count = shunt
        .section_count
        .or_else(|| metadata.is_none().then_some(calculated_section_count));
    let section_count =
        assigned_section_count.map_or(String::new(), |value| format!(" sectionCount=\"{value}\""));
    let regulating = control.mode != SwitchedShuntMode::Locked;
    let target = (control.vhigh + control.vlow) * level.nominal_kv / 2.0;
    let deadband = (control.vhigh - control.vlow).abs() * level.nominal_kv;
    let target_attribute = if regulating {
        format!(" targetV=\"{}\"", number(target))
    } else {
        String::new()
    };
    let deadband_attribute = if regulating {
        format!(" targetDeadband=\"{}\"", number(deadband))
    } else {
        String::new()
    };
    output.push_str(&format!(
        "      <iidm:shuntCompensator id=\"{}\"{}{section_count} voltageRegulatorOn=\"{regulating}\"{}{}{terminal}>\n",
        xml(id),
        identifiable_attributes(metadata),
        target_attribute,
        deadband_attribute,
    ));
    write_identifiable_children(metadata, output);
    if shunt
        .section_count
        .is_some_and(|value| value != calculated_section_count)
    {
        diagnostics.push(
            &codes::EMIT_XIIDM.field_dropped,
            format!("shunt `{id}` assigned section count does not match its calculated admittance"),
        );
    }
    if control.blocks.len() == 1 {
        let block = &control.blocks[0];
        let conductance = if conductance_omitted {
            String::new()
        } else {
            format!(
                " gPerSection=\"{}\"",
                number(powerio_core::electrical::calc_rated_admittance(block.g, kv))
            )
        };
        output.push_str(&format!(
            "        <iidm:shuntLinearModel{conductance} bPerSection=\"{}\" maximumSectionCount=\"{}\"/>\n",
            number(powerio_core::electrical::calc_rated_admittance(block.b, kv)),
            block.steps,
        ));
    } else {
        output.push_str("        <iidm:shuntNonLinearModel>\n");
        // IIDM sections are accumulated: each states the total with it and all previous ones on.
        let (mut total_g, mut total_b) = (0.0, 0.0);
        for block in &control.blocks {
            for _ in 0..block.steps {
                total_g += block.g;
                total_b += block.b;
                let conductance = if conductance_omitted {
                    String::new()
                } else {
                    format!(
                        " g=\"{}\"",
                        number(powerio_core::electrical::calc_rated_admittance(total_g, kv))
                    )
                };
                output.push_str(&format!(
                    "          <iidm:section{conductance} b=\"{}\"/>\n",
                    number(powerio_core::electrical::calc_rated_admittance(total_b, kv)),
                ));
            }
        }
        output.push_str("        </iidm:shuntNonLinearModel>\n");
    }
    if let Some(reference) = &control.regulating_terminal {
        output.push_str(&write_terminal_reference(
            "regulatingTerminal",
            reference,
            8,
        ));
    } else if control.control_bus.is_some_and(|bus| bus != shunt.bus) {
        diagnostics.push(
            &codes::EMIT_XIIDM.field_dropped,
            format!("shunt `{id}` remote regulated bus has no equipment terminal reference"),
        );
    }
    output.push_str("      </iidm:shuntCompensator>\n");
    if control.mode == SwitchedShuntMode::Continuous {
        diagnostics.push(
            &codes::EMIT_XIIDM.element_relabeled,
            format!("shunt `{id}` continuous control was emitted as XIIDM section control"),
        );
    }
    if (control.rmpct - 100.0).abs() > f64::EPSILON {
        diagnostics.push(
            &codes::EMIT_XIIDM.field_dropped,
            format!("shunt `{id}` reactive range percentage has no XIIDM field"),
        );
    }
}

fn matching_shunt_section_count(shunt: &Shunt) -> Option<u32> {
    let control = shunt.control.as_ref()?;
    let mut g = 0.0;
    let mut b = 0.0;
    let mut count = 0_u32;
    if admittance_matches(g, b, shunt.g, shunt.b) {
        return Some(count);
    }
    for block in &control.blocks {
        let step = if block.g.abs() > block.b.abs() {
            (shunt.g - g) / block.g
        } else if block.b != 0.0 {
            (shunt.b - b) / block.b
        } else {
            0.0
        };
        let steps = step.round();
        if steps >= 0.0 && steps <= f64::from(block.steps) {
            let candidate_g = g + steps * block.g;
            let candidate_b = b + steps * block.b;
            if admittance_matches(candidate_g, candidate_b, shunt.g, shunt.b) {
                return count.checked_add(steps as u32);
            }
        }
        g += f64::from(block.steps) * block.g;
        b += f64::from(block.steps) * block.b;
        count = count.checked_add(block.steps)?;
    }
    admittance_matches(g, b, shunt.g, shunt.b).then_some(count)
}

fn admittance_matches(first_g: f64, first_b: f64, second_g: f64, second_b: f64) -> bool {
    let tolerance_g = 1e-9 * (1.0 + first_g.abs().max(second_g.abs()));
    let tolerance_b = 1e-9 * (1.0 + first_b.abs().max(second_b.abs()));
    (first_g - second_g).abs() <= tolerance_g && (first_b - second_b).abs() <= tolerance_b
}

fn write_static_var_compensator(
    index: &XiidmWriteIndex<'_>,
    svc: &StaticVarCompensator,
    output: &mut String,
    diagnostics: &mut Diagnostics,
) {
    let id = svc.uid.as_deref().unwrap_or("static-var-compensator");
    let component = component_id("static_var_compensator", id).expect("valid stored identity");
    if !equipment_terminals_connect(index, &component, 1, diagnostics) {
        return;
    }
    let terminal = terminal_attributes(index, &component, 1, false, svc.in_service);
    let metadata = index.metadata(&component);
    let solution = injection_solution_attributes(index, &component, svc.p, svc.q);
    output.push_str(&format!(
        "      <iidm:staticVarCompensator id=\"{}\"{} bMin=\"{}\" bMax=\"{}\" voltageSetpoint=\"{}\" reactivePowerSetpoint=\"{}\" regulationMode=\"{}\" regulating=\"{}\"{terminal}{solution}>\n",
        xml(id),
        identifiable_attributes(metadata),
        number(svc.b_min_siemens),
        number(svc.b_max_siemens),
        number(svc.voltage_setpoint_kv),
        number(svc.reactive_power_setpoint_mvar),
        match svc.regulation_mode {
            StaticVarCompensatorRegulationMode::Voltage => "VOLTAGE",
            StaticVarCompensatorRegulationMode::ReactivePower => "REACTIVE_POWER",
        },
        svc.regulating,
    ));
    write_identifiable_children(metadata, output);
    if let Some(reference) = &svc.regulating_terminal {
        output.push_str(&write_terminal_reference(
            "regulatingTerminal",
            reference,
            8,
        ));
    } else if let Some(regulated) = svc
        .extras
        .get(PSSE_FACTS_REGULATED_BUS_EXTRA)
        .and_then(serde_json::Value::as_u64)
        .filter(|bus| usize::try_from(*bus).ok() != Some(svc.bus.0))
    {
        diagnostics.push(
            &codes::EMIT_XIIDM.field_dropped,
            format!(
                "static var compensator `{id}` regulates bus {regulated} without an exact regulating terminal; XIIDM output regulates the compensator terminal at the {} kV setpoint",
                number(svc.voltage_setpoint_kv),
            ),
        );
    }
    output.push_str("      </iidm:staticVarCompensator>\n");
}

fn transformer_tap_changers<'a>(
    index: &'a XiidmWriteIndex<'_>,
    transformer: &ComponentId,
    winding: u8,
) -> Vec<&'a NetworkTapChanger> {
    index
        .tap_changers
        .get(&(transformer.clone(), winding))
        .cloned()
        .unwrap_or_default()
}

fn current_tap_step(tap: &NetworkTapChanger) -> Option<&NetworkTapChangerStep> {
    let position = tap.tap_position?;
    tap.steps.iter().find(|step| step.position == position)
}

fn tap_step_factor(
    taps: &[&NetworkTapChanger],
    value: impl Fn(&NetworkTapChangerStep) -> f64,
) -> f64 {
    taps.iter()
        .filter_map(|tap| current_tap_step(tap))
        .map(value)
        .product()
}

fn write_tap_changer(
    tap: &NetworkTapChanger,
    three_winding: bool,
    output: &mut String,
    diagnostics: &mut Diagnostics,
) -> bool {
    if tap.steps.is_empty() {
        diagnostics.push(
            &codes::EMIT_XIIDM.record_dropped,
            format!(
                "transformer `{}` tap changer on winding {} has no steps",
                tap.transformer.local_id(),
                tap.winding
            ),
        );
        return false;
    }
    let base = match tap.kind {
        TapChangerKind::Ratio => "ratioTapChanger",
        TapChangerKind::Phase => "phaseTapChanger",
    };
    let element = if three_winding {
        format!("{base}{}", tap.winding)
    } else {
        base.to_owned()
    };
    let regulation_mode = match (tap.kind, tap.regulation_mode) {
        (_, None) => None,
        (TapChangerKind::Ratio, Some(TapChangerRegulationMode::Voltage)) => Some("VOLTAGE"),
        (TapChangerKind::Ratio, Some(TapChangerRegulationMode::ReactivePower)) => {
            Some("REACTIVE_POWER")
        }
        (TapChangerKind::Phase, Some(TapChangerRegulationMode::ActivePower)) => {
            Some("ACTIVE_POWER_CONTROL")
        }
        (TapChangerKind::Phase, Some(TapChangerRegulationMode::Current)) => Some("CURRENT_LIMITER"),
        _ => {
            diagnostics.push(
                &codes::EMIT_XIIDM.field_dropped,
                format!(
                    "transformer `{}` tap changer regulation mode is not representable by XIIDM {}",
                    tap.transformer.local_id(),
                    base
                ),
            );
            None
        }
    };
    let phase_mode = (tap.kind == TapChangerKind::Phase)
        .then_some(regulation_mode)
        .flatten();
    let load_tap_changing = format!(
        " loadTapChangingCapabilities=\"{}\"",
        tap.load_tap_changing_capabilities
    );
    output.push_str(&format!(
        "      <iidm:{element}{}{} lowTapPosition=\"{}\"{} regulating=\"{}\"{}{}{}>\n",
        tap.tap_position
            .map(|position| format!(" tapPosition=\"{position}\""))
            .unwrap_or_default(),
        tap.solved_tap_position
            .map(|position| format!(" solvedTapPosition=\"{position}\""))
            .unwrap_or_default(),
        tap.low_tap_position,
        load_tap_changing,
        tap.regulating,
        optional_text_attribute("regulationMode", phase_mode.or(regulation_mode)),
        optional_number_attribute("regulationValue", tap.regulation_value),
        optional_number_attribute("targetDeadband", tap.target_deadband),
    ));
    if let Some(reference) = &tap.regulation_terminal {
        output.push_str(&write_terminal_reference("terminalRef", reference, 8));
    }
    for step in ordered_xiidm_tap_steps(tap).expect("validated XIIDM tap step positions") {
        let alpha = if tap.kind == TapChangerKind::Phase {
            format!(" alpha=\"{}\"", number(step.alpha_degrees))
        } else {
            String::new()
        };
        output.push_str(&format!(
            "        <iidm:step rho=\"{}\"{alpha} r=\"{}\" x=\"{}\" g=\"{}\" b=\"{}\"/>\n",
            number(step.rho),
            number(step.resistance_deviation_percent),
            number(step.reactance_deviation_percent),
            number(step.conductance_deviation_percent),
            number(step.susceptance_deviation_percent),
        ));
    }
    output.push_str(&format!("      </iidm:{element}>\n"));
    true
}

fn write_three_winding_transformer(
    index: &XiidmWriteIndex<'_>,
    transformer: &Transformer3W,
    output: &mut String,
    diagnostics: &mut Diagnostics,
) {
    let id = transformer.uid.as_deref().unwrap_or("transformer");
    if transformer.magnetizing_differs_from(crate::network::MagnetizingConnection::StarPoint) {
        diagnostics.push(
            &codes::EMIT_XIIDM.value_substituted,
            format!(
                "three winding transformer `{id}` magnetizing admittance stated at winding 1's \
                 bus was written as leg 1's g1/b1, which IIDM connects at the star bus: the \
                 two placements are different circuits"
            ),
        );
    }
    let component = component_id("transformer_3w", id).expect("valid stored identity");
    if !equipment_terminals_connect(index, &component, 3, diagnostics) {
        return;
    }
    let buses: [&Bus; 3] = std::array::from_fn(|side| {
        let winding = &transformer.windings[side];
        index.bus(winding.bus)
    });
    let rated_u0 = transformer
        .extras
        .get(XIIDM_RATED_U0_EXTRA)
        .and_then(serde_json::Value::as_f64)
        .filter(|base| *base > 0.0)
        .unwrap_or(if transformer.windings[0].nominal_kv > 0.0 {
            transformer.windings[0].nominal_kv
        } else {
            buses[0].base_kv
        });
    let zbase =
        powerio_core::electrical::calc_impedance_base(rated_u0, index.base_mva).unwrap_or(f64::NAN);
    let star = transformer.calc_star_impedances();
    let winding_buses = transformer.windings.each_ref().map(|winding| winding.bus);
    let synthesized: [Option<NetworkTapChanger>; 3] = std::array::from_fn(|side| {
        let winding = &transformer.windings[side];
        let control = winding.control.as_ref()?;
        if !transformer_tap_changers(index, &component, side as u8 + 1).is_empty() {
            return None;
        }
        let base_ratio = winding_nominal_kv(winding, buses[side]) / buses[side].base_kv;
        tap_changer_from_control(
            index,
            &component,
            side as u8 + 1,
            &winding_buses,
            control,
            (winding.tap, winding.shift),
            |tap| base_ratio / tap,
            diagnostics,
        )
    });
    let taps: [Vec<&NetworkTapChanger>; 3] = std::array::from_fn(|side| {
        let mut taps = transformer_tap_changers(index, &component, side as u8 + 1);
        taps.extend(synthesized[side].as_ref());
        taps
    });
    let unapply = |value: f64, factor: f64| {
        if factor.abs() <= f64::EPSILON {
            value
        } else {
            value / factor
        }
    };
    let resistance_factor: [f64; 3] = std::array::from_fn(|side| {
        tap_step_factor(&taps[side], |step| {
            1.0 + step.resistance_deviation_percent / 100.0
        })
    });
    let reactance_factor: [f64; 3] = std::array::from_fn(|side| {
        tap_step_factor(&taps[side], |step| {
            1.0 + step.reactance_deviation_percent / 100.0
        })
    });
    let conductance_factor = tap_step_factor(&taps[0], |step| {
        1.0 + step.conductance_deviation_percent / 100.0
    });
    let susceptance_factor = tap_step_factor(&taps[0], |step| {
        1.0 + step.susceptance_deviation_percent / 100.0
    });
    let limits_attributes = selected_operational_limits_attributes(index, &component, 3, |side| {
        let winding = &transformer.windings[usize::from(side - 1)];
        states_a_limit([winding.rate_a, winding.rate_b, winding.rate_c])
    });
    output.push_str(&format!(
        "    <iidm:threeWindingsTransformer id=\"{}\"{} ratedU0=\"{}\" r1=\"{}\" x1=\"{}\" g1=\"{}\" b1=\"{}\" ratedU1=\"{}\" r2=\"{}\" x2=\"{}\" g2=\"0\" b2=\"0\" ratedU2=\"{}\" r3=\"{}\" x3=\"{}\" g3=\"0\" b3=\"0\" ratedU3=\"{}\"{}{}{}{}>\n",
        xml(id),
        optional_text_attribute("name", transformer.name.as_deref()),
        number(rated_u0),
        number(unapply(star[0].0 * zbase, resistance_factor[0])),
        number(unapply(star[0].1 * zbase, reactance_factor[0])),
        number(unapply(transformer.mag_g / zbase, conductance_factor)),
        number(unapply(transformer.mag_b / zbase, susceptance_factor)),
        number(winding_nominal_kv(&transformer.windings[0], buses[0])),
        number(unapply(star[1].0 * zbase, resistance_factor[1])),
        number(unapply(star[1].1 * zbase, reactance_factor[1])),
        number(winding_nominal_kv(&transformer.windings[1], buses[1])),
        number(unapply(star[2].0 * zbase, resistance_factor[2])),
        number(unapply(star[2].1 * zbase, reactance_factor[2])),
        number(winding_nominal_kv(&transformer.windings[2], buses[2])),
        terminal_attributes(index, &component, 1, true, transformer.in_service),
        terminal_attributes(index, &component, 2, true, transformer.in_service),
        terminal_attributes(index, &component, 3, true, transformer.in_service),
        limits_attributes,
    ));
    // The star voltage as PowSybl's PSS/E importer states it: `v` in kV on
    // `ratedU0` and `angle` in degrees.
    if (transformer.star_vm - 1.0).abs() > f64::EPSILON || transformer.star_va.abs() > f64::EPSILON
    {
        output.push_str(&format!(
            "      <iidm:property name=\"v\" value=\"{}\"/>\n      <iidm:property name=\"angle\" value=\"{}\"/>\n",
            number(transformer.star_vm * rated_u0),
            number(transformer.star_va),
        ));
    }
    for (side, (winding, bus)) in transformer.windings.iter().zip(buses).enumerate() {
        if synthesized[side].is_none() && !taps[side].is_empty() {
            for tap in &taps[side] {
                write_tap_changer(tap, true, output, diagnostics);
            }
            continue;
        }
        let synthesized_kind = synthesized[side].as_ref().map(|tap| tap.kind);
        if let Some(tap) = &synthesized[side] {
            write_tap_changer(tap, true, output, diagnostics);
        }
        let rated_u = winding_nominal_kv(winding, bus);
        let base_ratio = rated_u / bus.base_kv;
        let rho = if base_ratio == 0.0 || winding.tap == 0.0 {
            1.0
        } else {
            base_ratio / winding.tap
        };
        if synthesized_kind != Some(TapChangerKind::Ratio) && (rho - 1.0).abs() > f64::EPSILON {
            output.push_str(&format!(
                "      <iidm:ratioTapChanger{} tapPosition=\"0\" lowTapPosition=\"0\" loadTapChangingCapabilities=\"false\">\n        <iidm:step rho=\"{}\"/>\n      </iidm:ratioTapChanger{}>\n",
                side + 1,
                number(rho),
                side + 1,
            ));
        }
        if synthesized_kind != Some(TapChangerKind::Phase) && winding.shift != 0.0 {
            output.push_str(&format!(
                "      <iidm:phaseTapChanger{} tapPosition=\"0\" lowTapPosition=\"0\" loadTapChangingCapabilities=\"false\">\n        <iidm:step rho=\"1\" alpha=\"{}\"/>\n      </iidm:phaseTapChanger{}>\n",
                side + 1,
                number(-winding.shift),
                side + 1,
            ));
        }
    }
    if has_exact_operational_limit_groups(index, &component) {
        write_exact_operational_limit_groups(index, &component, output, diagnostics);
    } else {
        for (side, winding) in transformer.windings.iter().enumerate() {
            if states_a_limit([winding.rate_a, winding.rate_b, winding.rate_c]) {
                output.push_str(&format!(
                    "      <iidm:operationalLimitsGroup{} id=\"powerio\">\n",
                    side + 1
                ));
                write_loading_limits(
                    "apparentPowerLimits",
                    crate::thermal_limit::as_option(winding.rate_a),
                    crate::thermal_limit::as_option(winding.rate_b),
                    crate::thermal_limit::as_option(winding.rate_c),
                    output,
                );
                output.push_str(&format!(
                    "      </iidm:operationalLimitsGroup{}>\n",
                    side + 1
                ));
            }
            // Further rating sets (PSS/E RATE4 to RATE12) as unselected
            // groups, as a two winding branch writes them.
            let (unlimited, limited): (Vec<_>, Vec<_>) = transformer
                .winding_rating_sets(side)
                .into_iter()
                .partition(|rating| rating.rate_mva.is_infinite());
            for rating in unlimited {
                report_unlimited_rating_set(
                    &format!("three winding transformer `{id}` winding {}", side + 1),
                    &rating.name,
                    diagnostics,
                );
            }
            for (index, rating) in limited.into_iter().enumerate() {
                output.push_str(&format!(
                    "      <iidm:operationalLimitsGroup{side} id=\"rating-set-{}\">\n        <iidm:apparentPowerLimits permanentLimit=\"{}\" permanentLimitName=\"{}\"/>\n      </iidm:operationalLimitsGroup{side}>\n",
                    index + 1,
                    number(rating.rate_mva),
                    xml(&rating.name),
                    side = side + 1,
                ));
            }
        }
    }
    output.push_str("    </iidm:threeWindingsTransformer>\n");
    for (side, winding) in transformer.windings.iter().enumerate() {
        if let Some(control) = winding.control.as_ref().filter(|_| taps[side].is_empty()) {
            diagnostics.push(
                &codes::EMIT_XIIDM.field_dropped,
                format!(
                    "three winding transformer `{id}` winding {} {} data has no XIIDM transformer field",
                    side + 1,
                    transformer_control_mode_name(control.mode),
                ),
            );
        }
    }
}

fn winding_nominal_kv(winding: &Winding, bus: &Bus) -> f64 {
    if winding.nominal_kv > 0.0 {
        winding.nominal_kv
    } else {
        bus.base_kv
    }
}

fn hvdc_mode(line: &Hvdc) -> &str {
    match line.converters_mode {
        Some(HvdcConvertersMode::Side1RectifierSide2Inverter) => "SIDE_1_RECTIFIER_SIDE_2_INVERTER",
        Some(HvdcConvertersMode::Side1InverterSide2Rectifier) => "SIDE_1_INVERTER_SIDE_2_RECTIFIER",
        None => unreachable!("XIIDM HVDC emission was validated"),
    }
}

fn hvdc_station_id(line: &Hvdc, original_side: u8) -> String {
    let converter = if original_side == 1 {
        line.converter1.as_ref()
    } else {
        line.converter2.as_ref()
    };
    converter
        .expect("XIIDM HVDC emission was validated")
        .component
        .local_id()
        .to_owned()
}

fn hvdc_converter(line: &Hvdc, original_side: u8) -> Option<&HvdcConverter> {
    if original_side == 1 {
        line.converter1.as_ref()
    } else {
        line.converter2.as_ref()
    }
}

fn hvdc_original_side_is_from(line: &Hvdc, original_side: u8) -> bool {
    match hvdc_mode(line) {
        "SIDE_1_INVERTER_SIDE_2_RECTIFIER" => original_side == 2,
        _ => original_side == 1,
    }
}

fn terminal_attributes_for_bus(
    index: &XiidmWriteIndex<'_>,
    level: &VoltageLevel,
    bus: BusId,
    connected: bool,
) -> String {
    if level.topology_kind == TopologyKind::BusBreaker
        && let Some(configured) = index
            .bus_breaker_bus_by_calculated_bus
            .get(&(level.component.clone(), bus))
    {
        let id = xml(configured.component.local_id());
        return if connected {
            format!(" bus=\"{id}\" connectableBus=\"{id}\"")
        } else {
            format!(" connectableBus=\"{id}\"")
        };
    }
    if let Some(node) = index
        .connectivity_node_by_calculated_bus
        .get(&(level.component.clone(), bus))
        && let Some(number) = index.node_number(&node.component)
    {
        return format!(" node=\"{number}\"");
    }
    String::new()
}

fn write_hvdc_converter_stations(
    index: &XiidmWriteIndex<'_>,
    level: &VoltageLevel,
    included: &dyn Fn(&ComponentId) -> bool,
    output: &mut String,
    diagnostics: &mut Diagnostics,
) {
    for (line, original_side) in index
        .hvdc_converters_by_level
        .get(&level.component)
        .into_iter()
        .flatten()
        .copied()
    {
        let is_from = hvdc_original_side_is_from(line, original_side);
        let bus = if is_from { line.from } else { line.to };
        let id = hvdc_station_id(line, original_side);
        let converter =
            hvdc_converter(line, original_side).expect("XIIDM HVDC emission was validated");
        let component = converter.component.clone();
        if !included(&component) {
            continue;
        }
        let mut terminal = terminal_attributes(index, &component, 1, false, line.in_service);
        if terminal.is_empty() {
            terminal = terminal_attributes_for_bus(index, level, bus, line.in_service);
            if terminal.is_empty() {
                diagnostics.push(
                    &codes::EMIT_XIIDM.record_dropped,
                    format!(
                        "HVDC converter station `{id}` has no terminal in voltage level `{}`",
                        level.component.local_id()
                    ),
                );
                continue;
            }
        }
        let metadata = index.metadata(&component);
        let loss_factor = converter.loss_factor_percent;
        // The terminal p and q are flows from the bus into the station: `pf`
        // already is one, while `pt`, `qf`, and `qt` are injections (#700).
        let p = if is_from { line.pf } else { -line.pt };
        let (q, qmin, qmax) = if is_from {
            (line.qf, line.qminf, line.qmaxf)
        } else {
            (line.qt, line.qmint, line.qmaxt)
        };
        if converter.kind == HvdcConverterKind::Lcc {
            let power_factor = converter
                .power_factor
                .expect("XIIDM LCC emission was validated");
            let solution = if index.supplied_detailed_connectivity
                && index.terminal(&component, 1).is_some()
            {
                String::new()
            } else {
                injection_solution_attributes(index, &component, p, -q)
            };
            output.push_str(&format!(
                    "      <iidm:lccConverterStation id=\"{}\"{} lossFactor=\"{}\" powerFactor=\"{}\"{terminal}{solution}/>\n",
                    xml(&id),
                    identifiable_attributes(metadata),
                    number(loss_factor),
                    number(power_factor),
                ));
        } else {
            let voltage_regulator_on = converter
                .voltage_regulator_on
                .expect("XIIDM VSC emission was validated");
            let voltage_setpoint =
                optional_number_attribute("voltageSetpoint", converter.voltage_setpoint_kv);
            let reactive_power_setpoint = optional_number_attribute(
                "reactivePowerSetpoint",
                converter.reactive_power_setpoint_mvar,
            );
            let solution = if index.supplied_detailed_connectivity
                && index.terminal(&component, 1).is_some()
            {
                String::new()
            } else {
                injection_solution_attributes(index, &component, p, -q)
            };
            // A station that stated a reactive capability curve keeps it: the
            // curve states a reactive minimum and maximum per active power
            // point, and one minQ/maxQ pair states a wider reactive range at
            // every operating point but the one the pair came from. A station
            // with no curve states the terminal's own min and max.
            let mut reactive_limits = String::new();
            match index.reactive_limits.get(&component).copied() {
                Some(record) => write_reactive_limits(&record.limits, &mut reactive_limits),
                None => reactive_limits.push_str(&format!(
                    "        <iidm:minMaxReactiveLimits minQ=\"{}\" maxQ=\"{}\"/>\n",
                    number(qmin),
                    number(qmax),
                )),
            }
            output.push_str(&format!(
                    "      <iidm:vscConverterStation id=\"{}\"{} lossFactor=\"{}\" voltageRegulatorOn=\"{}\"{voltage_setpoint}{reactive_power_setpoint}{terminal}{solution}>\n{reactive_limits}{}      </iidm:vscConverterStation>\n",
                    xml(&id),
                    identifiable_attributes(metadata),
                    number(loss_factor),
                    voltage_regulator_on,
                    converter
                        .regulating_terminal
                        .as_ref()
                        .map_or_else(String::new, |reference| write_terminal_reference(
                            "regulatingTerminal",
                            reference,
                            8,
                        )),
                ));
        }
    }
}

fn write_hvdc_lines(
    network: &BalancedNetwork,
    index: &XiidmWriteIndex<'_>,
    included: &dyn Fn(&ComponentId) -> bool,
    output: &mut String,
    diagnostics: &mut Diagnostics,
) {
    for line in network
        .hvdc()
        .iter()
        .filter(|line| component_is_included(included, "hvdc", line.uid.as_deref()))
    {
        let id = line.uid.as_deref().unwrap_or("hvdc");
        let component = component_id("hvdc", id).expect("valid stored identity");
        let metadata = index.metadata(&component);
        let nominal_v = line
            .nominal_voltage_kv
            .expect("XIIDM HVDC emission was validated");
        let resistance = line
            .resistance_ohm
            .expect("XIIDM HVDC emission was validated");
        output.push_str(&format!(
            "  <iidm:hvdcLine id=\"{}\"{} r=\"{}\" nominalV=\"{}\" activePowerSetpoint=\"{}\" maxP=\"{}\" convertersMode=\"{}\" converterStation1=\"{}\" converterStation2=\"{}\"{}\n",
            xml(id),
            identifiable_attributes(metadata),
            number(resistance),
            number(nominal_v),
            number(line.pf),
            number(line.pmax),
            hvdc_mode(line),
            xml(&hvdc_station_id(line, 1)),
            xml(&hvdc_station_id(line, 2)),
            if has_identifiable_children(metadata) {
                ">"
            } else {
                "/>"
            },
        ));
        if has_identifiable_children(metadata) {
            write_identifiable_children(metadata, output);
            output.push_str("  </iidm:hvdcLine>\n");
        }
        if line.pmin != 0.0 {
            diagnostics.push(
                &codes::EMIT_XIIDM.field_dropped,
                format!(
                    "HVDC line `{id}` states an active power floor of {} MW; an XIIDM hvdcLine states `maxP` alone, so the floor reads back as 0",
                    line.pmin
                ),
            );
        }
        if line.cost.is_some() {
            diagnostics.push(
                &codes::EMIT_XIIDM.field_dropped,
                format!("HVDC line `{id}` dispatch cost has no XIIDM field"),
            );
        }
    }
}

fn write_line(
    index: &XiidmWriteIndex<'_>,
    branch: &Branch,
    output: &mut String,
    diagnostics: &mut Diagnostics,
    rows: &mut IidmRows<'_>,
) {
    let id = branch.uid.as_deref().unwrap_or("line");
    let component = component_id("branch", id).expect("valid stored identity");
    if !equipment_terminals_connect(index, &component, 2, diagnostics) {
        return;
    }
    let metadata = index.metadata(&component);
    let from = index.bus(branch.from);
    let to = index.bus(branch.to);
    let zbase = powerio_core::electrical::calc_branch_impedance_base(
        from.base_kv,
        to.base_kv,
        index.base_mva,
    )
    .unwrap_or(f64::NAN);
    let r = branch.r * zbase;
    let x = branch.x * zbase;
    let denominator = r * r + x * x;
    let y_real = if denominator == 0.0 {
        0.0
    } else {
        r / denominator
    };
    let y_imag = if denominator == 0.0 {
        0.0
    } else {
        -x / denominator
    };
    let charging = branch.calc_terminal_charging();
    let inverse = |shunt: f64, at: f64, other: f64, transmission: f64| {
        shunt * index.base_mva / (at * at) - (1.0 - other / at) * transmission
    };
    let g1 = inverse(charging.g_fr, from.base_kv, to.base_kv, y_real);
    let b1 = inverse(charging.b_fr, from.base_kv, to.base_kv, y_imag);
    let g2 = inverse(charging.g_to, to.base_kv, from.base_kv, y_real);
    let b2 = inverse(charging.b_to, to.base_kv, from.base_kv, y_imag);
    let terminal1 = terminal_attributes(index, &component, 1, true, branch.in_service);
    let terminal2 = terminal_attributes(index, &component, 2, true, branch.in_service);
    let limits = has_branch_operational_limits(branch);
    rows.branch(id, false);
    output.push_str(&format!(
        "  <iidm:line id=\"{}\"{} r=\"{}\" x=\"{}\" g1=\"{}\" b1=\"{}\" g2=\"{}\" b2=\"{}\"{terminal1}{terminal2}{}{}>\n",
        xml(id), identifiable_attributes_with_name(metadata, branch.name.as_deref()), number(r), number(x), number(g1), number(b1), number(g2), number(b2),
        branch_solution_attributes(index, &component, branch.solution),
        selected_operational_limits_attributes(index, &component, 2, |_| limits),
    ));
    write_identifiable_children(metadata, output);
    if limits || has_exact_operational_limit_groups(index, &component) {
        write_branch_operational_limits(index, &component, branch, 2, output, diagnostics);
    }
    output.push_str("  </iidm:line>\n");
    warn_branch_fields(id, branch, false, diagnostics);
}

fn write_transformer(
    index: &XiidmWriteIndex<'_>,
    branch: &Branch,
    output: &mut String,
    diagnostics: &mut Diagnostics,
    rows: &mut IidmRows<'_>,
) {
    let id = branch.uid.as_deref().unwrap_or("transformer");
    let component = component_id("branch", id).expect("valid stored identity");
    if !equipment_terminals_connect(index, &component, 2, diagnostics) {
        return;
    }
    let metadata = index.metadata(&component);
    let from = index.bus(branch.from);
    let to = index.bus(branch.to);
    let zbase = powerio_core::electrical::calc_impedance_base(to.base_kv, index.base_mva)
        .unwrap_or(f64::NAN);
    let charging = branch.calc_terminal_charging();
    if charging.g_to != 0.0 || charging.b_to != 0.0 {
        diagnostics.push(
            &codes::EMIT_XIIDM.value_collapsed,
            format!(
                "transformer `{id}` to-side charging combined into the single XIIDM transformer shunt; terminal admittances change"
            ),
        );
    }
    let mut taps = transformer_tap_changers(index, &component, 1);
    let synthesized = if taps.is_empty() {
        branch.control.as_ref().and_then(|control| {
            tap_changer_from_control(
                index,
                &component,
                1,
                &[branch.from, branch.to],
                control,
                (branch.calc_effective_tap(), branch.shift),
                |tap| 1.0 / tap,
                diagnostics,
            )
        })
    } else {
        None
    };
    taps.extend(synthesized.as_ref());
    let rho_factor = tap_step_factor(&taps, |step| step.rho);
    let resistance_factor = tap_step_factor(&taps, |step| {
        1.0 + step.resistance_deviation_percent / 100.0
    });
    let reactance_factor =
        tap_step_factor(&taps, |step| 1.0 + step.reactance_deviation_percent / 100.0);
    let conductance_factor = tap_step_factor(&taps, |step| {
        1.0 + step.conductance_deviation_percent / 100.0
    });
    let susceptance_factor = tap_step_factor(&taps, |step| {
        1.0 + step.susceptance_deviation_percent / 100.0
    });
    let unapply = |value: f64, factor: f64| {
        if factor.abs() <= f64::EPSILON {
            value
        } else {
            value / factor
        }
    };
    let terminal1 = terminal_attributes(index, &component, 1, true, branch.in_service);
    let terminal2 = terminal_attributes(index, &component, 2, true, branch.in_service);
    rows.branch(id, true);
    output.push_str(&format!(
        "    <iidm:twoWindingsTransformer id=\"{}\"{} r=\"{}\" x=\"{}\" g=\"{}\" b=\"{}\" ratedU1=\"{}\" ratedU2=\"{}\"{terminal1}{terminal2}{}{}>\n",
        xml(id),
        identifiable_attributes_with_name(metadata, branch.name.as_deref()),
        number(unapply(branch.r * zbase, resistance_factor)),
        number(unapply(branch.x * zbase, reactance_factor)),
        number(unapply(charging.calc_total_g() / zbase, conductance_factor)),
        number(unapply(charging.calc_total_b() / zbase, susceptance_factor)),
        number(from.base_kv * branch.calc_effective_tap() * rho_factor),
        number(to.base_kv),
        branch_solution_attributes(index, &component, branch.solution),
        selected_operational_limits_attributes(
            index,
            &component,
            2,
            |_| has_branch_operational_limits(branch),
        ),
    ));
    write_identifiable_children(metadata, output);
    for tap in &taps {
        write_tap_changer(tap, false, output, diagnostics);
    }
    if branch.shift != 0.0 && !taps.iter().any(|tap| tap.kind == TapChangerKind::Phase) {
        output.push_str(&format!(
            "      <iidm:phaseTapChanger tapPosition=\"0\" lowTapPosition=\"0\" loadTapChangingCapabilities=\"false\" regulationMode=\"CURRENT_LIMITER\" regulating=\"false\">\n        <iidm:step rho=\"1\" alpha=\"{}\"/>\n      </iidm:phaseTapChanger>\n",
            number(-branch.shift),
        ));
    }
    write_branch_operational_limits(index, &component, branch, 2, output, diagnostics);
    output.push_str("    </iidm:twoWindingsTransformer>\n");
    warn_branch_fields(id, branch, !taps.is_empty(), diagnostics);
}

/// The XIIDM tap changer for a winding's PSS/E style control when the source
/// supplied no tap changer, following PowSybl's PSS/E importer
/// ([`super::powsybl_psse::tap_control_from_psse`]). `present` is the
/// winding's ratio and shift, `own_buses` the transformer's terminal buses in
/// side order, and `step_rho` turns a step's tap ratio into the IIDM `rho`.
#[allow(clippy::too_many_arguments)]
fn tap_changer_from_control(
    index: &XiidmWriteIndex<'_>,
    transformer: &ComponentId,
    winding: u8,
    own_buses: &[BusId],
    control: &crate::network::TransformerControl,
    present: (f64, f64),
    step_rho: impl Fn(f64) -> f64,
    diagnostics: &mut Diagnostics,
) -> Option<NetworkTapChanger> {
    let regulated_kv = control
        .controlled_bus
        .and_then(|bus| index.buses.get(&bus))
        .map_or(0.0, |bus| bus.base_kv);
    let (present_tap, present_shift) = present;
    let present = if control.mode == TransformerControlMode::ActiveFlow {
        present_shift
    } else {
        present_tap
    };
    let tap = super::powsybl_psse::tap_control_from_psse(control, present, regulated_kv)?;
    // PowSybl regulates a terminal connected at the controlled bus
    // (psse-converter `TransformerConverter.defineRegulatingTerminal`); the
    // transformer's own terminal there comes first.
    let terminal = control.controlled_bus.and_then(|bus| {
        own_buses
            .iter()
            .position(|own| *own == bus)
            .and_then(|side| u8::try_from(side + 1).ok())
            .map(|terminal| TerminalReference {
                equipment: transformer.clone(),
                terminal,
            })
            .or_else(|| terminal_at_bus(index.network, bus))
    });
    let quantity = match tap.kind {
        TapChangerKind::Ratio => "ratio",
        TapChangerKind::Phase => "phase shift",
    };
    if tap.inserted_present {
        diagnostics.push(
            &codes::EMIT_XIIDM.value_substituted,
            format!(
                "transformer `{}` winding {winding} present {quantity} lies between its {} evenly spaced tap steps; the XIIDM tap changer states it as a step of its own, as PowSybl's PSS/E importer does, so it has {} steps",
                transformer.local_id(),
                control.ntp,
                tap.steps.len(),
            ),
        );
    }
    if tap.regulation_mode.is_some() && terminal.is_none() {
        diagnostics.push(
            &codes::EMIT_XIIDM.field_dropped,
            format!(
                "transformer `{}` winding {winding} regulates no bus with an XIIDM terminal; its tap changer is written as not regulating",
                transformer.local_id(),
            ),
        );
    }
    let steps = tap
        .steps
        .iter()
        .zip(0..)
        .map(|(value, position)| NetworkTapChangerStep {
            position,
            rho: match tap.kind {
                TapChangerKind::Ratio => step_rho(*value),
                TapChangerKind::Phase => 1.0,
            },
            alpha_degrees: match tap.kind {
                TapChangerKind::Ratio => 0.0,
                TapChangerKind::Phase => -value,
            },
            resistance_deviation_percent: 0.0,
            reactance_deviation_percent: 0.0,
            conductance_deviation_percent: 0.0,
            susceptance_deviation_percent: 0.0,
        })
        .collect();
    Some(NetworkTapChanger {
        component: None,
        transformer: transformer.clone(),
        winding,
        kind: tap.kind,
        tap_position: i32::try_from(tap.position).ok(),
        solved_tap_position: None,
        low_tap_position: 0,
        neutral_tap_position: None,
        normal_tap_position: None,
        voltage_step_increment_percent: None,
        load_tap_changing_capabilities: tap.kind == TapChangerKind::Ratio,
        regulating: tap.regulating && terminal.is_some(),
        regulation_mode: tap.regulation_mode,
        regulation_value: tap.regulation_value,
        target_deadband: tap.target_deadband,
        regulation_terminal: terminal,
        steps,
    })
}

/// Whether any of a, b, and c ratings bounds the flow.
fn states_a_limit(ratings: [f64; 3]) -> bool {
    ratings.iter().any(|rating| !rating.is_infinite())
}

/// An XIIDM limits group needs a finite permanent limit, so a rating set that
/// imposes no bound is reported rather than written.
fn report_unlimited_rating_set(owner: &str, name: &str, diagnostics: &mut Diagnostics) {
    diagnostics.push(
        &codes::EMIT_XIIDM.rating_set_dropped,
        format!(
            "{owner} rating set {name} states no limit and was not written: an XIIDM limits group needs a finite permanent limit"
        ),
    );
}

fn has_branch_operational_limits(branch: &Branch) -> bool {
    states_a_limit([branch.rate_a, branch.rate_b, branch.rate_c])
        || branch.current_ratings.is_some()
        || branch
            .rating_sets
            .iter()
            .any(|rating| !rating.rate_mva.is_infinite())
}

fn has_exact_operational_limit_groups(
    index: &XiidmWriteIndex<'_>,
    equipment: &ComponentId,
) -> bool {
    index.operational_limits.contains_key(equipment)
}

fn selected_operational_limits_attributes(
    index: &XiidmWriteIndex<'_>,
    equipment: &ComponentId,
    sides: u8,
    synthesize: impl Fn(u8) -> bool,
) -> String {
    let exact = has_exact_operational_limit_groups(index, equipment);
    let mut attributes = String::new();
    for side in 1..=sides {
        let selected = index
            .operational_limits
            .get(equipment)
            .into_iter()
            .flatten()
            .filter(|group| group.terminal == side && group.selected)
            .map(|group| group.id.as_str())
            .collect::<Vec<_>>();
        if !selected.is_empty() {
            attributes.push_str(&format!(
                " selectedOperationalLimitsGroupIds{side}=\"{}\"",
                xml(&format_string_array(&selected))
            ));
        } else if !exact && synthesize(side) {
            attributes.push_str(&format!(
                " selectedOperationalLimitsGroupIds{side}=\"powerio\""
            ));
        }
    }
    attributes
}

fn selected_boundary_operational_limits_attribute(
    index: &XiidmWriteIndex<'_>,
    equipment: &ComponentId,
) -> String {
    let selected = index
        .operational_limits
        .get(equipment)
        .into_iter()
        .flatten()
        .filter(|group| group.terminal == 1 && group.selected)
        .map(|group| group.id.as_str())
        .collect::<Vec<_>>();
    if selected.is_empty() {
        String::new()
    } else {
        format!(
            " selectedOperationalLimitsGroupIds=\"{}\"",
            xml(&format_string_array(&selected))
        )
    }
}

fn format_string_array(values: &[&str]) -> String {
    values
        .iter()
        .map(|value| {
            if value.contains([',', '"', '\n', '\r']) {
                format!("\"{}\"", value.replace('"', "\"\""))
            } else {
                (*value).to_owned()
            }
        })
        .collect::<Vec<_>>()
        .join(",")
}

fn write_branch_operational_limits(
    index: &XiidmWriteIndex<'_>,
    equipment: &ComponentId,
    branch: &Branch,
    sides: u8,
    output: &mut String,
    diagnostics: &mut Diagnostics,
) {
    if has_exact_operational_limit_groups(index, equipment) {
        write_exact_operational_limit_groups(index, equipment, output, diagnostics);
        return;
    }
    for rating in branch
        .rating_sets
        .iter()
        .filter(|rating| rating.rate_mva.is_infinite())
    {
        report_unlimited_rating_set(&format!("branch `{equipment}`"), &rating.name, diagnostics);
    }
    if !has_branch_operational_limits(branch) {
        return;
    }
    for side in 1..=sides {
        output.push_str(&format!(
            "      <iidm:operationalLimitsGroup{side} id=\"powerio\">\n"
        ));
        write_loading_limits(
            "apparentPowerLimits",
            crate::thermal_limit::as_option(branch.rate_a),
            crate::thermal_limit::as_option(branch.rate_b),
            crate::thermal_limit::as_option(branch.rate_c),
            output,
        );
        if let Some(current) = branch.current_ratings {
            write_loading_limits(
                "currentLimits",
                (current.c_rating_a != 0.0).then_some(current.c_rating_a),
                (current.c_rating_b != 0.0).then_some(current.c_rating_b),
                (current.c_rating_c != 0.0).then_some(current.c_rating_c),
                output,
            );
        }
        output.push_str(&format!("      </iidm:operationalLimitsGroup{side}>\n"));
        if side == 1 {
            for (index, rating) in branch
                .rating_sets
                .iter()
                .filter(|rating| !rating.rate_mva.is_infinite())
                .enumerate()
            {
                output.push_str(&format!(
                    "      <iidm:operationalLimitsGroup{side} id=\"rating-set-{}\">\n        <iidm:apparentPowerLimits permanentLimit=\"{}\" permanentLimitName=\"{}\"/>\n      </iidm:operationalLimitsGroup{side}>\n",
                    index + 1,
                    number(rating.rate_mva),
                    xml(&rating.name),
                ));
            }
        }
    }
}

fn write_exact_operational_limit_groups(
    index: &XiidmWriteIndex<'_>,
    equipment: &ComponentId,
    output: &mut String,
    diagnostics: &mut Diagnostics,
) {
    for group in index
        .operational_limits
        .get(equipment)
        .into_iter()
        .flatten()
    {
        output.push_str(&format!(
            "      <iidm:operationalLimitsGroup{} id=\"{}\">\n",
            group.terminal,
            xml(&group.id)
        ));
        write_properties(&group.properties, 8, output);
        if let Some(limits) = &group.active_power_limits {
            write_exact_loading_limits("activePowerLimits", limits, output, diagnostics);
        }
        if let Some(limits) = &group.apparent_power_limits {
            write_exact_loading_limits("apparentPowerLimits", limits, output, diagnostics);
        }
        if let Some(limits) = &group.current_limits {
            write_exact_loading_limits("currentLimits", limits, output, diagnostics);
        }
        output.push_str(&format!(
            "      </iidm:operationalLimitsGroup{}>\n",
            group.terminal
        ));
    }
}

fn write_boundary_operational_limit_groups(
    index: &XiidmWriteIndex<'_>,
    equipment: &ComponentId,
    output: &mut String,
    diagnostics: &mut Diagnostics,
) {
    for group in index
        .operational_limits
        .get(equipment)
        .into_iter()
        .flatten()
        .filter(|group| group.terminal == 1)
    {
        output.push_str(&format!(
            "        <iidm:operationalLimitsGroup id=\"{}\">\n",
            xml(&group.id)
        ));
        write_properties(&group.properties, 10, output);
        if let Some(limits) = &group.active_power_limits {
            write_boundary_loading_limits("activePowerLimits", limits, output, diagnostics);
        }
        if let Some(limits) = &group.apparent_power_limits {
            write_boundary_loading_limits("apparentPowerLimits", limits, output, diagnostics);
        }
        if let Some(limits) = &group.current_limits {
            write_boundary_loading_limits("currentLimits", limits, output, diagnostics);
        }
        output.push_str("        </iidm:operationalLimitsGroup>\n");
    }
}

fn write_boundary_loading_limits(
    element: &str,
    limits: &LoadingLimits,
    output: &mut String,
    diagnostics: &mut Diagnostics,
) {
    output.push_str(&format!(
        "          <iidm:{element}{}{}>\n",
        optional_text_attribute("permanentLimitName", limits.permanent_limit_name.as_deref()),
        optional_number_attribute("permanentLimit", limits.permanent_limit),
    ));
    for limit in &limits.temporary_limits {
        let duration = if limit.acceptable_duration_seconds == i32::MAX as u64 {
            String::new()
        } else if i32::try_from(limit.acceptable_duration_seconds).is_ok() {
            format!(
                " acceptableDuration=\"{}\"",
                limit.acceptable_duration_seconds
            )
        } else {
            diagnostics.push(
                &codes::EMIT_XIIDM.field_dropped,
                format!(
                    "temporary limit `{}` duration exceeds the XIIDM xs:int range",
                    limit.name
                ),
            );
            String::new()
        };
        let value = if limit.value.to_bits() == f64::MAX.to_bits() {
            String::new()
        } else {
            format!(" value=\"{}\"", number(limit.value))
        };
        let fictitious = if limit.fictitious {
            " fictitious=\"true\""
        } else {
            ""
        };
        output.push_str(&format!(
            "            <iidm:temporaryLimit name=\"{}\"{duration}{value}{fictitious}/>\n",
            xml(&limit.name)
        ));
    }
    output.push_str(&format!("          </iidm:{element}>\n"));
}

fn write_exact_loading_limits(
    element: &str,
    limits: &LoadingLimits,
    output: &mut String,
    diagnostics: &mut Diagnostics,
) {
    output.push_str(&format!(
        "        <iidm:{element}{}{}>\n",
        optional_text_attribute("permanentLimitName", limits.permanent_limit_name.as_deref()),
        optional_number_attribute("permanentLimit", limits.permanent_limit),
    ));
    for limit in &limits.temporary_limits {
        let duration = if limit.acceptable_duration_seconds == i32::MAX as u64 {
            String::new()
        } else if i32::try_from(limit.acceptable_duration_seconds).is_ok() {
            format!(
                " acceptableDuration=\"{}\"",
                limit.acceptable_duration_seconds
            )
        } else {
            diagnostics.push(
                &codes::EMIT_XIIDM.field_dropped,
                format!(
                    "temporary limit `{}` duration exceeds the XIIDM xs:int range",
                    limit.name
                ),
            );
            String::new()
        };
        let value = if limit.value.to_bits() == f64::MAX.to_bits() {
            String::new()
        } else {
            format!(" value=\"{}\"", number(limit.value))
        };
        let fictitious = if limit.fictitious {
            " fictitious=\"true\""
        } else {
            ""
        };
        output.push_str(&format!(
            "          <iidm:temporaryLimit name=\"{}\"{duration}{value}{fictitious}/>\n",
            xml(&limit.name)
        ));
    }
    output.push_str(&format!("        </iidm:{element}>\n"));
}

fn write_loading_limits(
    element: &str,
    permanent: Option<f64>,
    long_term: Option<f64>,
    short_term: Option<f64>,
    output: &mut String,
) {
    if permanent.is_none() && long_term.is_none() && short_term.is_none() {
        return;
    }
    output.push_str(&format!(
        "        <iidm:{element}{}>\n",
        permanent.map_or_else(String::new, |value| format!(
            " permanentLimit=\"{}\"",
            number(value)
        )),
    ));
    if let Some(long_term) = long_term {
        output.push_str(&format!(
            "          <iidm:temporaryLimit name=\"rate_b\" acceptableDuration=\"1200\" value=\"{}\"/>\n",
            number(long_term)
        ));
    }
    if let Some(short_term) = short_term {
        output.push_str(&format!(
            "          <iidm:temporaryLimit name=\"rate_c\" acceptableDuration=\"60\" value=\"{}\"/>\n",
            number(short_term)
        ));
    }
    output.push_str(&format!("        </iidm:{element}>\n"));
}

/// `control_written` is true when a tap changer states the branch's control.
fn warn_branch_fields(
    id: &str,
    branch: &Branch,
    control_written: bool,
    diagnostics: &mut Diagnostics,
) {
    if branch.has_angle_limits() {
        diagnostics.push(
            &codes::EMIT_XIIDM.field_dropped,
            format!("branch `{id}` angle bounds have no XIIDM branch attribute"),
        );
    }
    if let Some(control) = branch.control.as_ref().filter(|_| !control_written) {
        diagnostics.push(
            &codes::EMIT_XIIDM.field_dropped,
            format!(
                "transformer `{id}` {} data has no XIIDM transformer field",
                transformer_control_mode_name(control.mode),
            ),
        );
    }
}

fn transformer_control_mode_name(mode: TransformerControlMode) -> &'static str {
    match mode {
        TransformerControlMode::Fixed => "fixed tap control",
        TransformerControlMode::Voltage => "voltage control",
        TransformerControlMode::ReactiveFlow => "reactive power flow control",
        TransformerControlMode::ActiveFlow => "active power flow control",
        TransformerControlMode::DcLineQuantity => "DC line quantity control",
        TransformerControlMode::AsymmetricActiveFlow => "asymmetric active power flow control",
    }
}

/// Whether the equipment terminal is written with a `bus`, `connectableBus`,
/// or `node`, which XIIDM requires of every terminal. The condition matches
/// the attributes [`terminal_attributes`] writes.
fn terminal_connects(index: &XiidmWriteIndex<'_>, equipment: &ComponentId, side: u8) -> bool {
    index.terminal(equipment, side).is_some_and(|terminal| {
        terminal
            .node
            .as_ref()
            .is_some_and(|node| index.node_number(node).is_some())
            || terminal.connectable_bus.is_some()
            || (terminal.bus.is_some() && terminal.connected)
    })
}

/// Report equipment the writer leaves out because one of its terminals has
/// no place in the hierarchy. Returns `true` when every side connects.
fn equipment_terminals_connect(
    index: &XiidmWriteIndex<'_>,
    equipment: &ComponentId,
    sides: u8,
    diagnostics: &mut Diagnostics,
) -> bool {
    let unplaced = (1..=sides)
        .filter(|side| !terminal_connects(index, equipment, *side))
        .map(|side| side.to_string())
        .collect::<Vec<_>>();
    if unplaced.is_empty() {
        // This guard is called by the equipment writers after containment
        // filtering. Only records that reach their writer may be referenced.
        if let Some(emitted) = index.extension_targets.get(equipment) {
            emitted.set(true);
        }
        return true;
    }
    diagnostics.push(
        &codes::EMIT_XIIDM.record_dropped,
        format!(
            "`{equipment}` has no bus or node in the XIIDM hierarchy for terminal(s) {}; the equipment was not written",
            unplaced.join(", "),
        ),
    );
    false
}

fn terminal_attributes(
    index: &XiidmWriteIndex<'_>,
    equipment: &ComponentId,
    side: u8,
    branch: bool,
    _in_service: bool,
) -> String {
    let Some(terminal) = index.terminal(equipment, side) else {
        return String::new();
    };
    let suffix = if branch {
        side.to_string()
    } else {
        String::new()
    };
    let power = format!(
        "{}{}",
        optional_number_attribute(&format!("p{suffix}"), terminal.active_power_mw),
        optional_number_attribute(&format!("q{suffix}"), terminal.reactive_power_mvar),
    );
    if let Some(node) = terminal
        .node
        .as_ref()
        .and_then(|node| index.node_number(node))
    {
        let voltage_level = if branch {
            format!(
                " voltageLevelId{suffix}=\"{}\"",
                xml(terminal.voltage_level.local_id())
            )
        } else {
            String::new()
        };
        return format!(" node{suffix}=\"{node}\"{voltage_level}{power}");
    }
    let connected = terminal
        .bus
        .as_ref()
        .map(ComponentId::local_id)
        .filter(|_| terminal.connected);
    let connectable = terminal
        .connectable_bus
        .as_ref()
        .map(ComponentId::local_id)
        .or(connected);
    let mut attrs = String::new();
    if let Some(connected) = connected {
        attrs.push_str(&format!(" bus{suffix}=\"{}\"", xml(connected)));
    }
    if let Some(connectable) = connectable {
        attrs.push_str(&format!(" connectableBus{suffix}=\"{}\"", xml(connectable)));
    }
    if branch {
        attrs.push_str(&format!(
            " voltageLevelId{suffix}=\"{}\"",
            xml(terminal.voltage_level.local_id())
        ));
    }
    attrs.push_str(&power);
    attrs
}

#[cfg(test)]
fn component_metadata<'a>(
    detailed: &'a DetailedConnectivity,
    component: &ComponentId,
) -> Option<&'a ComponentMetadata> {
    detailed
        .component_metadata
        .iter()
        .find(|metadata| metadata.component == *component)
}

fn identifiable_attributes(metadata: Option<&ComponentMetadata>) -> String {
    let Some(metadata) = metadata else {
        return String::new();
    };
    let mut attributes = optional_text_attribute("name", metadata.name.as_deref());
    if metadata.fictitious {
        attributes.push_str(" fictitious=\"true\"");
    }
    attributes
}

fn identifiable_attributes_with_name(
    metadata: Option<&ComponentMetadata>,
    typed_name: Option<&str>,
) -> String {
    if metadata
        .and_then(|metadata| metadata.name.as_deref())
        .is_some()
    {
        return identifiable_attributes(metadata);
    }
    let mut attributes = optional_text_attribute("name", typed_name);
    if metadata.is_some_and(|metadata| metadata.fictitious) {
        attributes.push_str(" fictitious=\"true\"");
    }
    attributes
}

fn has_identifiable_children(metadata: Option<&ComponentMetadata>) -> bool {
    metadata.is_some_and(|value| {
        !value.aliases.is_empty()
            || !value.external_identifiers.is_empty()
            || !value.properties.is_empty()
    })
}

fn write_identifiable_children(metadata: Option<&ComponentMetadata>, output: &mut String) {
    write_identifiable_children_at(metadata, 6, output);
}

fn write_identifiable_children_at(
    metadata: Option<&ComponentMetadata>,
    indentation: usize,
    output: &mut String,
) {
    let Some(metadata) = metadata else {
        return;
    };
    let indentation = " ".repeat(indentation);
    for alias in &metadata.aliases {
        output.push_str(&format!(
            "{indentation}<iidm:alias{}>{}</iidm:alias>\n",
            optional_text_attribute("type", alias.alias_type.as_deref()),
            xml(&alias.value)
        ));
    }
    for identifier in &metadata.external_identifiers {
        output.push_str(&format!(
            "{indentation}<iidm:alias{}>{}</iidm:alias>\n",
            optional_text_attribute("type", identifier.authority.as_deref()),
            xml(&identifier.value)
        ));
    }
    for (name, value) in &metadata.properties {
        output.push_str(&format!(
            "{indentation}<iidm:property name=\"{}\" value=\"{}\"/>\n",
            xml(name),
            xml(value)
        ));
    }
}

fn optional_text_attribute(name: &str, value: Option<&str>) -> String {
    value.map_or_else(String::new, |value| format!(" {name}=\"{}\"", xml(value)))
}

fn optional_number_attribute(name: &str, value: Option<f64>) -> String {
    value.map_or_else(String::new, |value| {
        format!(" {name}=\"{}\"", number(value))
    })
}

fn write_terminal_reference(
    element: &str,
    reference: &TerminalReference,
    indentation: usize,
) -> String {
    let side = match reference.terminal {
        1 => String::new(),
        2 => " side=\"TWO\"".to_owned(),
        3 => " side=\"THREE\"".to_owned(),
        other => format!(" side=\"{other}\""),
    };
    format!(
        "{}<iidm:{element} id=\"{}\"{side}/>\n",
        " ".repeat(indentation),
        xml(reference.equipment.local_id()),
    )
}

fn switch_kind(kind: SwitchKind) -> &'static str {
    match kind {
        SwitchKind::Breaker => "BREAKER",
        SwitchKind::Disconnector => "DISCONNECTOR",
        SwitchKind::LoadBreakSwitch => "LOAD_BREAK_SWITCH",
    }
}

fn safe_ratio(value: f64, total: f64) -> f64 {
    if total == 0.0 { 0.0 } else { value / total }
}

fn branch_solution_attributes(
    index: &XiidmWriteIndex<'_>,
    equipment: &ComponentId,
    solution: Option<BranchSolution>,
) -> String {
    if index.terminal_solution.contains(equipment) {
        return String::new();
    }
    solution.map_or_else(String::new, |value| {
        format!(
            " p1=\"{}\" q1=\"{}\" p2=\"{}\" q2=\"{}\"",
            number(value.pf),
            number(value.qf),
            number(value.pt),
            number(value.qt)
        )
    })
}

fn injection_solution_attributes(
    index: &XiidmWriteIndex<'_>,
    equipment: &ComponentId,
    active_power_mw: f64,
    reactive_power_mvar: f64,
) -> String {
    if index.terminal_solution.contains(equipment) {
        String::new()
    } else {
        format!(
            " p=\"{}\" q=\"{}\"",
            number(active_power_mw),
            number(reactive_power_mvar),
        )
    }
}

/// The shortest decimal that reads back to exactly `value`, without an
/// exponent, so a value survives emission and a second read unchanged.
fn number(value: f64) -> String {
    if value == 0.0 {
        "0".to_owned()
    } else {
        value.to_string()
    }
}

fn xml(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;

    fn assert_f64_close(actual: f64, expected: f64) {
        let tolerance = f64::EPSILON * expected.abs().max(1.0);
        assert!(
            (actual - expected).abs() <= tolerance,
            "expected {expected}, got {actual}"
        );
    }

    const BUS_BREAKER: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<iidm:network xmlns:iidm="http://www.powsybl.org/schema/iidm/1_17" id="case" caseDate="2025-01-01T00:00:00Z" forecastDistance="0" sourceFormat="test" minimumValidationLevel="STEADY_STATE_HYPOTHESIS">
  <iidm:substation id="S" country="US" tso="MISO" geographicalTags="east">
    <iidm:voltageLevel id="VL1" nominalV="230" lowVoltageLimit="207" highVoltageLimit="253" topologyKind="BUS_BREAKER">
      <iidm:busBreakerTopology><iidm:bus id="B1" v="230" angle="0"/></iidm:busBreakerTopology>
      <iidm:generator id="G1" energySource="OTHER" minP="0" maxP="200" voltageRegulatorOn="true" targetP="100" targetQ="10" targetV="230" bus="B1" connectableBus="B1">
        <iidm:minMaxReactiveLimits minQ="-50" maxQ="50"/>
      </iidm:generator>
    </iidm:voltageLevel>
    <iidm:voltageLevel id="VL2" nominalV="230" topologyKind="BUS_BREAKER">
      <iidm:busBreakerTopology><iidm:bus id="B2" v="225" angle="-2"/></iidm:busBreakerTopology>
      <iidm:load id="L1" loadType="UNDEFINED" p0="90" q0="30" bus="B2" connectableBus="B2"/>
    </iidm:voltageLevel>
  </iidm:substation>
  <iidm:line id="LINE" r="2" x="20" g1="0" b1="0.0001" g2="0" b2="0.0001" bus1="B1" connectableBus1="B1" voltageLevelId1="VL1" bus2="B2" connectableBus2="B2" voltageLevelId2="VL2"/>
</iidm:network>"#;

    const REMOTE_GENERATOR_VOLTAGE_CONTROL: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<iidm:network xmlns:iidm="http://www.powsybl.org/schema/iidm/1_17" id="remote-generator-control" caseDate="2026-01-01T00:00:00Z" forecastDistance="0" sourceFormat="test" minimumValidationLevel="STEADY_STATE_HYPOTHESIS">
  <iidm:substation id="S">
    <iidm:voltageLevel id="VL1" nominalV="230" topologyKind="BUS_BREAKER">
      <iidm:busBreakerTopology><iidm:bus id="B1"/></iidm:busBreakerTopology>
      <iidm:generator id="G" energySource="OTHER" minP="0" maxP="200" voltageRegulatorOn="false" targetP="100" targetQ="10" targetV="119.6" bus="B1" connectableBus="B1">
        <iidm:regulatingTerminal id="L"/>
        <iidm:minMaxReactiveLimits minQ="-50" maxQ="50"/>
      </iidm:generator>
    </iidm:voltageLevel>
    <iidm:voltageLevel id="VL2" nominalV="115" topologyKind="BUS_BREAKER">
      <iidm:busBreakerTopology><iidm:bus id="B2"/></iidm:busBreakerTopology>
      <iidm:load id="L" loadType="UNDEFINED" p0="90" q0="30" bus="B2" connectableBus="B2"/>
    </iidm:voltageLevel>
  </iidm:substation>
</iidm:network>"#;

    // Reduced from PowSybl's MPL-2.0
    // `V1_17/activePowerControlRoundTripRef.xml` fixture.
    const POWSYBL_ACTIVE_POWER_CONTROL: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<iidm:network xmlns:iidm="http://www.powsybl.org/schema/iidm/1_17" xmlns:apc="http://www.powsybl.org/schema/iidm/ext/active_power_control/1_1" id="active-power-control" caseDate="2017-06-25T17:43:00.000+01:00" forecastDistance="0" sourceFormat="test" minimumValidationLevel="STEADY_STATE_HYPOTHESIS">
  <iidm:substation id="P1" country="FR" tso="R" geographicalTags="A">
    <iidm:voltageLevel id="VL" nominalV="400" topologyKind="BUS_BREAKER">
      <iidm:busBreakerTopology><iidm:bus id="B"/></iidm:busBreakerTopology>
      <iidm:generator id="GEN" energySource="OTHER" minP="-200" maxP="900" voltageRegulatorOn="true" targetP="607" targetV="400" targetQ="301" bus="B" connectableBus="B">
        <iidm:minMaxReactiveLimits minQ="-400" maxQ="400"/>
      </iidm:generator>
      <iidm:battery id="BAT" targetP="100" targetQ="20" minP="-200" maxP="200" bus="B" connectableBus="B">
        <iidm:minMaxReactiveLimits minQ="-50" maxQ="50"/>
      </iidm:battery>
    </iidm:voltageLevel>
  </iidm:substation>
  <iidm:extension id="GEN"><apc:activePowerControl participate="false" droop="3" participationFactor="1"/></iidm:extension>
  <iidm:extension id="BAT"><apc:activePowerControl participate="true" droop="4" participationFactor="1.2"/></iidm:extension>
</iidm:network>"#;

    const NODE_BREAKER: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<iidm:network xmlns:iidm="http://www.powsybl.org/schema/iidm/1_17" id="nodes" caseDate="2025-01-01T00:00:00Z" forecastDistance="0" sourceFormat="test" minimumValidationLevel="STEADY_STATE_HYPOTHESIS">
  <iidm:substation id="S">
    <iidm:voltageLevel id="VL" nominalV="110" topologyKind="NODE_BREAKER">
      <iidm:nodeBreakerTopology>
        <iidm:bus v="110" angle="0" nodes="0,1,2"/>
        <iidm:busbarSection id="BBS" node="2"/>
        <iidm:switch id="BR" kind="BREAKER" open="false" node1="1" node2="2"/>
        <iidm:internalConnection node1="0" node2="1"/>
      </iidm:nodeBreakerTopology>
      <iidm:generator id="G" energySource="OTHER" minP="0" maxP="10" voltageRegulatorOn="true" targetP="5" node="0">
        <iidm:minMaxReactiveLimits minQ="-2" maxQ="2"/>
      </iidm:generator>
    </iidm:voltageLevel>
  </iidm:substation>
</iidm:network>"#;

    #[test]
    fn xiidm_projection_refuses_connectivity_loss_and_reports_cgmes_only_records() {
        let empty_terminal = DcTerminal {
            component: None,
            sequence_number: None,
            dc_node: None,
            dc_topological_node: None,
            polarity: None,
            connected: None,
            active_power_mw: None,
            current_a: None,
        };
        let mut connectivity = DetailedConnectivity::default();
        connectivity.dc_busbars.push(crate::network::DcBusbar {
            component: component_id("dc_busbar", "B").unwrap(),
            equipment_container: None,
            dc_terminal: empty_terminal,
            rated_dc_voltage_kv: Some(320.0),
        });
        let error = diagnose_xiidm_projection(&connectivity, &mut Diagnostics::new()).unwrap_err();
        assert!(error.to_string().contains("DC busbar"));
        assert!(error.to_string().contains("without changing connectivity"));

        let mut connectivity = DetailedConnectivity::default();
        connectivity
            .dc_converter_units
            .push(crate::network::DcConverterUnit {
                component: component_id("dc_converter_unit", "U").unwrap(),
                substation: None,
                operation_mode: crate::network::DcConverterOperatingMode::Bipolar,
            });
        connectivity
            .dc_topological_nodes
            .push(crate::network::DcTopologicalNode {
                component: component_id("dc_topological_node", "TN").unwrap(),
                dc_converter_unit: Some(component_id("dc_converter_unit", "U").unwrap()),
            });
        let mut diagnostics = Diagnostics::new();
        diagnose_xiidm_projection(&connectivity, &mut diagnostics).unwrap();
        let messages = diagnostics
            .records()
            .iter()
            .filter(|diagnostic| diagnostic.code() == codes::EMIT_XIIDM.field_dropped.code)
            .map(powerio_core::Diagnostic::message)
            .collect::<Vec<_>>();
        assert_eq!(messages.len(), 2);
        assert!(
            messages
                .iter()
                .any(|message| message.contains("DC converter unit"))
        );
        assert!(
            messages
                .iter()
                .any(|message| message.contains("DC topological node"))
        );
    }

    #[test]
    fn xiidm_projection_reports_source_identities_and_metadata_it_cannot_retain() {
        let voltage_level = component_id("voltage_level", "VL").unwrap();
        let terminal = component_id("terminal", "terminal-mrid").unwrap();
        let connectivity_node = component_id("connectivity_node", "node-mrid").unwrap();
        let transformer = component_id("branch", "T").unwrap();
        let load = component_id("load", "L").unwrap();
        let mut connectivity = DetailedConnectivity::default();
        connectivity.terminals.push(Terminal {
            component: Some(terminal),
            equipment: load.clone(),
            terminal: 1,
            voltage_level: voltage_level.clone(),
            bus: None,
            connectable_bus: None,
            node: Some(connectivity_node.clone()),
            connected: false,
            active_power_mw: None,
            reactive_power_mvar: None,
        });
        connectivity.connectivity_nodes.push(ConnectivityNode {
            component: connectivity_node,
            voltage_level: voltage_level.clone(),
            node_number: Some(7),
            calculated_bus: None,
        });
        connectivity.tap_changers.push(NetworkTapChanger {
            component: Some(component_id("tap_changer", "tap-mrid").unwrap()),
            transformer,
            winding: 1,
            kind: TapChangerKind::Ratio,
            tap_position: Some(1),
            solved_tap_position: None,
            low_tap_position: 0,
            neutral_tap_position: None,
            normal_tap_position: Some(2),
            voltage_step_increment_percent: Some(1.25),
            load_tap_changing_capabilities: true,
            regulating: false,
            regulation_mode: None,
            regulation_value: None,
            target_deadband: None,
            regulation_terminal: None,
            steps: Vec::new(),
        });
        connectivity.component_metadata.push(ComponentMetadata {
            component: load,
            name: None,
            equipment_container: Some(voltage_level),
            aliases: Vec::new(),
            external_identifiers: vec![crate::network::ExternalIdentifier {
                value: "external-1".into(),
                authority: Some("authority".into()),
            }],
            properties: BTreeMap::new(),
            fictitious: false,
        });

        let mut diagnostics = Diagnostics::new();
        diagnose_xiidm_projection(&connectivity, &mut diagnostics).unwrap();
        let messages = diagnostics.lines().join("\n");
        assert!(messages.contains("`terminal/terminal-mrid` on `load/L` terminal 1"));
        assert!(messages.contains("terminal identit(ies) have no XIIDM 1.17 representation"));
        assert!(messages.contains("`connectivity_node/node-mrid`"));
        assert!(
            messages
                .contains("connectivity node identit(ies) are emitted as XIIDM local node numbers")
        );
        assert!(messages.contains("tap changer identity"));
        assert!(messages.contains("neutral tap position distinct from low tap position"));
        assert!(messages.contains("normal tap position distinct from assigned tap position"));
        assert!(messages.contains("voltage step increment"));
        assert!(messages.contains("state external identifiers, emitted as XIIDM aliases"));
        assert!(messages.contains("`load/L` in `voltage_level/VL`"));

        let mut native = DetailedConnectivity::default();
        native.connectivity_nodes.push(ConnectivityNode {
            component: node_component_id("VL", 7).unwrap(),
            voltage_level: component_id("voltage_level", "VL").unwrap(),
            node_number: Some(7),
            calculated_bus: None,
        });
        let mut diagnostics = Diagnostics::new();
        diagnose_xiidm_projection(&native, &mut diagnostics).unwrap();
        assert!(diagnostics.is_empty());
    }

    const EQUIPMENT_COVERAGE: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<iidm:network xmlns:iidm="http://www.powsybl.org/schema/iidm/1_17" id="equipment" caseDate="2026-01-01T00:00:00Z" forecastDistance="0" sourceFormat="test" minimumValidationLevel="STEADY_STATE_HYPOTHESIS">
  <iidm:substation id="S">
    <iidm:voltageLevel id="VL1" nominalV="132" topologyKind="BUS_BREAKER">
      <iidm:busBreakerTopology><iidm:bus id="B1" v="132" angle="0"/></iidm:busBreakerTopology>
      <iidm:generator id="G" energySource="OTHER" minP="0" maxP="200" voltageRegulatorOn="true" targetP="50" targetV="132" bus="B1" connectableBus="B1"><iidm:minMaxReactiveLimits minQ="-100" maxQ="100"/></iidm:generator>
      <iidm:vscConverterStation id="C1" lossFactor="1" voltageRegulatorOn="true" voltageSetpoint="132" bus="B1" connectableBus="B1" q="5"><iidm:minMaxReactiveLimits minQ="-20" maxQ="20"/></iidm:vscConverterStation>
    </iidm:voltageLevel>
    <iidm:voltageLevel id="VL2" nominalV="33" topologyKind="BUS_BREAKER">
      <iidm:busBreakerTopology><iidm:bus id="B2" v="33" angle="-1"/></iidm:busBreakerTopology>
      <iidm:vscConverterStation id="C2" lossFactor="1" voltageRegulatorOn="false" reactivePowerSetpoint="3" bus="B2" connectableBus="B2"><iidm:minMaxReactiveLimits minQ="-10" maxQ="10"/></iidm:vscConverterStation>
    </iidm:voltageLevel>
    <iidm:voltageLevel id="VL3" nominalV="11" topologyKind="BUS_BREAKER">
      <iidm:busBreakerTopology><iidm:bus id="B3" v="11" angle="-2"/></iidm:busBreakerTopology>
    </iidm:voltageLevel>
    <iidm:threeWindingsTransformer id="T3" ratedU0="132" ratedU1="132" ratedU2="33" ratedU3="11" r1="17.424" x1="34.848" r2="1.7424" x2="3.4848" r3="0.8712" x3="1.7424" bus1="B1" connectableBus1="B1" voltageLevelId1="VL1" bus2="B2" connectableBus2="B2" voltageLevelId2="VL2" bus3="B3" connectableBus3="B3" voltageLevelId3="VL3" selectedOperationalLimitsGroupIds1="normal">
      <iidm:ratioTapChanger2 tapPosition="0" lowTapPosition="0" loadTapChangingCapabilities="false"><iidm:property name="tap-kind" value="ratio"/><iidm:step rho="1.05"><iidm:property name="step-label" value="nominal"/></iidm:step></iidm:ratioTapChanger2>
      <iidm:operationalLimitsGroup1 id="normal"><iidm:apparentPowerLimits permanentLimit="90"><iidm:temporaryLimit name="emergency" acceptableDuration="600" value="100"/></iidm:apparentPowerLimits></iidm:operationalLimitsGroup1>
    </iidm:threeWindingsTransformer>
  </iidm:substation>
  <iidm:line id="L" r="1" x="10" bus1="B1" connectableBus1="B1" voltageLevelId1="VL1" bus2="B2" connectableBus2="B2" voltageLevelId2="VL2" selectedOperationalLimitsGroupIds1="normal" selectedOperationalLimitsGroupIds2="normal">
    <iidm:operationalLimitsGroup1 id="normal"><iidm:apparentPowerLimits permanentLimit="120"><iidm:property name="limit-set" value="seasonal"/><iidm:temporaryLimit name="long" acceptableDuration="1200" value="140"><iidm:property name="cause" value="contingency"/></iidm:temporaryLimit><iidm:temporaryLimit name="short" acceptableDuration="60" value="160"/></iidm:apparentPowerLimits><iidm:currentLimits permanentLimit="500"/></iidm:operationalLimitsGroup1>
    <iidm:operationalLimitsGroup1 id="seasonal"><iidm:apparentPowerLimits permanentLimit="100" permanentLimitName="summer"/></iidm:operationalLimitsGroup1>
    <iidm:operationalLimitsGroup2 id="normal"><iidm:apparentPowerLimits permanentLimit="110"/><iidm:currentLimits permanentLimit="450"/></iidm:operationalLimitsGroup2>
  </iidm:line>
  <iidm:hvdcLine id="DC" r="1" nominalV="320" activePowerSetpoint="100" maxP="150" convertersMode="SIDE_1_RECTIFIER_SIDE_2_INVERTER" converterStation1="C1" converterStation2="C2"/>
</iidm:network>"#;

    #[test]
    fn reads_bus_breaker_electrical_and_hierarchy_data() {
        let mut diagnostics = Diagnostics::new();
        let network = parse_xiidm_source(BUS_BREAKER, &mut diagnostics).unwrap();
        assert_eq!(network.name(), "case");
        assert!((network.base_mva() - 100.0).abs() < f64::EPSILON);
        assert_eq!(network.buses().len(), 2);
        assert_eq!(network.loads().len(), 1);
        assert_eq!(network.generators().len(), 1);
        assert_eq!(network.branches().len(), 1);
        assert_eq!(
            network.case_metadata().source_model_format.as_deref(),
            Some("test")
        );
        let detailed = network.detailed_connectivity().as_ref().unwrap();
        assert_eq!(detailed.substations.len(), 1);
        assert_eq!(detailed.voltage_levels.len(), 2);
        assert_eq!(detailed.terminals.len(), 4);
        assert!(
            diagnostics
                .records()
                .iter()
                .all(|diagnostic| !diagnostic.message().contains("system MVA base"))
        );
    }

    #[test]
    fn escaped_element_text_reads_back_and_round_trips() {
        // The writer escapes `&` in an alias; the reader takes the
        // predefined entity and a character reference back as text.
        let source = BUS_BREAKER.replacen(
            "<iidm:minMaxReactiveLimits minQ=\"-50\" maxQ=\"50\"/>\n      </iidm:generator>",
            "<iidm:minMaxReactiveLimits minQ=\"-50\" maxQ=\"50\"/>\n        <iidm:alias>A&amp;B&#60;C</iidm:alias>\n      </iidm:generator>",
            1,
        );
        assert!(source.contains("&amp;"), "the fixture edit did not apply");
        let network = parse_xiidm_source(&source, &mut Diagnostics::new()).unwrap();
        let detailed = network.detailed_connectivity().as_ref().unwrap();
        let generator = component_id("generator", "G1").unwrap();
        let aliases = &component_metadata(detailed, &generator).unwrap().aliases;
        assert!(
            aliases.iter().any(|alias| alias.value == "A&B<C"),
            "{aliases:?}"
        );
        let emission = write_xiidm(&network).unwrap();
        assert!(emission.text.contains("A&amp;B&lt;C"), "{}", emission.text);
        parse_xiidm_source(&emission.text, &mut Diagnostics::new()).unwrap();
    }

    #[test]
    fn attribute_values_are_normalized_before_they_reach_the_network() {
        // XML 1.0 attribute value normalization: literal whitespace characters
        // become spaces, and a character reference keeps its character.
        let source = BUS_BREAKER.replacen(
            "<iidm:substation id=\"S\"",
            "<iidm:substation id=\"S\" name=\"North\n\tyard&#10;east\"",
            1,
        );
        let network = parse_xiidm_source(&source, &mut Diagnostics::new()).unwrap();
        let detailed = network.detailed_connectivity().as_ref().unwrap();
        let substation = component_id("substation", "S").unwrap();
        assert_eq!(
            component_metadata(detailed, &substation)
                .unwrap()
                .name
                .as_deref(),
            Some("North  yard\neast")
        );
    }

    #[test]
    fn a_nondefault_system_base_is_reported_on_xiidm_emission() {
        let mut network = parse_xiidm_source(BUS_BREAKER, &mut Diagnostics::new()).unwrap();
        *network.base_mva_mut() = 50.0;
        let emission = write_xiidm(&network).unwrap();
        assert!(emission.diagnostics.iter().any(|diagnostic| {
            diagnostic.code() == "EMIT.XIIDM.VALUE_SUBSTITUTED"
                && diagnostic.message().contains("system base 50 MVA")
        }));

        let reparsed = parse_xiidm_source(&emission.text, &mut Diagnostics::new()).unwrap();
        let physical_ohms = |network: &BalancedNetwork| {
            let branch = &network.branches()[0];
            let from_kv = network
                .buses()
                .iter()
                .find(|bus| bus.id == branch.from)
                .unwrap()
                .base_kv;
            let to_kv = network
                .buses()
                .iter()
                .find(|bus| bus.id == branch.to)
                .unwrap()
                .base_kv;
            branch.r * from_kv * to_kv / network.base_mva()
        };
        assert_f64_close(physical_ohms(&reparsed), physical_ohms(&network));
    }

    #[test]
    fn generator_voltage_control_round_trips_with_exact_remote_terminal() {
        let network =
            parse_xiidm_source(REMOTE_GENERATOR_VOLTAGE_CONTROL, &mut Diagnostics::new()).unwrap();
        let generator = &network.generators()[0];
        assert!(!generator.voltage_regulation_on);
        assert_eq!(generator.regulated_bus, Some(BusId(2)));
        assert_eq!(
            generator.regulating_terminal,
            Some(TerminalReference {
                equipment: component_id("load", "L").unwrap(),
                terminal: 1,
            })
        );
        assert_f64_close(generator.vg, 1.04);

        let emission = write_xiidm(&network).unwrap();
        assert!(emission.text.contains("voltageRegulatorOn=\"false\""));
        assert!(emission.text.contains("targetV="));
        assert!(
            emission
                .text
                .contains("<iidm:regulatingTerminal id=\"L\"/>")
        );

        let reparsed = parse_xiidm_source(&emission.text, &mut Diagnostics::new()).unwrap();
        assert_eq!(
            reparsed.generators()[0].regulating_terminal,
            generator.regulating_terminal
        );
        assert_eq!(reparsed.generators()[0].regulated_bus, Some(BusId(2)));
        assert!(!reparsed.generators()[0].voltage_regulation_on);
        assert_f64_close(reparsed.generators()[0].vg, generator.vg);
    }

    /// #700: an IIDM battery states generation, positive into the network;
    /// PowerIO storage states withdrawal, positive when charging. A
    /// discharging battery is a negative `ps` and `qs`, and its reactive
    /// limits mirror.
    #[test]
    fn a_battery_target_is_generation_and_storage_power_is_withdrawal() {
        let source = POWSYBL_ACTIVE_POWER_CONTROL.replace(
            r#"<iidm:minMaxReactiveLimits minQ="-50" maxQ="50"/>"#,
            r#"<iidm:minMaxReactiveLimits minQ="-4" maxQ="6"/>"#,
        );
        let mut diagnostics = Diagnostics::new();
        let network = parse_xiidm_source(&source, &mut diagnostics).unwrap();
        let storage = &network.storage()[0];
        assert_f64_close(storage.ps, -100.0);
        assert_f64_close(storage.qs, -20.0);
        assert_f64_close(storage.qmin, -6.0);
        assert_f64_close(storage.qmax, 4.0);
        let written = write_xiidm(&network).unwrap().text;
        let battery = written
            .lines()
            .find(|line| line.contains("<iidm:battery "))
            .unwrap();
        assert!(battery.contains(r#"targetP="100""#), "{battery}");
        assert!(battery.contains(r#"targetQ="20""#), "{battery}");
        let reread = parse_xiidm_source(&written, &mut Diagnostics::new()).unwrap();
        assert_f64_close(reread.storage()[0].ps, -100.0);
        assert_f64_close(reread.storage()[0].qs, -20.0);
        assert_f64_close(reread.storage()[0].qmin, storage.qmin);
        assert_f64_close(reread.storage()[0].qmax, storage.qmax);
    }

    /// #700: a converter station's terminal `q` flows from the bus into the
    /// station, its `reactivePowerSetpoint` is injected into the bus, and
    /// `Hvdc::qf` and `qt` are injected into the bus.
    #[test]
    fn a_converter_terminal_q_is_the_negated_hvdc_injection() {
        let mut diagnostics = Diagnostics::new();
        let network = parse_xiidm_source(EQUIPMENT_COVERAGE, &mut diagnostics).unwrap();
        let hvdc = &network.hvdc()[0];
        assert_f64_close(hvdc.qf, -5.0);
        assert_f64_close(hvdc.qt, 3.0);
        let written = write_xiidm(&network).unwrap().text;
        let reread = parse_xiidm_source(&written, &mut Diagnostics::new()).unwrap();
        assert_f64_close(reread.hvdc()[0].qf, -5.0);
        assert_f64_close(reread.hvdc()[0].qt, 3.0);
    }

    #[test]
    fn reads_and_emits_powsybl_active_power_control_versions() {
        let mut diagnostics = Diagnostics::new();
        let network = parse_xiidm_source(POWSYBL_ACTIVE_POWER_CONTROL, &mut diagnostics).unwrap();
        assert!(
            !diagnostics
                .records()
                .iter()
                .any(|diagnostic| diagnostic.code() == "READ.XIIDM.ELEMENT_UNMAPPED")
        );
        let generator = network.generators()[0]
            .active_power_control
            .as_ref()
            .unwrap();
        assert!(!generator.participate);
        assert_eq!(generator.droop_percent, Some(3.0));
        assert_eq!(generator.participation_factor, Some(1.0));
        assert_eq!(generator.minimum_target_active_power_mw, None);
        assert_eq!(generator.maximum_target_active_power_mw, None);
        let battery = network.storage()[0].active_power_control.as_ref().unwrap();
        assert!(battery.participate);
        assert_eq!(battery.droop_percent, Some(4.0));
        assert_eq!(battery.participation_factor, Some(1.2));

        let emission = write_xiidm(&network).unwrap();
        assert!(emission.text.contains(ACTIVE_POWER_CONTROL_NAMESPACE_V1_2));
        assert!(emission.text.contains(
            "<apc:activePowerControl participate=\"false\" droop=\"3\" participationFactor=\"1\""
        ));
        let reparsed = parse_xiidm_source(&emission.text, &mut Diagnostics::new()).unwrap();
        assert_eq!(
            reparsed.generators()[0].active_power_control,
            network.generators()[0].active_power_control
        );
        assert_eq!(
            reparsed.storage()[0].active_power_control,
            network.storage()[0].active_power_control
        );

        let v1_2 = POWSYBL_ACTIVE_POWER_CONTROL
            .replace(
                ACTIVE_POWER_CONTROL_NAMESPACE_V1_1,
                ACTIVE_POWER_CONTROL_NAMESPACE_V1_2,
            )
            .replace(
                "participationFactor=\"1\"/>",
                "participationFactor=\"1\" maxTargetP=\"800\"/>",
            )
            .replace(
                "participationFactor=\"1.2\"/>",
                "participationFactor=\"1.2\" minTargetP=\"10\"/>",
            );
        let network = parse_xiidm_source(&v1_2, &mut Diagnostics::new()).unwrap();
        assert_eq!(
            network.generators()[0]
                .active_power_control
                .as_ref()
                .unwrap()
                .maximum_target_active_power_mw,
            Some(800.0)
        );
        assert_eq!(
            network.storage()[0]
                .active_power_control
                .as_ref()
                .unwrap()
                .minimum_target_active_power_mw,
            Some(10.0)
        );

        let v1_0 = POWSYBL_ACTIVE_POWER_CONTROL
            .replace(NAMESPACE, "http://www.powsybl.org/schema/iidm/1_12")
            .replace(
                ACTIVE_POWER_CONTROL_NAMESPACE_V1_1,
                ACTIVE_POWER_CONTROL_NAMESPACE_V1_0,
            )
            .replace(" participationFactor=\"1\"", "")
            .replace(" participationFactor=\"1.2\"", "");
        let network = parse_xiidm_source(&v1_0, &mut Diagnostics::new()).unwrap();
        assert_eq!(
            network.generators()[0]
                .active_power_control
                .as_ref()
                .unwrap()
                .participation_factor,
            None
        );

        let false_only = POWSYBL_ACTIVE_POWER_CONTROL
            .replace(" droop=\"3\" participationFactor=\"1\"", "")
            .replace(" droop=\"4\" participationFactor=\"1.2\"", "");
        let network = parse_xiidm_source(&false_only, &mut Diagnostics::new()).unwrap();
        let control = network.generators()[0]
            .active_power_control
            .as_ref()
            .unwrap();
        assert!(!control.participate);
        assert_eq!(control.droop_percent, None);
        assert_eq!(control.participation_factor, None);
    }

    #[test]
    fn active_power_control_uses_each_devices_signed_limits() {
        let mut net =
            parse_xiidm_source(POWSYBL_ACTIVE_POWER_CONTROL, &mut Diagnostics::new()).unwrap();
        net.generators_mut()[0]
            .active_power_control
            .as_mut()
            .unwrap()
            .maximum_target_active_power_mw = Some(900.0);
        let battery = &mut net.storage_mut()[0];
        battery.charge_rating = 80.0;
        let control = battery.active_power_control.as_mut().unwrap();
        control.minimum_target_active_power_mw = Some(-80.0);
        control.maximum_target_active_power_mw = Some(200.0);

        for restored in [
            parse_xiidm_source(&write_xiidm(&net).unwrap().text, &mut Diagnostics::new()).unwrap(),
            parse_jiidm_source(&write_jiidm(&net).unwrap().text, &mut Diagnostics::new()).unwrap(),
        ] {
            assert_eq!(
                restored.generators()[0].active_power_control,
                net.generators()[0].active_power_control
            );
            assert_eq!(
                restored.storage()[0].active_power_control,
                net.storage()[0].active_power_control
            );
        }
        for (min, max) in [(-81.0, 200.0), (-80.0, 201.0)] {
            let control = net.storage_mut()[0].active_power_control.as_mut().unwrap();
            control.minimum_target_active_power_mw = Some(min);
            control.maximum_target_active_power_mw = Some(max);
            for err in [
                write_xiidm(&net).unwrap_err(),
                write_jiidm(&net).unwrap_err(),
            ] {
                assert!(err.to_string().contains("on `BAT`"), "{err}");
            }
        }
    }

    #[test]
    fn rejects_invalid_active_power_control_values() {
        for invalid in [
            POWSYBL_ACTIVE_POWER_CONTROL
                .replace("participationFactor=\"1\"", "participationFactor=\"-1\""),
            POWSYBL_ACTIVE_POWER_CONTROL.replace("droop=\"3\"", "droop=\"NaN\""),
            POWSYBL_ACTIVE_POWER_CONTROL
                .replace(
                    ACTIVE_POWER_CONTROL_NAMESPACE_V1_1,
                    ACTIVE_POWER_CONTROL_NAMESPACE_V1_2,
                )
                .replace(
                    "participationFactor=\"1\"/>",
                    "participationFactor=\"1\" minTargetP=\"-201\"/>",
                ),
            POWSYBL_ACTIVE_POWER_CONTROL
                .replace(
                    ACTIVE_POWER_CONTROL_NAMESPACE_V1_1,
                    ACTIVE_POWER_CONTROL_NAMESPACE_V1_2,
                )
                .replace(
                    "participationFactor=\"1\"/>",
                    "participationFactor=\"1\" minTargetP=\"100\" maxTargetP=\"50\"/>",
                ),
        ] {
            assert!(parse_xiidm_source(&invalid, &mut Diagnostics::new()).is_err());
        }

        let mut network =
            parse_xiidm_source(POWSYBL_ACTIVE_POWER_CONTROL, &mut Diagnostics::new()).unwrap();
        network.generators_mut()[0]
            .active_power_control
            .as_mut()
            .unwrap()
            .participation_factor = Some(-1.0);
        assert!(write_xiidm(&network).is_err());
    }

    #[test]
    fn reads_node_breaker_connectivity_without_flattening_it_away() {
        let mut diagnostics = Diagnostics::new();
        let network = parse_xiidm_source(NODE_BREAKER, &mut diagnostics).unwrap();
        assert_eq!(network.buses().len(), 1);
        let detailed = network.detailed_connectivity().as_ref().unwrap();
        assert_eq!(detailed.connectivity_nodes.len(), 3);
        assert_eq!(detailed.busbar_sections.len(), 1);
        assert_eq!(detailed.switches.len(), 1);
        assert_eq!(detailed.internal_connections.len(), 1);
        assert!(
            detailed
                .connectivity_nodes
                .iter()
                .all(|node| node.calculated_bus == Some(BusId::new(1)))
        );
        assert!(detailed.terminals.iter().any(|terminal| {
            terminal.equipment == component_id("busbar_section", "BBS").unwrap()
                && terminal.terminal == 1
                && terminal.node == Some(component_id("connectivity_node", "VL/2").unwrap())
        }));
    }

    #[test]
    fn tap_changer_can_regulate_a_busbar_section_terminal() {
        let source = NODE_BREAKER
            .replace(
                "<iidm:bus v=\"110\" angle=\"0\" nodes=\"0,1,2\"/>",
                "<iidm:bus v=\"110\" angle=\"0\" nodes=\"0,1\"/><iidm:bus v=\"110\" angle=\"0\" nodes=\"2\"/>",
            )
            .replace("open=\"false\"", "open=\"true\"")
            .replace(
                "    </iidm:voltageLevel>\n  </iidm:substation>",
                r#"    </iidm:voltageLevel>
    <iidm:twoWindingsTransformer id="T" r="1" x="10" g="0" b="0" ratedU1="110" ratedU2="110" voltageLevelId1="VL" node1="0" voltageLevelId2="VL" node2="2">
      <iidm:ratioTapChanger regulating="true" tapPosition="0" lowTapPosition="0" loadTapChangingCapabilities="true" regulationMode="VOLTAGE" regulationValue="110">
        <iidm:terminalRef id="BBS"/>
        <iidm:step rho="1" r="0" x="0" g="0" b="0"/>
      </iidm:ratioTapChanger>
    </iidm:twoWindingsTransformer>
  </iidm:substation>"#,
            );
        let network = parse_xiidm_source(&source, &mut Diagnostics::new()).unwrap();
        let detailed = network.detailed_connectivity().as_ref().unwrap();
        let tap = detailed
            .tap_changers
            .iter()
            .find(|tap| tap.transformer.local_id() == "T")
            .unwrap();
        assert_eq!(
            tap.regulation_terminal,
            Some(TerminalReference {
                equipment: component_id("busbar_section", "BBS").unwrap(),
                terminal: 1,
            })
        );

        let emission = write_xiidm(&network).unwrap();
        assert!(emission.text.contains("<iidm:terminalRef id=\"BBS\"/>"));
        parse_xiidm_source(&emission.text, &mut Diagnostics::new()).unwrap();
    }

    #[test]
    fn valid_xiidm_preserves_an_omitted_generator_target_q() {
        let source = BUS_BREAKER
            .replace(NAMESPACE, "http://www.powsybl.org/schema/iidm/1_12")
            .replace(" targetQ=\"10\"", "");
        let network = parse_xiidm_source(&source, &mut Diagnostics::new()).unwrap();
        let component = component_id("generator", "G1").unwrap();
        assert_f64_close(network.generators()[0].qg, 0.0);
        assert!(
            network
                .detailed_connectivity()
                .as_deref()
                .unwrap()
                .omitted_fields
                .contains(&OmittedField {
                    component: component.clone(),
                    field: OmittedFieldName::ReactivePower,
                })
        );
        assert!(
            network
                .detailed_connectivity()
                .as_deref()
                .unwrap()
                .omitted_fields
                .contains(&OmittedField {
                    component: component.clone(),
                    field: OmittedFieldName::RatedApparentPower,
                })
        );

        let restored = crate::network::serde_round_trip(&network);
        let emission = write_xiidm(&restored).unwrap();
        let generator = emission
            .text
            .lines()
            .find(|line| line.contains("<iidm:generator id=\"G1\""))
            .unwrap();
        assert!(emission.text.contains(NAMESPACE));
        assert!(!emission.text.contains(EQUIPMENT_NAMESPACE));
        assert!(
            emission
                .text
                .contains("minimumValidationLevel=\"STEADY_STATE_HYPOTHESIS\"")
        );
        assert!(generator.contains("targetP=\"100\""));
        assert!(!generator.contains("targetQ="));
        assert!(generator.contains("targetV=\"230\""));
        assert!(!generator.contains("ratedS="));
        let reparsed = parse_xiidm_source(&emission.text, &mut Diagnostics::new()).unwrap();
        assert!(
            reparsed
                .detailed_connectivity()
                .as_deref()
                .unwrap()
                .omitted_fields
                .contains(&OmittedField {
                    component,
                    field: OmittedFieldName::ReactivePower,
                })
        );

        let mut changed = restored;
        changed.generators_mut()[0].mbase = 125.0;
        let changed = write_xiidm(&changed).unwrap();
        let generator = changed
            .text
            .lines()
            .find(|line| line.contains("<iidm:generator id=\"G1\""))
            .unwrap();
        assert!(generator.contains("ratedS=\"125\""));
    }

    #[test]
    fn reads_equipment_mode_xiidm_1_12_and_emits_xiidm_1_17() {
        let source = r#"<?xml version="1.0" encoding="UTF-8"?>
<iidm:network xmlns:iidm="http://www.powsybl.org/schema/iidm/equipment/1_12" id="old" caseDate="2021-01-03T00:00:00Z" forecastDistance="0" sourceFormat="DIE" minimumValidationLevel="EQUIPMENT">
  <iidm:substation id="S">
    <iidm:voltageLevel id="VL" nominalV="225" topologyKind="NODE_BREAKER">
      <iidm:nodeBreakerTopology><iidm:busbarSection id="BBS" node="0"/></iidm:nodeBreakerTopology>
      <iidm:load id="L" loadType="UNDEFINED" node="0"/>
      <iidm:generator id="G" energySource="SOLAR" minP="0" maxP="100" voltageRegulatorOn="true" node="0"><iidm:minMaxReactiveLimits minQ="-20" maxQ="20"/></iidm:generator>
      <iidm:battery id="BAT" minP="-10" maxP="10" node="0"><iidm:minMaxReactiveLimits minQ="-5" maxQ="5"/></iidm:battery>
      <iidm:shunt id="SH" voltageRegulatorOn="false" node="0"><iidm:shuntLinearModel bPerSection="-0.001" maximumSectionCount="1"/></iidm:shunt>
      <iidm:danglingLine id="BL" r="0" x="0.1" g="0" b="0" node="0"/>
    </iidm:voltageLevel>
  </iidm:substation>
</iidm:network>"#;
        assert!(looks_like_xiidm(source.as_bytes()));
        let mut diagnostics = Diagnostics::new();
        let network = parse_xiidm_source(source, &mut diagnostics).unwrap();
        assert_eq!(network.generators().len(), 1);
        assert_f64_close(network.generators()[0].pg, 0.0);
        assert_f64_close(network.generators()[0].qg, 0.0);
        assert_f64_close(network.generators()[0].vg, 1.0);
        assert_eq!(
            network.generators()[0].energy_source,
            GeneratorEnergySource::Solar
        );
        assert_eq!(network.loads().len(), 2);
        let load = network
            .loads()
            .iter()
            .find(|load| load.uid.as_deref() == Some("L"))
            .unwrap();
        assert_f64_close(load.p, 0.0);
        assert_f64_close(load.q, 0.0);
        assert_eq!(network.storage().len(), 1);
        assert_f64_close(network.storage()[0].ps, 0.0);
        assert_f64_close(network.storage()[0].qs, 0.0);
        assert_eq!(network.shunts().len(), 1);
        assert_eq!(network.shunts()[0].section_count, None);
        assert_f64_close(network.shunts()[0].g, 0.0);
        assert_f64_close(network.shunts()[0].b, 0.0);
        let detailed = network.detailed_connectivity().as_deref().unwrap();
        assert_eq!(detailed.omitted_fields.len(), 11);
        assert!(detailed.omitted_fields.contains(&OmittedField {
            component: component_id("generator", "G").unwrap(),
            field: OmittedFieldName::VoltageSetpoint,
        }));
        assert!(detailed.omitted_fields.contains(&OmittedField {
            component: component_id("generator", "G").unwrap(),
            field: OmittedFieldName::RatedApparentPower,
        }));
        assert!(detailed.omitted_fields.contains(&OmittedField {
            component: component_id("shunt", "SH").unwrap(),
            field: OmittedFieldName::ShuntConductancePerSection,
        }));
        let normalized = network.to_normalized().unwrap();
        assert_f64_close(normalized.generators()[0].pg, 0.0);
        assert_f64_close(normalized.generators()[0].qg, 0.0);
        assert_f64_close(normalized.generators()[0].vg, 1.0);
        assert_eq!(
            normalized
                .detailed_connectivity()
                .as_deref()
                .unwrap()
                .omitted_fields,
            detailed.omitted_fields
        );
        let restored = crate::network::serde_round_trip(&network);
        assert_eq!(
            restored
                .detailed_connectivity()
                .as_deref()
                .unwrap()
                .omitted_fields,
            detailed.omitted_fields
        );
        let mut edited = network.clone();
        edited.generators_mut()[0].pg = 25.0;
        let edited_detailed = edited.detailed_connectivity().as_deref().unwrap();
        assert!(
            !edited_detailed
                .omitted_fields
                .iter()
                .any(|omitted| { omitted.component == component_id("generator", "G").unwrap() })
        );
        assert!(
            edited_detailed
                .omitted_fields
                .iter()
                .any(|omitted| { omitted.component == component_id("load", "L").unwrap() })
        );
        let edited_emission = write_xiidm(&edited).unwrap();
        let generator_line = edited_emission
            .text
            .lines()
            .find(|line| line.contains("<iidm:generator id=\"G\""))
            .unwrap();
        assert!(generator_line.contains("targetP=\"25\""));
        assert!(generator_line.contains("targetQ=\"0\""));
        assert!(generator_line.contains("targetV=\"225\""));
        assert!(
            diagnostics
                .records()
                .iter()
                .any(|diagnostic| diagnostic.code() == "READ.XIIDM.VERSION_COMPATIBILITY")
        );
        assert!(
            diagnostics
                .lines()
                .iter()
                .any(|message| message.contains("has no `targetP`"))
        );
        let emission = write_xiidm(&network).unwrap();
        assert!(emission.text.contains(EQUIPMENT_NAMESPACE));
        assert!(emission.text.contains("energySource=\"SOLAR\""));
        assert!(!emission.text.contains("targetP="));
        assert!(!emission.text.contains("targetQ="));
        assert!(!emission.text.contains("targetV="));
        assert!(!emission.text.contains(" p0="));
        assert!(!emission.text.contains(" q0="));
        assert!(emission.text.contains("<iidm:shuntCompensator"));
        assert!(!emission.text.contains("sectionCount="));
        assert!(emission.text.contains("bPerSection=\"-0.001\""));
        assert!(!emission.text.contains("gPerSection="));
        assert!(!emission.text.contains("<iidm:shunt id="));
        let reparsed = parse_xiidm_source(&emission.text, &mut Diagnostics::new()).unwrap();
        assert_eq!(
            reparsed
                .detailed_connectivity()
                .as_deref()
                .unwrap()
                .omitted_fields,
            detailed.omitted_fields
        );
        assert_eq!(
            reparsed.generators()[0].energy_source,
            GeneratorEnergySource::Solar
        );
    }

    #[test]
    fn summarizes_repeated_equipment_mode_assignment_defaults() {
        let loads = (0..9)
            .map(|index| {
                format!(
                    "      <iidm:load id=\"L{index}\" loadType=\"UNDEFINED\" bus=\"B\" connectableBus=\"B\"/>"
                )
            })
            .collect::<Vec<_>>()
            .join("\n");
        let source = format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<iidm:network xmlns:iidm="http://www.powsybl.org/schema/iidm/equipment/1_17" id="defaults" caseDate="2026-01-01T00:00:00Z" forecastDistance="0" sourceFormat="test" minimumValidationLevel="EQUIPMENT">
  <iidm:substation id="S"><iidm:voltageLevel id="VL" nominalV="100" topologyKind="BUS_BREAKER">
    <iidm:busBreakerTopology><iidm:bus id="B"/></iidm:busBreakerTopology>
{loads}
  </iidm:voltageLevel></iidm:substation>
</iidm:network>"#
        );
        let mut diagnostics = Diagnostics::new();
        let network = parse_xiidm_source(&source, &mut diagnostics).unwrap();
        assert_eq!(network.loads().len(), 9);
        let summaries = diagnostics
            .records()
            .iter()
            .filter(|diagnostic| {
                diagnostic.code() == "READ.XIIDM.VALUE_DEFAULTED"
                    && diagnostic
                        .message()
                        .contains("equipment-mode load records have no")
            })
            .collect::<Vec<_>>();
        assert_eq!(summaries.len(), 2);
        assert!(
            summaries
                .iter()
                .all(|diagnostic| diagnostic.message().starts_with("9 XIIDM"))
        );
        assert!(summaries.iter().all(|diagnostic| {
            diagnostic
                .message()
                .contains("sample IDs: `L0`, `L1`, `L2`, `L3`, `L4`")
        }));
    }

    #[test]
    fn reads_each_supported_xiidm_input_version() {
        for version in ["1_12", "1_13", "1_14", "1_15", "1_16", "1_17"] {
            let source = BUS_BREAKER.replace(
                NAMESPACE,
                &format!("http://www.powsybl.org/schema/iidm/{version}"),
            );
            let mut diagnostics = Diagnostics::new();
            let network = parse_xiidm_source(&source, &mut diagnostics).unwrap();
            assert_eq!(network.buses().len(), 2, "XIIDM {version}");
            if version != "1_17" {
                assert!(
                    diagnostics.records().iter().any(|diagnostic| {
                        diagnostic.code() == "READ.XIIDM.VERSION_COMPATIBILITY"
                    })
                );
            }
            assert!(write_xiidm(&network).unwrap().text.contains(NAMESPACE));
        }
    }

    #[test]
    fn applies_legacy_svc_regulation_modes() {
        let source = r#"<?xml version="1.0" encoding="UTF-8"?>
<iidm:network xmlns:iidm="http://www.powsybl.org/schema/iidm/1_13" id="svc" caseDate="2026-01-01T00:00:00Z" forecastDistance="0" sourceFormat="test" minimumValidationLevel="STEADY_STATE_HYPOTHESIS">
  <iidm:voltageLevel id="VL" nominalV="400" topologyKind="BUS_BREAKER">
    <iidm:busBreakerTopology><iidm:bus id="B"/></iidm:busBreakerTopology>
    <iidm:staticVarCompensator id="SVC" bMin="-0.01" bMax="0.01" voltageSetpoint="400" reactivePowerSetpoint="0" regulationMode="OFF" bus="B" connectableBus="B" p="0" q="-26.6"/>
  </iidm:voltageLevel>
</iidm:network>"#;
        let network = parse_xiidm_source(source, &mut Diagnostics::new()).unwrap();
        assert_eq!(network.static_var_compensators().len(), 1);
        let svc = &network.static_var_compensators()[0];
        assert_eq!(
            svc.regulation_mode,
            StaticVarCompensatorRegulationMode::Voltage
        );
        assert!(!svc.regulating);
        let emission = write_xiidm(&network).unwrap();
        let record = emission
            .text
            .lines()
            .find(|line| line.contains("<iidm:staticVarCompensator"))
            .unwrap();
        assert_eq!(record.matches(" p=\"").count(), 1);
        assert_eq!(record.matches(" q=\"").count(), 1);
        parse_xiidm_source(&emission.text, &mut Diagnostics::new()).unwrap();

        let voltage = source.replace("regulationMode=\"OFF\"", "regulationMode=\"VOLTAGE\"");
        let network = parse_xiidm_source(&voltage, &mut Diagnostics::new()).unwrap();
        assert!(network.static_var_compensators()[0].regulating);
        let emission = write_xiidm(&network).unwrap();
        let record = emission
            .text
            .lines()
            .find(|line| line.contains("<iidm:staticVarCompensator"))
            .unwrap();
        assert!(record.contains("regulating=\"true\""));
    }

    #[test]
    fn applies_pre_1_14_phase_tap_capability_rule() {
        let source = r#"<?xml version="1.0" encoding="UTF-8"?>
<iidm:network xmlns:iidm="http://www.powsybl.org/schema/iidm/equipment/1_12" id="phase" caseDate="2026-01-01T00:00:00Z" forecastDistance="0" sourceFormat="test" minimumValidationLevel="EQUIPMENT">
  <iidm:substation id="S">
    <iidm:voltageLevel id="VL1" nominalV="225" topologyKind="BUS_BREAKER"><iidm:busBreakerTopology><iidm:bus id="B1"/></iidm:busBreakerTopology></iidm:voltageLevel>
    <iidm:voltageLevel id="VL2" nominalV="225" topologyKind="BUS_BREAKER"><iidm:busBreakerTopology><iidm:bus id="B2"/></iidm:busBreakerTopology></iidm:voltageLevel>
    <iidm:twoWindingsTransformer id="T" r="1" x="10" g="0" b="0" ratedU1="225" ratedU2="225" voltageLevelId1="VL1" bus1="B1" connectableBus1="B1" voltageLevelId2="VL2" bus2="B2" connectableBus2="B2">
      <iidm:phaseTapChanger regulating="false" lowTapPosition="0" tapPosition="0" regulationMode="CURRENT_LIMITER" regulationValue="100"><iidm:step rho="1" alpha="0" r="0" x="0" g="0" b="0"/></iidm:phaseTapChanger>
    </iidm:twoWindingsTransformer>
  </iidm:substation>
</iidm:network>"#;
        let network = parse_xiidm_source(source, &mut Diagnostics::new()).unwrap();
        let tap = &network
            .detailed_connectivity()
            .as_ref()
            .unwrap()
            .tap_changers[0];
        assert_eq!(tap.kind, TapChangerKind::Phase);
        assert!(tap.load_tap_changing_capabilities);

        let emission = write_xiidm(&network).unwrap();
        let tap = emission
            .text
            .lines()
            .find(|line| line.contains("<iidm:phaseTapChanger"))
            .unwrap();
        assert!(tap.contains("loadTapChangingCapabilities=\"true\""));
    }

    #[test]
    fn reads_legacy_fixed_phase_tap_as_nonregulating_current_limiter() {
        for version in ["1_12", "1_13"] {
            let source = format!(
                r#"<?xml version="1.0" encoding="UTF-8"?>
<iidm:network xmlns:iidm="http://www.powsybl.org/schema/iidm/{version}" id="phase" caseDate="2026-01-01T00:00:00Z" forecastDistance="0" sourceFormat="test" minimumValidationLevel="STEADY_STATE_HYPOTHESIS">
  <iidm:substation id="S">
    <iidm:voltageLevel id="VL1" nominalV="225" topologyKind="BUS_BREAKER"><iidm:busBreakerTopology><iidm:bus id="B1"/></iidm:busBreakerTopology></iidm:voltageLevel>
    <iidm:voltageLevel id="VL2" nominalV="225" topologyKind="BUS_BREAKER"><iidm:busBreakerTopology><iidm:bus id="B2"/></iidm:busBreakerTopology></iidm:voltageLevel>
    <iidm:twoWindingsTransformer id="T" r="1" x="10" g="0" b="0" ratedU1="225" ratedU2="225" voltageLevelId1="VL1" bus1="B1" connectableBus1="B1" voltageLevelId2="VL2" bus2="B2" connectableBus2="B2">
      <iidm:phaseTapChanger regulating="true" lowTapPosition="0" tapPosition="0" regulationMode="FIXED_TAP"><iidm:step rho="1" alpha="0" r="0" x="0" g="0" b="0"/></iidm:phaseTapChanger>
    </iidm:twoWindingsTransformer>
  </iidm:substation>
</iidm:network>"#
            );
            let mut diagnostics = Diagnostics::new();
            let network = parse_xiidm_source(&source, &mut diagnostics).unwrap();
            let tap = &network
                .detailed_connectivity()
                .as_ref()
                .unwrap()
                .tap_changers[0];
            assert!(!tap.regulating, "XIIDM {version}");
            assert_eq!(
                tap.regulation_mode,
                Some(TapChangerRegulationMode::Current),
                "XIIDM {version}"
            );
            assert!(diagnostics.lines().iter().any(|line| {
                line.contains("legacy FIXED_TAP mode")
                    && line.contains("CURRENT_LIMITER")
                    && line.contains("regulation disabled")
            }));

            let emission = write_xiidm(&network).unwrap();
            let phase = emission
                .text
                .lines()
                .find(|line| line.contains("<iidm:phaseTapChanger"))
                .unwrap();
            assert!(phase.contains("regulationMode=\"CURRENT_LIMITER\""));
            assert!(phase.contains("regulating=\"false\""));
        }
    }

    #[test]
    fn reads_pre_1_17_dc_switch_without_resistance() {
        let source = r#"<?xml version="1.0" encoding="UTF-8"?>
<iidm:network xmlns:iidm="http://www.powsybl.org/schema/iidm/1_16" id="dc-switch" caseDate="2026-01-01T00:00:00Z" forecastDistance="0" sourceFormat="test" minimumValidationLevel="STEADY_STATE_HYPOTHESIS">
  <iidm:dcNode id="N1" nominalV="500"/>
  <iidm:dcNode id="N2" nominalV="500"/>
  <iidm:dcSwitch id="S" dcNode1="N1" dcNode2="N2" kind="BREAKER" open="false"/>
</iidm:network>"#;
        let network = parse_xiidm_source(source, &mut Diagnostics::new()).unwrap();
        let switch = &network
            .detailed_connectivity()
            .as_ref()
            .unwrap()
            .dc_switches[0];
        assert_eq!(switch.resistance_ohm, Some(0.0));
        let emission = write_xiidm(&network).unwrap();
        assert!(emission.text.contains(" r=\"0\""));
    }

    #[test]
    fn refuses_unverified_xiidm_versions_with_a_structured_diagnostic() {
        let source = NODE_BREAKER.replace(NAMESPACE, "http://www.powsybl.org/schema/iidm/1_18");
        assert!(looks_like_xiidm(source.as_bytes()));
        let mut diagnostics = Diagnostics::new();
        let error = parse_xiidm_source(&source, &mut diagnostics).unwrap_err();
        assert!(
            error
                .to_string()
                .contains("supported input versions are 1.0 through 1.17")
        );
        assert!(
            diagnostics
                .records()
                .iter()
                .any(|diagnostic| diagnostic.code() == "PARSE.XIIDM.VERSION_UNSUPPORTED")
        );
    }

    #[test]
    fn phase_tap_changer_emits_the_xiidm_1_17_required_load_tap_attribute() {
        let source = r#"<?xml version="1.0" encoding="UTF-8"?>
<iidm:network xmlns:iidm="http://www.powsybl.org/schema/iidm/equipment/1_12" id="phase" caseDate="2021-01-03T00:00:00Z" forecastDistance="0" sourceFormat="test" minimumValidationLevel="EQUIPMENT">
  <iidm:substation id="S">
    <iidm:voltageLevel id="VL" nominalV="225" topologyKind="BUS_BREAKER">
      <iidm:busBreakerTopology><iidm:bus id="B1"/><iidm:bus id="B2"/></iidm:busBreakerTopology>
    </iidm:voltageLevel>
    <iidm:twoWindingsTransformer id="T" r="1" x="10" g="0" b="0" ratedU1="225" ratedU2="225" voltageLevelId1="VL" bus1="B1" connectableBus1="B1" voltageLevelId2="VL" bus2="B2" connectableBus2="B2">
      <iidm:phaseTapChanger lowTapPosition="0" tapPosition="0" regulating="false" regulationMode="CURRENT_LIMITER" regulationValue="1000"><iidm:step rho="1" alpha="5"/></iidm:phaseTapChanger>
    </iidm:twoWindingsTransformer>
  </iidm:substation>
</iidm:network>"#;
        let network = parse_xiidm_source(source, &mut Diagnostics::new()).unwrap();
        assert_eq!(network.branches().len(), 1);
        let emission = write_xiidm(&network).unwrap();
        let phase = emission
            .text
            .lines()
            .find(|line| line.contains("<iidm:phaseTapChanger"))
            .unwrap();
        assert!(phase.contains("loadTapChangingCapabilities=\"true\""));
        parse_xiidm_source(&emission.text, &mut Diagnostics::new()).unwrap();
    }

    #[test]
    fn node_breaker_connectivity_comes_from_connections_and_closed_switches() {
        let source = NODE_BREAKER
            .replace("open=\"false\"", "open=\"true\"")
            .replace(
                "        <iidm:bus v=\"110\" angle=\"0\" nodes=\"0,1,2\"/>\n",
                "",
            );
        let network = parse_xiidm_source(&source, &mut Diagnostics::new()).unwrap();
        assert_eq!(network.buses().len(), 2);
        let detailed = network.detailed_connectivity().as_ref().unwrap();
        let node2 = detailed
            .connectivity_nodes
            .iter()
            .find(|node| node.node_number == Some(2))
            .unwrap();
        let node0 = detailed
            .connectivity_nodes
            .iter()
            .find(|node| node.node_number == Some(0))
            .unwrap();
        assert_ne!(node0.calculated_bus, node2.calculated_bus);
    }

    #[test]
    fn fresh_emission_allocates_missing_node_numbers_without_collisions() {
        let mut network = parse_xiidm_source(NODE_BREAKER, &mut Diagnostics::new()).unwrap();
        let detailed =
            std::sync::Arc::make_mut(network.detailed_connectivity_mut().as_mut().unwrap());
        for node in &mut detailed.connectivity_nodes {
            node.node_number = (node.node_number == Some(1)).then_some(4);
        }

        let emission = write_xiidm(&network).unwrap();
        let reparsed = parse_xiidm_source(&emission.text, &mut Diagnostics::new()).unwrap();
        let numbers = reparsed
            .detailed_connectivity()
            .as_ref()
            .unwrap()
            .connectivity_nodes
            .iter()
            .filter_map(|node| node.node_number)
            .collect::<BTreeSet<_>>();
        assert_eq!(numbers, BTreeSet::from([0, 1, 4]));
    }

    #[test]
    fn reads_declared_iso_8859_1_xiidm_without_changing_the_source_bytes() {
        let source = BUS_BREAKER
            .replace("encoding=\"UTF-8\"", "encoding=\"ISO-8859-1\"")
            .replace("sourceFormat=\"test\"", "sourceFormat=\"Réseau PowSybl\"");
        let bytes: Vec<u8> = source
            .chars()
            .map(|value| u8::try_from(u32::from(value)).expect("fixture is ISO-8859-1"))
            .collect();
        assert!(std::str::from_utf8(&bytes).is_err());

        let source = powerio_core::Source::from_memory("case.xiidm", bytes.clone())
            .unwrap()
            .with_format(powerio_core::FormatId::new("xiidm").unwrap());
        let module = crate::format::parse(source).unwrap();
        let network = &module.value();
        assert_eq!(
            network.case_metadata().source_model_format.as_deref(),
            Some("Réseau PowSybl")
        );
        assert_eq!(
            module.source().unwrap().primary_buffer().unwrap().bytes(),
            bytes
        );

        let emitted = crate::format::emit(
            &module,
            crate::format::TargetFormat::Xiidm,
            powerio_core::Destination::memory("copy.xiidm").unwrap(),
        )
        .unwrap();
        assert_eq!(emitted.fidelity(), powerio_core::Fidelity::ExactSameFormat);
        let powerio_core::EmittedOutput::Memory { artifacts } = emitted.into_output() else {
            panic!("memory destination returned a path output");
        };
        assert_eq!(artifacts.len(), 1);
        assert_eq!(artifacts[0].bytes(), bytes);
    }

    #[test]
    fn a_utf8_byte_order_mark_is_skipped_and_counted_in_offsets() {
        let mut bytes = b"\xEF\xBB\xBF".to_vec();
        bytes.extend_from_slice(BUS_BREAKER.as_bytes());
        parse_xiidm_bytes(&bytes, &mut Diagnostics::new()).unwrap();

        let source = BUS_BREAKER.replacen("nominalV=\"230\"", "nominalX=\"230\"", 1);
        let mut bytes = b"\xEF\xBB\xBF".to_vec();
        bytes.extend_from_slice(source.as_bytes());
        let message = parse_xiidm_bytes(&bytes, &mut Diagnostics::new())
            .unwrap_err()
            .to_string();
        let offset: usize = message
            .rsplit("at byte ")
            .next()
            .and_then(|rest| rest.trim_end_matches(')').parse().ok())
            .expect("the message ends with the byte offset");
        assert!(
            bytes[offset..]
                .trim_ascii_start()
                .starts_with(b"<iidm:voltageLevel"),
            "{message}"
        );
    }

    #[test]
    fn a_single_byte_declaration_after_white_space_or_a_comment_still_selects_the_encoding() {
        let source = BUS_BREAKER
            .replace("encoding=\"UTF-8\"", "encoding=\"ISO-8859-1\"")
            .replace("sourceFormat=\"test\"", "sourceFormat=\"Réseau\"");
        for lead in ["\n  ", "<!-- exported -->", "\n<!-- a -->\n<!-- b -->\n"] {
            let bytes: Vec<u8> = format!("{lead}{source}")
                .chars()
                .map(|value| u8::try_from(u32::from(value)).expect("fixture is ISO-8859-1"))
                .collect();
            assert!(std::str::from_utf8(&bytes).is_err());
            let network = parse_xiidm_bytes(&bytes, &mut Diagnostics::new())
                .unwrap_or_else(|error| panic!("lead {lead:?}: {error}"));
            assert_eq!(
                network.case_metadata().source_model_format.as_deref(),
                Some("Réseau"),
                "lead {lead:?}"
            );
        }
    }

    #[test]
    fn utf16_is_rejected_with_or_without_a_byte_order_mark() {
        let utf16le: Vec<u8> = BUS_BREAKER
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect();
        let utf16be: Vec<u8> = BUS_BREAKER
            .encode_utf16()
            .flat_map(u16::to_be_bytes)
            .collect();
        let marked = |mark: [u8; 2]| [&mark[..], BUS_BREAKER.as_bytes()].concat();
        for (bytes, name) in [
            (utf16le, "UTF-16LE"),
            (utf16be, "UTF-16BE"),
            (marked([0xFF, 0xFE]), "UTF-16LE"),
            (marked([0xFE, 0xFF]), "UTF-16BE"),
        ] {
            let error = parse_xiidm_bytes(&bytes, &mut Diagnostics::new()).unwrap_err();
            assert!(
                error.to_string().contains("unsupported XIIDM XML encoding"),
                "{error}"
            );
            assert!(error.to_string().contains(name), "{error}");
        }
    }

    #[test]
    fn rejects_unknown_and_multibyte_xml_encodings() {
        for encoding in ["X-UNKNOWN-ENCODING", "Shift_JIS", "UTF-16"] {
            let source = BUS_BREAKER.replace("UTF-8", encoding);
            let error = parse_xiidm_bytes(source.as_bytes(), &mut Diagnostics::new()).unwrap_err();
            assert!(
                error.to_string().contains("unsupported XIIDM XML encoding"),
                "{encoding}: {error}"
            );
            assert!(error.to_string().contains(encoding), "{encoding}: {error}");
        }
    }

    #[test]
    fn a_read_failure_names_the_element_and_its_offset() {
        let source = BUS_BREAKER.replacen("nominalV=\"230\"", "nominalX=\"230\"", 1);
        let error = parse_xiidm_bytes(source.as_bytes(), &mut Diagnostics::new()).unwrap_err();
        let message = error.to_string();
        assert!(message.contains("attribute `nominalV`"), "{message}");
        assert!(
            message.contains("element `voltageLevel` `VL1`"),
            "{message}"
        );
        let offset: usize = message
            .rsplit("at byte ")
            .next()
            .and_then(|rest| rest.trim_end_matches(')').parse().ok())
            .expect("the message ends with the byte offset");
        assert!(
            source[offset..]
                .trim_start()
                .starts_with("<iidm:voltageLevel"),
            "{message}"
        );
    }

    #[test]
    fn non_utf8_xiidm_requires_an_encoding_declaration() {
        let source = BUS_BREAKER
            .replacen("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n", "", 1)
            .replace("sourceFormat=\"test\"", "sourceFormat=\"Réseau\"");
        let bytes: Vec<u8> = source
            .chars()
            .map(|value| u8::try_from(u32::from(value)).expect("fixture is ISO-8859-1"))
            .collect();
        let error = parse_xiidm_bytes(&bytes, &mut Diagnostics::new()).unwrap_err();
        assert!(
            error
                .to_string()
                .contains("cannot decode input using UTF-8")
        );
    }

    #[test]
    fn refuses_dtd_entities_and_dangling_bus_references() {
        let mut diagnostics = Diagnostics::new();
        let malicious = BUS_BREAKER.replacen(
            "<iidm:network",
            "<!DOCTYPE network [<!ENTITY xxe SYSTEM \"file:///etc/passwd\">]><iidm:network",
            1,
        );
        assert!(parse_xiidm_source(&malicious, &mut diagnostics).is_err());
        let dangling = BUS_BREAKER.replace("bus2=\"B2\"", "bus2=\"MISSING\"");
        assert!(parse_xiidm_source(&dangling, &mut Diagnostics::new()).is_err());
        let malformed = BUS_BREAKER.replace("</iidm:substation>", "</iidm:voltageLevel>");
        assert!(parse_xiidm_source(&malformed, &mut Diagnostics::new()).is_err());
    }

    #[test]
    fn refuses_oversized_and_deeply_nested_xiidm() {
        let oversized = vec![b' '; MAX_XIIDM_BYTES + 1];
        let error = parse_xiidm_bytes(&oversized, &mut Diagnostics::new()).unwrap_err();
        assert!(error.to_string().contains("byte input limit"));

        let mut nested = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?><iidm:network xmlns:iidm=\"{NAMESPACE}\" xmlns:ext=\"urn:test\" id=\"deep\" caseDate=\"2026-01-01T00:00:00Z\" forecastDistance=\"0\" sourceFormat=\"test\" minimumValidationLevel=\"EQUIPMENT\"><iidm:extension id=\"unknown\">"
        );
        for _ in 0..MAX_XIIDM_ELEMENT_DEPTH {
            nested.push_str("<ext:n>");
        }
        let error = parse_xiidm_source(&nested, &mut Diagnostics::new()).unwrap_err();
        assert!(error.to_string().contains("element nesting limit"));
    }

    #[test]
    fn skips_complete_extension_subtrees() {
        let source = BUS_BREAKER
            .replace(
                "xmlns:iidm=\"http://www.powsybl.org/schema/iidm/1_17\"",
                "xmlns:iidm=\"http://www.powsybl.org/schema/iidm/1_17\" xmlns:ext=\"urn:test\"",
            )
            .replace(
                "</iidm:network>",
                "  <iidm:extension id=\"G1\"><ext:bus><ext:property name=\"ignored\"/></ext:bus></iidm:extension>\n</iidm:network>",
            );
        let mut diagnostics = Diagnostics::new();
        let network = parse_xiidm_source(&source, &mut diagnostics).unwrap();
        assert_eq!(network.buses().len(), 2);
        assert!(
            diagnostics
                .lines()
                .iter()
                .any(|message| message.contains("XIIDM extension"))
        );
        assert!(
            !diagnostics
                .lines()
                .iter()
                .any(|message| message.contains("XIIDM element `bus`"))
        );
    }

    #[test]
    fn rejects_model_elements_outside_the_root_xiidm_namespace() {
        let mixed_release = BUS_BREAKER.replacen(
            "<iidm:bus id=\"B1\"",
            "<old:bus xmlns:old=\"http://www.powsybl.org/schema/iidm/1_16\" id=\"B1\"",
            1,
        );
        let error = parse_xiidm_source(&mixed_release, &mut Diagnostics::new()).unwrap_err();
        assert!(
            error
                .to_string()
                .contains("element `bus` uses XML namespace")
        );
        assert!(error.to_string().contains("schema/iidm/1_16"));

        let foreign = BUS_BREAKER.replacen(
            "<iidm:bus id=\"B1\"",
            "<foreign:bus xmlns:foreign=\"urn:foreign\" id=\"B1\"",
            1,
        );
        let error = parse_xiidm_source(&foreign, &mut Diagnostics::new()).unwrap_err();
        assert!(
            error
                .to_string()
                .contains("element `bus` uses XML namespace")
        );
        assert!(error.to_string().contains("urn:foreign"));

        let foreign_root = BUS_BREAKER
            .replacen(
                "<iidm:network",
                "<foreign:network xmlns:foreign=\"urn:foreign\"",
                1,
            )
            .replace("</iidm:network>", "</foreign:network>");
        let error = parse_xiidm_source(&foreign_root, &mut Diagnostics::new()).unwrap_err();
        assert!(
            error
                .to_string()
                .contains("root element uses XML namespace")
        );
        assert!(error.to_string().contains("urn:foreign"));
    }

    #[test]
    fn accepts_extensions_only_at_the_network_extension_point() {
        parse_xiidm_source(POWSYBL_ACTIVE_POWER_CONTROL, &mut Diagnostics::new()).unwrap();

        let misplaced = BUS_BREAKER.replacen(
            "    </iidm:voltageLevel>",
            "      <iidm:extension id=\"G1\"/>\n    </iidm:voltageLevel>",
            1,
        );
        let error = parse_xiidm_source(&misplaced, &mut Diagnostics::new()).unwrap_err();
        assert!(
            error
                .to_string()
                .contains("extension must be a direct child of a network")
        );

        let misplaced_model = BUS_BREAKER.replace(
            "</iidm:network>",
            "  <iidm:extension id=\"G1\"><iidm:bus id=\"not-an-extension\"/></iidm:extension>\n</iidm:network>",
        );
        let error = parse_xiidm_source(&misplaced_model, &mut Diagnostics::new()).unwrap_err();
        assert!(
            error
                .to_string()
                .contains("model element `bus` appears inside an extension")
        );
    }

    #[test]
    fn parses_powsybl_operational_limit_group_csv() {
        assert_eq!(
            parse_operational_limits_group_ids(
                "DEFAULT,activated_1_1,activated_1_2,\"notANiceName\"\"\",\"anotherName,,,\""
            )
            .unwrap(),
            vec![
                "DEFAULT",
                "activated_1_1",
                "activated_1_2",
                "notANiceName\"",
                "anotherName,,,",
            ]
        );
        assert!(parse_operational_limits_group_ids("\"unclosed").is_err());
    }

    #[test]
    fn reads_pre_1_16_selected_operational_limit_group_ids() {
        let source = EQUIPMENT_COVERAGE
            .replace("/schema/iidm/1_17", "/schema/iidm/1_12")
            .replace(
                "selectedOperationalLimitsGroupIds1",
                "selectedOperationalLimitsGroupId1",
            )
            .replace(
                "selectedOperationalLimitsGroupIds2",
                "selectedOperationalLimitsGroupId2",
            );
        let network = parse_xiidm_source(&source, &mut Diagnostics::new()).unwrap();
        let groups = &network
            .detailed_connectivity()
            .as_ref()
            .unwrap()
            .operational_limit_groups;
        assert_eq!(
            groups
                .iter()
                .filter(|group| group.equipment.local_id() == "L" && group.selected)
                .map(|group| (group.terminal, group.id.as_str()))
                .collect::<Vec<_>>(),
            vec![(1, "normal"), (2, "normal")]
        );

        let emission = write_xiidm(&network).unwrap();
        let line = emission
            .text
            .lines()
            .find(|line| line.contains("<iidm:line id=\"L\""))
            .unwrap();
        assert!(line.contains("selectedOperationalLimitsGroupIds1=\"normal\""));
        assert!(line.contains("selectedOperationalLimitsGroupIds2=\"normal\""));
    }

    #[test]
    fn applies_pre_1_14_ratio_tap_regulation_rule() {
        let source = EQUIPMENT_COVERAGE
            .replace("/schema/iidm/1_17", "/schema/iidm/1_12")
            .replace(
                "selectedOperationalLimitsGroupIds1",
                "selectedOperationalLimitsGroupId1",
            )
            .replace(
                "selectedOperationalLimitsGroupIds2",
                "selectedOperationalLimitsGroupId2",
            )
            .replace(
                "<iidm:ratioTapChanger2 tapPosition=\"0\" lowTapPosition=\"0\" loadTapChangingCapabilities=\"false\">",
                "<iidm:ratioTapChanger2 tapPosition=\"0\" lowTapPosition=\"0\" loadTapChangingCapabilities=\"false\" regulating=\"true\" regulationMode=\"VOLTAGE\" regulationValue=\"33\"><iidm:terminalRef id=\"T3\" side=\"TWO\"/>",
            );
        let mut diagnostics = Diagnostics::new();
        let network = parse_xiidm_source(&source, &mut diagnostics).unwrap();
        let tap = network
            .detailed_connectivity()
            .as_ref()
            .unwrap()
            .tap_changers
            .iter()
            .find(|tap| tap.transformer.local_id() == "T3" && tap.winding == 2)
            .unwrap();
        assert!(!tap.load_tap_changing_capabilities);
        assert!(!tap.regulating);
        assert!(diagnostics.lines().iter().any(|line| {
            line.contains("PowSybl treats regulation as disabled") && line.contains("T3")
        }));

        let emission = write_xiidm(&network).unwrap();
        let tap = emission
            .text
            .lines()
            .find(|line| line.contains("<iidm:ratioTapChanger2"))
            .unwrap();
        assert!(tap.contains("regulating=\"false\""));
    }

    #[test]
    fn fresh_emission_orders_and_validates_tap_step_positions() {
        let mut network = parse_xiidm_source(EQUIPMENT_COVERAGE, &mut Diagnostics::new()).unwrap();
        let detailed = Arc::make_mut(network.detailed_connectivity_mut().as_mut().unwrap());
        let tap = detailed
            .tap_changers
            .iter_mut()
            .find(|tap| tap.transformer.local_id() == "T3" && tap.winding == 2)
            .unwrap();
        let mut lower = tap.steps[0].clone();
        lower.position = -1;
        lower.rho = 0.95;
        let mut middle = tap.steps[0].clone();
        middle.position = 0;
        middle.rho = 1.0;
        let mut upper = tap.steps[0].clone();
        upper.position = 1;
        upper.rho = 1.05;
        tap.low_tap_position = -1;
        tap.tap_position = Some(0);
        tap.solved_tap_position = Some(1);
        tap.steps = vec![upper, lower, middle];

        let emission = write_xiidm(&network).unwrap();
        let reparsed = parse_xiidm_source(&emission.text, &mut Diagnostics::new()).unwrap();
        let tap = reparsed
            .detailed_connectivity()
            .as_ref()
            .unwrap()
            .tap_changers
            .iter()
            .find(|tap| tap.transformer.local_id() == "T3" && tap.winding == 2)
            .unwrap();
        assert_eq!(
            tap.steps
                .iter()
                .map(|step| (step.position, step.rho))
                .collect::<Vec<_>>(),
            vec![(-1, 0.95), (0, 1.0), (1, 1.05)]
        );
        assert_eq!(tap.tap_position, Some(0));
        assert_eq!(tap.solved_tap_position, Some(1));

        let mut noncontiguous = network.clone();
        let detailed = Arc::make_mut(noncontiguous.detailed_connectivity_mut().as_mut().unwrap());
        let tap = detailed
            .tap_changers
            .iter_mut()
            .find(|tap| tap.transformer.local_id() == "T3" && tap.winding == 2)
            .unwrap();
        tap.steps[0].position = 2;
        let error = write_xiidm(&noncontiguous).unwrap_err();
        assert!(error.to_string().contains("consecutive step positions"));
        assert!(
            error
                .to_string()
                .contains("position 2 where 1 was required")
        );

        let mut missing_assigned_step = network;
        let detailed = Arc::make_mut(
            missing_assigned_step
                .detailed_connectivity_mut()
                .as_mut()
                .unwrap(),
        );
        let tap = detailed
            .tap_changers
            .iter_mut()
            .find(|tap| tap.transformer.local_id() == "T3" && tap.winding == 2)
            .unwrap();
        tap.tap_position = Some(4);
        let error = write_xiidm(&missing_assigned_step).unwrap_err();
        assert!(
            error
                .to_string()
                .contains("tapPosition 4 has no matching step")
        );
    }

    // Reduced from PowSybl's MPL-2.0 `V1_17/slackTerminalRef.xml` shape: the
    // extension is attached to a voltage level and names one terminal.
    const POWSYBL_SLACK_TERMINAL: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<iidm:network xmlns:iidm="http://www.powsybl.org/schema/iidm/1_17" xmlns:slt="http://www.powsybl.org/schema/iidm/ext/slack_terminal/1_5" id="slack" caseDate="2026-01-01T00:00:00Z" forecastDistance="0" sourceFormat="test" minimumValidationLevel="STEADY_STATE_HYPOTHESIS">
  <iidm:substation id="S">
    <iidm:voltageLevel id="VL1" nominalV="230" topologyKind="BUS_BREAKER">
      <iidm:busBreakerTopology><iidm:bus id="B1"/></iidm:busBreakerTopology>
      <iidm:generator id="G1" energySource="OTHER" minP="0" maxP="200" voltageRegulatorOn="true" targetP="100" targetV="230" bus="B1" connectableBus="B1">
        <iidm:minMaxReactiveLimits minQ="-50" maxQ="50"/>
      </iidm:generator>
    </iidm:voltageLevel>
    <iidm:voltageLevel id="VL2" nominalV="230" topologyKind="BUS_BREAKER">
      <iidm:busBreakerTopology><iidm:bus id="B2"/></iidm:busBreakerTopology>
      <iidm:generator id="G2" energySource="OTHER" minP="0" maxP="200" voltageRegulatorOn="true" targetP="80" targetV="230" bus="B2" connectableBus="B2">
        <iidm:minMaxReactiveLimits minQ="-50" maxQ="50"/>
      </iidm:generator>
      <iidm:load id="L2" loadType="UNDEFINED" p0="170" q0="30" bus="B2" connectableBus="B2"/>
    </iidm:voltageLevel>
  </iidm:substation>
  <iidm:line id="LINE" r="2" x="20" g1="0" b1="0" g2="0" b2="0" bus1="B1" connectableBus1="B1" voltageLevelId1="VL1" bus2="B2" connectableBus2="B2" voltageLevelId2="VL2"/>
  <iidm:extension id="VL2"><slt:slackTerminal id="G2"/></iidm:extension>
</iidm:network>"#;

    /// The SlackTerminal extension is the only place IIDM states a reference
    /// bus, so reading it decides `BusType::Ref` instead of the first
    /// generator default.
    #[test]
    fn slack_terminal_extension_selects_the_reference_bus() {
        let mut diagnostics = Diagnostics::new();
        let network = parse_xiidm_source(POWSYBL_SLACK_TERMINAL, &mut diagnostics).unwrap();
        let reference = network
            .buses()
            .iter()
            .find(|bus| bus.kind == BusType::Ref)
            .unwrap();
        assert_eq!(reference.uid.as_deref(), Some("B2"));
        assert_eq!(
            network
                .buses()
                .iter()
                .filter(|bus| bus.kind == BusType::Ref)
                .count(),
            1
        );
        assert!(
            !diagnostics
                .records()
                .iter()
                .any(|record| record.message().contains("no mapped slack terminal")),
            "a declared slack terminal is not a defaulted reference"
        );
    }

    /// The reference bus survives a fresh emission: the writer states it as the
    /// same extension, on the voltage level holding a connectable at that bus.
    #[test]
    fn the_reference_bus_survives_fresh_emission_as_a_slack_terminal() {
        let network = parse_xiidm_source(POWSYBL_SLACK_TERMINAL, &mut Diagnostics::new()).unwrap();
        let emission = write_xiidm(&network).unwrap();
        assert!(
            emission
                .text
                .contains(&format!("xmlns:slt=\"{SLACK_TERMINAL_NAMESPACE}\""))
        );
        assert!(
            emission
                .text
                .contains("<iidm:extension id=\"VL2\">\n    <slt:slackTerminal id=\"G2\"/>")
        );

        let mut diagnostics = Diagnostics::new();
        let back = parse_xiidm_source(&emission.text, &mut diagnostics).unwrap();
        let reference = back
            .buses()
            .iter()
            .find(|bus| bus.kind == BusType::Ref)
            .unwrap();
        assert_eq!(reference.uid.as_deref(), Some("B2"));

        let jiidm = write_jiidm(&network).unwrap();
        let older = jiidm
            .text
            .replacen("\"version\" : \"1.5\"", "\"version\" : \"1.3\"", 1);
        assert_ne!(
            older, jiidm.text,
            "the fixture must state SlackTerminal 1.3"
        );
        let back = parse_jiidm_source(&older, &mut Diagnostics::new()).unwrap();
        let reference = back
            .buses()
            .iter()
            .find(|bus| bus.kind == BusType::Ref)
            .unwrap();
        assert_eq!(reference.uid.as_deref(), Some("B2"));
    }

    /// A slack terminal naming an equipment the document does not declare is a
    /// read error, as it is in PowSybl (`TerminalRefSerDe.resolve` throws on an
    /// identifiable that is not in the network).
    #[test]
    fn a_slack_terminal_naming_unknown_equipment_is_a_read_error() {
        let source = POWSYBL_SLACK_TERMINAL.replace(
            "<slt:slackTerminal id=\"G2\"/>",
            "<slt:slackTerminal id=\"MISSING\"/>",
        );
        let error = parse_xiidm_source(&source, &mut Diagnostics::new()).unwrap_err();
        assert!(error.to_string().contains("MISSING"), "{error}");
    }

    /// A VSC converter station's reactive capability curve states a reactive
    /// minimum and maximum per active power point; one minQ/maxQ pair states a
    /// different reactive range, so the curve is written as a curve.
    #[test]
    fn a_converter_station_reactive_capability_curve_survives_fresh_emission() {
        let source = EQUIPMENT_COVERAGE.replace(
            "<iidm:minMaxReactiveLimits minQ=\"-20\" maxQ=\"20\"/></iidm:vscConverterStation>",
            "<iidm:reactiveCapabilityCurve><iidm:point p=\"0\" minQ=\"-20\" maxQ=\"20\"/><iidm:point p=\"100\" minQ=\"-5\" maxQ=\"5\"/></iidm:reactiveCapabilityCurve></iidm:vscConverterStation>",
        );
        let network = parse_xiidm_source(&source, &mut Diagnostics::new()).unwrap();
        let emission = write_xiidm(&network).unwrap();
        let station = emission
            .text
            .split("<iidm:vscConverterStation id=\"C1\"")
            .nth(1)
            .unwrap()
            .split("</iidm:vscConverterStation>")
            .next()
            .unwrap();
        assert!(
            station.contains("<iidm:reactiveCapabilityCurve>"),
            "{station}"
        );
        assert!(
            station.contains("p=\"100\" minQ=\"-5\" maxQ=\"5\""),
            "{station}"
        );
        assert!(!station.contains("minMaxReactiveLimits"), "{station}");
    }

    /// A per-unit only case states no bus nominal voltage, and XIIDM states
    /// ohms and kV. One substituted kilovolt keeps every derived value finite
    /// and returns the same per-unit model.
    #[test]
    fn buses_with_no_nominal_voltage_are_written_at_one_kilovolt() {
        let mut network = BalancedNetwork::in_memory(
            "per unit only",
            DEFAULT_BASE_MVA,
            vec![
                Bus::new(BusId::new(1), BusType::Ref, 0.0),
                Bus::new(BusId::new(2), BusType::Pq, 0.0),
            ],
            vec![Branch::new(BusId::new(1), BusId::new(2), 0.01, 0.1)],
        );
        network
            .shunts_mut()
            .push(Shunt::new(BusId::new(2), 0.0, 0.19));
        network.generators_mut().push(Generator::new(BusId::new(1)));

        let emission = write_xiidm(&network).unwrap();
        assert!(
            emission.text.contains("nominalV=\"1\""),
            "{}",
            emission.text
        );
        assert!(!emission.text.contains("NaN"), "{}", emission.text);
        assert!(!emission.text.contains("inf"), "{}", emission.text);
        assert!(emission.diagnostics.iter().any(|diagnostic| {
            diagnostic.code() == codes::EMIT_XIIDM.value_substituted.code
                && diagnostic.message().contains("state no nominal voltage")
        }));

        // The reader divides by the same substituted nominal voltage the
        // writer multiplied by, so the per unit values return unchanged up to
        // the last bit of the two conversions.
        let back = parse_xiidm_source(&emission.text, &mut Diagnostics::new()).unwrap();
        for (returned, stated) in [
            (back.branches()[0].r, 0.01),
            (back.branches()[0].x, 0.1),
            (back.shunts()[0].b, 0.19),
        ] {
            assert!(
                (returned - stated).abs() <= 1e-12 * stated.abs(),
                "{returned} is not {stated}"
            );
        }
    }

    /// A MATPOWER shaped DC line states a loss model, not a DC circuit. The
    /// resistance and converter loss factors XIIDM states are derived from it,
    /// so the delivered power at the stated setpoint survives.
    #[test]
    fn a_dc_line_loss_model_becomes_an_xiidm_converter_model() {
        let mut network = BalancedNetwork::in_memory(
            "dc loss model",
            DEFAULT_BASE_MVA,
            vec![
                Bus::new(BusId::new(1), BusType::Ref, 345.0),
                Bus::new(BusId::new(2), BusType::Pq, 345.0),
            ],
            vec![Branch::new(BusId::new(1), BusId::new(2), 0.01, 0.1)],
        );
        network.generators_mut().push(Generator::new(BusId::new(1)));
        let mut line = Hvdc::new(BusId::new(1), BusId::new(2));
        line.uid = Some("dc".to_owned());
        line.pf = 10.0;
        line.loss0 = 1.0;
        line.loss1 = 0.01;
        line.pt = Hvdc::calc_delivered_power(line.pf, line.loss0, line.loss1);
        line.pmax = 10.0;
        line.vf = 1.01;
        line.vt = 1.0;
        network.hvdc_mut().push(line);

        let emission = write_xiidm(&network).unwrap();
        assert!(
            emission.text.contains("<iidm:hvdcLine id=\"dc\""),
            "{}",
            emission.text
        );
        assert!(
            emission.text.contains("lossFactor=\"1\""),
            "{}",
            emission.text
        );

        let back = parse_xiidm_source(&emission.text, &mut Diagnostics::new()).unwrap();
        let line = &back.hvdc()[0];
        assert!((line.loss0 - 1.0).abs() < 1e-9, "{}", line.loss0);
        assert!((line.loss1 - 0.01).abs() < 1e-9, "{}", line.loss1);
        assert!((line.pt - 8.9).abs() < 1e-9, "{}", line.pt);
        assert!((line.vf - 1.01).abs() < 1e-9, "{}", line.vf);
    }

    /// A DC line whose stated received power its own loss model does not
    /// produce reports the field XIIDM has no place for.
    #[test]
    fn a_dc_line_received_power_off_its_loss_model_is_reported() {
        let mut network = BalancedNetwork::in_memory(
            "dc received power",
            DEFAULT_BASE_MVA,
            vec![
                Bus::new(BusId::new(1), BusType::Ref, 345.0),
                Bus::new(BusId::new(2), BusType::Pq, 345.0),
            ],
            vec![Branch::new(BusId::new(1), BusId::new(2), 0.01, 0.1)],
        );
        network.generators_mut().push(Generator::new(BusId::new(1)));
        let mut line = Hvdc::new(BusId::new(1), BusId::new(2));
        line.uid = Some("dc".to_owned());
        line.pf = 2.0;
        line.pt = 1.96;
        line.pmax = 10.0;
        network.hvdc_mut().push(line);

        let emission = write_xiidm(&network).unwrap();
        assert!(emission.diagnostics.iter().any(|diagnostic| {
            diagnostic.code() == codes::EMIT_XIIDM.field_dropped.code
                && diagnostic.message().contains("delivered power")
                && diagnostic
                    .message()
                    .contains("no field for the receiving end")
        }));
    }

    #[test]
    fn fresh_emission_rejects_constant_y_reactive_limits_on_all_xiidm_equipment() {
        let mut network = parse_xiidm_source(EQUIPMENT_COVERAGE, &mut Diagnostics::new()).unwrap();
        let detailed = Arc::make_mut(network.detailed_connectivity_mut().as_mut().unwrap());
        let limits = detailed
            .equipment_reactive_limits
            .iter_mut()
            .find(|limits| limits.equipment.local_id() == "G")
            .unwrap();
        limits.limits = ReactiveLimits::CapabilityCurve(ReactiveCapabilityCurve {
            curve_style: CurveStyle::ConstantYValue,
            properties: BTreeMap::new(),
            points: vec![
                ReactiveCapabilityCurvePoint {
                    active_power_mw: 0.0,
                    minimum_reactive_power_mvar: -100.0,
                    maximum_reactive_power_mvar: 100.0,
                    properties: BTreeMap::new(),
                },
                ReactiveCapabilityCurvePoint {
                    active_power_mw: 200.0,
                    minimum_reactive_power_mvar: -50.0,
                    maximum_reactive_power_mvar: 50.0,
                    properties: BTreeMap::new(),
                },
            ],
        });

        let error = write_xiidm(&network).unwrap_err();
        assert!(error.to_string().contains("generator/G"));
        assert!(error.to_string().contains("CurveStyle.constantYValue"));
        assert!(error.to_string().contains("CurveStyle.straightLineYValues"));
    }

    #[test]
    fn network_properties_survive_fresh_emission() {
        let source = BUS_BREAKER.replacen(
            "  <iidm:substation",
            "  <iidm:property name=\"owner\" value=\"RTE\"/>\n  <iidm:substation",
            1,
        );
        let network = parse_xiidm_source(&source, &mut Diagnostics::new()).unwrap();
        let detailed = network.detailed_connectivity().as_ref().unwrap();
        let component = component_id("balanced_network", "case").unwrap();
        let metadata = component_metadata(detailed, &component).unwrap();
        assert_eq!(metadata.properties["owner"], "RTE");

        let emission = write_xiidm(&network).unwrap();
        assert!(
            emission
                .text
                .contains("  <iidm:property name=\"owner\" value=\"RTE\"/>")
        );
        let reparsed = parse_xiidm_source(&emission.text, &mut Diagnostics::new()).unwrap();
        let metadata = component_metadata(
            reparsed.detailed_connectivity().as_ref().unwrap(),
            &component,
        )
        .unwrap();
        assert_eq!(metadata.properties["owner"], "RTE");
    }

    #[test]
    fn empty_node_breaker_voltage_level_is_retained() {
        let source = r#"<?xml version="1.0" encoding="UTF-8"?>
<iidm:network xmlns:iidm="http://www.powsybl.org/schema/iidm/1_17" id="empty-level" caseDate="2026-01-01T00:00:00Z" forecastDistance="0" sourceFormat="test" minimumValidationLevel="STEADY_STATE_HYPOTHESIS">
  <iidm:voltageLevel id="VL" nominalV="400" topologyKind="NODE_BREAKER">
    <iidm:nodeBreakerTopology/>
  </iidm:voltageLevel>
</iidm:network>"#;
        let source =
            powerio_core::Source::from_memory("empty.xiidm", source.as_bytes().to_vec()).unwrap();
        let module = crate::format::parse(source).unwrap();
        assert_eq!(module.value().buses().as_slice(), []);
        assert_eq!(
            module
                .value()
                .detailed_connectivity()
                .as_ref()
                .unwrap()
                .voltage_levels
                .len(),
            1
        );
        assert!(
            module
                .diagnostics()
                .iter()
                .any(|diagnostic| diagnostic.message().contains("is empty"))
        );
    }

    #[test]
    fn fresh_emission_is_xiidm_1_17_and_reparses() {
        let network = parse_xiidm_source(BUS_BREAKER, &mut Diagnostics::new()).unwrap();
        let emission = write_xiidm(&network).unwrap();
        assert!(emission.text.contains(NAMESPACE));
        let reparsed = parse_xiidm_source(&emission.text, &mut Diagnostics::new()).unwrap();
        assert_eq!(reparsed.buses().len(), network.buses().len());
        assert_eq!(reparsed.loads().len(), network.loads().len());
        assert_eq!(reparsed.generators().len(), network.generators().len());
    }

    #[test]
    fn cross_substation_transformers_join_output_containers() {
        let source = BUS_BREAKER.replace(
            "    <iidm:voltageLevel id=\"VL2\"",
            "  </iidm:substation>\n  <iidm:substation id=\"S2\">\n    <iidm:voltageLevel id=\"VL2\"",
        );
        let mut network = parse_xiidm_source(&source, &mut Diagnostics::new()).unwrap();
        network.branches_mut()[0].tap = 1.1;

        let emission = write_xiidm(&network).unwrap();
        assert_eq!(emission.text.matches("<iidm:substation ").count(), 1);
        assert!(emission.text.contains("<iidm:twoWindingsTransformer"));
        assert!(!emission.text.contains("<iidm:line"));
        assert!(emission.diagnostics.iter().any(|diagnostic| {
            diagnostic.code() == codes::EMIT_XIIDM.value_collapsed.code
                && diagnostic.message().contains("different substations")
        }));

        let reparsed = parse_xiidm_source(&emission.text, &mut Diagnostics::new()).unwrap();
        assert_f64_close(reparsed.branches()[0].calc_effective_tap(), 1.1);
    }

    #[test]
    fn transformer_shunt_keeps_both_terminal_charging_values() {
        let source = BUS_BREAKER.replace(
            "    <iidm:voltageLevel id=\"VL2\"",
            "  </iidm:substation>\n  <iidm:substation id=\"S2\">\n    <iidm:voltageLevel id=\"VL2\"",
        );
        let mut network = parse_xiidm_source(&source, &mut Diagnostics::new()).unwrap();
        let branch = &mut network.branches_mut()[0];
        branch.tap = 1.02;
        branch.b = 0.2;
        branch.charging = Some(BranchCharging::new(0.0, 0.1, 0.0, 0.1));

        let emission = write_xiidm(&network).unwrap();
        assert!(emission.diagnostics.iter().any(|diagnostic| {
            diagnostic.code() == codes::EMIT_XIIDM.value_collapsed.code
                && diagnostic.message().contains("to-side charging")
        }));
        let reparsed = parse_xiidm_source(&emission.text, &mut Diagnostics::new()).unwrap();
        assert_f64_close(reparsed.branches()[0].calc_total_charging_b(), 0.2);
    }

    #[test]
    fn fresh_emission_preserves_line_transformer_and_hvdc_names() {
        let transformer = r#"    <iidm:twoWindingsTransformer id="T2" name="Named transformer" r="1" x="10" g="0" b="0" ratedU1="230" ratedU2="230" bus1="B1" connectableBus1="B1" voltageLevelId1="VL1" bus2="B2" connectableBus2="B2" voltageLevelId2="VL2"/>
"#;
        let source = BUS_BREAKER
            .replace(
                "  </iidm:substation>\n",
                &format!("{transformer}  </iidm:substation>\n"),
            )
            .replace(
                "<iidm:line id=\"LINE\"",
                "<iidm:line id=\"LINE\" name=\"Named line\"",
            );
        let network = parse_xiidm_source(&source, &mut Diagnostics::new()).unwrap();
        let emission = write_xiidm(&network).unwrap();
        assert!(
            emission
                .text
                .contains("<iidm:line id=\"LINE\" name=\"Named line\"")
        );
        assert!(
            emission
                .text
                .contains("<iidm:twoWindingsTransformer id=\"T2\" name=\"Named transformer\"")
        );

        let source = EQUIPMENT_COVERAGE.replace(
            "<iidm:hvdcLine id=\"DC\"",
            "<iidm:hvdcLine id=\"DC\" name=\"Named HVDC line\"",
        );
        let network = parse_xiidm_source(&source, &mut Diagnostics::new()).unwrap();
        let emission = write_xiidm(&network).unwrap();
        assert!(
            emission
                .text
                .contains("<iidm:hvdcLine id=\"DC\" name=\"Named HVDC line\"")
        );
    }

    #[test]
    fn fresh_emission_preserves_each_branch_terminal_connection() {
        let source = BUS_BREAKER.replace(
            "bus2=\"B2\" connectableBus2=\"B2\"",
            "connectableBus2=\"B2\"",
        );
        let network = parse_xiidm_source(&source, &mut Diagnostics::new()).unwrap();
        let emission = write_xiidm(&network).unwrap();
        let line = emission
            .text
            .lines()
            .find(|line| line.contains("<iidm:line"))
            .unwrap();
        assert!(line.contains("bus1=\"B1\""));
        assert!(line.contains("connectableBus1=\"B1\""));
        assert!(!line.contains("bus2=\"B2\""));
        assert!(line.contains("connectableBus2=\"B2\""));
    }

    #[test]
    fn partial_terminal_power_values_remain_partial() {
        let source = BUS_BREAKER.replace(
            "voltageLevelId2=\"VL2\"/>",
            "voltageLevelId2=\"VL2\" p1=\"12.5\"/>",
        );
        let network = parse_xiidm_source(&source, &mut Diagnostics::new()).unwrap();
        assert!(network.branches()[0].solution.is_none());
        let detailed = network.detailed_connectivity().as_ref().unwrap();
        let first = detailed
            .terminals
            .iter()
            .find(|terminal| terminal.equipment.local_id() == "LINE" && terminal.terminal == 1)
            .unwrap();
        assert_eq!(first.active_power_mw, Some(12.5));
        assert_eq!(first.reactive_power_mvar, None);
        let emission = write_xiidm(&network).unwrap();
        let line = emission
            .text
            .lines()
            .find(|line| line.contains("<iidm:line"))
            .unwrap();
        assert!(line.contains("p1=\"12.5\""));
        assert!(!line.contains("q1="));
        assert!(!line.contains("p2="));
        assert!(!line.contains("q2="));
    }

    #[test]
    fn absent_hvdc_converter_terminal_power_remains_absent() {
        let network = parse_xiidm_source(EQUIPMENT_COVERAGE, &mut Diagnostics::new()).unwrap();
        let detailed = network.detailed_connectivity().as_ref().unwrap();
        let second = detailed
            .terminals
            .iter()
            .find(|terminal| terminal.equipment.local_id() == "C2" && terminal.terminal == 1)
            .unwrap();
        assert_eq!(second.active_power_mw, None);
        assert_eq!(second.reactive_power_mvar, None);

        let emission = write_xiidm(&network).unwrap();
        let converter = emission
            .text
            .lines()
            .find(|line| line.contains("<iidm:vscConverterStation id=\"C2\""))
            .unwrap();
        assert!(!converter.contains(" p="));
        assert!(!converter.contains(" q="));

        let reparsed = parse_xiidm_source(&emission.text, &mut Diagnostics::new()).unwrap();
        let reparsed = reparsed.detailed_connectivity().as_ref().unwrap();
        let second = reparsed
            .terminals
            .iter()
            .find(|terminal| terminal.equipment.local_id() == "C2" && terminal.terminal == 1)
            .unwrap();
        assert_eq!(second.active_power_mw, None);
        assert_eq!(second.reactive_power_mvar, None);
    }

    #[test]
    fn iidm_is_input_only_and_normalizes_to_xiidm() {
        let source = powerio_core::Source::from_memory("case.xml", BUS_BREAKER.as_bytes().to_vec())
            .unwrap()
            .with_format(powerio_core::FormatId::new("iidm").unwrap());
        let module = crate::format::parse(source).unwrap();
        assert_eq!(module.value().source_format(), SourceFormat::Xiidm);
        assert_eq!(module.source().unwrap().format().unwrap().as_str(), "xiidm");
        assert_eq!(crate::format::parse_target_format("iidm"), None);
        assert_eq!(
            crate::format::parse_target_format("xiidm"),
            Some(crate::format::TargetFormat::Xiidm)
        );
    }

    #[test]
    fn xml_namespace_detects_xiidm_without_a_format_hint() {
        let source =
            powerio_core::Source::from_memory("case.xml", BUS_BREAKER.as_bytes().to_vec()).unwrap();
        let module = crate::format::parse(source).unwrap();
        assert_eq!(module.value().source_format(), SourceFormat::Xiidm);
        assert_eq!(module.source().unwrap().format().unwrap().as_str(), "xiidm");
    }

    #[test]
    fn node_breaker_fresh_emission_retains_detailed_topology() {
        let network = parse_xiidm_source(NODE_BREAKER, &mut Diagnostics::new()).unwrap();
        let emission = write_xiidm(&network).unwrap();
        let reparsed = parse_xiidm_source(&emission.text, &mut Diagnostics::new()).unwrap();
        let detailed = reparsed.detailed_connectivity().as_ref().unwrap();
        assert_eq!(detailed.connectivity_nodes.len(), 3);
        assert_eq!(detailed.busbar_sections.len(), 1);
        assert_eq!(detailed.switches.len(), 1);
        assert_eq!(detailed.internal_connections.len(), 1);
    }

    #[test]
    fn balanced_switches_survive_fresh_xiidm_without_detailed_connectivity() {
        let mut network = parse_xiidm_source(BUS_BREAKER, &mut Diagnostics::new()).unwrap();
        *network.detailed_connectivity_mut() = None;
        let from = network.buses()[0].id;
        let to = network.buses()[1].id;
        let mut switch = Switch::new(from, to, false);
        switch.uid = Some("coupler".into());
        switch.thermal_rating = Some(100.0);
        switch.current_rating = Some(500.0);
        switch.pf = Some(10.0);
        switch.qf = Some(2.0);
        switch.pt = Some(-9.8);
        switch.qt = Some(-1.9);
        network.switches_mut().push(switch);

        let emission = write_xiidm(&network).unwrap();
        assert!(emission.text.contains(
            "<iidm:switch id=\"coupler\" kind=\"BREAKER\" open=\"true\" retained=\"true\""
        ));
        assert!(emission.diagnostics.iter().any(|diagnostic| {
            diagnostic.code() == codes::EMIT_XIIDM.value_defaulted.code
                && diagnostic.message().contains("physical switch kind")
                && diagnostic.message().contains("breakers")
        }));
        let dropped = emission
            .diagnostics
            .iter()
            .find(|diagnostic| {
                diagnostic.code() == codes::EMIT_XIIDM.field_dropped.code
                    && diagnostic.message().contains("switch/coupler")
            })
            .expect("unrepresentable switch fields are diagnosed")
            .message();
        for field in [
            "thermal rating",
            "current rating",
            "from-side active power",
            "from-side reactive power",
            "to-side active power",
            "to-side reactive power",
        ] {
            assert!(dropped.contains(field), "missing `{field}` in `{dropped}`");
        }

        let reparsed = parse_xiidm_source(&emission.text, &mut Diagnostics::new()).unwrap();
        assert_eq!(reparsed.switches().len(), 1);
        assert_eq!(reparsed.switches()[0].uid.as_deref(), Some("coupler"));
        assert!(!reparsed.switches()[0].closed);
        let detailed = reparsed.detailed_connectivity().as_deref().unwrap();
        assert_eq!(detailed.switches.len(), 1);
        assert_eq!(detailed.switches[0].kind, SwitchKind::Breaker);
        assert!(detailed.switches[0].open);
    }

    #[test]
    fn metadata_only_detailed_connectivity_derives_a_writable_hierarchy() {
        let mut network = parse_xiidm_source(BUS_BREAKER, &mut Diagnostics::new()).unwrap();
        let metadata = network
            .detailed_connectivity()
            .as_ref()
            .unwrap()
            .component_metadata
            .clone();
        *network.detailed_connectivity_mut() = Some(Arc::new(DetailedConnectivity {
            component_metadata: metadata,
            ..DetailedConnectivity::default()
        }));

        let emission = write_xiidm(&network).unwrap();
        assert!(emission.diagnostics.iter().any(|diagnostic| {
            diagnostic.code() == codes::EMIT_XIIDM.value_defaulted.code
                && diagnostic.message().contains("hierarchy was derived")
        }));
        let reparsed = parse_xiidm_source(&emission.text, &mut Diagnostics::new()).unwrap();
        assert_ne!(
            reparsed
                .detailed_connectivity()
                .as_ref()
                .unwrap()
                .voltage_levels
                .as_slice(),
            []
        );
    }

    #[test]
    fn dc_only_detailed_connectivity_needs_no_ac_voltage_level() {
        let source = r#"<?xml version="1.0" encoding="UTF-8"?>
<iidm:network xmlns:iidm="http://www.powsybl.org/schema/iidm/1_17" id="dc-only" caseDate="2026-01-01T00:00:00Z" forecastDistance="0" sourceFormat="test" minimumValidationLevel="STEADY_STATE_HYPOTHESIS">
  <iidm:dcNode id="N1" nominalV="500"/>
  <iidm:dcNode id="N2" nominalV="500"/>
  <iidm:dcSwitch id="S" dcNode1="N1" dcNode2="N2" kind="BREAKER" open="false" r="0"/>
</iidm:network>"#;
        let network = parse_xiidm_source(source, &mut Diagnostics::new()).unwrap();

        let emission = write_xiidm(&network).unwrap();
        assert!(emission.text.contains("<iidm:dcNode"));
        assert!(emission.text.contains("<iidm:dcSwitch"));
        assert!(!emission.diagnostics.iter().any(|diagnostic| {
            diagnostic.code() == codes::EMIT_XIIDM.value_defaulted.code
                && diagnostic.message().contains("hierarchy was derived")
        }));
    }

    #[test]
    fn fresh_emission_rejects_dangling_detailed_topology_references() {
        let mut network = parse_xiidm_source(NODE_BREAKER, &mut Diagnostics::new()).unwrap();
        let detailed = Arc::make_mut(network.detailed_connectivity_mut().as_mut().unwrap());
        detailed.connectivity_nodes[0].voltage_level =
            component_id("voltage_level", "missing").unwrap();

        let error = write_xiidm(&network).unwrap_err().to_string();
        assert!(error.contains("network validation failed before XIIDM emission"));
        assert!(error.contains("references unknown voltage level"));
    }

    #[test]
    fn node_breaker_emission_keeps_a_disconnected_terminals_physical_node() {
        let mut network = parse_xiidm_source(NODE_BREAKER, &mut Diagnostics::new()).unwrap();
        let detailed = Arc::make_mut(network.detailed_connectivity_mut().as_mut().unwrap());
        let generator_terminal = detailed
            .terminals
            .iter_mut()
            .find(|terminal| {
                terminal.equipment.component_type() == "generator"
                    && terminal.equipment.local_id() == "G"
            })
            .unwrap();
        generator_terminal.connected = false;
        let node_number = detailed
            .connectivity_nodes
            .iter()
            .find(|node| node.component == *generator_terminal.node.as_ref().unwrap())
            .and_then(|node| node.node_number)
            .unwrap();

        let emission = write_xiidm(&network).unwrap();
        let generator = emission
            .text
            .lines()
            .find(|line| line.contains("<iidm:generator id=\"G\""))
            .unwrap();
        assert!(generator.contains(&format!(" node=\"{node_number}\"")));
        parse_xiidm_source(&emission.text, &mut Diagnostics::new()).unwrap();
    }

    #[test]
    fn maps_three_winding_hvdc_and_operational_limits() {
        let mut diagnostics = Diagnostics::new();
        let network = parse_xiidm_source(EQUIPMENT_COVERAGE, &mut diagnostics).unwrap();
        let unmapped_limit_properties = diagnostics
            .records()
            .iter()
            .filter(|diagnostic| diagnostic.code() == "READ.XIIDM.FIELD_UNMAPPED")
            .map(powerio_core::Diagnostic::message)
            .filter(|message| message.contains("operational limits group `normal`"))
            .collect::<Vec<_>>();
        assert_eq!(unmapped_limit_properties.len(), 2);
        assert!(
            unmapped_limit_properties
                .iter()
                .any(|message| message.contains("`limit-set=seasonal` on `apparentPowerLimits`"))
        );
        assert!(
            unmapped_limit_properties
                .iter()
                .any(|message| message.contains("`cause=contingency` on `temporaryLimit`"))
        );
        let unmapped_fields = diagnostics
            .records()
            .iter()
            .filter(|diagnostic| diagnostic.code() == "READ.XIIDM.FIELD_UNMAPPED")
            .map(powerio_core::Diagnostic::message)
            .collect::<Vec<_>>();
        assert!(
            unmapped_fields
                .iter()
                .any(|message| message.contains("`tap-kind=ratio`")
                    && message.contains("`ratioTapChanger2`"))
        );
        assert!(
            unmapped_fields
                .iter()
                .any(|message| message.contains("`step-label=nominal`")
                    && message.contains("`step`"))
        );
        assert_eq!(network.branches().len(), 1);
        assert_eq!(network.transformers_3w().len(), 1);
        assert_eq!(network.hvdc().len(), 1);

        let branch = &network.branches()[0];
        assert_f64_close(branch.rate_a, 110.0);
        assert_f64_close(branch.rate_b, 140.0);
        assert_f64_close(branch.rate_c, 160.0);
        assert_f64_close(branch.current_ratings.unwrap().c_rating_a, 450.0);
        assert_eq!(branch.rating_sets.len(), 1);
        assert_eq!(branch.rating_sets[0].name, "summer");
        assert_f64_close(branch.rating_sets[0].rate_mva, 100.0);

        let transformer = &network.transformers_3w()[0];
        assert!((transformer.z[0].r - 0.11).abs() < 1e-12);
        assert!((transformer.windings[1].tap - 1.0 / 1.05).abs() < 1e-12);
        assert_f64_close(transformer.windings[0].rate_a, 90.0);

        let hvdc = &network.hvdc()[0];
        assert_f64_close(hvdc.pf, 100.0);
        assert_f64_close(hvdc.pmax, 150.0);
        assert!((hvdc.loss1 - 0.02).abs() < 1e-12);
        assert!(hvdc.pt < hvdc.pf);

        let emission = write_xiidm(&network).unwrap();
        assert!(emission.text.contains("<iidm:threeWindingsTransformer"));
        assert!(emission.text.contains("<iidm:vscConverterStation"));
        assert!(emission.text.contains("voltageRegulatorOn=\"false\""));
        assert!(emission.text.contains("<iidm:hvdcLine"));
        assert!(emission.text.contains("<iidm:operationalLimitsGroup1"));
        assert!(
            emission
                .text
                .contains("operationalLimitsGroup1 id=\"seasonal\"")
        );
        assert!(emission.text.contains("permanentLimitName=\"summer\""));
        assert!(
            emission
                .text
                .contains("selectedOperationalLimitsGroupIds1=\"normal\"")
        );
        assert!(
            !emission
                .text
                .contains("selectedOperationalLimitsGroupIds1=\"powerio\"")
        );
        assert!(!emission.text.contains("limit-set"));
        assert!(!emission.text.contains("contingency"));
        assert!(!emission.text.contains("tap-kind"));
        assert!(!emission.text.contains("step-label"));
        let reparsed = parse_xiidm_source(&emission.text, &mut Diagnostics::new()).unwrap();
        assert_eq!(reparsed.transformers_3w().len(), 1);
        assert_eq!(reparsed.hvdc().len(), 1);
        assert_f64_close(reparsed.branches()[0].rate_a, 110.0);
        assert_eq!(reparsed.branches()[0].rating_sets, branch.rating_sets);

        let mut without_hierarchy = network.clone();
        *without_hierarchy.detailed_connectivity_mut() = None;
        let derived = write_xiidm(&without_hierarchy).unwrap();
        assert!(derived.text.contains("<iidm:threeWindingsTransformer"));
        assert!(derived.text.contains("<iidm:hvdcLine"));
        let reparsed_derived = parse_xiidm_source(&derived.text, &mut Diagnostics::new()).unwrap();
        assert_eq!(reparsed_derived.transformers_3w().len(), 1);
        assert_eq!(reparsed_derived.hvdc().len(), 1);
    }

    /// The DC circuit fields a source may not state are derived from the DC
    /// line's own loss model rather than refused, and the derivation keeps the
    /// power the line delivers.
    #[test]
    fn xiidm_hvdc_emission_derives_the_dc_circuit_fields_a_source_omits() {
        let network = parse_xiidm_source(EQUIPMENT_COVERAGE, &mut Diagnostics::new()).unwrap();
        let stated = &network.hvdc()[0];
        let (loss0, loss1, delivered) = (stated.loss0, stated.loss1, stated.pt);

        let mut without_dc_circuit = network.clone();
        let line = &mut without_dc_circuit.hvdc_mut()[0];
        line.nominal_voltage_kv = None;
        line.resistance_ohm = None;
        line.converters_mode = None;
        line.converter1 = None;
        line.converter2 = None;
        let emission = write_xiidm(&without_dc_circuit).unwrap();
        assert!(emission.text.contains("<iidm:hvdcLine id=\"DC\""));

        let back = parse_xiidm_source(&emission.text, &mut Diagnostics::new()).unwrap();
        let line = &back.hvdc()[0];
        assert!((line.loss0 - loss0).abs() < 1e-9, "{} {loss0}", line.loss0);
        assert!((line.loss1 - loss1).abs() < 1e-9, "{} {loss1}", line.loss1);
        assert!(
            (line.pt - delivered).abs() < 1e-9,
            "{} {delivered}",
            line.pt
        );
    }

    #[test]
    fn xiidm_hvdc_emission_refuses_missing_required_values() {
        let network = parse_xiidm_source(EQUIPMENT_COVERAGE, &mut Diagnostics::new()).unwrap();

        let mut missing_regulation_flag = network.clone();
        missing_regulation_flag.hvdc_mut()[0]
            .converter1
            .as_mut()
            .unwrap()
            .voltage_regulator_on = None;
        let error = write_xiidm(&missing_regulation_flag).unwrap_err();
        assert!(error.to_string().contains("voltageRegulatorOn"));

        let mut missing_power_factor = network;
        let converter = missing_power_factor.hvdc_mut()[0]
            .converter1
            .as_mut()
            .unwrap();
        converter.kind = HvdcConverterKind::Lcc;
        converter.power_factor = None;
        let error = write_xiidm(&missing_power_factor).unwrap_err();
        assert!(error.to_string().contains("powerFactor"));
    }

    #[test]
    fn xiidm_hvdc_emission_does_not_invent_optional_vsc_setpoints() {
        let mut network = parse_xiidm_source(EQUIPMENT_COVERAGE, &mut Diagnostics::new()).unwrap();
        let converter = network.hvdc_mut()[0].converter1.as_mut().unwrap();
        converter.voltage_setpoint_kv = None;
        converter.reactive_power_setpoint_mvar = None;

        let emission = write_xiidm(&network).unwrap();
        let station = emission
            .text
            .lines()
            .find(|line| line.contains("<iidm:vscConverterStation id=\"C1\""))
            .unwrap();
        assert!(station.contains("voltageRegulatorOn="));
        assert!(!station.contains("voltageSetpoint="));
        assert!(!station.contains("reactivePowerSetpoint="));
    }

    #[test]
    fn rejects_missing_selected_operational_limits_group() {
        let missing = EQUIPMENT_COVERAGE.replacen(
            "selectedOperationalLimitsGroupIds1=\"normal\"",
            "selectedOperationalLimitsGroupIds1=\"missing\"",
            1,
        );
        let error = parse_xiidm_source(&missing, &mut Diagnostics::new()).unwrap_err();
        assert!(
            error
                .to_string()
                .contains("missing operational limits group")
        );
    }

    #[test]
    fn absent_operational_limit_selection_does_not_select_a_group() {
        let source = EQUIPMENT_COVERAGE.replace(
            " selectedOperationalLimitsGroupIds1=\"normal\" selectedOperationalLimitsGroupIds2=\"normal\"",
            "",
        );
        let network = parse_xiidm_source(&source, &mut Diagnostics::new()).unwrap();
        assert_eq!(network.branches()[0].rate_a, f64::INFINITY);
        let groups = &network
            .detailed_connectivity()
            .as_ref()
            .unwrap()
            .operational_limit_groups;
        assert!(
            groups
                .iter()
                .filter(|group| group.equipment.local_id() == "L")
                .all(|group| !group.selected)
        );
        let emission = write_xiidm(&network).unwrap();
        let line = emission
            .text
            .lines()
            .find(|line| line.contains("<iidm:line"))
            .unwrap();
        assert!(!line.contains("selectedOperationalLimitsGroupIds"));
    }

    #[test]
    fn maps_and_emits_xiidm_physical_dc_equipment() {
        let source = r#"<?xml version="1.0" encoding="UTF-8"?>
<iidm:network xmlns:iidm="http://www.powsybl.org/schema/iidm/1_17" id="dc" caseDate="2026-01-01T00:00:00Z" forecastDistance="0" sourceFormat="test" minimumValidationLevel="STEADY_STATE_HYPOTHESIS">
  <iidm:dcNode id="N1" name="first" fictitious="true" nominalV="500" v="498"><iidm:alias type="source">n-1</iidm:alias><iidm:property name="owner" value="RTE"/></iidm:dcNode>
  <iidm:dcNode id="N2" nominalV="500"/>
  <iidm:dcSwitch id="S" dcNode1="N1" dcNode2="N2" kind="DISCONNECTOR" open="true" r="0.9"/>
  <iidm:dcGround id="G" dcNode="N1" r="0.1" connected="false"/>
  <iidm:dcLine id="L" dcNode1="N1" dcNode2="N2" r="4" connected1="true" connected2="true" dcP1="100" dcI1="200" dcP2="-98" dcI2="-195"/>
</iidm:network>"#;
        let network = parse_xiidm_source(source, &mut Diagnostics::new()).unwrap();
        assert_eq!(network.buses().as_slice(), []);
        let detailed = network.detailed_connectivity().as_ref().unwrap();
        assert_eq!(detailed.dc_nodes.len(), 2);
        assert_eq!(detailed.dc_grounds.len(), 1);
        assert_eq!(detailed.dc_lines.len(), 1);
        assert_eq!(detailed.dc_switches.len(), 1);
        assert_eq!(detailed.dc_nodes[0].nominal_voltage_kv, Some(500.0));
        assert_eq!(detailed.dc_grounds[0].resistance_ohm, Some(0.1));
        assert_eq!(detailed.dc_lines[0].resistance_ohm, Some(4.0));
        assert_eq!(detailed.dc_switches[0].open, Some(true));
        assert_eq!(detailed.dc_lines[0].dc_terminal1.current_a, Some(200.0));
        let metadata = component_metadata(detailed, &detailed.dc_nodes[0].component).unwrap();
        assert!(metadata.fictitious);
        assert_eq!(metadata.aliases[0].value, "n-1");
        assert_eq!(metadata.properties["owner"], "RTE");

        let restored = crate::network::serde_round_trip(&network);
        assert_eq!(restored.buses().as_slice(), []);
        assert_eq!(
            restored.detailed_connectivity().as_ref().unwrap().dc_nodes,
            detailed.dc_nodes
        );

        let emission = write_xiidm(&network).unwrap();
        assert!(emission.text.contains("<iidm:dcNode"));
        assert!(emission.text.contains("<iidm:dcSwitch"));
        assert!(emission.text.contains("<iidm:dcGround"));
        assert!(emission.text.contains("<iidm:dcLine"));
        let reparsed = parse_xiidm_source(&emission.text, &mut Diagnostics::new()).unwrap();
        let reparsed = reparsed.detailed_connectivity().as_ref().unwrap();
        assert_eq!(reparsed.dc_nodes, detailed.dc_nodes);
        assert_eq!(reparsed.dc_grounds, detailed.dc_grounds);
        assert_eq!(reparsed.dc_lines, detailed.dc_lines);
        assert_eq!(reparsed.dc_switches, detailed.dc_switches);

        let mut missing_nominal_voltage = network.clone();
        let detailed = std::sync::Arc::make_mut(
            missing_nominal_voltage
                .detailed_connectivity_mut()
                .as_mut()
                .unwrap(),
        );
        detailed.dc_nodes[0].nominal_voltage_kv = None;
        let error = write_xiidm(&missing_nominal_voltage).unwrap_err();
        assert!(matches!(error, Error::Emit { .. }));
        assert!(error.to_string().contains("nominalV"));
    }

    #[test]
    fn maps_and_emits_xiidm_physical_ac_dc_converters() {
        let source = r#"<?xml version="1.0" encoding="UTF-8"?>
<iidm:network xmlns:iidm="http://www.powsybl.org/schema/iidm/1_17" id="converters" caseDate="2026-01-01T00:00:00Z" forecastDistance="0" sourceFormat="test" minimumValidationLevel="STEADY_STATE_HYPOTHESIS">
  <iidm:dcNode id="N1" nominalV="500"/>
  <iidm:dcNode id="N2" nominalV="500"/>
  <iidm:substation id="S">
    <iidm:voltageLevel id="VL" nominalV="400" topologyKind="BUS_BREAKER">
      <iidm:busBreakerTopology><iidm:bus id="B1"/><iidm:bus id="B2"/></iidm:busBreakerTopology>
      <iidm:voltageSourceConverter id="VSC" dcNode1="N1" dcConnected1="true" dcNode2="N2" dcConnected2="false" idleLoss="2" switchingLoss="0.2" resistiveLoss="0.000002" controlMode="P_PCC_DROOP" targetP="301" targetVdc="502" bus1="B1" connectableBus1="B1" bus2="B2" connectableBus2="B2" p1="-100" q2="-200.8" dcP1="-102" dcI2="202" voltageRegulatorOn="true" voltageSetpoint="397">
        <iidm:pccTerminal id="VSC" number="ONE"/>
        <iidm:droopCurve><iidm:segment minV="-100" maxV="100" k="-5"/></iidm:droopCurve>
        <iidm:reactiveCapabilityCurve><iidm:property name="curve" value="retained"/><iidm:point p="-200" minQ="-190" maxQ="192"><iidm:property name="point" value="one"/></iidm:point><iidm:point p="200" minQ="-189" maxQ="191"/></iidm:reactiveCapabilityCurve>
      </iidm:voltageSourceConverter>
      <iidm:lineCommutatedConverter id="LCC" dcNode1="N1" dcConnected1="false" dcNode2="N2" dcConnected2="false" idleLoss="0" switchingLoss="0" resistiveLoss="0" controlMode="V_DC" targetVdc="502" connectableBus1="B1" reactiveModel="FIXED_POWER_FACTOR" powerFactor="0.92">
        <iidm:pccTerminal id="LCC" number="ONE"/>
      </iidm:lineCommutatedConverter>
    </iidm:voltageLevel>
  </iidm:substation>
</iidm:network>"#;
        let network = parse_xiidm_source(source, &mut Diagnostics::new()).unwrap();
        let detailed = network.detailed_connectivity().as_ref().unwrap();
        assert_eq!(detailed.voltage_source_converters.len(), 1);
        assert_eq!(detailed.line_commutated_converters.len(), 1);
        assert_eq!(detailed.terminals.len(), 3);
        let vsc = &detailed.voltage_source_converters[0];
        assert_eq!(
            vsc.control_mode,
            Some(AcDcConverterControlMode::ActivePowerAtPccAndDcVoltageDroopCurve)
        );
        assert_eq!(vsc.voltage_regulator_on, Some(true));
        assert_eq!(vsc.dc_terminal1.active_power_mw, Some(-102.0));
        assert_eq!(vsc.dc_terminal2.current_a, Some(202.0));
        let Some(ReactiveLimits::CapabilityCurve(curve)) = &vsc.reactive_limits else {
            panic!("expected reactive capability curve");
        };
        assert_eq!(curve.curve_style, CurveStyle::StraightLineYValues);
        assert_eq!(curve.properties["curve"], "retained");
        assert_eq!(curve.points[0].properties["point"], "one");

        let emission = write_xiidm(&network).unwrap();
        assert!(emission.text.contains("<iidm:voltageSourceConverter"));
        assert!(emission.text.contains("<iidm:lineCommutatedConverter"));
        assert!(emission.text.contains("number=\"ONE\""));
        assert!(
            emission
                .text
                .lines()
                .filter(|line| line.contains("<iidm:bus id="))
                .all(|line| !line.contains(" v=") && !line.contains(" angle="))
        );
        let reparsed = parse_xiidm_source(&emission.text, &mut Diagnostics::new()).unwrap();
        let reparsed = reparsed.detailed_connectivity().as_ref().unwrap();
        assert_eq!(
            reparsed.voltage_source_converters,
            detailed.voltage_source_converters
        );
        assert_eq!(
            reparsed.line_commutated_converters,
            detailed.line_commutated_converters
        );

        let mut converter_limits = network.clone();
        let detailed = std::sync::Arc::make_mut(
            converter_limits
                .detailed_connectivity_mut()
                .as_mut()
                .unwrap(),
        );
        detailed.voltage_source_converters[0].minimum_active_power_mw = Some(-250.0);
        detailed.line_commutated_converters[0].maximum_active_power_mw = Some(250.0);
        let emission = write_xiidm(&converter_limits).unwrap();
        let dropped_limits = emission
            .diagnostics
            .iter()
            .filter(|diagnostic| diagnostic.code() == codes::EMIT_XIIDM.field_dropped.code)
            .collect::<Vec<_>>();
        assert_eq!(dropped_limits.len(), 2);
        assert!(
            dropped_limits
                .iter()
                .any(|diagnostic| diagnostic.message().contains("VSC")
                    && diagnostic.message().contains("minimum active power"))
        );
        assert!(
            dropped_limits
                .iter()
                .any(|diagnostic| diagnostic.message().contains("LCC")
                    && diagnostic.message().contains("maximum active power"))
        );

        let mut constant_curve = network.clone();
        let detailed =
            std::sync::Arc::make_mut(constant_curve.detailed_connectivity_mut().as_mut().unwrap());
        let Some(ReactiveLimits::CapabilityCurve(curve)) = detailed.voltage_source_converters[0]
            .reactive_limits
            .as_mut()
        else {
            panic!("expected reactive capability curve");
        };
        curve.curve_style = CurveStyle::ConstantYValue;
        let error = write_xiidm(&constant_curve).unwrap_err();
        assert!(matches!(error, Error::Emit { .. }));
        assert!(error.to_string().contains("CurveStyle.constantYValue"));
        assert!(error.to_string().contains("CurveStyle.straightLineYValues"));

        let mut missing_reactive_limits = network.clone();
        let detailed = std::sync::Arc::make_mut(
            missing_reactive_limits
                .detailed_connectivity_mut()
                .as_mut()
                .unwrap(),
        );
        detailed.voltage_source_converters[0].reactive_limits = None;
        let error = write_xiidm(&missing_reactive_limits).unwrap_err();
        assert!(matches!(error, Error::Emit { .. }));
        assert!(error.to_string().contains("reactive limits"));
    }

    /// The reduced-model station states its reactive setpoint as an
    /// injection into the AC bus (PowSybl `vscConverterStation`), and its
    /// limits bound that injection: a negative setpoint and asymmetric limits
    /// read and write back with their signs.
    #[test]
    fn a_converter_station_reactive_setpoint_and_limits_keep_the_injection_sign() {
        let station = r#"<iidm:vscConverterStation id="C2" lossFactor="1" voltageRegulatorOn="false" reactivePowerSetpoint="3" bus="B2" connectableBus="B2"><iidm:minMaxReactiveLimits minQ="-10" maxQ="10"/></iidm:vscConverterStation>"#;
        let signed = station
            .replace(
                r#"reactivePowerSetpoint="3""#,
                r#"reactivePowerSetpoint="-7""#,
            )
            .replace(r#"minQ="-10" maxQ="10""#, r#"minQ="-30" maxQ="12""#);
        assert_eq!(EQUIPMENT_COVERAGE.matches(station).count(), 1);
        let source = EQUIPMENT_COVERAGE.replacen(station, &signed, 1);
        let network = parse_xiidm_source(&source, &mut Diagnostics::new()).unwrap();
        let hvdc = &network.hvdc()[0];
        let converter = hvdc.converter2.as_ref().unwrap();
        assert_eq!(
            converter.component,
            component_id("hvdc_converter", "C2").unwrap()
        );
        assert_eq!(converter.reactive_power_setpoint_mvar, Some(-7.0));
        assert_f64_close(hvdc.qt, -7.0);
        assert_f64_close(hvdc.qmint, -30.0);
        assert_f64_close(hvdc.qmaxt, 12.0);

        let emission = write_xiidm(&network).unwrap();
        let written = emission
            .text
            .lines()
            .find(|line| line.contains("<iidm:vscConverterStation id=\"C2\""))
            .unwrap();
        assert!(
            written.contains("reactivePowerSetpoint=\"-7\""),
            "{written}"
        );
        assert!(emission.text.contains("minQ=\"-30\" maxQ=\"12\""));
        let reparsed = parse_xiidm_source(&emission.text, &mut Diagnostics::new()).unwrap();
        assert_eq!(reparsed.hvdc()[0].converter2, hvdc.converter2);
        assert_f64_close(reparsed.hvdc()[0].qt, -7.0);
    }

    /// The detailed converter states its reactive setpoint in load
    /// convention at the point of common coupling (PowSybl
    /// `voltageSourceConverter`, as CGMES `VsConverter.targetQpcc`), and its
    /// capability curve bounds that withdrawal: a negative setpoint and an
    /// asymmetric curve read and write back with their signs.
    #[test]
    fn a_detailed_converter_reactive_setpoint_and_curve_keep_the_load_sign() {
        let source = r#"<?xml version="1.0" encoding="UTF-8"?>
<iidm:network xmlns:iidm="http://www.powsybl.org/schema/iidm/1_17" id="converters" caseDate="2026-01-01T00:00:00Z" forecastDistance="0" sourceFormat="test" minimumValidationLevel="STEADY_STATE_HYPOTHESIS">
  <iidm:dcNode id="N1" nominalV="500"/>
  <iidm:dcNode id="N2" nominalV="500"/>
  <iidm:substation id="S">
    <iidm:voltageLevel id="VL" nominalV="400" topologyKind="BUS_BREAKER">
      <iidm:busBreakerTopology><iidm:bus id="B1"/><iidm:bus id="B2"/></iidm:busBreakerTopology>
      <iidm:voltageSourceConverter id="VSC" dcNode1="N1" dcConnected1="true" dcNode2="N2" dcConnected2="false" idleLoss="2" switchingLoss="0.2" resistiveLoss="0.000002" controlMode="P_PCC" targetP="301" bus1="B1" connectableBus1="B1" bus2="B2" connectableBus2="B2" voltageRegulatorOn="false" reactivePowerSetpoint="-7">
        <iidm:pccTerminal id="VSC" number="ONE"/>
        <iidm:reactiveCapabilityCurve><iidm:point p="-200" minQ="-190" maxQ="12"/><iidm:point p="200" minQ="-189" maxQ="11"/></iidm:reactiveCapabilityCurve>
      </iidm:voltageSourceConverter>
    </iidm:voltageLevel>
  </iidm:substation>
</iidm:network>"#;
        let network = parse_xiidm_source(source, &mut Diagnostics::new()).unwrap();
        let detailed = network.detailed_connectivity().as_ref().unwrap();
        let vsc = &detailed.voltage_source_converters[0];
        assert_eq!(vsc.voltage_regulator_on, Some(false));
        assert_eq!(vsc.reactive_power_setpoint_mvar, Some(-7.0));
        let Some(ReactiveLimits::CapabilityCurve(curve)) = &vsc.reactive_limits else {
            panic!("expected reactive capability curve");
        };
        assert_eq!(
            curve
                .points
                .iter()
                .map(|point| (
                    point.active_power_mw,
                    point.minimum_reactive_power_mvar,
                    point.maximum_reactive_power_mvar,
                ))
                .collect::<Vec<_>>(),
            vec![(-200.0, -190.0, 12.0), (200.0, -189.0, 11.0)]
        );

        let emission = write_xiidm(&network).unwrap();
        let written = emission
            .text
            .lines()
            .find(|line| line.contains("<iidm:voltageSourceConverter id=\"VSC\""))
            .unwrap();
        assert!(
            written.contains("reactivePowerSetpoint=\"-7\""),
            "{written}"
        );
        assert!(emission.text.contains("minQ=\"-190\" maxQ=\"12\""));
        let reparsed = parse_xiidm_source(&emission.text, &mut Diagnostics::new()).unwrap();
        assert_eq!(
            reparsed
                .detailed_connectivity()
                .as_ref()
                .unwrap()
                .voltage_source_converters,
            detailed.voltage_source_converters
        );
    }

    #[test]
    fn fresh_emission_does_not_invent_calculated_bus_solution_values() {
        let source = r#"<?xml version="1.0" encoding="UTF-8"?>
<iidm:network xmlns:iidm="http://www.powsybl.org/schema/iidm/1_17" id="calculated" caseDate="2026-01-01T00:00:00Z" forecastDistance="0" sourceFormat="test" minimumValidationLevel="STEADY_STATE_HYPOTHESIS">
  <iidm:substation id="S">
    <iidm:voltageLevel id="VL" nominalV="400" topologyKind="NODE_BREAKER">
      <iidm:nodeBreakerTopology>
        <iidm:busbarSection id="B1" node="0"/>
        <iidm:busbarSection id="B2" node="1"/>
        <iidm:bus nodes="0"><iidm:property name="calculated-source" value="study"/></iidm:bus>
      </iidm:nodeBreakerTopology>
    </iidm:voltageLevel>
  </iidm:substation>
</iidm:network>"#;
        let mut diagnostics = Diagnostics::new();
        let network = parse_xiidm_source(source, &mut diagnostics).unwrap();
        assert!(diagnostics.records().iter().any(|diagnostic| {
            diagnostic.code() == "READ.XIIDM.FIELD_UNMAPPED"
                && diagnostic.message().contains("`calculated-source=study`")
                && diagnostic.message().contains("`bus`")
        }));
        assert_eq!(network.buses().len(), 2);
        let detailed = network.detailed_connectivity().as_ref().unwrap();
        assert_eq!(detailed.calculated_buses.len(), 1);
        assert_eq!(detailed.calculated_buses[0].voltage_kv, None);
        assert_eq!(detailed.calculated_buses[0].angle_degrees, None);

        let emission = write_xiidm(&network).unwrap();
        let calculated = emission
            .text
            .lines()
            .filter(|line| line.contains("<iidm:bus nodes="))
            .collect::<Vec<_>>();
        assert_eq!(calculated.len(), 1);
        assert!(!calculated[0].contains(" v="));
        assert!(!calculated[0].contains(" angle="));
        assert!(!emission.text.contains("calculated-source"));
    }

    #[test]
    fn derived_bus_identifier_changes_are_diagnosed() {
        let mut network = parse_xiidm_source(BUS_BREAKER, &mut Diagnostics::new()).unwrap();
        *network.detailed_connectivity_mut() = None;
        network.buses_mut()[0].uid = Some("source-bus".to_owned());
        for (emission, code) in [
            (
                write_xiidm(&network).unwrap(),
                codes::EMIT_XIIDM.value_substituted.code,
            ),
            (
                write_jiidm(&network).unwrap(),
                codes::EMIT_JIIDM.value_substituted.code,
            ),
        ] {
            assert!(emission.diagnostics.iter().any(|d| {
                d.code() == code
                    && d.message()
                        .contains("uid `source-bus` is replaced by configured bus id `B1`")
            }));
        }
        let emission = write_xiidm(&network).unwrap();
        let restored = parse_xiidm_source(&emission.text, &mut Diagnostics::new()).unwrap();
        assert_eq!(restored.buses()[0].uid.as_deref(), Some("B1"));
        assert!(
            !write_xiidm(&restored)
                .unwrap()
                .diagnostics
                .iter()
                .any(|d| d.message().contains("is replaced by configured bus id"))
        );
    }

    #[test]
    fn derived_xiidm_bus_ids_reject_equipment_uid_collisions() {
        let mut network = parse_xiidm_source(BUS_BREAKER, &mut Diagnostics::new()).unwrap();
        *network.detailed_connectivity_mut() = None;
        network.loads_mut()[0].uid = Some("B1".to_owned());

        for error in [
            write_xiidm(&network).unwrap_err(),
            write_jiidm(&network).unwrap_err(),
        ] {
            let message = error.to_string();
            assert!(
                message.contains("derived XIIDM bus id `B1` collides with load id `B1`"),
                "{message}"
            );
        }
    }

    #[test]
    fn derived_xiidm_bus_ids_reject_hvdc_converter_station_collisions() {
        let mut network = parse_xiidm_source(EQUIPMENT_COVERAGE, &mut Diagnostics::new()).unwrap();
        *network.detailed_connectivity_mut() = None;
        network.hvdc_mut()[0]
            .converter1
            .as_mut()
            .expect("fixture has converter station 1")
            .component = component_id("voltage_source_converter", "B1").unwrap();

        for error in [
            write_xiidm(&network).unwrap_err(),
            write_jiidm(&network).unwrap_err(),
        ] {
            let message = error.to_string();
            assert!(
                message.contains(
                    "derived XIIDM bus id `B1` collides with HVDC converter station id `B1`"
                ),
                "{message}"
            );
        }
    }

    #[test]
    fn derived_xiidm_bus_ids_ignore_detailed_converter_stations_not_emitted() {
        let source = r#"<?xml version="1.0" encoding="UTF-8"?>
<iidm:network xmlns:iidm="http://www.powsybl.org/schema/iidm/1_17" id="detailed-vsc" caseDate="2026-01-01T00:00:00Z" forecastDistance="0" sourceFormat="test" minimumValidationLevel="STEADY_STATE_HYPOTHESIS">
  <iidm:dcNode id="N1" nominalV="500"/>
  <iidm:dcNode id="N2" nominalV="500"/>
  <iidm:substation id="S">
    <iidm:voltageLevel id="VL" nominalV="400" topologyKind="BUS_BREAKER">
      <iidm:busBreakerTopology><iidm:bus id="B1"/><iidm:bus id="B2"/></iidm:busBreakerTopology>
      <iidm:voltageSourceConverter id="VSC" dcNode1="N1" dcConnected1="true" dcNode2="N2" dcConnected2="false" idleLoss="2" switchingLoss="0.2" resistiveLoss="0.000002" controlMode="P_PCC" voltageRegulatorOn="false" reactivePowerSetpoint="0" targetP="301" bus1="B1" connectableBus1="B1" bus2="B2" connectableBus2="B2">
        <iidm:minMaxReactiveLimits minQ="-10" maxQ="10"/>
        <iidm:pccTerminal id="VSC" number="ONE"/>
      </iidm:voltageSourceConverter>
    </iidm:voltageLevel>
  </iidm:substation>
</iidm:network>"#;
        let mut network = parse_xiidm_source(source, &mut Diagnostics::new()).unwrap();
        let detailed = Arc::make_mut(network.detailed_connectivity_mut().as_mut().unwrap());
        assert_eq!(detailed.voltage_source_converters.len(), 1);
        let original_id = component_id("voltage_source_converter", "VSC").unwrap();
        let collision_id = component_id("voltage_source_converter", "B1").unwrap();
        let converter = &mut detailed.voltage_source_converters[0];
        converter.component = collision_id.clone();
        converter
            .pcc_terminal
            .as_mut()
            .expect("fixture has a PCC terminal")
            .equipment = collision_id.clone();
        let terminal = detailed
            .terminals
            .iter_mut()
            .find(|terminal| terminal.equipment == original_id && terminal.terminal == 1)
            .expect("fixture has the converter's AC terminal");
        terminal.equipment = collision_id;
        detailed.voltage_levels.clear();

        let xiidm =
            write_xiidm(&network).expect("omitted detailed converter must not block bus B1");
        assert!(xiidm.text.contains("<iidm:bus id=\"B1\""), "{}", xiidm.text);
        assert!(
            !xiidm.text.contains("<iidm:voltageSourceConverter"),
            "derived XIIDM must omit the detailed-only converter"
        );

        let jiidm =
            write_jiidm(&network).expect("omitted detailed converter must not block bus B1");
        assert!(
            !jiidm.text.contains("voltageSourceConverter"),
            "derived JIIDM must omit the detailed-only converter"
        );
    }

    #[test]
    fn xiidm_emission_rejects_duplicate_equipment_uids_across_types() {
        let mut network = parse_xiidm_source(BUS_BREAKER, &mut Diagnostics::new()).unwrap();
        let duplicate = network.branches()[0].uid.as_deref().unwrap().to_owned();
        network.loads_mut()[0].uid = Some(duplicate.clone());

        let expected = format!(
            "document id `{duplicate}` is used by both load and branch; XIIDM document ids must be unique"
        );
        for error in [
            write_xiidm(&network).unwrap_err(),
            write_jiidm(&network).unwrap_err(),
        ] {
            let message = error.to_string();
            assert!(message.contains(&expected), "{message}");
        }
    }

    #[test]
    fn xiidm_emission_rejects_hvdc_converter_station_id_collisions() {
        let mut first = parse_xiidm_source(EQUIPMENT_COVERAGE, &mut Diagnostics::new()).unwrap();
        let first_id = first.hvdc()[0]
            .converter1
            .as_ref()
            .expect("fixture has converter station 1")
            .component
            .local_id()
            .to_owned();
        first.generators_mut()[0].uid = Some(first_id.clone());
        let expected = format!(
            "document id `{first_id}` is used by both generator and HVDC converter station; XIIDM document ids must be unique"
        );
        for error in [
            write_xiidm(&first).unwrap_err(),
            write_jiidm(&first).unwrap_err(),
        ] {
            let message = error.to_string();
            assert!(message.contains(&expected), "{message}");
        }

        let mut second = parse_xiidm_source(EQUIPMENT_COVERAGE, &mut Diagnostics::new()).unwrap();
        *second.detailed_connectivity_mut() = None;
        let second_id = second.hvdc()[0]
            .converter2
            .as_ref()
            .expect("fixture has converter station 2")
            .component
            .local_id()
            .to_owned();
        second.branches_mut()[0].uid = Some(second_id.clone());
        let expected = format!(
            "document id `{second_id}` is used by both branch and HVDC converter station; XIIDM document ids must be unique"
        );
        for error in [
            write_xiidm(&second).unwrap_err(),
            write_jiidm(&second).unwrap_err(),
        ] {
            let message = error.to_string();
            assert!(message.contains(&expected), "{message}");
        }
    }

    #[test]
    fn xiidm_emission_rejects_duplicate_detailed_dc_equipment_ids() {
        let source = r#"<?xml version="1.0" encoding="UTF-8"?>
<iidm:network xmlns:iidm="http://www.powsybl.org/schema/iidm/1_17" id="dc-only" caseDate="2026-01-01T00:00:00Z" forecastDistance="0" sourceFormat="test" minimumValidationLevel="STEADY_STATE_HYPOTHESIS">
  <iidm:dcNode id="N1" nominalV="500"/>
  <iidm:dcNode id="N2" nominalV="500"/>
  <iidm:dcSwitch id="S" dcNode1="N1" dcNode2="N2" kind="BREAKER" open="false" r="0"/>
</iidm:network>"#;
        let mut network = parse_xiidm_source(source, &mut Diagnostics::new()).unwrap();
        let detailed = Arc::make_mut(network.detailed_connectivity_mut().as_mut().unwrap());
        detailed.dc_switches[0].component = component_id("dc_switch", "N1").unwrap();

        let message = write_xiidm(&network).unwrap_err().to_string();
        assert!(
            message.contains(
                "document id `N1` is used by both DC node and DC switch; XIIDM document ids must be unique"
            ),
            "{message}"
        );
    }

    #[test]
    fn xiidm_uid_validation_only_counts_detailed_equipment_when_emitted() {
        let boundary = |id: &str, calculation_load: Option<ComponentId>| BoundaryLine {
            component: component_id("boundary_line", id).unwrap(),
            voltage_level: component_id("voltage_level", "VL1").unwrap(),
            active_power_setpoint_mw: 0.0,
            reactive_power_setpoint_mvar: 0.0,
            resistance_ohm: 1.0,
            reactance_ohm: 1.0,
            conductance_siemens: 0.0,
            susceptance_siemens: 0.0,
            pairing_key: None,
            generation: None,
            calculation_load,
            calculation_generator: None,
        };

        let mut omitted = parse_xiidm_source(BUS_BREAKER, &mut Diagnostics::new()).unwrap();
        let detailed = Arc::make_mut(omitted.detailed_connectivity_mut().as_mut().unwrap());
        detailed.voltage_levels.clear();
        detailed.boundary_lines.push(boundary("BL", None));
        omitted.loads_mut()[0].uid = Some("BL".to_owned());
        validate_xiidm_equipment_uid_uniqueness(&omitted, false)
            .expect("a boundary line omitted by derived emission does not own an emitted ID");
        let error = validate_xiidm_equipment_uid_uniqueness(&omitted, true).unwrap_err();
        assert!(
            error.to_string().contains(
                "document id `BL` is used by both boundary line and load; XIIDM document ids must be unique"
            ),
            "{error}"
        );

        let mut projection = parse_xiidm_source(BUS_BREAKER, &mut Diagnostics::new()).unwrap();
        let detailed = Arc::make_mut(projection.detailed_connectivity_mut().as_mut().unwrap());
        detailed.voltage_levels.clear();
        detailed
            .boundary_lines
            .push(boundary("U", Some(component_id("load", "U").unwrap())));
        projection.loads_mut()[0].uid = Some("U".to_owned());
        projection.branches_mut()[0].uid = Some("U".to_owned());
        let error = validate_xiidm_equipment_uid_uniqueness(&projection, false).unwrap_err();
        assert!(
            error.to_string().contains(
                "document id `U` is used by both load and branch; XIIDM document ids must be unique"
            ),
            "{error}"
        );

        let mut shared_projection =
            parse_xiidm_source(BUS_BREAKER, &mut Diagnostics::new()).unwrap();
        let calculation_id = component_id("load", "U").unwrap();
        let detailed = Arc::make_mut(
            shared_projection
                .detailed_connectivity_mut()
                .as_mut()
                .unwrap(),
        );
        detailed
            .boundary_lines
            .push(boundary("BL1", Some(calculation_id.clone())));
        detailed
            .boundary_lines
            .push(boundary("BL2", Some(calculation_id)));
        shared_projection.loads_mut()[0].uid = Some("U".to_owned());
        validate_xiidm_equipment_uid_uniqueness(&shared_projection, true)
            .expect("one calculation record may be referenced by multiple boundaries");

        let duplicate = shared_projection.loads()[0].clone();
        shared_projection.loads_mut().push(duplicate);
        let error = validate_xiidm_equipment_uid_uniqueness(&shared_projection, true).unwrap_err();
        assert!(
            error
                .to_string()
                .contains("calculation-only load uid `U` occurs in multiple records"),
            "{error}"
        );
    }

    #[test]
    fn missing_area_records_diagnose_only_changed_bus_assignments() {
        let mut network = parse_xiidm_source(BUS_BREAKER, &mut Diagnostics::new()).unwrap();
        network.buses_mut()[0].area = 1;
        network.buses_mut()[1].area = 2;
        let message = "1 bus area assignment(s) have no matching area record";
        for (emission, code) in [
            (
                write_xiidm(&network).unwrap(),
                codes::EMIT_XIIDM.field_dropped.code,
            ),
            (
                write_jiidm(&network).unwrap(),
                codes::EMIT_JIIDM.field_dropped.code,
            ),
        ] {
            assert!(
                emission.diagnostics.iter().any(|finding| {
                    finding.code() == code && finding.message().contains(message)
                }),
                "{:?}",
                emission.render_diagnostics()
            );
        }
        let emission = write_xiidm(&network).unwrap();
        let restored = parse_xiidm_source(&emission.text, &mut Diagnostics::new()).unwrap();
        assert_eq!(
            restored
                .buses()
                .iter()
                .map(|bus| bus.area)
                .collect::<Vec<_>>(),
            vec![1, 1]
        );
        let canonical = write_xiidm(&restored).unwrap();
        assert!(
            !canonical
                .diagnostics
                .iter()
                .any(|finding| finding.message().contains("bus area assignment(s)"))
        );
        network.buses_mut()[0].area = 0;
        assert!(
            write_xiidm(&network)
                .unwrap()
                .diagnostics
                .iter()
                .any(|finding| finding.message().contains("2 bus area assignment(s)"))
        );
        network.buses_mut()[0].area = 1;
        network.areas_mut().extend([Area::new(1), Area::new(2)]);
        let emission = write_xiidm(&network).unwrap();
        assert!(!emission.diagnostics.iter().any(|finding| {
            finding
                .message()
                .contains("bus area assignment(s) have no matching area record")
        }));
        let restored = parse_xiidm_source(&emission.text, &mut Diagnostics::new()).unwrap();
        assert_eq!(
            restored
                .buses()
                .iter()
                .map(|bus| bus.area)
                .collect::<Vec<_>>(),
            vec![1, 2]
        );
    }

    #[test]
    fn area_and_nonlinear_shunt_survive_fresh_emission() {
        let source = r#"<?xml version="1.0" encoding="UTF-8"?>
<iidm:network xmlns:iidm="http://www.powsybl.org/schema/iidm/1_17" id="area-shunt" caseDate="2026-01-01T00:00:00Z" forecastDistance="0" sourceFormat="test" minimumValidationLevel="STEADY_STATE_HYPOTHESIS">
  <iidm:substation id="S">
    <iidm:voltageLevel id="VL" nominalV="100" topologyKind="BUS_BREAKER">
      <iidm:busBreakerTopology><iidm:bus id="B"/></iidm:busBreakerTopology>
      <iidm:load id="L" loadType="UNDEFINED" p0="10" q0="2" bus="B" connectableBus="B"><iidm:zipModel c0p="1" c1p="0" c2p="0" c0q="1" c1q="0" c2q="0"><iidm:property name="load-model-source" value="study"/></iidm:zipModel></iidm:load>
      <iidm:shuntCompensator id="SH" sectionCount="2" voltageRegulatorOn="true" targetV="101" targetDeadband="2" bus="B" connectableBus="B">
        <iidm:shuntNonLinearModel>
          <iidm:property name="shunt-model-source" value="study"/>
          <iidm:section g="0.001" b="0.002"><iidm:property name="section-source" value="study"/></iidm:section>
          <iidm:section g="0.003" b="0.004"/>
        </iidm:shuntNonLinearModel>
        <iidm:regulatingTerminal id="L"/>
      </iidm:shuntCompensator>
    </iidm:voltageLevel>
  </iidm:substation>
  <iidm:area id="A7" name="control area" areaType="ControlArea" interchangeTarget="12.5">
    <iidm:voltageLevelRef id="VL"/>
  </iidm:area>
</iidm:network>"#;
        let mut diagnostics = Diagnostics::new();
        let network = parse_xiidm_source(source, &mut diagnostics).unwrap();
        for (parent, property) in [
            ("zipModel", "load-model-source=study"),
            ("shuntNonLinearModel", "shunt-model-source=study"),
            ("section", "section-source=study"),
        ] {
            assert!(diagnostics.records().iter().any(|diagnostic| {
                diagnostic.code() == "READ.XIIDM.FIELD_UNMAPPED"
                    && diagnostic.message().contains(&format!("`{parent}`"))
                    && diagnostic.message().contains(&format!("`{property}`"))
            }));
        }
        assert_eq!(network.areas().len(), 1);
        assert_eq!(network.areas()[0].number, 7);
        assert_eq!(network.areas()[0].uid.as_deref(), Some("A7"));
        assert_eq!(network.areas()[0].area_type.as_deref(), Some("ControlArea"));
        assert_f64_close(network.areas()[0].net_interchange, 12.5);
        assert_eq!(network.buses()[0].area, 7);
        // IIDM sections are accumulated, so sectionCount 2 is the second section alone
        // and the second block is the increment from the first section to the second.
        assert_f64_close(network.shunts()[0].g, 30.0);
        assert_f64_close(network.shunts()[0].b, 40.0);
        let control = network.shunts()[0].control.as_ref().unwrap();
        assert_eq!(control.blocks.len(), 2);
        assert_eq!(
            control.blocks[0],
            ShuntBlock::with_admittance(1, 10.0, 20.0)
        );
        assert_eq!(
            control.blocks[1],
            ShuntBlock::with_admittance(1, 20.0, 20.0)
        );
        assert_eq!(
            control
                .regulating_terminal
                .as_ref()
                .map(|value| value.equipment.local_id()),
            Some("L")
        );

        let emission = write_xiidm(&network).unwrap();
        assert!(emission.text.contains("<iidm:shuntNonLinearModel>"));
        assert!(
            emission
                .text
                .contains("<iidm:section g=\"0.003\" b=\"0.004\"/>")
        );
        assert!(emission.text.contains("<iidm:area id=\"A7\""));
        assert!(emission.text.contains("<iidm:voltageLevelRef id=\"VL\"/>"));
        assert!(!emission.text.contains("load-model-source"));
        assert!(!emission.text.contains("shunt-model-source"));
        assert!(!emission.text.contains("section-source"));
        let reparsed = parse_xiidm_source(&emission.text, &mut Diagnostics::new()).unwrap();
        assert_eq!(reparsed.areas(), network.areas());
        assert_eq!(reparsed.shunts(), network.shunts());
    }

    #[test]
    fn boundary_and_tie_lines_survive_fresh_emission_without_duplicate_rows() {
        let source = r#"<?xml version="1.0" encoding="UTF-8"?>
<iidm:network xmlns:iidm="http://www.powsybl.org/schema/iidm/1_17" id="boundaries" caseDate="2026-01-01T00:00:00Z" forecastDistance="0" sourceFormat="test" minimumValidationLevel="STEADY_STATE_HYPOTHESIS">
  <iidm:substation id="S">
    <iidm:voltageLevel id="VL1" nominalV="100" topologyKind="BUS_BREAKER">
      <iidm:busBreakerTopology><iidm:bus id="B1"/></iidm:busBreakerTopology>
      <iidm:boundaryLine id="BL1" p0="1" q0="2" r="3" x="4" g="0.01" b="0.02" pairingKey="pair" bus="B1" connectableBus="B1" selectedOperationalLimitsGroupIds="&quot;not,A&quot;,plain">
        <iidm:operationalLimitsGroup id="not,A"><iidm:property name="owner" value="RTE"/><iidm:currentLimits permanentLimit="350"/></iidm:operationalLimitsGroup>
        <iidm:operationalLimitsGroup id="plain"><iidm:apparentPowerLimits permanentLimit="200"/></iidm:operationalLimitsGroup>
      </iidm:boundaryLine>
      <iidm:boundaryLine id="U" p0="5" q0="6" r="7" x="8" generationVoltageRegulationOn="true" generationMinP="0" generationMaxP="20" generationTargetP="10" generationTargetV="100" bus="B1" connectableBus="B1">
        <iidm:reactiveCapabilityCurve><iidm:property name="curve" value="exact"/><iidm:point p="0" minQ="-10" maxQ="10"/><iidm:point p="10" minQ="20" maxQ="0"/></iidm:reactiveCapabilityCurve>
      </iidm:boundaryLine>
    </iidm:voltageLevel>
    <iidm:voltageLevel id="VL2" nominalV="100" topologyKind="BUS_BREAKER">
      <iidm:busBreakerTopology><iidm:bus id="B2"/></iidm:busBreakerTopology>
      <iidm:boundaryLine id="BL2" p0="-1" q0="-2" r="9" x="10" g="0.03" b="0.04" pairingKey="pair" bus="B2" connectableBus="B2"/>
    </iidm:voltageLevel>
  </iidm:substation>
  <iidm:tieLine id="TL" name="tie" boundaryLineId1="BL1" boundaryLineId2="BL2"><iidm:alias type="source">tie-alias</iidm:alias></iidm:tieLine>
</iidm:network>"#;
        let mut diagnostics = Diagnostics::new();
        let network = parse_xiidm_source(source, &mut diagnostics).unwrap();
        let detailed = network.detailed_connectivity().as_ref().unwrap();
        assert_eq!(detailed.boundary_lines.len(), 3);
        assert_eq!(detailed.tie_lines.len(), 1);
        assert_eq!(network.loads().len(), 1);
        assert_eq!(network.generators().len(), 1);
        assert_eq!(network.branches().len(), 1);
        assert_f64_close(network.generators()[0].qmin, 10.0);
        assert_f64_close(network.generators()[0].qmax, 10.0);
        assert_eq!(
            detailed.operational_limit_groups[0].properties["owner"],
            "RTE"
        );

        let emission = write_xiidm(&network).unwrap();
        assert_eq!(emission.text.matches("<iidm:boundaryLine ").count(), 3);
        assert_eq!(emission.text.matches("<iidm:tieLine ").count(), 1);
        assert!(!emission.text.contains("<iidm:load id=\"U\""));
        assert!(!emission.text.contains("<iidm:generator id=\"U\""));
        assert!(!emission.text.contains("<iidm:line id=\"TL\""));
        assert!(
            emission
                .text
                .contains("selectedOperationalLimitsGroupIds=\"&quot;not,A&quot;,plain\"")
        );
        assert!(emission.text.contains("<iidm:reactiveCapabilityCurve>"));
        assert!(
            emission
                .text
                .contains("<iidm:property name=\"owner\" value=\"RTE\"/>")
        );

        let mut empty_pairing_key = network.clone();
        std::sync::Arc::make_mut(
            empty_pairing_key
                .detailed_connectivity_mut()
                .as_mut()
                .unwrap(),
        )
        .boundary_lines
        .iter_mut()
        .find(|boundary| boundary.component.local_id() == "U")
        .unwrap()
        .pairing_key = Some(String::new());
        let empty_pairing_key = write_xiidm(&empty_pairing_key).unwrap();
        let boundary = empty_pairing_key
            .text
            .lines()
            .find(|line| line.contains("<iidm:boundaryLine id=\"U\""))
            .unwrap();
        assert!(!boundary.contains("pairingKey="));

        let reparsed = parse_xiidm_source(&emission.text, &mut Diagnostics::new()).unwrap();
        let reparsed_detail = reparsed.detailed_connectivity().as_ref().unwrap();
        assert_eq!(reparsed_detail.boundary_lines, detailed.boundary_lines);
        assert_eq!(reparsed_detail.tie_lines, detailed.tie_lines);
        assert_eq!(
            reparsed_detail.operational_limit_groups,
            detailed.operational_limit_groups
        );
    }

    #[test]
    fn the_slack_terminal_skips_equipment_the_writer_omits() {
        // A boundary line's calculation load and generator are not written.
        // When one came first at the reference bus, the extension was dropped
        // even though an ordinary generator there was written.
        let source = r#"<?xml version="1.0" encoding="UTF-8"?>
<iidm:network xmlns:iidm="http://www.powsybl.org/schema/iidm/1_17" id="slack" caseDate="2026-01-01T00:00:00Z" forecastDistance="0" sourceFormat="test" minimumValidationLevel="STEADY_STATE_HYPOTHESIS">
  <iidm:substation id="S">
    <iidm:voltageLevel id="VL1" nominalV="100" topologyKind="BUS_BREAKER">
      <iidm:busBreakerTopology><iidm:bus id="B1"/></iidm:busBreakerTopology>
      <iidm:generator id="G" energySource="OTHER" minP="0" maxP="200" voltageRegulatorOn="true" targetP="100" targetQ="10" targetV="100" bus="B1" connectableBus="B1">
        <iidm:minMaxReactiveLimits minQ="-50" maxQ="50"/>
      </iidm:generator>
      <iidm:boundaryLine id="U" p0="5" q0="6" r="7" x="8" generationVoltageRegulationOn="true" generationMinP="0" generationMaxP="20" generationTargetP="10" generationTargetV="100" bus="B1" connectableBus="B1"/>
    </iidm:voltageLevel>
  </iidm:substation>
</iidm:network>"#;
        let mut network = parse_xiidm_source(source, &mut Diagnostics::new()).unwrap();
        for bus in network.buses_mut() {
            bus.kind = BusType::Ref;
        }
        // The calculation generator precedes the ordinary one.
        let calculation = network
            .generators()
            .iter()
            .position(|generator| generator.uid.as_deref() == Some("U"))
            .unwrap();
        network.generators_mut().swap(0, calculation);
        let emission = write_xiidm(&network).unwrap();
        assert!(
            emission.text.contains("<slt:slackTerminal id=\"G\"/>"),
            "{}",
            emission.text
        );
        assert!(
            !emission
                .diagnostics
                .iter()
                .any(|d| d.message().contains("slackTerminal extension")),
            "{:?}",
            emission.render_diagnostics()
        );
    }

    #[test]
    fn a_partial_boundary_generation_assignment_is_not_lost() {
        let source = BUS_BREAKER.replacen(
            "      <iidm:generator id=\"G1\"",
            "      <iidm:boundaryLine id=\"BL\" p0=\"0\" q0=\"0\" r=\"1\" x=\"2\" generationTargetQ=\"7\" bus=\"B1\" connectableBus=\"B1\"/>\n      <iidm:generator id=\"G1\"",
            1,
        );
        let network = parse_xiidm_source(&source, &mut Diagnostics::new()).unwrap();
        let boundary = network
            .detailed_connectivity()
            .as_ref()
            .unwrap()
            .boundary_lines
            .iter()
            .find(|boundary| boundary.component.local_id() == "BL")
            .unwrap();
        let generation = boundary.generation.as_ref().unwrap();
        assert_eq!(generation.target_reactive_power_mvar, Some(7.0));
        assert!(!generation.voltage_regulation_on);
        let generator = network
            .generators()
            .iter()
            .find(|generator| generator.uid.as_deref() == Some("BL"))
            .unwrap();
        assert_f64_close(generator.qg, 7.0);

        let emission = write_xiidm(&network).unwrap();
        let boundary = emission
            .text
            .lines()
            .find(|line| line.contains("<iidm:boundaryLine id=\"BL\""))
            .unwrap();
        assert!(boundary.contains("generationTargetQ=\"7\""));
    }

    #[test]
    fn diagnoses_voltage_ratio_three_winding_shunt_and_zero_zip_projection() {
        let two_winding = BUS_BREAKER.replacen(
            "  </iidm:substation>",
            "    <iidm:twoWindingsTransformer id=\"T\" r=\"1\" x=\"10\" g=\"0\" b=\"0\" ratedU1=\"230\" ratedU2=\"115\" bus1=\"B1\" connectableBus1=\"B1\" voltageLevelId1=\"VL1\" bus2=\"B2\" connectableBus2=\"B2\" voltageLevelId2=\"VL2\"/>\n  </iidm:substation>",
            1,
        );
        let mut diagnostics = Diagnostics::new();
        parse_xiidm_source(&two_winding, &mut diagnostics).unwrap();
        assert!(diagnostics.lines().iter().any(|line| {
            line.contains("two winding transformer `T`")
                && line.contains("ratedU2=115")
                && line.contains("normalizes ratedU2")
        }));

        let three_winding = EQUIPMENT_COVERAGE
            .replace("ratedU0=\"132\"", "ratedU0=\"130\"")
            .replace("r2=\"1.7424\"", "g2=\"0.001\" r2=\"1.7424\"");
        let mut diagnostics = Diagnostics::new();
        let network = parse_xiidm_source(&three_winding, &mut diagnostics).unwrap();
        let transformer = network
            .transformers_3w()
            .iter()
            .find(|transformer| transformer.uid.as_deref() == Some("T3"))
            .unwrap();
        assert_eq!(
            transformer
                .extras
                .get(XIIDM_RATED_U0_EXTRA)
                .and_then(serde_json::Value::as_f64),
            Some(130.0)
        );
        assert!(
            !diagnostics
                .lines()
                .iter()
                .any(|line| line.contains("ratedU0"))
        );
        assert!(diagnostics.lines().iter().any(|line| {
            line.contains("three winding transformer `T3`")
                && line.contains("leg shunt admittances")
        }));

        let zero_zip = BUS_BREAKER.replace(
            "<iidm:load id=\"L1\" loadType=\"UNDEFINED\" p0=\"90\" q0=\"30\" bus=\"B2\" connectableBus=\"B2\"/>",
            "<iidm:load id=\"L1\" loadType=\"UNDEFINED\" p0=\"0\" q0=\"0\" bus=\"B2\" connectableBus=\"B2\"><iidm:zipModel c0p=\"1\" c1p=\"0\" c2p=\"0\" c0q=\"1\" c1q=\"0\" c2q=\"0\"/></iidm:load>",
        );
        let mut diagnostics = Diagnostics::new();
        let network = parse_xiidm_source(&zero_zip, &mut diagnostics).unwrap();
        assert!(diagnostics.lines().iter().any(|line| {
            line.contains("load `L1` has zero p0") && line.contains("ZIP coefficients")
        }));
        assert!(diagnostics.lines().iter().any(|line| {
            line.contains("load `L1` has zero q0") && line.contains("ZIP coefficients")
        }));
        let emission = write_xiidm(&network).unwrap();
        assert!(emission.text.contains(
            "<iidm:zipModel c0p=\"0\" c1p=\"0\" c2p=\"0\" c0q=\"0\" c1q=\"0\" c2q=\"0\"/>"
        ));
    }

    #[test]
    fn one_level_subnetworks_retain_parent_metadata_and_component_containment() {
        let source = r#"<?xml version="1.0" encoding="UTF-8"?>
<iidm:network xmlns:iidm="http://www.powsybl.org/schema/iidm/1_17" id="Merged" caseDate="2026-01-01T00:00:00Z" forecastDistance="0" sourceFormat="root" minimumValidationLevel="STEADY_STATE_HYPOTHESIS">
  <iidm:network id="A" name="first" caseDate="2026-01-01T01:00:00Z" forecastDistance="1" sourceFormat="part-a" minimumValidationLevel="STEADY_STATE_HYPOTHESIS">
    <iidm:property name="owner" value="RTE"/>
    <iidm:substation id="SA"><iidm:voltageLevel id="VA" nominalV="100" topologyKind="BUS_BREAKER"><iidm:busBreakerTopology><iidm:bus id="BA"/></iidm:busBreakerTopology><iidm:boundaryLine id="DLA" p0="0" q0="0" r="1" x="2" bus="BA" connectableBus="BA"/></iidm:voltageLevel></iidm:substation>
  </iidm:network>
  <iidm:network id="B" caseDate="2026-01-01T02:00:00Z" forecastDistance="2" sourceFormat="part-b" minimumValidationLevel="STEADY_STATE_HYPOTHESIS">
    <iidm:substation id="SB"><iidm:voltageLevel id="VB" nominalV="100" topologyKind="BUS_BREAKER"><iidm:busBreakerTopology><iidm:bus id="BB"/></iidm:busBreakerTopology><iidm:boundaryLine id="DLB" p0="0" q0="0" r="3" x="4" bus="BB" connectableBus="BB"/></iidm:voltageLevel></iidm:substation>
  </iidm:network>
  <iidm:tieLine id="TL" boundaryLineId1="DLA" boundaryLineId2="DLB"/>
</iidm:network>"#;
        let network = parse_xiidm_source(source, &mut Diagnostics::new()).unwrap();
        let detailed = network.detailed_connectivity().as_ref().unwrap();
        assert_eq!(detailed.subnetworks.len(), 2);
        let root = component_id("balanced_network", "Merged").unwrap();
        assert!(
            detailed
                .subnetworks
                .iter()
                .all(|value| value.parent == root)
        );
        let first = &detailed.subnetworks[0];
        assert_eq!(first.component, component_id("subnetwork", "A").unwrap());
        assert_eq!(
            first.case_metadata.source_model_format.as_deref(),
            Some("part-a")
        );
        assert!(
            first
                .components
                .contains(&component_id("substation", "SA").unwrap())
        );
        assert!(
            first
                .components
                .contains(&component_id("voltage_level", "VA").unwrap())
        );
        assert!(
            first
                .components
                .contains(&component_id("bus", "BA").unwrap())
        );
        assert!(
            first
                .components
                .contains(&component_id("boundary_line", "DLA").unwrap())
        );
        let metadata = component_metadata(detailed, &first.component).unwrap();
        assert_eq!(metadata.name.as_deref(), Some("first"));
        assert_eq!(metadata.properties["owner"], "RTE");

        let emission = write_xiidm(&network).unwrap();
        assert_eq!(emission.text.matches("<iidm:network id=\"").count(), 2);
        assert_eq!(emission.text.matches("<iidm:substation ").count(), 2);
        assert_eq!(emission.text.matches("<iidm:tieLine ").count(), 1);
        let reparsed = parse_xiidm_source(&emission.text, &mut Diagnostics::new()).unwrap();
        let reparsed = reparsed.detailed_connectivity().as_ref().unwrap();
        assert_eq!(reparsed.subnetworks, detailed.subnetworks);
        assert_eq!(reparsed.boundary_lines, detailed.boundary_lines);
        assert_eq!(reparsed.tie_lines, detailed.tie_lines);

        let nested = source.replacen(
            "<iidm:substation id=\"SA\">",
            "<iidm:network id=\"nested\" caseDate=\"2026-01-01T03:00:00Z\" forecastDistance=\"0\" sourceFormat=\"nested\" minimumValidationLevel=\"EQUIPMENT\"><iidm:substation id=\"SA\">",
            1,
        );
        let error = parse_xiidm_source(&nested, &mut Diagnostics::new()).unwrap_err();
        assert!(error.to_string().contains("only one level"));
    }

    #[test]
    fn jiidm_is_recognized_by_its_leading_version_field() {
        assert!(looks_like_jiidm(
            "{\n  \"version\" : \"1.17\",\n  \"id\" : \"x\"}"
        ));
        assert!(looks_like_jiidm("\u{feff}{\"version\":\"1.0\"}"));
        assert!(!looks_like_jiidm("{\"id\":\"x\",\"version\":\"1.17\"}"));
        assert!(!looks_like_jiidm("{\"version\":\"3.2.2\"}"));
        assert!(!looks_like_jiidm("{\"version\":1}"));
        assert!(!looks_like_jiidm("[{\"version\":\"1.17\"}]"));
    }

    #[test]
    fn json_numbers_pass_through_or_shorten() {
        assert_eq!(json_number("24").as_deref(), Some("24"));
        assert_eq!(json_number("-9999.99").as_deref(), Some("-9999.99"));
        assert_eq!(json_number("1.93E-4").as_deref(), Some("1.93E-4"));
        assert_eq!(json_number("007").as_deref(), Some("7"));
        assert_eq!(json_number("5.").as_deref(), Some("5"));
        assert_eq!(json_number(".5").as_deref(), Some("0.5"));
        assert_eq!(json_number("NaN"), None);
        assert_eq!(json_number("inf"), None);
    }

    #[test]
    fn jiidm_extensions_and_unknown_versions_follow_the_xml_rules() {
        let document = r#"{
  "version" : "1.13",
  "extensionVersions" : [ {
    "extensionName" : "activePowerControl",
    "version" : "1.1"
  } ],
  "id" : "sim1",
  "caseDate" : "2013-01-15T18:45:00.000+01:00",
  "forecastDistance" : 0,
  "sourceFormat" : "test",
  "minimumValidationLevel" : "STEADY_STATE_HYPOTHESIS",
  "substations" : [ {
    "id" : "P1",
    "voltageLevels" : [ {
      "id" : "VL",
      "nominalV" : 24.0,
      "topologyKind" : "BUS_BREAKER",
      "busBreakerTopology" : {
        "buses" : [ { "id" : "B", "v" : 24.5, "angle" : 0.0 } ]
      },
      "generators" : [ {
        "id" : "GEN",
        "energySource" : "OTHER",
        "minP" : 0.0,
        "maxP" : 100.0,
        "voltageRegulatorOn" : true,
        "targetP" : 50.0,
        "targetV" : 24.5,
        "bus" : "B",
        "connectableBus" : "B",
        "minMaxReactiveLimits" : { "minQ" : -10.0, "maxQ" : 10.0 }
      } ]
    } ]
  } ],
  "extensions" : [ {
    "id" : "GEN",
    "position" : { "feeder" : { "direction" : "BOTTOM", "order" : [ 1, 2 ] } },
    "activePowerControl" : { "participate" : true, "droop" : 2.0, "participationFactor" : 1.5 }
  } ]
}"#;
        let mut diagnostics = Diagnostics::new();
        let network = parse_jiidm_source(document, &mut diagnostics).unwrap();
        assert_eq!(network.source_format(), SourceFormat::Jiidm);
        assert_eq!(network.buses().len(), 1);
        let control = network.generators()[0]
            .active_power_control
            .as_ref()
            .unwrap();
        assert!(control.participate);
        assert_eq!(control.droop_percent, Some(2.0));
        assert_eq!(control.participation_factor, Some(1.5));
        let messages = diagnostics
            .records()
            .iter()
            .map(|diagnostic| format!("{}: {}", diagnostic.code(), diagnostic.message()))
            .collect::<Vec<_>>();
        assert!(messages.iter().any(|message| {
            message.starts_with("READ.XIIDM.ELEMENT_UNMAPPED")
                && message.contains("`position` on `GEN`")
        }));
        assert!(messages.iter().any(|message| {
            message.starts_with("READ.XIIDM.VERSION_COMPATIBILITY") && message.contains("1.13")
        }));

        let unsupported = document.replacen("\"version\" : \"1.13\"", "\"version\" : \"1.18\"", 1);
        let mut diagnostics = Diagnostics::new();
        let error = parse_jiidm_source(&unsupported, &mut diagnostics).unwrap_err();
        assert!(error.to_string().contains("1.0 through 1.17"));
        assert!(
            diagnostics
                .records()
                .iter()
                .any(|diagnostic| diagnostic.code() == "PARSE.XIIDM.VERSION_UNSUPPORTED")
        );

        let fresh = write_jiidm(&network).unwrap();
        assert!(fresh.text.contains("\"extensionVersions\" : [ {"));
        assert!(
            fresh
                .text
                .contains("\"extensionName\" : \"activePowerControl\"")
        );
        let reread = parse_jiidm_source(&fresh.text, &mut Diagnostics::new()).unwrap();
        assert_eq!(
            reread.generators()[0].active_power_control,
            network.generators()[0].active_power_control
        );
    }

    #[test]
    fn pre_1_8_self_connected_switches_and_unregulated_shunts_are_read_as_powsybl_does() {
        let source = r#"<?xml version="1.0" encoding="UTF-8"?>
<iidm:network xmlns:iidm="http://www.powsybl.org/schema/iidm/1_1" id="legacy" caseDate="2019-01-01T00:00:00Z" forecastDistance="0" sourceFormat="test">
  <iidm:substation id="S" country="FR">
    <iidm:voltageLevel id="VL" nominalV="380.0" topologyKind="BUS_BREAKER">
      <iidm:busBreakerTopology>
        <iidm:bus id="B1"/>
        <iidm:bus id="B2"/>
        <iidm:switch id="SELF" kind="BREAKER" retained="true" open="false" bus1="B1" bus2="B1"/>
        <iidm:switch id="SW" kind="BREAKER" retained="true" open="false" bus1="B1" bus2="B2"/>
      </iidm:busBreakerTopology>
      <iidm:generator id="G" energySource="OTHER" minP="0.0" maxP="100.0" voltageRegulatorOn="true" targetP="10.0" targetV="380.0" bus="B1" connectableBus="B1">
        <iidm:minMaxReactiveLimits minQ="-10.0" maxQ="10.0"/>
      </iidm:generator>
      <iidm:shunt id="SH" bPerSection="1.0E-5" maximumSectionCount="2" currentSectionCount="1" bus="B2" connectableBus="B2"/>
      <iidm:load id="L" loadType="UNDEFINED" p0="5.0" q0="1.0" bus="B2" connectableBus="B2"/>
    </iidm:voltageLevel>
  </iidm:substation>
</iidm:network>"#;
        let mut diagnostics = Diagnostics::new();
        let network = parse_xiidm_source(source, &mut diagnostics).unwrap();
        let switches = network
            .detailed_connectivity()
            .as_ref()
            .unwrap()
            .switches
            .iter()
            .map(|switch| switch.component.local_id().to_owned())
            .collect::<Vec<_>>();
        assert_eq!(switches, vec!["SW".to_owned()]);
        assert!(diagnostics.records().iter().any(|diagnostic| {
            diagnostic.code() == "READ.XIIDM.VERSION_COMPATIBILITY"
                && diagnostic.message().contains("`SELF`")
        }));
        let shunt = &network.shunts()[0];
        assert_eq!(shunt.section_count, Some(1));
        assert_f64_close(shunt.b, 1.0e-5 * 380.0 * 380.0);
        assert!(
            shunt
                .control
                .as_ref()
                .is_none_or(|control| control.mode == SwitchedShuntMode::Locked)
        );
        assert!(write_xiidm(&network).unwrap().text.contains(NAMESPACE));
    }
}
