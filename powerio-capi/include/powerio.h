/* PowerIO C ABI.
 *
 * PIO_VERSION_MAJOR, PIO_VERSION_MINOR, and PIO_VERSION_PATCH name the
 * PowerIO release this header was generated from, and pio_version_numbers
 * returns the release of the loaded library. A program compiled against this
 * header works with a library from the same release series, as Cargo defines
 * it (the same major and minor numbers before 1.0, the same major number from
 * 1.0 on), at this release or a newer one. Within a release series the C ABI
 * only gains symbols: no symbol is removed, and no signature or struct layout
 * changes.
 *
 * Grid exchange data enters through PioSource and pio_parse. pio_emit writes
 * a selected grid exchange format. PowerIO IR uses pio_module_serialize and
 * pio_module_deserialize. Every input and returned span carries a byte or
 * element count.
 *
 * Values use canonical structural type names. pio_value_is_type performs an
 * exact comparison, and the typed accessors return owner-rooted views without
 * serializing or copying the module value.
 *
 * Each opaque handle has retain and release functions. A child value,
 * network, collection entry, or artifact keeps its owner alive. Concurrent
 * immutable access is allowed; releasing one raw handle concurrently with a
 * call that uses that same raw handle is caller error. pio_apply_updates and
 * pio_apply_bus_load_active_power need exclusive access to their PioModule
 * handle for the duration of the call, and they invalidate every plain
 * Pio*View struct previously read from that handle; owner rooted handles
 * stay valid. Every pointer a caller passes must be aligned for its type and
 * must address at most PTRDIFF_MAX bytes.
 *
 * Every fallible operation reports through PioError **. A NULL error
 * parameter discards the error. Branch on pio_error_code, not on message
 * text. No Rust panic crosses the ABI boundary.
 *
 * Generated from the Rust declarations with cbindgen using this file.
 */

#ifndef POWERIO_H
#define POWERIO_H

#include <stdarg.h>
#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>
#include <stdlib.h>
typedef struct PioCollection PioCollection;
typedef struct PioArtifact PioArtifact;
typedef struct PioActivePower PioActivePower;
typedef struct PioAcOpfPreparation PioAcOpfPreparation;
typedef struct PioDcOpfPreparation PioDcOpfPreparation;
typedef struct PioDcOperators PioDcOperators;
typedef struct PioIslands PioIslands;
typedef struct PioSensitivities PioSensitivities;
typedef struct PioApparentPower PioApparentPower;
typedef struct PioBalancedNetwork PioBalancedNetwork;
typedef struct PioCalculationUpdate PioCalculationUpdate;
typedef struct PioCalculationInstance PioCalculationInstance;
typedef struct PioCalculationSolution PioCalculationSolution;
typedef struct PioComponentId PioComponentId;
typedef struct PioContingencyResolution PioContingencyResolution;
typedef struct PioContingencySet PioContingencySet;
typedef struct PioDestination PioDestination;
typedef struct PioDetailedConnectivity PioDetailedConnectivity;
typedef struct PioDiagnostics PioDiagnostics;
typedef struct PioEmitResult PioEmitResult;
typedef struct PioError PioError;
typedef struct PioGeoApplyReport PioGeoApplyReport;
typedef struct PioGeoLayer PioGeoLayer;
typedef struct PioJsonValue PioJsonValue;
typedef struct PioModule PioModule;
typedef struct PioMonitoredSet PioMonitoredSet;
typedef struct PioMulticonductorNetwork PioMulticonductorNetwork;
typedef struct PioNetworkUpdate PioNetworkUpdate;
typedef struct PioOperatingPoint PioOperatingPoint;
typedef struct PioOperatingPointUpdate PioOperatingPointUpdate;
typedef struct PioReactivePower PioReactivePower;
typedef struct PioScenarioSetHandle PioScenarioSetHandle;
typedef struct PioSource PioSource;
typedef struct PioSparseMatrix PioSparseMatrix;
typedef struct PioString PioString;
typedef struct PioSubsystemSet PioSubsystemSet;
typedef struct PioTimeSeriesHandle PioTimeSeriesHandle;
typedef struct PioUpdateChange PioUpdateChange;
typedef struct PioUpdateReport PioUpdateReport;
typedef struct PioValueHandle PioValueHandle;
typedef struct PioVector PioVector;

/**
 * Major number of the PowerIO release this header was generated from.
 *
 * A program compiled against this header works with a library from the same
 * release series, as Cargo defines it (the same major and minor numbers
 * before 1.0, the same major number from 1.0 on), at this release or a newer
 * one. Compare the three numbers with `pio_version_numbers` before you use
 * the library.
 */
#define PIO_VERSION_MAJOR 0

/**
 * Minor number of the PowerIO release this header was generated from.
 */
#define PIO_VERSION_MINOR 12

/**
 * Patch number of the PowerIO release this header was generated from.
 */
#define PIO_VERSION_PATCH 10

/**
 * Borrowed UTF-8 bytes. The bytes need not end in NUL.
 */
typedef struct {
    const char *data;
    size_t len;
} PioStringView;

/**
 * The three numbers of a PowerIO release, such as 0.12.0.
 */
typedef struct {
    uint32_t major;
    uint32_t minor;
    uint32_t patch;
} PioVersionView;

/**
 * One borrowed source byte range from a diagnostic.
 */
typedef struct {
    PioStringView source;
    uint64_t byte_start;
    uint64_t byte_end;
} PioDiagnosticSpanView;

/**
 * Borrowed binary bytes.
 */
typedef struct {
    const uint8_t *data;
    size_t len;
} PioByteView;

/**
 * One caller-owned companion for an in-memory source. Both views are copied
 * during source construction; no filesystem acquisition is permitted.
 */
typedef struct {
    PioStringView name;
    PioByteView bytes;
} PioNamedBufferView;

/**
 * Borrowed stable component identity.
 */
typedef struct {
    PioStringView component_type;
    PioStringView local_id;
} PioComponentIdView;

/**
 * One network element a contingency case bound to. `id.component_type` names
 * the table `row` indexes, and every element states it. `id.local_id` is the
 * element's own identity, and its `len` is 0 when the network states none for
 * the row; read the `len` rather than the `data` pointer, which is
 * unspecified at that length. `in_service` is the element's own flag as the
 * network states it before the case is applied.
 */
typedef struct {
    PioComponentIdView id;
    size_t row;
    bool in_service;
} PioContingencyComponentView;

/**
 * Explicit conductor-resolved SINCAL reader selection. Zero initialization
 * means no selected variant, no snapshot, and no acquired-table companion.
 * The presence flags distinguish omission from an explicit zero.
 */
typedef struct {
    bool has_variant;
    int64_t variant;
    bool has_snapshot_hours;
    double snapshot_hours;
    /**
     * Relative companion name. NULL/0 omits it; non-NULL empty text is invalid.
     */
    PioStringView acquired_tables;
    /**
     * Experimental schema-11.5 NULL source controls as inactive; default false.
     */
    bool assume_inactive_source_controls;
} PioSincalReadOptions;

/**
 * Explicit balanced SINCAL reader selection; presence flags preserve zero.
 */
typedef struct {
    bool has_variant;
    int64_t variant;
    bool has_snapshot_hours;
    double snapshot_hours;
    PioStringView acquired_tables;
} PioSincalBalancedReadOptions;

/**
 * Borrowed parsing options. Zero initialization preserves pio_parse behavior.
 * All nested pointers need remain valid only during the call. These layouts
 * are fixed; a future incompatible layout requires a new ABI or input type.
 */
typedef struct {
    /**
     * Optional explicit file acquisition root (NULL/0 means default).
     */
    PioStringView acquisition_root;
    /**
     * NULL omits SINCAL selection. Otherwise requires sincal-multiconductor.
     */
    const PioSincalReadOptions *sincal_multiconductor;
    /**
     * NULL omits balanced selection. Otherwise requires sincal-balanced.
     */
    const PioSincalBalancedReadOptions *sincal_balanced;
} PioParseOptions;

/**
 * Program identity recorded with one module.
 */
typedef struct {
    PioStringView name;
    PioStringView version;
} PioModuleProducerView;

/**
 * One durable source descriptor recorded with a module.
 */
typedef struct {
    PioStringView id;
    PioStringView name;
    uint64_t byte_length;
    PioStringView format;
    bool has_format;
    PioStringView digest_algorithm;
    PioStringView digest;
    bool has_digest;
} PioModuleSourceView;

/**
 * One typed value target and its relation to source bytes.
 */
typedef struct {
    PioStringView target;
    PioStringView relation;
    size_t span_count;
} PioModuleSourceMapEntryView;

/**
 * One borrowed source byte range from a source map entry.
 */
typedef struct {
    PioStringView source;
    uint64_t byte_start;
    uint64_t byte_end;
} PioSourceSpanView;

/**
 * One operation recorded in module history.
 */
typedef struct {
    PioStringView id;
    PioStringView kind;
    PioStringView name;
    PioStringView input_type;
    bool has_input_type;
    PioStringView output_type;
    bool has_output_type;
    size_t parameter_count;
    size_t assumption_count;
    size_t loss_count;
} PioModuleHistoryEntryView;

/**
 * One named structured parameter in a module history entry.
 */
typedef struct {
    PioStringView name;
    PioStringView value_kind;
} PioModuleHistoryParameterView;

/**
 * One namespaced structured module extension.
 */
typedef struct {
    PioStringView namespace_;
    PioStringView value_kind;
} PioModuleExtensionView;

/**
 * One structured JSON value stored in module history or extensions.
 */
typedef struct {
    PioStringView kind;
    bool boolean_value;
    PioStringView number_kind;
    int64_t signed_integer_value;
    uint64_t unsigned_integer_value;
    double floating_point_value;
    PioStringView string_value;
    size_t element_count;
} PioJsonValueView;

/**
 * One key and value type in a structured JSON object.
 */
typedef struct {
    PioStringView key;
    PioStringView value_kind;
} PioJsonObjectEntryView;

/**
 * Shape and conventions of one prepared DC OPF calculation.
 */
typedef struct {
    PioStringView name;
    size_t bus_count;
    size_t generator_count;
    size_t branch_count;
    size_t source_generator_count;
    size_t source_branch_count;
    double base_mva;
    PioStringView units;
    PioStringView branch_susceptance_formula;
    PioStringView objective;
    bool skip_zero_impedance;
    bool synthesize_unrated_limits;
    bool correct_angle_difference_bounds;
    size_t reference_bus_count;
    size_t skipped_zero_impedance_count;
} PioDcOpfPreparationView;

/**
 * Borrowed `size_t` values.
 */
typedef struct {
    const size_t *data;
    size_t len;
} PioSizeView;

/**
 * One dense bus row in a DC OPF preparation.
 */
typedef struct {
    size_t bus_id;
    size_t analysis_row;
    size_t source_row;
    bool has_source_row;
    double active_power_demand;
    double shunt_conductance;
    double phase_shift_injection;
} PioDcOpfBusView;

/**
 * Borrowed `double` values.
 */
typedef struct {
    const double *data;
    size_t len;
} PioF64View;

/**
 * One generator row in a DC OPF preparation.
 */
typedef struct {
    PioStringView component_id;
    size_t bus_index;
    size_t analysis_row;
    size_t source_row;
    bool has_source_row;
    double quadratic_cost;
    double linear_cost;
    double constant_cost;
    bool has_piecewise_linear_cost;
    PioF64View piecewise_linear_power;
    PioF64View piecewise_linear_value;
    double active_power_max;
    double active_power_min;
    bool capability_active;
} PioDcOpfGeneratorView;

/**
 * One active branch row in a DC OPF preparation.
 */
typedef struct {
    PioStringView component_id;
    size_t from_bus_index;
    size_t to_bus_index;
    double susceptance_magnitude;
    double phase_shift_radians;
    double active_power_max;
    double angle_difference_min_radians;
    double angle_difference_max_radians;
    size_t analysis_row;
    PioStringView source_kind;
    size_t source_row;
    size_t winding;
    bool has_winding;
    bool thermal_limit_active;
    bool angle_bound_active;
} PioDcOpfBranchView;

/**
 * Shape and conventions of one prepared AC OPF calculation.
 */
typedef struct {
    PioStringView name;
    size_t bus_count;
    size_t generator_count;
    size_t storage_count;
    size_t branch_count;
    size_t source_generator_count;
    size_t source_branch_count;
    double base_mva;
    PioStringView units;
    PioStringView objective;
    bool skip_zero_impedance;
    bool synthesize_unrated_limits;
    bool correct_angle_difference_bounds;
    size_t reference_bus_count;
    size_t skipped_zero_impedance_count;
} PioAcOpfPreparationView;

/**
 * One dense bus row in an AC OPF preparation.
 */
typedef struct {
    size_t bus_id;
    size_t analysis_row;
    size_t source_row;
    bool has_source_row;
    double active_power_demand;
    double reactive_power_demand;
    double shunt_conductance;
    double shunt_susceptance;
    double voltage_magnitude_min_pu;
    double voltage_magnitude_max_pu;
    double initial_voltage_magnitude_pu;
    double initial_voltage_angle_radians;
    bool voltage_bound_active;
} PioAcOpfBusView;

/**
 * One generator row in an AC OPF preparation.
 */
typedef struct {
    PioStringView component_id;
    size_t bus_index;
    size_t analysis_row;
    size_t source_row;
    bool has_source_row;
    double quadratic_cost;
    double linear_cost;
    double constant_cost;
    bool has_piecewise_linear_cost;
    PioF64View piecewise_linear_power;
    PioF64View piecewise_linear_value;
    double active_power_max;
    double active_power_min;
    double reactive_power_max;
    double reactive_power_min;
    double initial_active_power;
    double initial_reactive_power;
    double voltage_magnitude_setpoint_pu;
    bool capability_active;
} PioAcOpfGeneratorView;

/**
 * One storage row in an AC OPF preparation.
 */
typedef struct {
    PioStringView component_id;
    size_t bus_index;
    size_t source_row;
    double initial_active_power;
    double initial_reactive_power;
    double energy;
    double energy_rating;
    double charge_rating;
    double discharge_rating;
    double charge_efficiency;
    double discharge_efficiency;
    double apparent_power_max;
    double reactive_power_min;
    double reactive_power_max;
    double resistance_pu;
    double reactance_pu;
    double active_power_loss;
    double reactive_power_loss;
    bool in_service;
} PioAcOpfStorageView;

/**
 * One active branch row in an AC OPF preparation.
 */
typedef struct {
    PioStringView component_id;
    size_t from_bus_index;
    size_t to_bus_index;
    double series_conductance;
    double series_susceptance;
    double from_conductance;
    double from_susceptance;
    double to_conductance;
    double to_susceptance;
    double tap_ratio;
    double phase_shift_radians;
    double apparent_power_max;
    double angle_difference_min_radians;
    double angle_difference_max_radians;
    size_t analysis_row;
    PioStringView source_kind;
    size_t source_row;
    size_t winding;
    bool has_winding;
    bool thermal_limit_active;
    bool angle_bound_active;
} PioAcOpfBranchView;

/**
 * One bus boundary specification in a DC power flow instance.
 */
typedef struct {
    size_t bus_id;
    PioStringView kind;
    double net_active_power_mw;
    double voltage_angle_degrees;
} PioDcBusSpecificationView;

/**
 * One bus boundary specification in an AC power flow instance.
 */
typedef struct {
    size_t bus_id;
    PioStringView kind;
    double net_active_power_mw;
    double net_reactive_power_mvar;
    double voltage_magnitude_pu;
    double voltage_angle_degrees;
} PioAcBusSpecificationView;

/**
 * One voltage node and its fixed phasor, in volts and radians.
 */
typedef struct {
    PioStringView bus;
    PioStringView terminal;
    double reference_magnitude;
    double reference_angle;
    bool is_root;
} PioLinDist3FlowNodeView;

/**
 * One line conductor in the solution's physical row order.
 * Positions are zero based. Positive power flows from parent to child.
 */
typedef struct {
    PioStringView line;
    size_t source_line_row;
    size_t conductor_position;
    PioStringView parent_bus;
    PioStringView parent_terminal;
    PioStringView child_bus;
    PioStringView child_terminal;
    bool reversed;
} PioLinDist3FlowConductorView;

/**
 * One typed objective term.
 */
typedef struct {
    PioStringView kind;
} PioObjectiveTermView;

/**
 * One active constraint family and its element selection.
 */
typedef struct {
    PioStringView family;
    PioStringView selection;
    size_t identity_count;
} PioActiveConstraintView;

/**
 * One prescribed multiconductor load terminal power.
 */
typedef struct {
    PioStringView load;
    size_t terminal_count;
    PioStringView voltage_model;
} PioPrescribedTerminalPowerView;

/**
 * Complete borrowed load voltage law, including piecewise transitions.
 * Presence flags distinguish absent transition parameters from zero.
 */
typedef struct {
    PioStringView model;
    PioF64View nominal_voltage_v;
    PioF64View active_power_constant_impedance;
    PioF64View active_power_constant_current;
    PioF64View active_power_constant_power;
    PioF64View reactive_power_constant_impedance;
    PioF64View reactive_power_constant_current;
    PioF64View reactive_power_constant_power;
    PioF64View active_power_exponent;
    PioF64View reactive_power_exponent;
    double voltage_low_pu;
    bool has_voltage_low;
    double voltage_min_pu;
    bool has_voltage_min;
    double voltage_max_pu;
    bool has_voltage_max;
    double cutoff_pu;
    bool has_cutoff;
    double current_limit_pu;
    bool has_current_limit;
} PioDistLoadVoltageModelView;

/**
 * Prescribed terminal powers and the full borrowed voltage law of one PF load.
 */
typedef struct {
    PioStringView load;
    size_t terminal_count;
    PioF64View active_power_w;
    PioF64View reactive_power_var;
    PioDistLoadVoltageModelView voltage_model;
} PioPrescribedLoadDetailsView;

/**
 * One terminal of a prescribed multiconductor load.
 */
typedef struct {
    PioStringView terminal;
    double active_power_w;
    double reactive_power_var;
    double nominal_voltage_v;
    bool has_nominal_voltage;
    double active_impedance_fraction;
    double active_current_fraction;
    double active_power_fraction;
    double reactive_impedance_fraction;
    double reactive_current_fraction;
    double reactive_power_fraction;
    double active_power_exponent;
    double reactive_power_exponent;
} PioTerminalPowerView;

/**
 * One prescribed multiconductor source terminal voltage.
 */
typedef struct {
    PioStringView source;
    size_t terminal_count;
} PioPrescribedSourceVoltageView;

/**
 * One terminal of a prescribed multiconductor source.
 */
typedef struct {
    PioStringView terminal;
    double magnitude_v;
    double angle_radians;
} PioTerminalVoltageView;

/**
 * One isolated multiconductor terminal.
 */
typedef struct {
    PioStringView bus;
    PioStringView terminal;
} PioIsolatedTerminalView;

/**
 * One active multiconductor equipment control.
 */
typedef struct {
    PioStringView kind;
    PioStringView component_id;
} PioActiveControlView;

/**
 * Set sizes and time horizon of one AC SCUC instance.
 */
typedef struct {
    size_t period_count;
    size_t device_count;
    size_t producer_count;
    size_t consumer_count;
    size_t shunt_count;
    size_t branch_switching_cost_count;
    size_t transformer_control_count;
    size_t active_reserve_zone_count;
    size_t reactive_reserve_zone_count;
    size_t contingency_count;
} PioScucDimensionsView;

/**
 * Required SCUC violation costs.
 */
typedef struct {
    double active_power_balance;
    double reactive_power_balance;
    double branch_thermal_limit;
    double energy_requirement;
} PioScucViolationCostView;

/**
 * Active power ramp limits for one SCUC device, in per unit per hour.
 */
typedef struct {
    double up_pu_per_hour;
    double down_pu_per_hour;
    double startup_pu_per_hour;
    double shutdown_pu_per_hour;
} PioScucRampLimitsView;

/**
 * Reserve quantity limits for one SCUC device.
 */
typedef struct {
    double regulation_up_pu;
    double regulation_down_pu;
    double synchronized_pu;
    double nonsynchronized_pu;
    double ramping_up_online_pu;
    double ramping_down_online_pu;
    double ramping_up_offline_pu;
    double ramping_down_offline_pu;
} PioScucReserveLimitsView;

/**
 * Initial commitment durations for one SCUC device.
 */
typedef struct {
    double accumulated_up_time_hours;
    double accumulated_down_time_hours;
} PioScucInitialCommitmentView;

/**
 * Additional active and reactive power capability relation for one device.
 */
typedef struct {
    PioStringView kind;
    double reactive_power_at_zero_active_power_pu;
    double reactive_power_at_zero_active_power_min_pu;
    double reactive_power_at_zero_active_power_max_pu;
    double slope;
    double slope_min;
    double slope_max;
} PioScucReactiveCapabilityView;

/**
 * One SCUC producer or consumer.
 */
typedef struct {
    PioComponentIdView id;
    PioStringView kind;
    bool initial_on_status;
    double on_cost;
    double startup_cost;
    double shutdown_cost;
    double minimum_up_time_hours;
    double minimum_down_time_hours;
    PioScucRampLimitsView ramp_limits;
    PioScucReserveLimitsView reserve_limits;
    PioScucInitialCommitmentView initial_commitment;
    PioScucReactiveCapabilityView reactive_capability;
    size_t period_count;
    size_t startup_cost_adjustment_count;
    size_t startup_limit_count;
    size_t energy_upper_bound_count;
    size_t energy_lower_bound_count;
} PioScucDeviceView;

/**
 * One downtime dependent startup cost adjustment.
 */
typedef struct {
    double cost;
    double maximum_down_time_hours;
} PioScucStartupCostAdjustmentView;

/**
 * One limit on the number of device startups during a time window.
 */
typedef struct {
    double start_time_hours;
    double end_time_hours;
    uint64_t maximum_startups;
} PioScucStartupLimitView;

/**
 * One energy requirement over a time window, in per unit as defined by GOC3.
 */
typedef struct {
    double start_time_hours;
    double end_time_hours;
    double energy_pu;
} PioScucEnergyRequirementView;

/**
 * Reserve costs for one device and one interval, in $/(p.u. h).
 */
typedef struct {
    double regulation_up;
    double regulation_down;
    double synchronized;
    double nonsynchronized;
    double ramping_up_online;
    double ramping_down_online;
    double ramping_up_offline;
    double ramping_down_offline;
    double reactive_up;
    double reactive_down;
} PioScucReserveCostsView;

/**
 * One SCUC device period.
 */
typedef struct {
    bool on_status_min;
    bool on_status_max;
    double active_power_min_pu;
    double active_power_max_pu;
    double reactive_power_min_pu;
    double reactive_power_max_pu;
    size_t energy_cost_block_count;
    PioScucReserveCostsView reserve_costs;
} PioScucDevicePeriodView;

/**
 * One piecewise linear active energy cost block.
 */
typedef struct {
    double marginal_cost;
    double block_size_pu;
} PioScucEnergyCostBlockView;

/**
 * Discrete step limits for one SCUC shunt.
 */
typedef struct {
    PioComponentIdView id;
    double conductance_per_step_pu;
    double susceptance_per_step_pu;
    int64_t step_min;
    int64_t step_max;
    int64_t initial_step;
} PioScucShuntView;

/**
 * Connection and disconnection costs for one switchable AC branch.
 */
typedef struct {
    PioComponentIdView id;
    double connection_cost;
    double disconnection_cost;
} PioScucBranchSwitchingCostView;

/**
 * Tap ratio and phase shift bounds for one transformer.
 */
typedef struct {
    PioComponentIdView id;
    double tap_ratio_min;
    double tap_ratio_max;
    double phase_shift_min_radians;
    double phase_shift_max_radians;
} PioScucTransformerControlView;

/**
 * One active power reserve zone.
 */
typedef struct {
    PioComponentIdView id;
    double regulation_up_requirement_fraction;
    double regulation_down_requirement_fraction;
    double synchronized_requirement_fraction;
    double nonsynchronized_requirement_fraction;
    double regulation_up_violation_cost;
    double regulation_down_violation_cost;
    double synchronized_violation_cost;
    double nonsynchronized_violation_cost;
    double ramping_up_violation_cost;
    double ramping_down_violation_cost;
    size_t period_count;
    size_t bus_count;
} PioScucActiveReserveZoneView;

/**
 * One period of an active power reserve zone.
 */
typedef struct {
    double ramping_up_requirement_pu;
    double ramping_down_requirement_pu;
} PioScucActiveReservePeriodView;

/**
 * One reactive power reserve zone.
 */
typedef struct {
    PioComponentIdView id;
    double reactive_up_violation_cost;
    double reactive_down_violation_cost;
    size_t period_count;
    size_t bus_count;
} PioScucReactiveReserveZoneView;

/**
 * One period of a reactive power reserve zone.
 */
typedef struct {
    double reactive_up_requirement_pu;
    double reactive_down_requirement_pu;
} PioScucReactiveReservePeriodView;

/**
 * One named SCUC contingency.
 */
typedef struct {
    PioComponentIdView id;
    size_t component_count;
} PioScucContingencyView;

/**
 * One component removed by a SCUC contingency.
 */
typedef struct {
    PioComponentIdView id;
} PioScucContingencyComponentView;

/**
 * A borrowed time label and optional duration in seconds. The label remains
 * valid while the time-series handle is live and unmodified.
 */
typedef struct {
    PioStringView label;
    double duration_seconds;
    bool has_duration;
} PioTimePointView;

/**
 * Coordinate metadata for a balanced network.
 */
typedef struct {
    bool has_geo;
    PioStringView space;
    PioStringView crs;
    bool has_crs;
    PioStringView kind;
    bool has_kind;
    bool has_canvas;
    double canvas_width;
    bool has_canvas_width;
    double canvas_height;
    bool has_canvas_height;
    PioStringView canvas_units;
    bool has_canvas_units;
} PioBalancedGeoView;

/**
 * Exact table lengths in source neutral detailed connectivity.
 */
typedef struct {
    size_t omitted_fields;
    size_t component_metadata;
    size_t subnetworks;
    size_t substations;
    size_t voltage_levels;
    size_t bus_breaker_buses;
    size_t calculated_buses;
    size_t connectivity_nodes;
    size_t busbar_sections;
    size_t junctions;
    size_t terminals;
    size_t switches;
    size_t internal_connections;
    size_t operational_limit_groups;
    size_t tap_changers;
    size_t equipment_reactive_limits;
    size_t boundary_lines;
    size_t tie_lines;
    size_t dc_converter_units;
    size_t dc_topological_nodes;
    size_t dc_nodes;
    size_t dc_grounds;
    size_t dc_busbars;
    size_t dc_lines;
    size_t dc_series_devices;
    size_t dc_switches;
    size_t voltage_source_converters;
    size_t line_commutated_converters;
} PioDetailedConnectivityCountsView;

/**
 * One source field that was absent rather than explicitly assigned a value.
 */
typedef struct {
    PioComponentIdView component;
    PioStringView field;
} PioOmittedFieldView;

/**
 * Source neutral metadata attached to one stable component identity.
 */
typedef struct {
    PioComponentIdView component;
    PioStringView name;
    bool has_name;
    PioComponentIdView equipment_container;
    bool has_equipment_container;
    bool fictitious;
    size_t alias_count;
    size_t external_identifier_count;
    size_t property_count;
} PioComponentMetadataView;

/**
 * One source neutral component alias.
 */
typedef struct {
    PioStringView value;
    PioStringView alias_type;
    bool has_alias_type;
} PioComponentAliasView;

/**
 * One source neutral external component identifier.
 */
typedef struct {
    PioStringView value;
    PioStringView authority;
    bool has_authority;
} PioExternalIdentifierView;

/**
 * One source neutral string property.
 */
typedef struct {
    PioStringView name;
    PioStringView value;
} PioStringPropertyView;

/**
 * Source neutral case metadata attached to one subnetwork.
 */
typedef struct {
    PioStringView case_date;
    bool has_case_date;
    int32_t forecast_distance;
    bool has_forecast_distance;
    PioStringView source_model_format;
    bool has_source_model_format;
    PioStringView minimum_validation_level;
    bool has_minimum_validation_level;
} PioCaseMetadataView;

/**
 * One PowSybl subnetwork contained directly by the balanced network.
 */
typedef struct {
    PioComponentIdView component;
    PioComponentIdView parent;
    PioCaseMetadataView case_metadata;
    size_t component_count;
} PioSubnetworkView;

/**
 * One source neutral substation.
 */
typedef struct {
    PioComponentIdView component;
    PioStringView country;
    bool has_country;
    PioStringView operator_name;
    bool has_operator_name;
    size_t geographical_tag_count;
} PioSubstationView;

/**
 * One source neutral voltage level.
 */
typedef struct {
    PioComponentIdView component;
    PioComponentIdView substation;
    bool has_substation;
    double nominal_voltage_kv;
    double low_voltage_limit_kv;
    bool has_low_voltage_limit;
    double high_voltage_limit_kv;
    bool has_high_voltage_limit;
    PioStringView topology_kind;
    size_t bus_count;
} PioVoltageLevelView;

/**
 * One configured bus in bus breaker topology.
 */
typedef struct {
    PioComponentIdView component;
    PioComponentIdView voltage_level;
    size_t calculated_bus_id;
    bool has_calculated_bus;
    double voltage_kv;
    bool has_voltage;
    double angle_degrees;
    bool has_angle;
} PioBusBreakerBusView;

/**
 * One calculated bus explicitly recorded in node breaker topology.
 */
typedef struct {
    PioComponentIdView voltage_level;
    size_t calculated_bus_id;
    size_t node_count;
    double voltage_kv;
    bool has_voltage;
    double angle_degrees;
    bool has_angle;
} PioCalculatedBusView;

/**
 * One source neutral connectivity node.
 */
typedef struct {
    PioComponentIdView component;
    PioComponentIdView voltage_level;
    int32_t node_number;
    bool has_node_number;
    size_t calculated_bus_id;
    bool has_calculated_bus;
} PioConnectivityNodeView;

/**
 * One source neutral busbar section.
 */
typedef struct {
    PioComponentIdView component;
    PioComponentIdView voltage_level;
    PioComponentIdView node;
} PioBusbarSectionView;

/**
 * One source neutral CIM junction.
 */
typedef struct {
    PioComponentIdView component;
} PioJunctionView;

/**
 * One source neutral AC terminal.
 */
typedef struct {
    PioComponentIdView component;
    bool has_component;
    PioComponentIdView equipment;
    uint8_t terminal;
    PioComponentIdView voltage_level;
    PioComponentIdView bus;
    bool has_bus;
    PioComponentIdView connectable_bus;
    bool has_connectable_bus;
    PioComponentIdView node;
    bool has_node;
    bool connected;
    double active_power_mw;
    bool has_active_power;
    double reactive_power_mvar;
    bool has_reactive_power;
} PioDetailedTerminalView;

/**
 * One source neutral bus breaker or node breaker switch.
 */
typedef struct {
    PioComponentIdView component;
    PioComponentIdView voltage_level;
    PioStringView kind;
    PioStringView endpoint1_kind;
    PioComponentIdView endpoint1;
    PioStringView endpoint2_kind;
    PioComponentIdView endpoint2;
    bool open;
    bool retained;
} PioTopologySwitchView;

/**
 * One permanent connection between two node breaker connectivity nodes.
 */
typedef struct {
    PioComponentIdView voltage_level;
    PioComponentIdView node1;
    PioComponentIdView node2;
} PioInternalConnectionView;

/**
 * One named source neutral loading limit set at an equipment terminal.
 */
typedef struct {
    PioComponentIdView equipment;
    uint8_t terminal;
    PioStringView id;
    bool selected;
    size_t property_count;
    bool has_current_limits;
    double current_permanent_limit_a;
    PioStringView current_permanent_limit_name;
    bool has_current_permanent_limit;
    bool has_current_permanent_limit_name;
    size_t current_temporary_limit_count;
    bool has_active_power_limits;
    double active_power_permanent_limit_mw;
    PioStringView active_power_permanent_limit_name;
    bool has_active_power_permanent_limit;
    bool has_active_power_permanent_limit_name;
    size_t active_power_temporary_limit_count;
    bool has_apparent_power_limits;
    double apparent_power_permanent_limit_mva;
    PioStringView apparent_power_permanent_limit_name;
    bool has_apparent_power_permanent_limit;
    bool has_apparent_power_permanent_limit_name;
    size_t apparent_power_temporary_limit_count;
} PioOperationalLimitGroupView;

/**
 * One temporary source neutral loading limit.
 */
typedef struct {
    PioStringView name;
    double value;
    uint64_t acceptable_duration_seconds;
    bool fictitious;
} PioTemporaryLimitView;

/**
 * Min/max or active power dependent reactive limits.
 */
typedef struct {
    PioStringView kind;
    double minimum_reactive_power_mvar;
    double maximum_reactive_power_mvar;
    bool has_minimum_and_maximum;
    PioStringView curve_style;
    bool has_curve_style;
    size_t property_count;
    size_t point_count;
} PioReactiveLimitsView;

/**
 * Optional generation attached to one PowSybl boundary line.
 */
typedef struct {
    bool voltage_regulation_on;
    double minimum_active_power_mw;
    bool has_minimum_active_power;
    double maximum_active_power_mw;
    bool has_maximum_active_power;
    double target_active_power_mw;
    bool has_target_active_power;
    double target_reactive_power_mvar;
    bool has_target_reactive_power;
    double target_voltage_kv;
    bool has_target_voltage;
    PioReactiveLimitsView reactive_limits;
    bool has_reactive_limits;
} PioBoundaryLineGenerationView;

/**
 * One PowSybl boundary line retained beside the balanced calculation view.
 */
typedef struct {
    PioComponentIdView component;
    PioComponentIdView voltage_level;
    double active_power_setpoint_mw;
    double reactive_power_setpoint_mvar;
    double resistance_ohm;
    double reactance_ohm;
    double conductance_siemens;
    double susceptance_siemens;
    PioStringView pairing_key;
    bool has_pairing_key;
    PioBoundaryLineGenerationView generation;
    bool has_generation;
    PioComponentIdView calculation_load;
    bool has_calculation_load;
    PioComponentIdView calculation_generator;
    bool has_calculation_generator;
} PioBoundaryLineView;

/**
 * One point of a reactive capability curve.
 */
typedef struct {
    double active_power_mw;
    double minimum_reactive_power_mvar;
    double maximum_reactive_power_mvar;
    size_t property_count;
} PioReactiveCapabilityCurvePointView;

/**
 * One PowSybl tie line and the two boundary lines that define it.
 */
typedef struct {
    PioComponentIdView component;
    PioComponentIdView boundary_line1;
    PioComponentIdView boundary_line2;
    PioComponentIdView calculation_branch;
    bool has_calculation_branch;
} PioTieLineView;

/**
 * Borrowed reference to one numbered equipment terminal.
 */
typedef struct {
    PioComponentIdView equipment;
    uint8_t terminal;
} PioTerminalReferenceView;

/**
 * One source neutral transformer tap changer.
 */
typedef struct {
    PioComponentIdView component;
    bool has_component;
    PioComponentIdView transformer;
    uint8_t winding;
    PioStringView kind;
    int32_t tap_position;
    bool has_tap_position;
    int32_t solved_tap_position;
    bool has_solved_tap_position;
    int32_t low_tap_position;
    int32_t neutral_tap_position;
    bool has_neutral_tap_position;
    int32_t normal_tap_position;
    bool has_normal_tap_position;
    double voltage_step_increment_percent;
    bool has_voltage_step_increment_percent;
    bool load_tap_changing_capabilities;
    bool regulating;
    PioStringView regulation_mode;
    bool has_regulation_mode;
    double regulation_value;
    bool has_regulation_value;
    double target_deadband;
    bool has_target_deadband;
    PioTerminalReferenceView regulation_terminal;
    bool has_regulation_terminal;
    size_t step_count;
} PioTapChangerView;

/**
 * One source neutral transformer tap changer step.
 */
typedef struct {
    int32_t position;
    double ratio_pu;
    double phase_shift_degrees;
    double resistance_deviation_percent;
    double reactance_deviation_percent;
    double conductance_deviation_percent;
    double susceptance_deviation_percent;
} PioTapChangerStepView;

/**
 * Reactive limits retained for one equipment record.
 */
typedef struct {
    PioComponentIdView equipment;
    PioReactiveLimitsView limits;
} PioEquipmentReactiveLimitsView;

/**
 * One source neutral DC converter unit.
 */
typedef struct {
    PioComponentIdView component;
    PioComponentIdView substation;
    bool has_substation;
    PioStringView operation_mode;
} PioDcConverterUnitView;

/**
 * One physical or energized node in source neutral DC connectivity.
 */
typedef struct {
    PioComponentIdView component;
    PioStringView kind;
    double nominal_voltage_kv;
    bool has_nominal_voltage;
    double voltage_kv;
    bool has_voltage;
    PioComponentIdView dc_converter_unit;
    bool has_dc_converter_unit;
    PioComponentIdView dc_topological_node;
    bool has_dc_topological_node;
} PioDcNodeView;

/**
 * One terminal of source neutral DC conducting equipment.
 */
typedef struct {
    PioComponentIdView component;
    bool has_component;
    uint32_t sequence_number;
    bool has_sequence_number;
    PioComponentIdView dc_node;
    bool has_dc_node;
    PioComponentIdView dc_topological_node;
    bool has_dc_topological_node;
    PioStringView polarity;
    bool has_polarity;
    bool connected;
    bool has_connected;
    double active_power_mw;
    bool has_active_power;
    double current_a;
    bool has_current;
} PioDcTerminalView;

/**
 * One source neutral DC conducting equipment record.
 */
typedef struct {
    PioComponentIdView component;
    PioComponentIdView equipment_container;
    bool has_equipment_container;
    PioStringView kind;
    size_t terminal_count;
    PioDcTerminalView terminal1;
    PioDcTerminalView terminal2;
    double rated_dc_voltage_kv;
    bool has_rated_dc_voltage;
    double resistance_ohm;
    bool has_resistance;
    double inductance_h;
    bool has_inductance;
    double capacitance_f;
    bool has_capacitance;
    double length_km;
    bool has_length;
    PioStringView switch_kind;
    bool has_switch_kind;
    bool open;
    bool has_open;
} PioDcEquipmentView;

/**
 * One source neutral AC/DC converter.
 */
typedef struct {
    PioComponentIdView component;
    PioStringView kind;
    PioComponentIdView dc_converter_unit;
    bool has_dc_converter_unit;
    PioDcTerminalView dc_terminal1;
    PioDcTerminalView dc_terminal2;
    double base_apparent_power_mva;
    bool has_base_apparent_power;
    double minimum_active_power_mw;
    bool has_minimum_active_power;
    double maximum_active_power_mw;
    bool has_maximum_active_power;
    double minimum_dc_voltage_kv;
    bool has_minimum_dc_voltage;
    double maximum_dc_voltage_kv;
    bool has_maximum_dc_voltage;
    double rated_dc_voltage_kv;
    bool has_rated_dc_voltage;
    double valve_u0_kv;
    bool has_valve_u0;
    uint32_t number_of_valves;
    bool has_number_of_valves;
    double idle_loss_mw;
    bool has_idle_loss;
    double switching_loss_mw_per_ampere;
    bool has_switching_loss;
    double resistive_loss_ohm;
    bool has_resistive_loss;
    PioStringView control_mode;
    bool has_control_mode;
    double active_power_at_pcc_mw;
    bool has_active_power_at_pcc;
    double reactive_power_at_pcc_mvar;
    bool has_reactive_power_at_pcc;
    double target_active_power_mw;
    bool has_target_active_power;
    double target_dc_voltage_kv;
    bool has_target_dc_voltage;
    PioTerminalReferenceView pcc_terminal;
    bool has_pcc_terminal;
    size_t droop_curve_segment_count;
    bool has_droop_curve;
    double droop;
    bool has_droop;
    double droop_compensation;
    bool has_droop_compensation;
    double q_share;
    bool has_q_share;
    double maximum_modulation_index;
    bool has_maximum_modulation_index;
    double maximum_valve_current_a;
    bool has_maximum_valve_current;
    double dc_current_a;
    bool has_dc_current;
    double ac_voltage_kv;
    bool has_ac_voltage;
    double dc_voltage_kv;
    bool has_dc_voltage;
    bool voltage_regulator_on;
    bool has_voltage_regulator_on;
    double voltage_setpoint_kv;
    bool has_voltage_setpoint;
    double reactive_power_setpoint_mvar;
    bool has_reactive_power_setpoint;
    PioReactiveLimitsView reactive_limits;
    bool has_reactive_limits;
    double pole_loss_active_power_mw;
    bool has_pole_loss_active_power;
    PioStringView reactive_model;
    bool has_reactive_model;
    double power_factor;
    bool has_power_factor;
    PioStringView operating_mode;
    bool has_operating_mode;
    double rated_dc_current_a;
    bool has_rated_dc_current;
    double minimum_alpha_degrees;
    bool has_minimum_alpha;
    double maximum_alpha_degrees;
    bool has_maximum_alpha;
    double minimum_gamma_degrees;
    bool has_minimum_gamma;
    double maximum_gamma_degrees;
    bool has_maximum_gamma;
    double target_alpha_degrees;
    bool has_target_alpha;
    double target_gamma_degrees;
    bool has_target_gamma;
    double target_dc_current_a;
    bool has_target_dc_current;
    double alpha_degrees;
    bool has_alpha;
    double gamma_degrees;
    bool has_gamma;
    double delta_degrees;
    bool has_delta;
    double uf_kv;
    bool has_uf;
    double uv_kv;
    bool has_uv;
} PioAcDcConverterView;

/**
 * One segment of an AC/DC converter DC voltage droop curve.
 */
typedef struct {
    double minimum_voltage_kv;
    double maximum_voltage_kv;
    double k;
} PioDroopCurveSegmentView;

/**
 * One point in a balanced network coordinate space.
 */
typedef struct {
    double x;
    double y;
    PioStringView kind;
    bool has_kind;
} PioBalancedLocationView;

/**
 * One balanced bus. String and coefficient spans borrow from the network.
 */
typedef struct {
    PioStringView component_id;
    bool has_component_id;
    size_t id;
    PioStringView bus_type;
    double vm_pu;
    double va_degrees;
    double base_kv;
    double vmax_pu;
    double vmin_pu;
    bool has_emergency_voltage_limits;
    double emergency_vmax_pu;
    double emergency_vmin_pu;
    size_t area;
    size_t zone;
    PioStringView name;
    bool has_name;
    PioBalancedLocationView location;
    bool has_location;
} PioBalancedBusView;

/**
 * Voltage dependence attached to one balanced load.
 */
typedef struct {
    PioStringView kind;
    double p_constant_power_mw;
    double q_constant_power_mvar;
    double p_constant_current_mw;
    double q_constant_current_mvar;
    double p_constant_impedance_mw;
    double q_constant_impedance_mvar;
    double exponential_p_mw;
    double exponential_q_mvar;
    double gamma_p;
    double gamma_q;
    double nominal_voltage_pu;
    bool has_nominal_voltage;
    int32_t load_type;
    bool has_load_type;
    double scaling;
    bool has_scaling;
} PioBalancedLoadVoltageModelView;

/**
 * One balanced load.
 */
typedef struct {
    PioStringView component_id;
    bool has_component_id;
    size_t bus_id;
    double p_mw;
    double q_mvar;
    bool in_service;
    PioBalancedLoadVoltageModelView voltage_model;
} PioBalancedLoadView;

/**
 * One balanced shunt.
 */
typedef struct {
    PioStringView component_id;
    bool has_component_id;
    size_t bus_id;
    double conductance_mw;
    double susceptance_mvar;
    bool in_service;
    uint32_t section_count;
    bool has_section_count;
    bool has_control;
    PioStringView control_mode;
    double control_vmax_pu;
    double control_vmin_pu;
    size_t control_bus_id;
    bool has_control_bus;
    double control_reactive_range_percent;
    size_t control_block_count;
} PioBalancedShuntView;

/**
 * One switched shunt block.
 */
typedef struct {
    uint32_t steps;
    double conductance_mw;
    double susceptance_mvar;
} PioShuntBlockView;

/**
 * One balanced static VAR compensator.
 */
typedef struct {
    PioStringView component_id;
    bool has_component_id;
    size_t bus_id;
    double minimum_susceptance_siemens;
    double maximum_susceptance_siemens;
    double voltage_setpoint_kv;
    double reactive_power_setpoint_mvar;
    PioStringView regulation_mode;
    bool regulating;
    PioTerminalReferenceView regulating_terminal;
    bool has_regulating_terminal;
    double active_power_mw;
    double reactive_power_mvar;
    bool in_service;
} PioBalancedStaticVarCompensatorView;

/**
 * Automatic transformer tap or phase control.
 */
typedef struct {
    PioStringView mode;
    bool enabled;
    size_t controlled_bus_id;
    bool has_controlled_bus;
    bool controlled_bus_on_winding_side;
    PioTerminalReferenceView regulating_terminal;
    bool has_regulating_terminal;
    double tap_min;
    double tap_max;
    double band_min;
    double band_max;
    uint32_t tap_position_count;
    double mva_base;
    double winding_connection_angle;
    bool has_winding_connection_angle;
} PioTransformerControlView;

/**
 * One balanced branch or two-winding transformer.
 * The three current ratings keep their source units. IIDM uses amperes.
 * PowerModels uses per unit when per_unit is true and equivalent MVA
 * at nominal voltage otherwise. The rate fields are separate MVA limits.
 */
typedef struct {
    PioStringView component_id;
    bool has_component_id;
    PioStringView name;
    bool has_name;
    size_t from_bus_id;
    size_t to_bus_id;
    double resistance_pu;
    double reactance_pu;
    double total_charging_susceptance_pu;
    bool terminal_charging_is_explicit;
    double from_conductance_pu;
    double from_susceptance_pu;
    double to_conductance_pu;
    double to_susceptance_pu;
    double rate_a_mva;
    double rate_b_mva;
    double rate_c_mva;
    size_t additional_rating_count;
    bool has_current_ratings;
    double current_rating_a;
    double current_rating_b;
    double current_rating_c;
    double tap_ratio;
    double effective_tap_ratio;
    double phase_shift_degrees;
    bool in_service;
    double angle_min_degrees;
    double angle_max_degrees;
    PioTransformerControlView control;
    bool has_control;
    size_t route_point_count;
    bool has_route;
} PioBalancedBranchView;

/**
 * One named branch MVA rating beyond rating A, B, and C.
 */
typedef struct {
    PioStringView name;
    double rate_mva;
} PioBranchRatingView;

/**
 * One generator cost curve.
 */
typedef struct {
    uint8_t model;
    double startup;
    double shutdown;
    size_t ncost;
    PioF64View coefficients;
} PioGeneratorCostView;

/**
 * Governor and distributed slack settings for a generator or storage element.
 */
typedef struct {
    bool participate;
    double droop_percent;
    bool has_droop_percent;
    double participation_factor;
    bool has_participation_factor;
    double minimum_target_active_power_mw;
    bool has_minimum_target_active_power;
    double maximum_target_active_power_mw;
    bool has_maximum_target_active_power;
} PioActivePowerControlView;

/**
 * One balanced generator.
 */
typedef struct {
    PioStringView component_id;
    bool has_component_id;
    size_t bus_id;
    PioStringView energy_source;
    double active_power_mw;
    double reactive_power_mvar;
    double active_power_max_mw;
    double active_power_min_mw;
    double reactive_power_max_mvar;
    double reactive_power_min_mvar;
    double voltage_setpoint_pu;
    double machine_base_mva;
    bool in_service;
    bool has_cost;
    PioGeneratorCostView cost;
    size_t regulated_bus_id;
    bool has_regulated_bus;
    size_t capability_count;
    PioActivePowerControlView active_power_control;
    bool has_active_power_control;
    bool voltage_regulation_on;
    PioTerminalReferenceView regulating_terminal;
    bool has_regulating_terminal;
} PioBalancedGeneratorView;

/**
 * One optional generator capability or ramp field.
 */
typedef struct {
    PioStringView name;
    double value;
    bool has_value;
} PioGeneratorCapabilityView;

/**
 * One balanced storage element. The current_rating field keeps source units.
 * For PowerModels, use the input per_unit flag as for PioBalancedBranchView.
 */
typedef struct {
    PioStringView component_id;
    bool has_component_id;
    size_t bus_id;
    double active_power_mw;
    double reactive_power_mvar;
    double energy_mwh;
    double energy_rating_mwh;
    double charge_rating_mw;
    double discharge_rating_mw;
    double charge_efficiency;
    double discharge_efficiency;
    double thermal_rating_mva;
    double current_rating;
    bool has_current_rating;
    double reactive_power_min_mvar;
    double reactive_power_max_mvar;
    double resistance_pu;
    double reactance_pu;
    double active_power_loss_mw;
    double reactive_power_loss_mvar;
    bool in_service;
    PioActivePowerControlView active_power_control;
    bool has_active_power_control;
} PioBalancedStorageView;

/**
 * One balanced transmission switch. The current_rating_a field keeps source
 * units. Check the input basis as for PioBalancedBranchView before treating
 * the number as amperes.
 */
typedef struct {
    PioStringView component_id;
    bool has_component_id;
    size_t from_bus_id;
    size_t to_bus_id;
    bool closed;
    double thermal_rating_mva;
    bool has_thermal_rating;
    double current_rating_a;
    bool has_current_rating;
    double from_active_power_mw;
    bool has_from_active_power;
    double from_reactive_power_mvar;
    bool has_from_reactive_power;
    double to_active_power_mw;
    bool has_to_active_power;
    double to_reactive_power_mvar;
    bool has_to_reactive_power;
} PioBalancedSwitchView;

/**
 * One AC terminal converter station of a balanced HVDC line.
 */
typedef struct {
    PioComponentIdView component;
    PioStringView kind;
    double loss_factor_percent;
    bool voltage_regulator_on;
    bool has_voltage_regulator_on;
    double voltage_setpoint_kv;
    bool has_voltage_setpoint;
    double reactive_power_setpoint_mvar;
    bool has_reactive_power_setpoint;
    double power_factor;
    bool has_power_factor;
    PioTerminalReferenceView regulating_terminal;
    bool has_regulating_terminal;
} PioBalancedHvdcConverterView;

/**
 * One balanced two terminal HVDC line in the stored MATPOWER signs.
 *
 * From active power is positive into the link. To active power and both
 * reactive powers are positive into their buses. To obtain the powers
 * drawn from each bus, use (from_active, -from_reactive) and
 * (-to_active, -to_reactive). The active loss is from_active - to_active.
 */
typedef struct {
    PioStringView component_id;
    bool has_component_id;
    size_t from_bus_id;
    size_t to_bus_id;
    bool in_service;
    double from_active_power_mw;
    double to_active_power_mw;
    double from_reactive_power_mvar;
    double to_reactive_power_mvar;
    double from_voltage_pu;
    double to_voltage_pu;
    double minimum_active_power_mw;
    double maximum_active_power_mw;
    double minimum_from_reactive_power_mvar;
    double maximum_from_reactive_power_mvar;
    double minimum_to_reactive_power_mvar;
    double maximum_to_reactive_power_mvar;
    double constant_loss_mw;
    double proportional_loss;
    double resistance_ohm;
    bool has_resistance;
    double nominal_voltage_kv;
    bool has_nominal_voltage;
    PioStringView converters_mode;
    bool has_converters_mode;
    PioBalancedHvdcConverterView converter1;
    bool has_converter1;
    PioBalancedHvdcConverterView converter2;
    bool has_converter2;
    PioGeneratorCostView cost;
    bool has_cost;
} PioBalancedHvdcView;

/**
 * One balanced three winding transformer.
 */
typedef struct {
    PioStringView component_id;
    bool has_component_id;
    PioStringView name;
    bool has_name;
    size_t winding_count;
    size_t impedance_count;
    double star_voltage_magnitude_pu;
    double star_voltage_angle_degrees;
    double magnetizing_conductance_pu;
    double magnetizing_susceptance_pu;
    bool in_service;
    /**
     * Where the magnetizing admittance connects: `star_point` (between the
     * star point and ground) or `winding1_terminal` (between winding 1's bus
     * and ground, outside its ratio, as PSS/E states it).
     */
    PioStringView magnetizing_connection;
} PioBalancedThreeWindingTransformerView;

/**
 * One winding of a balanced three winding transformer.
 */
typedef struct {
    size_t bus_id;
    double tap_ratio;
    double phase_shift_degrees;
    double nominal_voltage_kv;
    double rating_a_mva;
    double rating_b_mva;
    double rating_c_mva;
    PioTransformerControlView control;
    bool has_control;
} PioThreeWindingTransformerWindingView;

/**
 * One pairwise impedance of a balanced three winding transformer.
 */
typedef struct {
    double resistance_pu;
    double reactance_pu;
    double base_mva;
} PioThreeWindingTransformerImpedanceView;

/**
 * One balanced control area.
 */
typedef struct {
    size_t number;
    size_t slack_bus_id;
    bool has_slack_bus;
    double net_interchange_mw;
    double tolerance_mw;
    PioStringView name;
    bool has_name;
    PioStringView component_id;
    bool has_component_id;
    PioStringView area_type;
    bool has_area_type;
} PioBalancedAreaView;

/**
 * Coordinate metadata for a multiconductor network.
 */
typedef struct {
    bool has_geo;
    PioStringView space;
    PioStringView crs;
    bool has_crs;
    PioStringView kind;
    bool has_kind;
    bool has_canvas;
    double canvas_width;
    bool has_canvas_width;
    double canvas_height;
    bool has_canvas_height;
    PioStringView canvas_units;
    bool has_canvas_units;
} PioMulticonductorGeoView;

/**
 * Exact table lengths in a multiconductor network.
 *
 * Source extension `extras` maps are not exposed through the C ABI. They are
 * retained by PowerIO for same format emission but are not PowerIO domain data.
 */
typedef struct {
    size_t buses;
    size_t line_codes;
    size_t lines;
    size_t switches;
    size_t transformers;
    size_t loads;
    size_t generators;
    size_t inverter_based_resources;
    size_t control_profiles;
    size_t shunts;
    size_t capacitors;
    size_t voltage_sources;
    size_t untyped_objects;
    size_t commands;
    size_t options;
} PioMulticonductorNetworkCountsView;

/**
 * One point in a multiconductor network coordinate space.
 */
typedef struct {
    double x;
    double y;
    PioStringView kind;
    bool has_kind;
} PioMulticonductorLocationView;

/**
 * One multiconductor bus.
 */
typedef struct {
    PioStringView id;
    size_t terminal_count;
    size_t grounded_terminal_count;
    double voltage_min_v;
    bool has_voltage_min;
    double voltage_max_v;
    bool has_voltage_max;
    /**
     * Nonuniform phase bounds, in phase-terminal order, used when the scalar is absent.
     */
    PioF64View phase_to_ground_voltage_min_v;
    bool has_phase_to_ground_voltage_min;
    PioF64View phase_to_ground_voltage_max_v;
    bool has_phase_to_ground_voltage_max;
    PioF64View phase_to_neutral_voltage_min_v;
    bool has_phase_to_neutral_voltage_min;
    PioF64View phase_to_neutral_voltage_max_v;
    bool has_phase_to_neutral_voltage_max;
    PioF64View phase_to_phase_voltage_min_v;
    bool has_phase_to_phase_voltage_min;
    PioF64View phase_to_phase_voltage_max_v;
    bool has_phase_to_phase_voltage_max;
    double positive_sequence_voltage_min_v;
    bool has_positive_sequence_voltage_min;
    double positive_sequence_voltage_max_v;
    bool has_positive_sequence_voltage_max;
    double negative_sequence_voltage_max_v;
    bool has_negative_sequence_voltage_max;
    double zero_sequence_voltage_max_v;
    bool has_zero_sequence_voltage_max;
    double neutral_to_ground_voltage_max_v;
    bool has_neutral_to_ground_voltage_max;
    PioMulticonductorLocationView location;
    bool has_location;
} PioMulticonductorBusView;

/**
 * One multiconductor line code.
 */
typedef struct {
    PioStringView name;
    size_t conductor_count;
    size_t resistance_matrix_row_count;
    size_t reactance_matrix_row_count;
    size_t conductance_from_matrix_row_count;
    size_t susceptance_from_matrix_row_count;
    size_t conductance_to_matrix_row_count;
    size_t susceptance_to_matrix_row_count;
    PioF64View current_limit_a;
    bool has_current_limit;
    PioF64View apparent_power_limit_va;
    bool has_apparent_power_limit;
    PioStringView source;
    bool has_source;
} PioMulticonductorLineCodeView;

/**
 * One multiconductor line.
 */
typedef struct {
    PioStringView name;
    PioStringView bus_from;
    PioStringView bus_to;
    size_t terminal_map_from_count;
    size_t terminal_map_to_count;
    PioStringView line_code;
    double length_m;
    size_t route_point_count;
    bool has_route;
    PioF64View current_limit_a;
    bool has_current_limit;
    PioF64View apparent_power_limit_va;
    bool has_apparent_power_limit;
} PioMulticonductorLineView;

/**
 * One multiconductor switch.
 */
typedef struct {
    PioStringView name;
    PioStringView bus_from;
    PioStringView bus_to;
    size_t terminal_map_from_count;
    size_t terminal_map_to_count;
    bool open;
    PioF64View current_limit_a;
    bool has_current_limit;
} PioMulticonductorSwitchView;

/**
 * One multiconductor transformer.
 */
typedef struct {
    PioStringView name;
    size_t winding_count;
    PioF64View short_circuit_reactance_percent;
    size_t phase_count;
} PioMulticonductorTransformerView;

/**
 * One winding of a multiconductor transformer.
 */
typedef struct {
    PioStringView bus;
    size_t terminal_map_count;
    PioStringView connection;
    double rated_voltage_v;
    double apparent_power_rating_va;
    double resistance_percent;
    double tap;
    double neutral_resistance_ohm;
    bool has_neutral_resistance;
    double neutral_reactance_ohm;
    bool has_neutral_reactance;
} PioMulticonductorTransformerWindingView;

/**
 * One multiconductor load.
 */
typedef struct {
    PioStringView name;
    PioStringView bus;
    size_t terminal_map_count;
    PioStringView configuration;
    PioF64View active_power_nominal_w;
    PioF64View reactive_power_nominal_var;
    PioStringView voltage_model;
    PioF64View nominal_voltage_v;
    PioF64View active_power_constant_impedance;
    PioF64View active_power_constant_current;
    PioF64View active_power_constant_power;
    PioF64View reactive_power_constant_impedance;
    PioF64View reactive_power_constant_current;
    PioF64View reactive_power_constant_power;
    PioF64View active_power_exponent;
    PioF64View reactive_power_exponent;
} PioMulticonductorLoadView;

/**
 * One multiconductor load with its complete voltage law. Existing load views
 * retain their ABI layout and continue to reject laws they cannot describe.
 */
typedef struct {
    PioStringView name;
    PioStringView bus;
    size_t terminal_map_count;
    PioStringView configuration;
    PioF64View active_power_nominal_w;
    PioF64View reactive_power_nominal_var;
    PioDistLoadVoltageModelView voltage_model;
} PioMulticonductorLoadDetailsView;

/**
 * One multiconductor generator.
 */
typedef struct {
    PioStringView name;
    PioStringView bus;
    size_t terminal_map_count;
    PioStringView configuration;
    PioF64View active_power_nominal_w;
    PioF64View reactive_power_nominal_var;
    PioF64View active_power_min_w;
    bool has_active_power_min;
    PioF64View active_power_max_w;
    bool has_active_power_max;
    PioF64View reactive_power_min_var;
    bool has_reactive_power_min;
    PioF64View reactive_power_max_var;
    bool has_reactive_power_max;
    PioF64View active_power_dispatch_cost_per_kwh;
    bool has_active_power_dispatch_cost;
    PioF64View apparent_power_limit_va;
    bool has_apparent_power_limit;
    PioF64View current_limit_a;
    bool has_current_limit;
} PioMulticonductorGeneratorView;

/**
 * One inverter based resource.
 */
typedef struct {
    PioStringView name;
    PioStringView bus;
    size_t terminal_map_count;
    PioStringView topology;
    PioStringView prime_mover;
    PioF64View apparent_power_limit_va;
    PioF64View current_limit_a;
    bool has_current_limit;
    double active_power_available_w;
    bool has_active_power_available;
    PioF64View active_power_min_w;
    bool has_active_power_min;
    PioF64View active_power_max_w;
    bool has_active_power_max;
    PioF64View reactive_power_min_var;
    bool has_reactive_power_min;
    PioF64View reactive_power_max_var;
    bool has_reactive_power_max;
    PioStringView control_profile;
    bool has_control_profile;
    PioStringView voltage_aggregation;
    bool has_voltage_aggregation;
} PioInverterBasedResourceView;

/**
 * One inverter control profile.
 */
typedef struct {
    PioStringView name;
    bool has_power_factor;
    double power_factor;
    bool has_volt_var;
    PioStringView volt_var_voltage_reference;
    bool has_volt_var_voltage_reference;
    PioF64View volt_var_breakpoints;
    PioF64View volt_var_reactive_power_limits;
    PioStringView volt_var_reactive_power_unit;
    bool has_volt_var_reactive_power_unit;
    PioStringView volt_var_reactive_power_reference;
    bool has_volt_var_reactive_power_reference;
    double volt_var_active_power_min_for_reactive_power_w;
    bool has_volt_var_active_power_min_for_reactive_power;
    double volt_var_active_power_min_for_max_reactive_power_w;
    bool has_volt_var_active_power_min_for_max_reactive_power;
    bool has_volt_watt;
    PioStringView volt_watt_voltage_reference;
    bool has_volt_watt_voltage_reference;
    PioF64View volt_watt_breakpoints;
    PioF64View volt_watt_active_power_limits;
    PioStringView volt_watt_active_power_unit;
    bool has_volt_watt_active_power_unit;
    PioStringView volt_watt_active_power_reference;
    bool has_volt_watt_active_power_reference;
} PioControlProfileView;

/**
 * One multiconductor shunt.
 */
typedef struct {
    PioStringView name;
    PioStringView bus;
    size_t terminal_map_count;
    size_t conductance_matrix_row_count;
    size_t susceptance_matrix_row_count;
} PioMulticonductorShuntView;

/**
 * One multiconductor capacitor.
 */
typedef struct {
    PioStringView name;
    PioStringView bus;
    size_t terminal_map_count;
    PioStringView configuration;
    double rated_reactive_power_var;
    double nominal_voltage_v;
} PioMulticonductorCapacitorView;

/**
 * One multiconductor voltage source.
 */
typedef struct {
    PioStringView name;
    PioStringView bus;
    size_t terminal_map_count;
    PioF64View voltage_magnitude_v;
    PioF64View voltage_angle_rad;
    /**
     * Dollars/kWh in phase order, excluding neutral terminals.
     */
    PioF64View energy_cost_rate_per_kwh;
    bool has_energy_cost_rate;
} PioVoltageSourceView;

/**
 * One source object retained without a typed PowerIO representation.
 */
typedef struct {
    PioStringView class_name;
    PioStringView name;
    size_t property_count;
} PioMulticonductorUntypedObjectView;

/**
 * One property of an untyped source object.
 */
typedef struct {
    PioStringView name;
    bool has_name;
    PioStringView value;
} PioMulticonductorUntypedPropertyView;

/**
 * One retained source command.
 */
typedef struct {
    PioStringView verb;
    PioStringView args;
} PioMulticonductorCommandView;

/**
 * One AC island of a balanced network, read from a `PioIslands` handle.
 * Every view is borrowed from the handle. Bus indices are zero based
 * positions in the network's bus table; bus ids are the source's own.
 * `generator_rows` and `hvdc_rows` are zero based positions in the generator
 * and HVDC tables: the in service generators on the island's buses and the in
 * service HVDC lines that tie it to another island. `supplied` is true when an
 * in service generator can supply the island.
 */
typedef struct {
    PioSizeView bus_indices;
    PioSizeView bus_ids;
    PioSizeView reference_bus_indices;
    PioSizeView reference_bus_ids;
    PioSizeView generator_rows;
    PioSizeView hvdc_rows;
    bool supplied;
} PioIslandView;

/**
 * Complete source boundary without changing the legacy source-view layout.
 * Source phasors specify V(terminal) - V(reference). A named reference is
 * on source.bus and does not imply grounding; an absent reference means
 * earth. Borrowed data lives with the owner.
 */
typedef struct {
    PioVoltageSourceView source;
    PioStringView reference_terminal;
    bool has_reference_terminal;
} PioVoltageSourceBoundaryView;

/**
 * One branch's opening and closing cost in objective units, by branch
 * identity. Only a change against the initial topology costs anything.
 */
typedef struct {
    PioStringView id;
    double open_cost;
    double close_cost;
} PioBranchSwitchingCost;

/**
 * Explicit current magnitude limits at a branch's two terminals, per unit
 * on the system MVA base and each terminal bus's nominal voltage. A side
 * whose `has_` flag is false is unbounded.
 */
typedef struct {
    PioStringView id;
    double from_pu;
    double to_pu;
    bool has_from_pu;
    bool has_to_pu;
} PioBranchCurrentLimit;

/**
 * AC optimal transmission switching options. `switchable` is `all`,
 * `none`, or `only` (then `identities` names the switchable branches);
 * `islanding` is `forbidden` or `allowed`; `current_limits` is `skip`,
 * `stated`, or `derive_from_rate_a`. Arrays carry their element counts and
 * are read during the call only.
 */
typedef struct {
    PioStringView switchable;
    const PioStringView *identities;
    size_t identities_len;
    const PioBranchSwitchingCost *switching_costs;
    size_t switching_costs_len;
    PioStringView islanding;
    size_t max_open;
    bool has_max_open;
    size_t max_switched;
    bool has_max_switched;
    PioStringView current_limits;
    const PioBranchCurrentLimit *stated_current_limits;
    size_t stated_current_limits_len;
} PioAcOtsOptions;

/**
 * The stated switching options of one AC optimal transmission switching
 * instance, and its branch count. Per-branch settings are read with
 * `pio_ac_ots_instance_branch_at`. The strings are static.
 */
typedef struct {
    PioStringView switchable;
    PioStringView islanding;
    PioStringView current_limits;
    size_t branch_count;
    size_t max_open;
    bool has_max_open;
    size_t max_switched;
    bool has_max_switched;
} PioAcOtsOptionsView;

/**
 * One physical branch as an AC optimal transmission switching instance
 * sees it: its identity, initial status, whether it may switch, its
 * switching costs, its stated current limits, and the current limits that
 * apply under the instance's policy. Borrowed data lives with the owner.
 */
typedef struct {
    PioStringView id;
    bool initial_closed;
    bool switchable;
    bool has_switching_cost;
    double open_cost;
    double close_cost;
    double stated_from_pu;
    double stated_to_pu;
    bool has_stated_from_pu;
    bool has_stated_to_pu;
    double current_from_pu;
    double current_to_pu;
    bool has_current_from_pu;
    bool has_current_to_pu;
} PioAcOtsBranchView;

/**
 * The totals of one AC optimal transmission switching solution. The
 * objective includes the switching cost when the instance's objective
 * states the switching cost term.
 */
typedef struct {
    size_t branch_count;
    size_t branches_open;
    size_t branches_switched;
    double switching_cost;
    double objective;
} PioAcOtsSolutionView;

#ifdef __cplusplus
extern "C" {
#endif // __cplusplus

/**
 * Return the PowerIO crate version.
 */
PioStringView pio_version(void);

/**
 * Return the release of this library as numbers.
 *
 * The library works with a program compiled against a header from the same
 * release series at the library's release or an older one; see
 * `PIO_VERSION_MAJOR`.
 */
PioVersionView pio_version_numbers(void);

/**
 * The failure's stable diagnostic code.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioStringView pio_error_code(const PioError *error);

/**
 * The rendered failure message.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioStringView pio_error_message(const PioError *error);

/**
 * The structured diagnostics that caused the failure.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioDiagnostics *pio_error_diagnostics(const PioError *error);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 * The input handle must remain live and immutable throughout this call.
 */
PioError *pio_error_retain(const PioError *error);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 * A non-null handle must be owned and unused by concurrent calls.
 */
void pio_error_release(PioError *error);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
size_t pio_diagnostics_len(const PioDiagnostics *diagnostics);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioStringView pio_diagnostic_code(const PioDiagnostics *diagnostics, size_t index);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioStringView pio_diagnostic_severity(const PioDiagnostics *diagnostics, size_t index);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioStringView pio_diagnostic_message(const PioDiagnostics *diagnostics, size_t index);

/**
 * Whether this diagnostic has a durable identity.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_diagnostic_has_id(const PioDiagnostics *diagnostics, size_t index);

/**
 * Borrow this diagnostic's durable identity, or an empty view when absent.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioStringView pio_diagnostic_id(const PioDiagnostics *diagnostics, size_t index);

/**
 * Whether this diagnostic names a value element.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_diagnostic_has_target(const PioDiagnostics *diagnostics, size_t index);

/**
 * Borrow this diagnostic's value element locator, or an empty view when absent.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioStringView pio_diagnostic_target(const PioDiagnostics *diagnostics, size_t index);

/**
 * Whether this diagnostic carries a suggested action.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_diagnostic_has_suggested_action(const PioDiagnostics *diagnostics, size_t index);

/**
 * Borrow this diagnostic's suggested action, or an empty view when absent.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioStringView pio_diagnostic_suggested_action(const PioDiagnostics *diagnostics, size_t index);

/**
 * Number of source byte ranges attached to this diagnostic.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
size_t pio_diagnostic_n_spans(const PioDiagnostics *diagnostics, size_t index);

/**
 * Read one source byte range. The source string borrows from `diagnostics`.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_diagnostic_span(const PioDiagnostics *diagnostics,
                         size_t index,
                         size_t span_index,
                         PioDiagnosticSpanView *output,
                         PioError **error);

/**
 * Number of other diagnostic identities referenced by this diagnostic.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
size_t pio_diagnostic_n_related(const PioDiagnostics *diagnostics, size_t index);

/**
 * Borrow one related diagnostic identity, or an empty view when out of range.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioStringView pio_diagnostic_related(const PioDiagnostics *diagnostics,
                                     size_t index,
                                     size_t related_index);

/**
 * Serialize this diagnostic's structured details as an owned JSON object.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioString *pio_diagnostic_details_json(const PioDiagnostics *diagnostics,
                                       size_t index,
                                       PioError **error);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 * The input handle must remain live and immutable throughout this call.
 */
PioDiagnostics *pio_diagnostics_retain(const PioDiagnostics *diagnostics);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 * A non-null handle must be owned and unused by concurrent calls.
 */
void pio_diagnostics_release(PioDiagnostics *diagnostics);

/**
 * Acquire a file or directory path.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioSource *pio_source_open(const char *path, size_t path_len, PioError **error);

/**
 * Retain named bytes as an in-memory source. Binary content is supported.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioSource *pio_source_from_memory(const char *name,
                                  size_t name_len,
                                  const uint8_t *data,
                                  size_t data_len,
                                  PioError **error);

/**
 * Construct a memory source with explicitly supplied relative companions.
 * Copies the primary and companion bytes before returning an owned handle.
 * This source never reads referenced files from the filesystem.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 * buffers addresses buffers_len readable views; NULL is valid only at zero length.
 */
PioSource *pio_source_from_memory_with_buffers(const char *name,
                                               size_t name_len,
                                               const uint8_t *data,
                                               size_t data_len,
                                               const PioNamedBufferView *buffers,
                                               size_t buffers_len,
                                               PioError **error);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 * The input handle must remain live and immutable throughout this call.
 */
PioSource *pio_source_retain(const PioSource *source);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 * A non-null handle must be owned and unused by concurrent calls.
 */
void pio_source_release(PioSource *source);

/**
 * Select a filesystem output path.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioDestination *pio_destination_path(const char *path, size_t path_len, PioError **error);

/**
 * Select memory output and prefix returned artifact names with `root`.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioDestination *pio_destination_memory(const char *root, size_t root_len, PioError **error);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 * The input handle must remain live and immutable throughout this call.
 */
PioDestination *pio_destination_retain(const PioDestination *destination);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 * A non-null handle must be owned and unused by concurrent calls.
 */
void pio_destination_release(PioDestination *destination);

/**
 * Parse one geographic sidecar from an acquired source.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioGeoLayer *pio_geo_layer_parse(const PioSource *source, PioError **error);

/**
 * Return diagnostics produced while parsing a geographic sidecar.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioDiagnostics *pio_geo_layer_diagnostics(const PioGeoLayer *layer);

/**
 * Write the layer as the canonical `.geo.json` document: a GeoJSON
 * FeatureCollection whose `powerio_geo` member states the coordinate space
 * and the writer's version. The text is owned by the returned handle and read
 * with `pio_string_view`; release it with `pio_string_release`.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioString *pio_geo_layer_to_geojson(const PioGeoLayer *layer, PioError **error);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 * The input handle must remain live and immutable throughout this call.
 */
PioGeoLayer *pio_geo_layer_retain(const PioGeoLayer *layer);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 * A non-null handle must be owned and unused by concurrent calls.
 */
void pio_geo_layer_release(PioGeoLayer *layer);

/**
 * Read text from an acquired source as a PSS/E contingency description file.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioContingencySet *pio_contingency_set_parse(const PioSource *source, PioError **error);

/**
 * Return the notes the contingency reader produced, which are empty for a set
 * taken from a module value and for an expanded set.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioDiagnostics *pio_contingency_set_diagnostics(const PioContingencySet *set);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
size_t pio_contingency_set_case_count(const PioContingencySet *set);

/**
 * Read one case name by zero based position, in the set's own order.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioStringView pio_contingency_set_case_name(const PioContingencySet *set,
                                            size_t index,
                                            PioError **error);

/**
 * Write the set back as `.con` text, so an expanded set reaches a file. The
 * text is owned by the returned handle and read with `pio_string_view`;
 * release it with `pio_string_release`.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioString *pio_contingency_set_to_con(const PioContingencySet *set, PioError **error);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 * The input handle must remain live and immutable throughout this call.
 */
PioContingencySet *pio_contingency_set_retain(const PioContingencySet *set);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 * A non-null handle must be owned and unused by concurrent calls.
 */
void pio_contingency_set_release(PioContingencySet *set);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
size_t pio_subsystem_set_count(const PioSubsystemSet *set);

/**
 * Read one subsystem name by zero based position, in the file's own order.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioStringView pio_subsystem_set_name(const PioSubsystemSet *set, size_t index, PioError **error);

/**
 * Write the set back as `.sub` text. The text is owned by the returned
 * handle and read with `pio_string_view`; release it with
 * `pio_string_release`.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioString *pio_subsystem_set_to_sub(const PioSubsystemSet *set, PioError **error);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 * The input handle must remain live and immutable throughout this call.
 */
PioSubsystemSet *pio_subsystem_set_retain(const PioSubsystemSet *set);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 * A non-null handle must be owned and unused by concurrent calls.
 */
void pio_subsystem_set_release(PioSubsystemSet *set);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
size_t pio_monitored_set_statement_count(const PioMonitoredSet *set);

/**
 * Write the set back as `.mon` text. The text is owned by the returned
 * handle and read with `pio_string_view`; release it with
 * `pio_string_release`.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioString *pio_monitored_set_to_mon(const PioMonitoredSet *set, PioError **error);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 * The input handle must remain live and immutable throughout this call.
 */
PioMonitoredSet *pio_monitored_set_retain(const PioMonitoredSet *set);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 * A non-null handle must be owned and unused by concurrent calls.
 */
void pio_monitored_set_release(PioMonitoredSet *set);

/**
 * Bind every case of the set to the elements of one balanced network.
 *
 * Binding reports rather than refuses: an action naming no element of the
 * network is kept with its reason and its case is counted unresolved, while
 * the actions of that case that did bind stay listed.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioContingencyResolution *pio_contingency_set_resolve(const PioContingencySet *set,
                                                      const PioBalancedNetwork *network,
                                                      PioError **error);

/**
 * Expand every automatic specification of the set against one network and one
 * subsystem set, producing a set whose cases are all explicit.
 *
 * When `out_notes` is not NULL it receives an independently owned diagnostics
 * handle holding one note per specification that expanded into nothing. A
 * specification naming a subsystem the subsystem set does not state stays in
 * the returned set.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioContingencySet *pio_contingency_set_expand(const PioContingencySet *set,
                                              const PioBalancedNetwork *network,
                                              const PioSubsystemSet *subsystems,
                                              PioDiagnostics **out_notes,
                                              PioError **error);

/**
 * The buses of one balanced network that a named subsystem selects, in
 * ascending bus number order.
 *
 * The name is matched without case and without surrounding whitespace, the
 * way a `.con` or `.mon` statement names a subsystem. A name the subsystem
 * set does not state reports `BIND.CAPI.INDEX_OUT_OF_RANGE`.
 *
 * The returned vector owns its values: read them with `pio_vector_values` and
 * release the handle with `pio_vector_release`. Each value is a bus number,
 * an integer a double represents exactly.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioVector *pio_balanced_network_select_subsystem_buses(const PioBalancedNetwork *network,
                                                       const PioSubsystemSet *subsystems,
                                                       const char *name,
                                                       size_t name_len,
                                                       PioError **error);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
size_t pio_contingency_resolution_case_count(const PioContingencyResolution *resolution);

/**
 * The number of cases whose every action bound.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
size_t pio_contingency_resolution_resolved_count(const PioContingencyResolution *resolution);

/**
 * The number of cases holding at least one action that did not bind.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
size_t pio_contingency_resolution_unresolved_count(const PioContingencyResolution *resolution);

/**
 * The number of actions the reader kept as text, counted over every case.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
size_t pio_contingency_resolution_unrecognized_statement_count(const PioContingencyResolution *resolution);

/**
 * Read one case name by zero based position, in the set's own order.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioStringView pio_contingency_resolution_case_name(const PioContingencyResolution *resolution,
                                                   size_t index,
                                                   PioError **error);

/**
 * Whether every action of one case bound. A NULL handle or an index out of
 * range reads as false; `pio_contingency_resolution_case_unresolved_count`
 * tells the two apart.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_contingency_resolution_case_is_resolved(const PioContingencyResolution *resolution,
                                                 size_t index);

/**
 * The number of elements one case's actions bound to.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
size_t pio_contingency_resolution_case_component_count(const PioContingencyResolution *resolution,
                                                       size_t index);

/**
 * Read one element one case bound to, by zero based case and element
 * position, in action order.
 *
 * The element's `id.component_type` names the table `row` indexes whether or
 * not the network states an identity for the row, and `id.local_id` has `len`
 * 0 when it states none.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_contingency_resolution_case_component(const PioContingencyResolution *resolution,
                                               size_t case_index,
                                               size_t component_index,
                                               PioContingencyComponentView *output,
                                               PioError **error);

/**
 * The number of one case's actions that bound to nothing.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
size_t pio_contingency_resolution_case_unresolved_count(const PioContingencyResolution *resolution,
                                                        size_t index);

/**
 * Read why one action of one case bound to nothing, as a fixed snake case
 * name: `no_such_bus`, `no_such_branch`, `ambiguous_branch`,
 * `ambiguous_transformer_3w`, `no_such_machine`, `no_such_shunt`,
 * `no_such_load`, `no_such_transformer_3w`, `unrecognized`,
 * `no_such_bus_name`, `ambiguous_bus_name`, `no_such_branch_name`, or
 * `ambiguous_branch_name`. Python reports the same names.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioStringView pio_contingency_resolution_case_unresolved_reason(const PioContingencyResolution *resolution,
                                                                size_t case_index,
                                                                size_t unresolved_index,
                                                                PioError **error);

/**
 * Read the statement of one action of one case that bound to nothing, by zero
 * based case and action position. The text is the `.con` line
 * `pio_contingency_set_to_con` writes for that action, without its line
 * ending, and the view borrows the resolution handle.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioStringView pio_contingency_resolution_case_unresolved_action(const PioContingencyResolution *resolution,
                                                                size_t case_index,
                                                                size_t unresolved_index,
                                                                PioError **error);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 * The input handle must remain live and immutable throughout this call.
 */
PioContingencyResolution *pio_contingency_resolution_retain(const PioContingencyResolution *resolution);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 * A non-null handle must be owned and unused by concurrent calls.
 */
void pio_contingency_resolution_release(PioContingencyResolution *resolution);

/**
 * Parse one acquired grid exchange source.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioModule *pio_parse(const PioSource *source,
                     const char *format,
                     size_t format_len,
                     PioError **error);

/**
 * Parse with optional typed reader and acquisition selections. NULL options
 * is identical to pio_parse. Explicit SINCAL options require the matching
 * format token and never select or balance a network family implicitly.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 * Non-NULL options and nested selections must be readable for their declared
 * types, with all borrowed strings valid through the call.
 */
PioModule *pio_parse_with_options(const PioSource *source,
                                  const char *format,
                                  size_t format_len,
                                  const PioParseOptions *selections,
                                  PioError **error);

/**
 * Deserialize one PowerIO IR source.
 *
 * A document carries the PowerIO IR schema name and version that
 * `pio_schema_report` reports. This library refuses any unsupported identity
 * or version through `error`, naming what it found.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioModule *pio_module_deserialize(const PioSource *source, PioError **error);

/**
 * Construct a DC power flow calculation module from a balanced network module.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioModule *pio_module_to_dc_pf_instance(const PioModule *module, PioError **error);

/**
 * Construct an AC power flow calculation module from a balanced network module.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioModule *pio_module_to_ac_pf_instance(const PioModule *module, PioError **error);

/**
 * Construct a DC optimal power flow calculation module from a balanced network module.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioModule *pio_module_to_dc_opf_instance(const PioModule *module, PioError **error);

/**
 * Construct an AC optimal power flow calculation module from a balanced network module.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioModule *pio_module_to_ac_opf_instance(const PioModule *module, PioError **error);

/**
 * Construct a multiconductor AC power flow calculation module from a
 * multiconductor network module.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioModule *pio_module_to_mc_ac_pf_instance(const PioModule *module, PioError **error);

/**
 * Construct a multiconductor AC optimal power flow calculation module from a
 * multiconductor network module.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioModule *pio_module_to_mc_ac_opf_instance(const PioModule *module, PioError **error);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioModule *pio_module_to_lindist3flow_opf_instance(const PioModule *module, PioError **error);

/**
 * Apply one geographic layer to a balanced or multiconductor network module.
 * The input module is unchanged. When `out_report` is not NULL, it receives
 * an independently owned report handle.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioModule *pio_module_apply_geo_layer(const PioModule *module,
                                      const PioGeoLayer *layer,
                                      PioGeoApplyReport **out_report,
                                      PioError **error);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
size_t pio_geo_apply_report_matched_buses(const PioGeoApplyReport *report);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
size_t pio_geo_apply_report_matched_branches(const PioGeoApplyReport *report);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
size_t pio_geo_apply_report_unmatched_features(const PioGeoApplyReport *report);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
size_t pio_geo_apply_report_unlocated_buses(const PioGeoApplyReport *report);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
size_t pio_geo_apply_report_unlocated_branches(const PioGeoApplyReport *report);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
size_t pio_geo_apply_report_note_count(const PioGeoApplyReport *report);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioStringView pio_geo_apply_report_note_at(const PioGeoApplyReport *report,
                                           size_t index,
                                           PioError **error);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 * The input handle must remain live and immutable throughout this call.
 */
PioGeoApplyReport *pio_geo_apply_report_retain(const PioGeoApplyReport *report);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 * A non-null handle must be owned and unused by concurrent calls.
 */
void pio_geo_apply_report_release(PioGeoApplyReport *report);

/**
 * Return an owner-rooted view of the module's value.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioValueHandle *pio_module_value(const PioModule *module);

/**
 * Return the module's stored diagnostics.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioDiagnostics *pio_module_diagnostics(const PioModule *module);

/**
 * Read the program identity recorded with a module.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_module_producer(const PioModule *module, PioModuleProducerView *output, PioError **error);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
size_t pio_module_source_count(const PioModule *module);

/**
 * Read one durable source descriptor by zero based position.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_module_source_at(const PioModule *module,
                          size_t index,
                          PioModuleSourceView *output,
                          PioError **error);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
size_t pio_module_source_map_count(const PioModule *module);

/**
 * Read one source map entry by zero based position.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_module_source_map_at(const PioModule *module,
                              size_t index,
                              PioModuleSourceMapEntryView *output,
                              PioError **error);

/**
 * Read one byte range from a source map entry.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_module_source_map_span_at(const PioModule *module,
                                   size_t entry_index,
                                   size_t span_index,
                                   PioSourceSpanView *output,
                                   PioError **error);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
size_t pio_module_history_count(const PioModule *module);

/**
 * Read one operation from module history by zero based position.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_module_history_at(const PioModule *module,
                           size_t index,
                           PioModuleHistoryEntryView *output,
                           PioError **error);

/**
 * Read one named structured history parameter by zero based position.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_module_history_parameter_at(const PioModule *module,
                                     size_t history_index,
                                     size_t parameter_index,
                                     PioModuleHistoryParameterView *output,
                                     PioError **error);

/**
 * Return an owner-rooted structured history parameter value.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioJsonValue *pio_module_history_parameter_value_at(const PioModule *module,
                                                    size_t history_index,
                                                    size_t parameter_index,
                                                    PioError **error);

/**
 * Read one assumption attached to a history entry.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioStringView pio_module_history_assumption_at(const PioModule *module,
                                               size_t history_index,
                                               size_t assumption_index,
                                               PioError **error);

/**
 * Read one declared loss attached to a history entry.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioStringView pio_module_history_loss_at(const PioModule *module,
                                         size_t history_index,
                                         size_t loss_index,
                                         PioError **error);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
size_t pio_module_extension_count(const PioModule *module);

/**
 * Read one namespaced structured module extension by zero based position.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_module_extension_at(const PioModule *module,
                             size_t index,
                             PioModuleExtensionView *output,
                             PioError **error);

/**
 * Return an owner-rooted structured module extension value.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioJsonValue *pio_module_extension_value_at(const PioModule *module,
                                            size_t index,
                                            PioError **error);

/**
 * Read the type and scalar or collection data for a structured value.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_json_value_get(const PioJsonValue *value, PioJsonValueView *output, PioError **error);

/**
 * Return one owner-rooted element from a structured JSON array.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioJsonValue *pio_json_value_array_at(const PioJsonValue *value, size_t index, PioError **error);

/**
 * Read one key and value type from a structured JSON object.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_json_value_object_entry_at(const PioJsonValue *value,
                                    size_t index,
                                    PioJsonObjectEntryView *output,
                                    PioError **error);

/**
 * Return one owner-rooted value from a structured JSON object by position.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioJsonValue *pio_json_value_object_value_at(const PioJsonValue *value,
                                             size_t index,
                                             PioError **error);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 * The input handle must remain live and immutable throughout this call.
 */
PioJsonValue *pio_json_value_retain(const PioJsonValue *value);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 * A non-null handle must be owned and unused by concurrent calls.
 */
void pio_json_value_release(PioJsonValue *value);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 * The input handle must remain live and immutable throughout this call.
 */
PioModule *pio_module_retain(const PioModule *module);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 * A non-null handle must be owned and unused by concurrent calls.
 */
void pio_module_release(PioModule *module);

/**
 * Canonical structural type name, such as `powerio.BalancedNetwork`.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioStringView pio_value_type_name(const PioValueHandle *value);

/**
 * Exact structural type predicate.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_value_is_type(const PioValueHandle *value, const char *type_name, size_t type_name_len);

/**
 * Borrow the value as a balanced network without serialization or copying.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioBalancedNetwork *pio_value_balanced_network(const PioValueHandle *value, PioError **error);

/**
 * Take the value as a geographic layer handle. The layer is copied out of
 * the value, so the handle outlives the module the way
 * `pio_geo_layer_parse` produces one.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioGeoLayer *pio_value_geo_layer(const PioValueHandle *value, PioError **error);

/**
 * Borrow the value as a PSS/E contingency description file without copying.
 * The handle holds the module owner alive, so it stays readable after the
 * module handle is released. A set taken this way carries no reader notes.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioContingencySet *pio_value_contingency_set(const PioValueHandle *value, PioError **error);

/**
 * Borrow the value as a PSS/E subsystem description file without copying. The
 * handle holds the module owner alive, so it stays readable after the module
 * handle is released.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioSubsystemSet *pio_value_subsystem_set(const PioValueHandle *value, PioError **error);

/**
 * Borrow the value as a PSS/E monitored element file without copying. The
 * handle holds the module owner alive, so it stays readable after the module
 * handle is released.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioMonitoredSet *pio_value_monitored_set(const PioValueHandle *value, PioError **error);

/**
 * Borrow the value as a multiconductor network without serialization or copying.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioMulticonductorNetwork *pio_value_multiconductor_network(const PioValueHandle *value,
                                                           PioError **error);

/**
 * Borrow the value as a time series.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioTimeSeriesHandle *pio_value_time_series(const PioValueHandle *value, PioError **error);

/**
 * Borrow the value as a scenario set.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioScenarioSetHandle *pio_value_scenario_set(const PioValueHandle *value, PioError **error);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioOperatingPoint *pio_value_balanced_operating_point(const PioValueHandle *value,
                                                      PioError **error);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioOperatingPoint *pio_value_multiconductor_operating_point(const PioValueHandle *value,
                                                            PioError **error);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioCalculationInstance *pio_value_dc_pf_instance(const PioValueHandle *value, PioError **error);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioCalculationInstance *pio_value_ac_pf_instance(const PioValueHandle *value, PioError **error);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioCalculationInstance *pio_value_dc_opf_instance(const PioValueHandle *value, PioError **error);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioCalculationInstance *pio_value_ac_opf_instance(const PioValueHandle *value, PioError **error);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioCalculationInstance *pio_value_mc_ac_pf_instance(const PioValueHandle *value, PioError **error);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioCalculationInstance *pio_value_mc_ac_opf_instance(const PioValueHandle *value, PioError **error);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioCalculationInstance *pio_value_lindist3flow_opf_instance(const PioValueHandle *value,
                                                            PioError **error);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioCalculationInstance *pio_value_ac_scuc_instance(const PioValueHandle *value, PioError **error);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioCalculationSolution *pio_value_dc_pf_solution(const PioValueHandle *value, PioError **error);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioCalculationSolution *pio_value_ac_pf_solution(const PioValueHandle *value, PioError **error);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioCalculationSolution *pio_value_dc_opf_solution(const PioValueHandle *value, PioError **error);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioCalculationSolution *pio_value_ac_opf_solution(const PioValueHandle *value, PioError **error);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioCalculationSolution *pio_value_socwr_opf_solution(const PioValueHandle *value, PioError **error);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioCalculationSolution *pio_value_mc_ac_pf_solution(const PioValueHandle *value, PioError **error);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioCalculationSolution *pio_value_mc_ac_opf_solution(const PioValueHandle *value, PioError **error);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioCalculationSolution *pio_value_lindist3flow_opf_solution(const PioValueHandle *value,
                                                            PioError **error);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioCalculationSolution *pio_value_ac_scuc_solution(const PioValueHandle *value, PioError **error);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioStringView pio_operating_point_type_name(const PioOperatingPoint *point);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioStringView pio_calculation_instance_type_name(const PioCalculationInstance *instance);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioStringView pio_calculation_solution_type_name(const PioCalculationSolution *solution);

/**
 * Return an owner-rooted view of the exact calculation instance retained by
 * a calculation solution.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioCalculationInstance *pio_calculation_solution_instance(const PioCalculationSolution *solution,
                                                          PioError **error);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioBalancedNetwork *pio_operating_point_balanced_network(const PioOperatingPoint *point,
                                                         PioError **error);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioMulticonductorNetwork *pio_operating_point_multiconductor_network(const PioOperatingPoint *point,
                                                                     PioError **error);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioBalancedNetwork *pio_calculation_instance_balanced_network(const PioCalculationInstance *instance,
                                                              PioError **error);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioMulticonductorNetwork *pio_calculation_instance_multiconductor_network(const PioCalculationInstance *instance,
                                                                          PioError **error);

/**
 * Build the matrix free DC OPF inputs from one typed instance.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioDcOpfPreparation *pio_build_dc_opf_preparation(const PioCalculationInstance *instance,
                                                  const char *units,
                                                  size_t units_len,
                                                  bool skip_zero_impedance,
                                                  bool synthesize_unrated_limits,
                                                  bool correct_angle_difference_bounds,
                                                  PioError **error);

/**
 * Read the dimensions and conventions of a DC OPF preparation.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_dc_opf_preparation_summary(const PioDcOpfPreparation *preparation,
                                    PioDcOpfPreparationView *output,
                                    PioError **error);

/**
 * Borrow the dense reference bus indices of a DC OPF preparation.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioSizeView pio_dc_opf_preparation_reference_buses(const PioDcOpfPreparation *preparation);

/**
 * Borrow the analysis rows skipped for zero impedance.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioSizeView pio_dc_opf_preparation_skipped_zero_impedance(const PioDcOpfPreparation *preparation);

/**
 * Read one dense bus row of a DC OPF preparation.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_dc_opf_preparation_bus_at(const PioDcOpfPreparation *preparation,
                                   size_t index,
                                   PioDcOpfBusView *output,
                                   PioError **error);

/**
 * Read one generator row of a DC OPF preparation.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_dc_opf_preparation_generator_at(const PioDcOpfPreparation *preparation,
                                         size_t index,
                                         PioDcOpfGeneratorView *output,
                                         PioError **error);

/**
 * Read one active branch row of a DC OPF preparation.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_dc_opf_preparation_branch_at(const PioDcOpfPreparation *preparation,
                                      size_t index,
                                      PioDcOpfBranchView *output,
                                      PioError **error);

/**
 * Build the matrix free AC OPF inputs from one typed instance.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioAcOpfPreparation *pio_build_ac_opf_preparation(const PioCalculationInstance *instance,
                                                  const char *units,
                                                  size_t units_len,
                                                  bool skip_zero_impedance,
                                                  bool synthesize_unrated_limits,
                                                  bool correct_angle_difference_bounds,
                                                  PioError **error);

/**
 * Read the dimensions and conventions of an AC OPF preparation.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_ac_opf_preparation_summary(const PioAcOpfPreparation *preparation,
                                    PioAcOpfPreparationView *output,
                                    PioError **error);

/**
 * Borrow the dense reference bus indices of an AC OPF preparation.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioSizeView pio_ac_opf_preparation_reference_buses(const PioAcOpfPreparation *preparation);

/**
 * Borrow the analysis rows skipped for zero impedance.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioSizeView pio_ac_opf_preparation_skipped_zero_impedance(const PioAcOpfPreparation *preparation);

/**
 * Read one dense bus row of an AC OPF preparation.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_ac_opf_preparation_bus_at(const PioAcOpfPreparation *preparation,
                                   size_t index,
                                   PioAcOpfBusView *output,
                                   PioError **error);

/**
 * Read one generator row of an AC OPF preparation.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_ac_opf_preparation_generator_at(const PioAcOpfPreparation *preparation,
                                         size_t index,
                                         PioAcOpfGeneratorView *output,
                                         PioError **error);

/**
 * Read one storage row of an AC OPF preparation.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_ac_opf_preparation_storage_at(const PioAcOpfPreparation *preparation,
                                       size_t index,
                                       PioAcOpfStorageView *output,
                                       PioError **error);

/**
 * Read one active branch row of an AC OPF preparation.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_ac_opf_preparation_branch_at(const PioAcOpfPreparation *preparation,
                                      size_t index,
                                      PioAcOpfBranchView *output,
                                      PioError **error);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
size_t pio_dc_pf_instance_bus_specification_count(const PioCalculationInstance *instance);

/**
 * Read one DC power flow bus specification by zero based bus table position.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_dc_pf_instance_bus_specification_at(const PioCalculationInstance *instance,
                                             size_t index,
                                             PioDcBusSpecificationView *output,
                                             PioError **error);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioStringView pio_dc_pf_instance_branch_susceptance_formula(const PioCalculationInstance *instance);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
size_t pio_ac_pf_instance_bus_specification_count(const PioCalculationInstance *instance);

/**
 * Read one AC power flow bus specification by zero based bus table position.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_ac_pf_instance_bus_specification_at(const PioCalculationInstance *instance,
                                             size_t index,
                                             PioAcBusSpecificationView *output,
                                             PioError **error);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioStringView pio_dc_opf_instance_branch_susceptance_formula(const PioCalculationInstance *instance);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
size_t pio_lindist3flow_opf_instance_node_count(const PioCalculationInstance *instance);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
size_t pio_lindist3flow_opf_instance_conductor_count(const PioCalculationInstance *instance);

/**
 * Read a node by zero based position. Strings borrow the instance handle.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_lindist3flow_opf_instance_node_at(const PioCalculationInstance *instance,
                                           size_t index,
                                           PioLinDist3FlowNodeView *output,
                                           PioError **error);

/**
 * Read a conductor by zero based position. Strings borrow the instance handle.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_lindist3flow_opf_instance_conductor_at(const PioCalculationInstance *instance,
                                                size_t index,
                                                PioLinDist3FlowConductorView *output,
                                                PioError **error);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
size_t pio_calculation_instance_objective_term_count(const PioCalculationInstance *instance);

/**
 * Read one typed objective term by zero based position.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_calculation_instance_objective_term_at(const PioCalculationInstance *instance,
                                                size_t index,
                                                PioObjectiveTermView *output,
                                                PioError **error);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
size_t pio_calculation_instance_active_constraint_count(const PioCalculationInstance *instance);

/**
 * Read one active constraint family by zero based position.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_calculation_instance_active_constraint_at(const PioCalculationInstance *instance,
                                                   size_t index,
                                                   PioActiveConstraintView *output,
                                                   PioError **error);

/**
 * Read one selected component identity from an `only` constraint selection.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioStringView pio_calculation_instance_active_constraint_identity_at(const PioCalculationInstance *instance,
                                                                     size_t constraint_index,
                                                                     size_t identity_index,
                                                                     PioError **error);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_calculation_instance_has_initial_point(const PioCalculationInstance *instance);

/**
 * Return the optional owner-rooted initial operating point. A calculation
 * instance with no initial point returns NULL without setting an error.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioOperatingPoint *pio_calculation_instance_initial_point(const PioCalculationInstance *instance,
                                                          PioError **error);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
size_t pio_mc_ac_pf_instance_load_count(const PioCalculationInstance *instance);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_mc_ac_pf_instance_load_at(const PioCalculationInstance *instance,
                                   size_t index,
                                   PioPrescribedTerminalPowerView *output,
                                   PioError **error);

/**
 * Borrow prescribed powers and their full voltage law from a PF instance.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_mc_ac_pf_instance_load_details_at(const PioCalculationInstance *instance,
                                           size_t index,
                                           PioPrescribedLoadDetailsView *output,
                                           PioError **error);

/**
 * Borrow one prescribed load terminal name, including for bounded laws.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_mc_ac_pf_instance_load_terminal_name_at(const PioCalculationInstance *instance,
                                                 size_t load_index,
                                                 size_t terminal_index,
                                                 PioStringView *output,
                                                 PioError **error);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_mc_ac_pf_instance_load_terminal_at(const PioCalculationInstance *instance,
                                            size_t load_index,
                                            size_t terminal_index,
                                            PioTerminalPowerView *output,
                                            PioError **error);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
size_t pio_mc_ac_pf_instance_source_count(const PioCalculationInstance *instance);

/**
 * Legacy source parameters. Referenced sources fail with a type mismatch;
 * use pio_mc_ac_pf_instance_source_boundary_at for both voltage endpoints.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_mc_ac_pf_instance_source_at(const PioCalculationInstance *instance,
                                     size_t index,
                                     PioPrescribedSourceVoltageView *output,
                                     PioError **error);

/**
 * Legacy earth-referenced terminal voltage. Referenced sources fail with a
 * type mismatch; use pio_mc_ac_pf_instance_source_boundary_at instead.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_mc_ac_pf_instance_source_terminal_at(const PioCalculationInstance *instance,
                                              size_t source_index,
                                              size_t terminal_index,
                                              PioTerminalVoltageView *output,
                                              PioError **error);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
size_t pio_mc_ac_pf_instance_isolated_terminal_count(const PioCalculationInstance *instance);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_mc_ac_pf_instance_isolated_terminal_at(const PioCalculationInstance *instance,
                                                size_t index,
                                                PioIsolatedTerminalView *output,
                                                PioError **error);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
size_t pio_mc_ac_pf_instance_active_control_count(const PioCalculationInstance *instance);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_mc_ac_pf_instance_active_control_at(const PioCalculationInstance *instance,
                                             size_t index,
                                             PioActiveControlView *output,
                                             PioError **error);

/**
 * Read semantic collection sizes for one AC SCUC instance.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_ac_scuc_instance_dimensions(const PioCalculationInstance *instance,
                                     PioScucDimensionsView *output,
                                     PioError **error);

/**
 * Borrow interval durations in hours, in chronological order.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioF64View pio_ac_scuc_instance_interval_durations(const PioCalculationInstance *instance);

/**
 * Read the four required violation costs.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_ac_scuc_instance_violation_costs(const PioCalculationInstance *instance,
                                          PioScucViolationCostView *output,
                                          PioError **error);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
size_t pio_ac_scuc_instance_device_count(const PioCalculationInstance *instance);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_ac_scuc_instance_device_at(const PioCalculationInstance *instance,
                                    size_t index,
                                    PioScucDeviceView *output,
                                    PioError **error);

/**
 * Read one device by its exact source UID.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_ac_scuc_instance_device_get(const PioCalculationInstance *instance,
                                     const char *uid,
                                     size_t uid_len,
                                     PioScucDeviceView *output,
                                     PioError **error);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
size_t pio_ac_scuc_instance_device_startup_cost_adjustment_count(const PioCalculationInstance *instance,
                                                                 size_t device_index);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_ac_scuc_instance_device_startup_cost_adjustment_at(const PioCalculationInstance *instance,
                                                            size_t device_index,
                                                            size_t adjustment_index,
                                                            PioScucStartupCostAdjustmentView *output,
                                                            PioError **error);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
size_t pio_ac_scuc_instance_device_startup_limit_count(const PioCalculationInstance *instance,
                                                       size_t device_index);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_ac_scuc_instance_device_startup_limit_at(const PioCalculationInstance *instance,
                                                  size_t device_index,
                                                  size_t limit_index,
                                                  PioScucStartupLimitView *output,
                                                  PioError **error);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
size_t pio_ac_scuc_instance_device_energy_upper_bound_count(const PioCalculationInstance *instance,
                                                            size_t device_index);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_ac_scuc_instance_device_energy_upper_bound_at(const PioCalculationInstance *instance,
                                                       size_t device_index,
                                                       size_t requirement_index,
                                                       PioScucEnergyRequirementView *output,
                                                       PioError **error);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
size_t pio_ac_scuc_instance_device_energy_lower_bound_count(const PioCalculationInstance *instance,
                                                            size_t device_index);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_ac_scuc_instance_device_energy_lower_bound_at(const PioCalculationInstance *instance,
                                                       size_t device_index,
                                                       size_t requirement_index,
                                                       PioScucEnergyRequirementView *output,
                                                       PioError **error);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_ac_scuc_instance_device_period_at(const PioCalculationInstance *instance,
                                           size_t device_index,
                                           size_t period_index,
                                           PioScucDevicePeriodView *output,
                                           PioError **error);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
size_t pio_ac_scuc_instance_device_energy_cost_block_count(const PioCalculationInstance *instance,
                                                           size_t device_index,
                                                           size_t period_index);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_ac_scuc_instance_device_energy_cost_block_at(const PioCalculationInstance *instance,
                                                      size_t device_index,
                                                      size_t period_index,
                                                      size_t block_index,
                                                      PioScucEnergyCostBlockView *output,
                                                      PioError **error);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
size_t pio_ac_scuc_instance_shunt_count(const PioCalculationInstance *instance);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_ac_scuc_instance_shunt_at(const PioCalculationInstance *instance,
                                   size_t index,
                                   PioScucShuntView *output,
                                   PioError **error);

/**
 * Read one shunt by its exact source UID.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_ac_scuc_instance_shunt_get(const PioCalculationInstance *instance,
                                    const char *uid,
                                    size_t uid_len,
                                    PioScucShuntView *output,
                                    PioError **error);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
size_t pio_ac_scuc_instance_branch_switching_cost_count(const PioCalculationInstance *instance);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_ac_scuc_instance_branch_switching_cost_at(const PioCalculationInstance *instance,
                                                   size_t index,
                                                   PioScucBranchSwitchingCostView *output,
                                                   PioError **error);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
size_t pio_ac_scuc_instance_transformer_control_count(const PioCalculationInstance *instance);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_ac_scuc_instance_transformer_control_at(const PioCalculationInstance *instance,
                                                 size_t index,
                                                 PioScucTransformerControlView *output,
                                                 PioError **error);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
size_t pio_ac_scuc_instance_active_reserve_zone_count(const PioCalculationInstance *instance);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_ac_scuc_instance_active_reserve_zone_at(const PioCalculationInstance *instance,
                                                 size_t index,
                                                 PioScucActiveReserveZoneView *output,
                                                 PioError **error);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_ac_scuc_instance_active_reserve_zone_period_at(const PioCalculationInstance *instance,
                                                        size_t zone_index,
                                                        size_t period_index,
                                                        PioScucActiveReservePeriodView *output,
                                                        PioError **error);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_ac_scuc_instance_active_reserve_zone_bus_at(const PioCalculationInstance *instance,
                                                     size_t zone_index,
                                                     size_t bus_index,
                                                     PioComponentIdView *output,
                                                     PioError **error);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
size_t pio_ac_scuc_instance_reactive_reserve_zone_count(const PioCalculationInstance *instance);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_ac_scuc_instance_reactive_reserve_zone_at(const PioCalculationInstance *instance,
                                                   size_t index,
                                                   PioScucReactiveReserveZoneView *output,
                                                   PioError **error);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_ac_scuc_instance_reactive_reserve_zone_period_at(const PioCalculationInstance *instance,
                                                          size_t zone_index,
                                                          size_t period_index,
                                                          PioScucReactiveReservePeriodView *output,
                                                          PioError **error);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_ac_scuc_instance_reactive_reserve_zone_bus_at(const PioCalculationInstance *instance,
                                                       size_t zone_index,
                                                       size_t bus_index,
                                                       PioComponentIdView *output,
                                                       PioError **error);

/**
 * Return the number of named contingencies.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
size_t pio_ac_scuc_instance_contingency_count(const PioCalculationInstance *instance);

/**
 * Read one named contingency in source order.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_ac_scuc_instance_contingency_at(const PioCalculationInstance *instance,
                                         size_t contingency_index,
                                         PioScucContingencyView *output,
                                         PioError **error);

/**
 * Read one named contingency by its exact source UID.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_ac_scuc_instance_contingency_get(const PioCalculationInstance *instance,
                                          const char *uid,
                                          size_t uid_len,
                                          PioScucContingencyView *output,
                                          PioError **error);

/**
 * Read one stable component identity from a named contingency.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_ac_scuc_instance_contingency_component_at(const PioCalculationInstance *instance,
                                                   size_t contingency_index,
                                                   size_t component_index,
                                                   PioScucContingencyComponentView *output,
                                                   PioError **error);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioBalancedNetwork *pio_calculation_solution_balanced_network(const PioCalculationSolution *solution,
                                                              PioError **error);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioMulticonductorNetwork *pio_calculation_solution_multiconductor_network(const PioCalculationSolution *solution,
                                                                          PioError **error);

/**
 * Read one operating point quantity by its PowerIO quantity name and stable
 * component identity. Multiconductor terminal identities use
 * component/terminal. Returns false when the point does not contain the
 * quantity or identity.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_operating_point_get_value(const PioOperatingPoint *point,
                                   const char *quantity,
                                   size_t quantity_len,
                                   const char *identity,
                                   size_t identity_len,
                                   double *out_value,
                                   PioError **error);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 * The input handle must remain live and immutable throughout this call.
 */
PioOperatingPoint *pio_operating_point_retain(const PioOperatingPoint *point);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 * A non-null handle must be owned and unused by concurrent calls.
 */
void pio_operating_point_release(PioOperatingPoint *point);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 * The input handle must remain live and immutable throughout this call.
 */
PioCalculationInstance *pio_calculation_instance_retain(const PioCalculationInstance *instance);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 * A non-null handle must be owned and unused by concurrent calls.
 */
void pio_calculation_instance_release(PioCalculationInstance *instance);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 * The input handle must remain live and immutable throughout this call.
 */
PioDcOpfPreparation *pio_dc_opf_preparation_retain(const PioDcOpfPreparation *preparation);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 * A non-null handle must be owned and unused by concurrent calls.
 */
void pio_dc_opf_preparation_release(PioDcOpfPreparation *preparation);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 * The input handle must remain live and immutable throughout this call.
 */
PioAcOpfPreparation *pio_ac_opf_preparation_retain(const PioAcOpfPreparation *preparation);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 * A non-null handle must be owned and unused by concurrent calls.
 */
void pio_ac_opf_preparation_release(PioAcOpfPreparation *preparation);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 * The input handle must remain live and immutable throughout this call.
 */
PioCalculationSolution *pio_calculation_solution_retain(const PioCalculationSolution *solution);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 * A non-null handle must be owned and unused by concurrent calls.
 */
void pio_calculation_solution_release(PioCalculationSolution *solution);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 * The input handle must remain live and immutable throughout this call.
 */
PioValueHandle *pio_value_retain(const PioValueHandle *value);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 * A non-null handle must be owned and unused by concurrent calls.
 */
void pio_value_release(PioValueHandle *value);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
size_t pio_time_series_len(const PioTimeSeriesHandle *series);

/**
 * Read time metadata at a zero-based position without serializing the value.
 * Returns false and reports an error for an invalid handle, index or output.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_time_series_time_point(const PioTimeSeriesHandle *series,
                                size_t index,
                                PioTimePointView *out,
                                PioError **error);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioStringView pio_time_series_element_type(const PioTimeSeriesHandle *series);

/**
 * Return an owner-rooted entry by zero-based position.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioValueHandle *pio_time_series_get(const PioTimeSeriesHandle *series,
                                    size_t index,
                                    PioError **error);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 * The input handle must remain live and immutable throughout this call.
 */
PioTimeSeriesHandle *pio_time_series_retain(const PioTimeSeriesHandle *series);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 * A non-null handle must be owned and unused by concurrent calls.
 */
void pio_time_series_release(PioTimeSeriesHandle *series);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
size_t pio_scenario_set_len(const PioScenarioSetHandle *set);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioStringView pio_scenario_set_element_type(const PioScenarioSetHandle *set);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioStringView pio_scenario_set_id_at(const PioScenarioSetHandle *set, size_t index);

/**
 * Return an owner-rooted scenario value by zero-based position.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioValueHandle *pio_scenario_set_get_at(const PioScenarioSetHandle *set,
                                        size_t index,
                                        PioError **error);

/**
 * Return an owner-rooted scenario value by exact scenario ID.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioValueHandle *pio_scenario_set_get(const PioScenarioSetHandle *set,
                                     const char *id,
                                     size_t id_len,
                                     PioError **error);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 * The input handle must remain live and immutable throughout this call.
 */
PioScenarioSetHandle *pio_scenario_set_retain(const PioScenarioSetHandle *set);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 * A non-null handle must be owned and unused by concurrent calls.
 */
void pio_scenario_set_release(PioScenarioSetHandle *set);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioStringView pio_balanced_network_name(const PioBalancedNetwork *network);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
double pio_balanced_network_base_mva(const PioBalancedNetwork *network);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
double pio_balanced_network_base_frequency_hz(const PioBalancedNetwork *network);

/**
 * Read the optional coordinate space metadata for a balanced network.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_balanced_network_geo(const PioBalancedNetwork *network,
                              PioBalancedGeoView *output,
                              PioError **error);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_balanced_network_has_detailed_connectivity(const PioBalancedNetwork *network);

/**
 * Return the optional owner-rooted detailed connectivity view.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioDetailedConnectivity *pio_balanced_network_detailed_connectivity(const PioBalancedNetwork *network);

/**
 * Read every detailed connectivity table length.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_detailed_connectivity_counts(const PioDetailedConnectivity *details,
                                      PioDetailedConnectivityCountsView *output,
                                      PioError **error);

/**
 * Read one field that was absent from the source representation.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_detailed_connectivity_omitted_field_at(const PioDetailedConnectivity *details,
                                                size_t index,
                                                PioOmittedFieldView *output,
                                                PioError **error);

/**
 * Read one component metadata record by zero based table position.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_detailed_connectivity_component_metadata_at(const PioDetailedConnectivity *details,
                                                     size_t index,
                                                     PioComponentMetadataView *output,
                                                     PioError **error);

/**
 * Read one alias from a component metadata record.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_detailed_connectivity_component_alias_at(const PioDetailedConnectivity *details,
                                                  size_t metadata_index,
                                                  size_t alias_index,
                                                  PioComponentAliasView *output,
                                                  PioError **error);

/**
 * Read one external identifier from a component metadata record.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_detailed_connectivity_external_identifier_at(const PioDetailedConnectivity *details,
                                                      size_t metadata_index,
                                                      size_t identifier_index,
                                                      PioExternalIdentifierView *output,
                                                      PioError **error);

/**
 * Read one string property from a component metadata record.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_detailed_connectivity_component_property_at(const PioDetailedConnectivity *details,
                                                     size_t metadata_index,
                                                     size_t property_index,
                                                     PioStringPropertyView *output,
                                                     PioError **error);

/**
 * Read one PowSybl subnetwork by zero based table position.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_detailed_connectivity_subnetwork_at(const PioDetailedConnectivity *details,
                                             size_t index,
                                             PioSubnetworkView *output,
                                             PioError **error);

/**
 * Read one component identity contained by a PowSybl subnetwork.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_detailed_connectivity_subnetwork_component_at(const PioDetailedConnectivity *details,
                                                       size_t subnetwork_index,
                                                       size_t component_index,
                                                       PioComponentIdView *output,
                                                       PioError **error);

/**
 * Read one substation by zero based table position.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_detailed_connectivity_substation_at(const PioDetailedConnectivity *details,
                                             size_t index,
                                             PioSubstationView *output,
                                             PioError **error);

/**
 * Read one geographical tag of a substation.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_detailed_connectivity_substation_geographical_tag_at(const PioDetailedConnectivity *details,
                                                              size_t substation_index,
                                                              size_t tag_index,
                                                              PioStringView *output,
                                                              PioError **error);

/**
 * Read one voltage level by zero based table position.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_detailed_connectivity_voltage_level_at(const PioDetailedConnectivity *details,
                                                size_t index,
                                                PioVoltageLevelView *output,
                                                PioError **error);

/**
 * Read one balanced bus ID assigned to a voltage level.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_detailed_connectivity_voltage_level_bus_at(const PioDetailedConnectivity *details,
                                                    size_t voltage_level_index,
                                                    size_t bus_index,
                                                    size_t *output,
                                                    PioError **error);

/**
 * Read one configured bus breaker bus by zero based table position.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_detailed_connectivity_bus_breaker_bus_at(const PioDetailedConnectivity *details,
                                                  size_t index,
                                                  PioBusBreakerBusView *output,
                                                  PioError **error);

/**
 * Read one calculated bus by zero based table position.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_detailed_connectivity_calculated_bus_at(const PioDetailedConnectivity *details,
                                                 size_t index,
                                                 PioCalculatedBusView *output,
                                                 PioError **error);

/**
 * Read one node identity from a calculated bus.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_detailed_connectivity_calculated_bus_node_at(const PioDetailedConnectivity *details,
                                                      size_t calculated_bus_index,
                                                      size_t node_index,
                                                      PioComponentIdView *output,
                                                      PioError **error);

/**
 * Read one connectivity node by zero based table position.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_detailed_connectivity_node_at(const PioDetailedConnectivity *details,
                                       size_t index,
                                       PioConnectivityNodeView *output,
                                       PioError **error);

/**
 * Read one busbar section by zero based table position.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_detailed_connectivity_busbar_section_at(const PioDetailedConnectivity *details,
                                                 size_t index,
                                                 PioBusbarSectionView *output,
                                                 PioError **error);

/**
 * Read one CIM junction by zero based table position.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_detailed_connectivity_junction_at(const PioDetailedConnectivity *details,
                                           size_t index,
                                           PioJunctionView *output,
                                           PioError **error);

/**
 * Read one AC terminal by zero based table position.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_detailed_connectivity_terminal_at(const PioDetailedConnectivity *details,
                                           size_t index,
                                           PioDetailedTerminalView *output,
                                           PioError **error);

/**
 * Read one detailed topology switch by zero based table position.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_detailed_connectivity_switch_at(const PioDetailedConnectivity *details,
                                         size_t index,
                                         PioTopologySwitchView *output,
                                         PioError **error);

/**
 * Read one node breaker internal connection by zero based table position.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_detailed_connectivity_internal_connection_at(const PioDetailedConnectivity *details,
                                                      size_t index,
                                                      PioInternalConnectionView *output,
                                                      PioError **error);

/**
 * Read one operational limit group by zero based table position.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_detailed_connectivity_operational_limit_group_at(const PioDetailedConnectivity *details,
                                                          size_t index,
                                                          PioOperationalLimitGroupView *output,
                                                          PioError **error);

/**
 * Read one string property from an operational limit group.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_detailed_connectivity_operational_limit_group_property_at(const PioDetailedConnectivity *details,
                                                                   size_t group_index,
                                                                   size_t property_index,
                                                                   PioStringPropertyView *output,
                                                                   PioError **error);

/**
 * Read one temporary current, active power, or apparent power limit.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_detailed_connectivity_temporary_limit_at(const PioDetailedConnectivity *details,
                                                  size_t group_index,
                                                  const char *quantity,
                                                  size_t quantity_len,
                                                  size_t limit_index,
                                                  PioTemporaryLimitView *output,
                                                  PioError **error);

/**
 * Read one PowSybl boundary line by zero based table position.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_detailed_connectivity_boundary_line_at(const PioDetailedConnectivity *details,
                                                size_t index,
                                                PioBoundaryLineView *output,
                                                PioError **error);

/**
 * Read one property on a boundary line generation reactive limit record.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_detailed_connectivity_boundary_line_reactive_limit_property_at(const PioDetailedConnectivity *details,
                                                                        size_t boundary_line_index,
                                                                        size_t property_index,
                                                                        PioStringPropertyView *output,
                                                                        PioError **error);

/**
 * Read one point from a boundary line generation reactive capability curve.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_detailed_connectivity_boundary_line_reactive_capability_point_at(const PioDetailedConnectivity *details,
                                                                          size_t boundary_line_index,
                                                                          size_t point_index,
                                                                          PioReactiveCapabilityCurvePointView *output,
                                                                          PioError **error);

/**
 * Read one property from one boundary line reactive capability curve point.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_detailed_connectivity_boundary_line_reactive_capability_point_property_at(const PioDetailedConnectivity *details,
                                                                                   size_t boundary_line_index,
                                                                                   size_t point_index,
                                                                                   size_t property_index,
                                                                                   PioStringPropertyView *output,
                                                                                   PioError **error);

/**
 * Read one PowSybl tie line by zero based table position.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_detailed_connectivity_tie_line_at(const PioDetailedConnectivity *details,
                                           size_t index,
                                           PioTieLineView *output,
                                           PioError **error);

/**
 * Read one transformer tap changer by zero based table position.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_detailed_connectivity_tap_changer_at(const PioDetailedConnectivity *details,
                                              size_t index,
                                              PioTapChangerView *output,
                                              PioError **error);

/**
 * Read one transformer tap changer step by zero based position.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_detailed_connectivity_tap_changer_step_at(const PioDetailedConnectivity *details,
                                                   size_t tap_changer_index,
                                                   size_t step_index,
                                                   PioTapChangerStepView *output,
                                                   PioError **error);

/**
 * Read reactive limits retained for one equipment record.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_detailed_connectivity_equipment_reactive_limits_at(const PioDetailedConnectivity *details,
                                                            size_t index,
                                                            PioEquipmentReactiveLimitsView *output,
                                                            PioError **error);

/**
 * Read one property from an equipment reactive limit record.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_detailed_connectivity_equipment_reactive_limit_property_at(const PioDetailedConnectivity *details,
                                                                    size_t equipment_index,
                                                                    size_t property_index,
                                                                    PioStringPropertyView *output,
                                                                    PioError **error);

/**
 * Read one point from an equipment reactive capability curve.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_detailed_connectivity_equipment_reactive_capability_point_at(const PioDetailedConnectivity *details,
                                                                      size_t equipment_index,
                                                                      size_t point_index,
                                                                      PioReactiveCapabilityCurvePointView *output,
                                                                      PioError **error);

/**
 * Read one property from an equipment reactive capability curve point.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_detailed_connectivity_equipment_reactive_capability_point_property_at(const PioDetailedConnectivity *details,
                                                                               size_t equipment_index,
                                                                               size_t point_index,
                                                                               size_t property_index,
                                                                               PioStringPropertyView *output,
                                                                               PioError **error);

/**
 * Read one DC converter unit by zero based table position.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_detailed_connectivity_dc_converter_unit_at(const PioDetailedConnectivity *details,
                                                    size_t index,
                                                    PioDcConverterUnitView *output,
                                                    PioError **error);

/**
 * Read one DC topological node by zero based table position.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_detailed_connectivity_dc_topological_node_at(const PioDetailedConnectivity *details,
                                                      size_t index,
                                                      PioDcNodeView *output,
                                                      PioError **error);

/**
 * Read one physical DC node by zero based table position.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_detailed_connectivity_dc_node_at(const PioDetailedConnectivity *details,
                                          size_t index,
                                          PioDcNodeView *output,
                                          PioError **error);

/**
 * Read one DC ground by zero based table position.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_detailed_connectivity_dc_ground_at(const PioDetailedConnectivity *details,
                                            size_t index,
                                            PioDcEquipmentView *output,
                                            PioError **error);

/**
 * Read one DC busbar by zero based table position.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_detailed_connectivity_dc_busbar_at(const PioDetailedConnectivity *details,
                                            size_t index,
                                            PioDcEquipmentView *output,
                                            PioError **error);

/**
 * Read one DC line by zero based table position.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_detailed_connectivity_dc_line_at(const PioDetailedConnectivity *details,
                                          size_t index,
                                          PioDcEquipmentView *output,
                                          PioError **error);

/**
 * Read one DC series device by zero based table position.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_detailed_connectivity_dc_series_device_at(const PioDetailedConnectivity *details,
                                                   size_t index,
                                                   PioDcEquipmentView *output,
                                                   PioError **error);

/**
 * Read one DC switch by zero based table position.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_detailed_connectivity_dc_switch_at(const PioDetailedConnectivity *details,
                                            size_t index,
                                            PioDcEquipmentView *output,
                                            PioError **error);

/**
 * Read one voltage source converter by zero based table position.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_detailed_connectivity_voltage_source_converter_at(const PioDetailedConnectivity *details,
                                                           size_t index,
                                                           PioAcDcConverterView *output,
                                                           PioError **error);

/**
 * Read one line commutated converter by zero based table position.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_detailed_connectivity_line_commutated_converter_at(const PioDetailedConnectivity *details,
                                                            size_t index,
                                                            PioAcDcConverterView *output,
                                                            PioError **error);

/**
 * Read one DC voltage droop curve segment from a voltage source converter.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_detailed_connectivity_voltage_source_converter_droop_curve_segment_at(const PioDetailedConnectivity *details,
                                                                               size_t converter_index,
                                                                               size_t segment_index,
                                                                               PioDroopCurveSegmentView *output,
                                                                               PioError **error);

/**
 * Read one DC voltage droop curve segment from a line commutated converter.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_detailed_connectivity_line_commutated_converter_droop_curve_segment_at(const PioDetailedConnectivity *details,
                                                                                size_t converter_index,
                                                                                size_t segment_index,
                                                                                PioDroopCurveSegmentView *output,
                                                                                PioError **error);

/**
 * Read one property from a voltage source converter reactive limit record.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_detailed_connectivity_voltage_source_converter_reactive_limit_property_at(const PioDetailedConnectivity *details,
                                                                                   size_t converter_index,
                                                                                   size_t property_index,
                                                                                   PioStringPropertyView *output,
                                                                                   PioError **error);

/**
 * Read one point from a voltage source converter reactive capability curve.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_detailed_connectivity_voltage_source_converter_reactive_capability_point_at(const PioDetailedConnectivity *details,
                                                                                     size_t converter_index,
                                                                                     size_t point_index,
                                                                                     PioReactiveCapabilityCurvePointView *output,
                                                                                     PioError **error);

/**
 * Read one property from a voltage source converter reactive capability point.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_detailed_connectivity_voltage_source_converter_reactive_capability_point_property_at(const PioDetailedConnectivity *details,
                                                                                              size_t converter_index,
                                                                                              size_t point_index,
                                                                                              size_t property_index,
                                                                                              PioStringPropertyView *output,
                                                                                              PioError **error);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 * The input handle must remain live and immutable throughout this call.
 */
PioDetailedConnectivity *pio_detailed_connectivity_retain(const PioDetailedConnectivity *details);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 * A non-null handle must be owned and unused by concurrent calls.
 */
void pio_detailed_connectivity_release(PioDetailedConnectivity *details);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
size_t pio_balanced_network_bus_count(const PioBalancedNetwork *network);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
size_t pio_balanced_network_branch_count(const PioBalancedNetwork *network);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
size_t pio_balanced_network_load_count(const PioBalancedNetwork *network);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
size_t pio_balanced_network_shunt_count(const PioBalancedNetwork *network);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
size_t pio_balanced_network_static_var_compensator_count(const PioBalancedNetwork *network);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
size_t pio_balanced_network_generator_count(const PioBalancedNetwork *network);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
size_t pio_balanced_network_storage_count(const PioBalancedNetwork *network);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
size_t pio_balanced_network_switch_count(const PioBalancedNetwork *network);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
size_t pio_balanced_network_hvdc_count(const PioBalancedNetwork *network);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
size_t pio_balanced_network_three_winding_transformer_count(const PioBalancedNetwork *network);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
size_t pio_balanced_network_area_count(const PioBalancedNetwork *network);

/**
 * Return the analysis network used by the AC and DC matrix builders.
 * Each in-service three-winding transformer adds one star bus and three
 * winding branches, with the service flags, tap ratios, phase shifts and
 * magnetizing admittance of the original unit. Without a live transformer
 * this retains the input handle. The original tables are unchanged.
 * Release the returned handle with pio_balanced_network_release.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioBalancedNetwork *pio_balanced_network_expand_transformers_3w(const PioBalancedNetwork *network,
                                                                PioError **error);

/**
 * Read one bus by zero based table position.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_balanced_network_bus_at(const PioBalancedNetwork *network,
                                 size_t index,
                                 PioBalancedBusView *output,
                                 PioError **error);

/**
 * Read one load by zero based table position.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_balanced_network_load_at(const PioBalancedNetwork *network,
                                  size_t index,
                                  PioBalancedLoadView *output,
                                  PioError **error);

/**
 * Read one shunt by zero based table position.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_balanced_network_shunt_at(const PioBalancedNetwork *network,
                                   size_t index,
                                   PioBalancedShuntView *output,
                                   PioError **error);

/**
 * Read one switched shunt block by zero based position.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_balanced_network_shunt_block_at(const PioBalancedNetwork *network,
                                         size_t shunt_index,
                                         size_t block_index,
                                         PioShuntBlockView *output,
                                         PioError **error);

/**
 * Read one static VAR compensator by zero based table position.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_balanced_network_static_var_compensator_at(const PioBalancedNetwork *network,
                                                    size_t index,
                                                    PioBalancedStaticVarCompensatorView *output,
                                                    PioError **error);

/**
 * Read one branch by zero based table position.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_balanced_network_branch_at(const PioBalancedNetwork *network,
                                    size_t index,
                                    PioBalancedBranchView *output,
                                    PioError **error);

/**
 * Read one point from an explicitly stored balanced branch route.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_balanced_network_branch_route_point_at(const PioBalancedNetwork *network,
                                                size_t branch_index,
                                                size_t point_index,
                                                PioBalancedLocationView *output,
                                                PioError **error);

/**
 * Read one additional named branch MVA rating.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_balanced_network_branch_rating_at(const PioBalancedNetwork *network,
                                           size_t branch_index,
                                           size_t rating_index,
                                           PioBranchRatingView *output,
                                           PioError **error);

/**
 * Read one generator by zero based table position.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_balanced_network_generator_at(const PioBalancedNetwork *network,
                                       size_t index,
                                       PioBalancedGeneratorView *output,
                                       PioError **error);

/**
 * Read one named generator capability or ramp field.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_balanced_network_generator_capability_at(const PioBalancedNetwork *network,
                                                  size_t generator_index,
                                                  size_t capability_index,
                                                  PioGeneratorCapabilityView *output,
                                                  PioError **error);

/**
 * Read one storage element by zero based table position.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_balanced_network_storage_at(const PioBalancedNetwork *network,
                                     size_t index,
                                     PioBalancedStorageView *output,
                                     PioError **error);

/**
 * Read one transmission switch by zero based table position.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_balanced_network_switch_at(const PioBalancedNetwork *network,
                                    size_t index,
                                    PioBalancedSwitchView *output,
                                    PioError **error);

/**
 * Read one HVDC line by zero based table position.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_balanced_network_hvdc_at(const PioBalancedNetwork *network,
                                  size_t index,
                                  PioBalancedHvdcView *output,
                                  PioError **error);

/**
 * Read one three winding transformer by zero based table position.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_balanced_network_three_winding_transformer_at(const PioBalancedNetwork *network,
                                                       size_t index,
                                                       PioBalancedThreeWindingTransformerView *output,
                                                       PioError **error);

/**
 * Read one winding of a three winding transformer.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_balanced_network_three_winding_transformer_winding_at(const PioBalancedNetwork *network,
                                                               size_t transformer_index,
                                                               size_t winding_index,
                                                               PioThreeWindingTransformerWindingView *output,
                                                               PioError **error);

/**
 * Read one pairwise impedance of a three winding transformer.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_balanced_network_three_winding_transformer_impedance_at(const PioBalancedNetwork *network,
                                                                 size_t transformer_index,
                                                                 size_t impedance_index,
                                                                 PioThreeWindingTransformerImpedanceView *output,
                                                                 PioError **error);

/**
 * Read one control area by zero based table position.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_balanced_network_area_at(const PioBalancedNetwork *network,
                                  size_t index,
                                  PioBalancedAreaView *output,
                                  PioError **error);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 * The input handle must remain live and immutable throughout this call.
 */
PioBalancedNetwork *pio_balanced_network_retain(const PioBalancedNetwork *network);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 * A non-null handle must be owned and unused by concurrent calls.
 */
void pio_balanced_network_release(PioBalancedNetwork *network);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioStringView pio_multiconductor_network_name(const PioMulticonductorNetwork *network);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_multiconductor_network_has_name(const PioMulticonductorNetwork *network);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioStringView pio_multiconductor_network_source_format(const PioMulticonductorNetwork *network);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_multiconductor_network_has_source_format(const PioMulticonductorNetwork *network);

/**
 * Read the network coordinate metadata, including absence through `has_geo`.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_multiconductor_network_geo(const PioMulticonductorNetwork *network,
                                    PioMulticonductorGeoView *output,
                                    PioError **error);

/**
 * Read exact table lengths. Defaulted source fields and arbitrary extension
 * maps are retained internally and are not separate domain tables.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_multiconductor_network_counts(const PioMulticonductorNetwork *network,
                                       PioMulticonductorNetworkCountsView *output,
                                       PioError **error);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
double pio_multiconductor_network_base_frequency_hz(const PioMulticonductorNetwork *network);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
size_t pio_multiconductor_network_bus_count(const PioMulticonductorNetwork *network);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
size_t pio_multiconductor_network_line_count(const PioMulticonductorNetwork *network);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
size_t pio_multiconductor_network_load_count(const PioMulticonductorNetwork *network);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
size_t pio_multiconductor_network_generator_count(const PioMulticonductorNetwork *network);

/**
 * Read one multiconductor bus by zero based table position. Borrowed strings
 * and numeric spans remain valid while the network handle is alive.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_multiconductor_network_bus_at(const PioMulticonductorNetwork *network,
                                       size_t index,
                                       PioMulticonductorBusView *output,
                                       PioError **error);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_multiconductor_network_bus_terminal_at(const PioMulticonductorNetwork *network,
                                                size_t bus_index,
                                                size_t terminal_index,
                                                PioStringView *output,
                                                PioError **error);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_multiconductor_network_bus_grounded_terminal_at(const PioMulticonductorNetwork *network,
                                                         size_t bus_index,
                                                         size_t terminal_index,
                                                         PioStringView *output,
                                                         PioError **error);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_multiconductor_network_line_code_at(const PioMulticonductorNetwork *network,
                                             size_t index,
                                             PioMulticonductorLineCodeView *output,
                                             PioError **error);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_multiconductor_network_line_code_resistance_matrix_row_at(const PioMulticonductorNetwork *network,
                                                                   size_t line_code_index,
                                                                   size_t row_index,
                                                                   PioF64View *output,
                                                                   PioError **error);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_multiconductor_network_line_code_reactance_matrix_row_at(const PioMulticonductorNetwork *network,
                                                                  size_t line_code_index,
                                                                  size_t row_index,
                                                                  PioF64View *output,
                                                                  PioError **error);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_multiconductor_network_line_code_conductance_from_matrix_row_at(const PioMulticonductorNetwork *network,
                                                                         size_t line_code_index,
                                                                         size_t row_index,
                                                                         PioF64View *output,
                                                                         PioError **error);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_multiconductor_network_line_code_susceptance_from_matrix_row_at(const PioMulticonductorNetwork *network,
                                                                         size_t line_code_index,
                                                                         size_t row_index,
                                                                         PioF64View *output,
                                                                         PioError **error);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_multiconductor_network_line_code_conductance_to_matrix_row_at(const PioMulticonductorNetwork *network,
                                                                       size_t line_code_index,
                                                                       size_t row_index,
                                                                       PioF64View *output,
                                                                       PioError **error);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_multiconductor_network_line_code_susceptance_to_matrix_row_at(const PioMulticonductorNetwork *network,
                                                                       size_t line_code_index,
                                                                       size_t row_index,
                                                                       PioF64View *output,
                                                                       PioError **error);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_multiconductor_network_line_at(const PioMulticonductorNetwork *network,
                                        size_t index,
                                        PioMulticonductorLineView *output,
                                        PioError **error);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_multiconductor_network_line_terminal_from_at(const PioMulticonductorNetwork *network,
                                                      size_t line_index,
                                                      size_t terminal_index,
                                                      PioStringView *output,
                                                      PioError **error);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_multiconductor_network_line_terminal_to_at(const PioMulticonductorNetwork *network,
                                                    size_t line_index,
                                                    size_t terminal_index,
                                                    PioStringView *output,
                                                    PioError **error);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_multiconductor_network_line_route_point_at(const PioMulticonductorNetwork *network,
                                                    size_t line_index,
                                                    size_t point_index,
                                                    PioMulticonductorLocationView *output,
                                                    PioError **error);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_multiconductor_network_switch_at(const PioMulticonductorNetwork *network,
                                          size_t index,
                                          PioMulticonductorSwitchView *output,
                                          PioError **error);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_multiconductor_network_switch_terminal_from_at(const PioMulticonductorNetwork *network,
                                                        size_t switch_index,
                                                        size_t terminal_index,
                                                        PioStringView *output,
                                                        PioError **error);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_multiconductor_network_switch_terminal_to_at(const PioMulticonductorNetwork *network,
                                                      size_t switch_index,
                                                      size_t terminal_index,
                                                      PioStringView *output,
                                                      PioError **error);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_multiconductor_network_transformer_at(const PioMulticonductorNetwork *network,
                                               size_t index,
                                               PioMulticonductorTransformerView *output,
                                               PioError **error);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_multiconductor_network_transformer_winding_at(const PioMulticonductorNetwork *network,
                                                       size_t transformer_index,
                                                       size_t winding_index,
                                                       PioMulticonductorTransformerWindingView *output,
                                                       PioError **error);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_multiconductor_network_transformer_winding_terminal_at(const PioMulticonductorNetwork *network,
                                                                size_t transformer_index,
                                                                size_t winding_index,
                                                                size_t terminal_index,
                                                                PioStringView *output,
                                                                PioError **error);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_multiconductor_network_load_at(const PioMulticonductorNetwork *network,
                                        size_t index,
                                        PioMulticonductorLoadView *output,
                                        PioError **error);

/**
 * Borrow a load and its complete voltage law, without cloning or serializing its network.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_multiconductor_network_load_details_at(const PioMulticonductorNetwork *network,
                                                size_t index,
                                                PioMulticonductorLoadDetailsView *output,
                                                PioError **error);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_multiconductor_network_load_terminal_at(const PioMulticonductorNetwork *network,
                                                 size_t load_index,
                                                 size_t terminal_index,
                                                 PioStringView *output,
                                                 PioError **error);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_multiconductor_network_generator_at(const PioMulticonductorNetwork *network,
                                             size_t index,
                                             PioMulticonductorGeneratorView *output,
                                             PioError **error);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_multiconductor_network_generator_terminal_at(const PioMulticonductorNetwork *network,
                                                      size_t generator_index,
                                                      size_t terminal_index,
                                                      PioStringView *output,
                                                      PioError **error);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_multiconductor_network_inverter_based_resource_at(const PioMulticonductorNetwork *network,
                                                           size_t index,
                                                           PioInverterBasedResourceView *output,
                                                           PioError **error);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_multiconductor_network_inverter_based_resource_terminal_at(const PioMulticonductorNetwork *network,
                                                                    size_t resource_index,
                                                                    size_t terminal_index,
                                                                    PioStringView *output,
                                                                    PioError **error);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_multiconductor_network_control_profile_at(const PioMulticonductorNetwork *network,
                                                   size_t index,
                                                   PioControlProfileView *output,
                                                   PioError **error);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_multiconductor_network_shunt_at(const PioMulticonductorNetwork *network,
                                         size_t index,
                                         PioMulticonductorShuntView *output,
                                         PioError **error);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_multiconductor_network_shunt_terminal_at(const PioMulticonductorNetwork *network,
                                                  size_t shunt_index,
                                                  size_t terminal_index,
                                                  PioStringView *output,
                                                  PioError **error);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_multiconductor_network_shunt_conductance_matrix_row_at(const PioMulticonductorNetwork *network,
                                                                size_t shunt_index,
                                                                size_t row_index,
                                                                PioF64View *output,
                                                                PioError **error);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_multiconductor_network_shunt_susceptance_matrix_row_at(const PioMulticonductorNetwork *network,
                                                                size_t shunt_index,
                                                                size_t row_index,
                                                                PioF64View *output,
                                                                PioError **error);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_multiconductor_network_capacitor_at(const PioMulticonductorNetwork *network,
                                             size_t index,
                                             PioMulticonductorCapacitorView *output,
                                             PioError **error);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_multiconductor_network_capacitor_terminal_at(const PioMulticonductorNetwork *network,
                                                      size_t capacitor_index,
                                                      size_t terminal_index,
                                                      PioStringView *output,
                                                      PioError **error);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_multiconductor_network_voltage_source_at(const PioMulticonductorNetwork *network,
                                                  size_t index,
                                                  PioVoltageSourceView *output,
                                                  PioError **error);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_multiconductor_network_voltage_source_terminal_at(const PioMulticonductorNetwork *network,
                                                           size_t source_index,
                                                           size_t terminal_index,
                                                           PioStringView *output,
                                                           PioError **error);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_multiconductor_network_untyped_object_at(const PioMulticonductorNetwork *network,
                                                  size_t index,
                                                  PioMulticonductorUntypedObjectView *output,
                                                  PioError **error);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_multiconductor_network_untyped_object_property_at(const PioMulticonductorNetwork *network,
                                                           size_t object_index,
                                                           size_t property_index,
                                                           PioMulticonductorUntypedPropertyView *output,
                                                           PioError **error);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_multiconductor_network_command_at(const PioMulticonductorNetwork *network,
                                           size_t index,
                                           PioMulticonductorCommandView *output,
                                           PioError **error);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_multiconductor_network_option_at(const PioMulticonductorNetwork *network,
                                          size_t index,
                                          PioStringPropertyView *output,
                                          PioError **error);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 * The input handle must remain live and immutable throughout this call.
 */
PioMulticonductorNetwork *pio_multiconductor_network_retain(const PioMulticonductorNetwork *network);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 * A non-null handle must be owned and unused by concurrent calls.
 */
void pio_multiconductor_network_release(PioMulticonductorNetwork *network);

/**
 * Construct a stable component identity.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioComponentId *pio_component_id_new(const char *component_type,
                                     size_t component_type_len,
                                     const char *local_id,
                                     size_t local_id_len,
                                     PioError **error);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioStringView pio_component_id_type(const PioComponentId *component);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioStringView pio_component_id_local_id(const PioComponentId *component);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 * The input handle must remain live and immutable throughout this call.
 */
PioComponentId *pio_component_id_retain(const PioComponentId *component);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 * A non-null handle must be owned and unused by concurrent calls.
 */
void pio_component_id_release(PioComponentId *component);

PioActivePower *pio_active_power_from_watts(double value);

PioActivePower *pio_active_power_from_megawatts(double value);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
double pio_active_power_value(const PioActivePower *power);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioStringView pio_active_power_unit(const PioActivePower *power);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 * The input handle must remain live and immutable throughout this call.
 */
PioActivePower *pio_active_power_retain(const PioActivePower *power);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 * A non-null handle must be owned and unused by concurrent calls.
 */
void pio_active_power_release(PioActivePower *power);

PioReactivePower *pio_reactive_power_from_vars(double value);

PioReactivePower *pio_reactive_power_from_megavars(double value);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
double pio_reactive_power_value(const PioReactivePower *power);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioStringView pio_reactive_power_unit(const PioReactivePower *power);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 * The input handle must remain live and immutable throughout this call.
 */
PioReactivePower *pio_reactive_power_retain(const PioReactivePower *power);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 * A non-null handle must be owned and unused by concurrent calls.
 */
void pio_reactive_power_release(PioReactivePower *power);

PioApparentPower *pio_apparent_power_from_volt_amperes(double value);

PioApparentPower *pio_apparent_power_from_megavolt_amperes(double value);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
double pio_apparent_power_value(const PioApparentPower *power);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioStringView pio_apparent_power_unit(const PioApparentPower *power);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 * The input handle must remain live and immutable throughout this call.
 */
PioApparentPower *pio_apparent_power_retain(const PioApparentPower *power);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 * A non-null handle must be owned and unused by concurrent calls.
 */
void pio_apparent_power_release(PioApparentPower *power);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioOperatingPointUpdate *pio_operating_point_update_set_load_active_power(const PioComponentId *load,
                                                                          const char *terminal,
                                                                          size_t terminal_len,
                                                                          const PioActivePower *power,
                                                                          PioError **error);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioOperatingPointUpdate *pio_operating_point_update_set_load_reactive_power(const PioComponentId *load,
                                                                            const char *terminal,
                                                                            size_t terminal_len,
                                                                            const PioReactivePower *power,
                                                                            PioError **error);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioOperatingPointUpdate *pio_operating_point_update_set_generator_active_power(const PioComponentId *generator,
                                                                               const char *terminal,
                                                                               size_t terminal_len,
                                                                               const PioActivePower *power,
                                                                               PioError **error);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioOperatingPointUpdate *pio_operating_point_update_set_generator_reactive_power(const PioComponentId *generator,
                                                                                 const char *terminal,
                                                                                 size_t terminal_len,
                                                                                 const PioReactivePower *power,
                                                                                 PioError **error);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioOperatingPointUpdate *pio_operating_point_update_set_generator_voltage_magnitude(const PioComponentId *generator,
                                                                                    double voltage_magnitude_per_unit,
                                                                                    PioError **error);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioOperatingPointUpdate *pio_operating_point_update_set_generator_in_service(const PioComponentId *generator,
                                                                             bool in_service,
                                                                             PioError **error);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioOperatingPointUpdate *pio_operating_point_update_set_branch_in_service(const PioComponentId *branch,
                                                                          bool in_service,
                                                                          PioError **error);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioOperatingPointUpdate *pio_operating_point_update_set_transformer_tap_ratio(const PioComponentId *transformer,
                                                                              double tap_ratio,
                                                                              PioError **error);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioOperatingPointUpdate *pio_operating_point_update_set_transformer_phase_shift_degrees(const PioComponentId *transformer,
                                                                                        double phase_shift_degrees,
                                                                                        PioError **error);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioOperatingPointUpdate *pio_operating_point_update_set_switch_closed(const PioComponentId *switch_id,
                                                                      bool closed,
                                                                      PioError **error);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioNetworkUpdate *pio_network_update_set_branch_thermal_rating(const PioComponentId *branch,
                                                               const char *terminal,
                                                               size_t terminal_len,
                                                               const PioApparentPower *rating,
                                                               PioError **error);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioCalculationUpdate *pio_calculation_update_from_operating_point(const PioOperatingPointUpdate *update,
                                                                  PioError **error);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioCalculationUpdate *pio_calculation_update_from_network(const PioNetworkUpdate *update,
                                                          PioError **error);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 * The input handle must remain live and immutable throughout this call.
 */
PioOperatingPointUpdate *pio_operating_point_update_retain(const PioOperatingPointUpdate *update);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 * A non-null handle must be owned and unused by concurrent calls.
 */
void pio_operating_point_update_release(PioOperatingPointUpdate *update);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 * The input handle must remain live and immutable throughout this call.
 */
PioNetworkUpdate *pio_network_update_retain(const PioNetworkUpdate *update);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 * A non-null handle must be owned and unused by concurrent calls.
 */
void pio_network_update_release(PioNetworkUpdate *update);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 * The input handle must remain live and immutable throughout this call.
 */
PioCalculationUpdate *pio_calculation_update_retain(const PioCalculationUpdate *update);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 * A non-null handle must be owned and unused by concurrent calls.
 */
void pio_calculation_update_release(PioCalculationUpdate *update);

/**
 * Apply a complete typed update batch atomically.
 *
 * Owner rooted handles obtained before the call (values, networks, collection
 * entries, artifacts) keep the pre-update module alive. Plain view structs read
 * from this module handle (`PioStringView`, `PioModuleSourceView`, history and
 * source map views) are invalidated by a successful call and must be read
 * again. The caller must hold exclusive access to `module` for the duration of
 * the call: no concurrent call of any kind on this handle, including retain.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 * The module handle requires exclusive access, including exclusion of retain.
 */
PioUpdateReport *pio_apply_updates(PioModule *module,
                                   const PioCalculationUpdate *const *updates,
                                   size_t updates_len,
                                   PioError **error);

/**
 * Replace aggregate active demand at one bus using the named allocation rule.
 *
 * The same view invalidation and exclusivity rules as `pio_apply_updates`
 * apply.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 * The module handle requires exclusive access, including exclusion of retain.
 */
PioUpdateReport *pio_apply_bus_load_active_power(PioModule *module,
                                                 size_t bus_id,
                                                 const PioActivePower *power,
                                                 const char *allocation,
                                                 size_t allocation_len,
                                                 PioError **error);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
size_t pio_update_report_len(const PioUpdateReport *report);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_update_report_connectivity_changed(const PioUpdateReport *report);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioUpdateChange *pio_update_report_change(const PioUpdateReport *report,
                                          size_t index,
                                          PioError **error);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioComponentId *pio_update_change_component_id(const PioUpdateChange *change);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioStringView pio_update_change_field(const PioUpdateChange *change);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioStringView pio_update_change_terminal(const PioUpdateChange *change);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 * The input handle must remain live and immutable throughout this call.
 */
PioUpdateReport *pio_update_report_retain(const PioUpdateReport *report);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 * A non-null handle must be owned and unused by concurrent calls.
 */
void pio_update_report_release(PioUpdateReport *report);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 * The input handle must remain live and immutable throughout this call.
 */
PioUpdateChange *pio_update_change_retain(const PioUpdateChange *change);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 * A non-null handle must be owned and unused by concurrent calls.
 */
void pio_update_change_release(PioUpdateChange *change);

/**
 * Emit one module as a grid exchange format.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioEmitResult *pio_emit(const PioModule *module,
                        const char *format,
                        size_t format_len,
                        const PioDestination *destination,
                        PioError **error);

/**
 * Serialize one module as PowerIO IR.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioEmitResult *pio_module_serialize(const PioModule *module,
                                    const PioDestination *destination,
                                    PioError **error);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioStringView pio_emit_result_layout(const PioEmitResult *result);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioStringView pio_emit_result_fidelity(const PioEmitResult *result);

/**
 * The element map as JSON: which written row each bus, branch, and
 * generator became. An empty view when the emission recorded no map (a
 * retained source echo, or a target whose writer records none).
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioStringView pio_emit_result_element_map(const PioEmitResult *result);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
size_t pio_emit_result_artifact_count(const PioEmitResult *result);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioArtifact *pio_emit_result_artifact(const PioEmitResult *result, size_t index, PioError **error);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioDiagnostics *pio_emit_result_diagnostics(const PioEmitResult *result);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 * The input handle must remain live and immutable throughout this call.
 */
PioEmitResult *pio_emit_result_retain(const PioEmitResult *result);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 * A non-null handle must be owned and unused by concurrent calls.
 */
void pio_emit_result_release(PioEmitResult *result);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioStringView pio_artifact_name(const PioArtifact *artifact);

/**
 * Return emitted memory bytes. A path destination has no memory bytes and
 * returns an empty view.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioByteView pio_artifact_bytes(const PioArtifact *artifact);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 * The input handle must remain live and immutable throughout this call.
 */
PioArtifact *pio_artifact_retain(const PioArtifact *artifact);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 * A non-null handle must be owned and unused by concurrent calls.
 */
void pio_artifact_release(PioArtifact *artifact);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioStringView pio_calculation_solution_termination(const PioCalculationSolution *solution);

/**
 * Return an OPF or SCUC objective. SOCWR reports a lower bound through
 * pio_socwr_opf_solution_get_objective_lower_bound instead.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_calculation_solution_get_objective(const PioCalculationSolution *solution,
                                            double *out_objective);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_socwr_opf_solution_get_objective_lower_bound(const PioCalculationSolution *solution,
                                                      double *out_lower_bound);

/**
 * Copy one named solution quantity into an independently owned vector.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioVector *pio_calculation_solution_get_values(const PioCalculationSolution *solution,
                                               const char *quantity,
                                               size_t quantity_len,
                                               PioError **error);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
size_t pio_ac_scuc_solution_time_count(const PioCalculationSolution *solution);

/**
 * Copy one AC SCUC output row for one time position into an owned vector.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioVector *pio_ac_scuc_solution_get_values_at(const PioCalculationSolution *solution,
                                              const char *quantity,
                                              size_t quantity_len,
                                              size_t time_index,
                                              PioError **error);

/**
 * Build the DC operators of a balanced network once. `formula` selects the
 * branch susceptance as in `pio_calc_incidence_matrix`; NULL means
 * `series_susceptance`. With `skip_zero_impedance` false a zero impedance
 * branch fails the build with `BUILD.OPERATOR.ZERO_IMPEDANCE`; with it true
 * the branch is dropped from the branch axis and reported by
 * `pio_dc_operators_skipped_branch_rows`. The bus axis is every bus in table
 * order; the branch axis is every in service, non self loop branch in table
 * order, followed by three winding transformer windings, less any skipped
 * branch. Release with `pio_dc_operators_release`.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioDcOperators *pio_calc_dc_operators(const PioBalancedNetwork *network,
                                      const char *formula,
                                      size_t formula_len,
                                      bool skip_zero_impedance,
                                      PioError **error);

/**
 * The length of the bus axis.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
size_t pio_dc_operators_n_buses(const PioDcOperators *operators);

/**
 * The length of the branch axis.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
size_t pio_dc_operators_n_branches(const PioDcOperators *operators);

/**
 * Bus axis row to source bus id. Borrowed from the handle.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioSizeView pio_dc_operators_bus_ids(const PioDcOperators *operators);

/**
 * Branch axis row to the analysis branch row it represents: the position in
 * the network's branch table, with three winding transformer windings after
 * the branches. Borrowed from the handle.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioSizeView pio_dc_operators_branch_rows(const PioDcOperators *operators);

/**
 * Analysis branch rows dropped under `skip_zero_impedance`, in table order.
 * Borrowed from the handle.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioSizeView pio_dc_operators_skipped_branch_rows(const PioDcOperators *operators);

/**
 * The stable identity of branch axis row `index`: the source uid when one
 * exists, else `branches:<row>`. An index past the branch axis returns an
 * empty view. Borrowed from the handle.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioStringView pio_dc_operators_branch_identity(const PioDcOperators *operators, size_t index);

/**
 * The incidence matrix `A`, branches by buses, over the handle's axes.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioSparseMatrix *pio_dc_operators_incidence_matrix(const PioDcOperators *operators,
                                                   PioError **error);

/**
 * The bus susceptance matrix `B = A' diag(b) A`, buses by buses.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioSparseMatrix *pio_dc_operators_bus_susceptance_matrix(const PioDcOperators *operators,
                                                         PioError **error);

/**
 * The branch flow matrix `Bf = diag(b) A`, branches by buses.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioSparseMatrix *pio_dc_operators_branch_flow_matrix(const PioDcOperators *operators,
                                                     PioError **error);

/**
 * The per branch susceptances `b` over the branch axis.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioVector *pio_dc_operators_branch_susceptances(const PioDcOperators *operators, PioError **error);

/**
 * The per branch phase shift injection `b .* shift`.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioVector *pio_dc_operators_branch_phase_shift_injection(const PioDcOperators *operators,
                                                         PioError **error);

/**
 * The per bus phase shift injection `A' (b .* shift)`.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioVector *pio_dc_operators_bus_phase_shift_injection(const PioDcOperators *operators,
                                                      PioError **error);

/**
 * DC branch flows for bus voltage angles in radians over the bus axis.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioVector *pio_dc_operators_branch_flow_dc(const PioDcOperators *operators,
                                           const double *voltage_angles,
                                           size_t voltage_angles_len,
                                           PioError **error);

/**
 * DC bus injections for bus voltage angles in radians over the bus axis.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioVector *pio_dc_operators_bus_injection_dc(const PioDcOperators *operators,
                                             const double *voltage_angles,
                                             size_t voltage_angles_len,
                                             PioError **error);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 * The input handle must remain live and immutable throughout this call.
 */
PioDcOperators *pio_dc_operators_retain(const PioDcOperators *operators);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 * A non-null handle must be owned and unused by concurrent calls.
 */
void pio_dc_operators_release(PioDcOperators *operators);

/**
 * Partition a balanced network into AC islands, as the Rust
 * `BalancedNetwork::calc_islands` does. Two buses share an island when a path
 * of in service branches, closed switches, and in service three winding
 * transformer windings joins them; HVDC lines do not join islands. Buses
 * typed isolated belong to no island and are listed by
 * `pio_islands_isolated_bus_ids`. Islands come largest first, ties in
 * ascending order of their smallest bus id; buses within an island in
 * ascending id order. Release with `pio_islands_release`.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioIslands *pio_balanced_network_islands(const PioBalancedNetwork *network, PioError **error);

/**
 * The number of islands. A NULL handle has none.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
size_t pio_islands_count(const PioIslands *islands);

/**
 * Read island `index`, zero based in the order `pio_balanced_network_islands`
 * documents. The views stay valid while the handle is alive.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_islands_at(const PioIslands *islands,
                    size_t index,
                    PioIslandView *output,
                    PioError **error);

/**
 * Zero based bus table positions of the buses typed isolated, in ascending
 * bus id order. Borrowed from the handle.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioSizeView pio_islands_isolated_bus_indices(const PioIslands *islands);

/**
 * Source bus ids of the buses typed isolated, in ascending order. Borrowed
 * from the handle.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioSizeView pio_islands_isolated_bus_ids(const PioIslands *islands);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 * The input handle must remain live and immutable throughout this call.
 */
PioIslands *pio_islands_retain(const PioIslands *islands);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 * A non-null handle must be owned and unused by concurrent calls.
 */
void pio_islands_release(PioIslands *islands);

/**
 * DC power transfer and line outage distribution factors of a balanced
 * network, through the same Rust routine the Python binding calls
 * (`calc_ptdf_lodf_with_options`). `formula` selects the branch susceptance
 * as in `pio_calc_incidence_matrix`; NULL means `series_susceptance`.
 * `solver` is `auto`, `dense`, or `sparse`; NULL means `auto`, which takes the
 * dense factorization on small cases and the sparse one on large cases.
 *
 * The DC bus susceptance matrix is grounded at every reference bus, one row
 * and column each, so a network needs one reference per island; a network
 * that leaves an island without one fails with the matrix crate's finding.
 * Every reference bus column of the PTDF is zero. The bus axis is the bus
 * table in order, followed by one star bus per in service three winding
 * transformer; the branch axis is every in service, non self loop branch in
 * table order, followed by the three winding transformer windings. Entries
 * at or below `1e-12` in magnitude read as zero. Release with
 * `pio_sensitivities_release`.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioSensitivities *pio_calc_sensitivities(const PioBalancedNetwork *network,
                                         const char *formula,
                                         size_t formula_len,
                                         const char *solver,
                                         size_t solver_len,
                                         PioError **error);

/**
 * The length of the bus axis: the PTDF column count.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
size_t pio_sensitivities_n_buses(const PioSensitivities *sensitivities);

/**
 * The length of the branch axis: the PTDF row count and the LODF order.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
size_t pio_sensitivities_n_branches(const PioSensitivities *sensitivities);

/**
 * Bus axis position to source bus id. Borrowed from the handle.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioSizeView pio_sensitivities_bus_ids(const PioSensitivities *sensitivities);

/**
 * Branch axis position to the branch table row it represents, with three
 * winding transformer windings after the branches. Borrowed from the handle.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioSizeView pio_sensitivities_branch_rows(const PioSensitivities *sensitivities);

/**
 * The stable identity of branch axis position `index`: the source uid when
 * one exists, else `branches:<row>`. An index past the branch axis returns an
 * empty view. Borrowed from the handle.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioStringView pio_sensitivities_branch_identity(const PioSensitivities *sensitivities,
                                                size_t index);

/**
 * Bus axis positions of the reference buses the build grounded, in ascending
 * order: every reference bus of the network. Borrowed from the handle.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioSizeView pio_sensitivities_reference_bus_indices(const PioSensitivities *sensitivities);

/**
 * The PTDF, branches by buses, row major: entry `(l, k)` sits at
 * `l * n_buses + k` and is the flow on branch `l` per unit injected at bus `k`
 * and withdrawn at the reference bus of its island. Borrowed from the handle.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioF64View pio_sensitivities_ptdf(const PioSensitivities *sensitivities);

/**
 * The LODF, branches by branches, row major: entry `(l, k)` sits at
 * `l * n_branches + k` and is the share of branch `k`'s pre-outage flow that
 * moves onto branch `l` when `k` goes out. The diagonal is `-1`; a branch
 * whose outage splits an island has a zero column. Borrowed from the handle.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioF64View pio_sensitivities_lodf(const PioSensitivities *sensitivities);

/**
 * The factorization the build used: `dense_cholesky`, `dense_inverse`,
 * `sparse_cholesky`, `sparse_ldlt`, `sparse_lu`, or `sparse_empty`.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioStringView pio_sensitivities_solver_path(const PioSensitivities *sensitivities);

/**
 * The order of the grounded system the build factored: the bus count less
 * the reference count.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
size_t pio_sensitivities_reduced_dimension(const PioSensitivities *sensitivities);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 * The input handle must remain live and immutable throughout this call.
 */
PioSensitivities *pio_sensitivities_retain(const PioSensitivities *sensitivities);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 * A non-null handle must be owned and unused by concurrent calls.
 */
void pio_sensitivities_release(PioSensitivities *sensitivities);

/**
 * Signed branch by bus incidence matrix of a balanced network. `formula`
 * names the branch susceptance formula, which decides the zero impedance
 * guard: `series_susceptance` (the default when `formula` is NULL),
 * `series_susceptance_no_phase_shift`, `tap_adjusted_reactance`,
 * `tap_adjusted_series_susceptance`, or `reactance_only`. Any other token
 * fails with `REQUEST.CAPI.UNKNOWN_FORMULA`.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioSparseMatrix *pio_calc_incidence_matrix(const PioBalancedNetwork *network,
                                           const char *formula,
                                           size_t formula_len,
                                           PioError **error);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioSparseMatrix *pio_calc_bus_susceptance_matrix(const PioBalancedNetwork *network,
                                                 const char *formula,
                                                 size_t formula_len,
                                                 PioError **error);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioSparseMatrix *pio_calc_branch_flow_matrix(const PioBalancedNetwork *network,
                                             const char *formula,
                                             size_t formula_len,
                                             PioError **error);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioVector *pio_calc_branch_susceptances(const PioBalancedNetwork *network,
                                        const char *formula,
                                        size_t formula_len,
                                        PioError **error);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioVector *pio_calc_branch_phase_shift_injection(const PioBalancedNetwork *network,
                                                 const char *formula,
                                                 size_t formula_len,
                                                 PioError **error);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioVector *pio_calc_bus_phase_shift_injection(const PioBalancedNetwork *network,
                                              const char *formula,
                                              size_t formula_len,
                                              PioError **error);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioVector *pio_calc_branch_flow_dc(const PioBalancedNetwork *network,
                                   const char *formula,
                                   size_t formula_len,
                                   const double *voltage_angles,
                                   size_t voltage_angles_len,
                                   PioError **error);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioVector *pio_calc_bus_injection_dc(const PioBalancedNetwork *network,
                                     const char *formula,
                                     size_t formula_len,
                                     const double *voltage_angles,
                                     size_t voltage_angles_len,
                                     PioError **error);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
size_t pio_sparse_matrix_rows(const PioSparseMatrix *matrix);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
size_t pio_sparse_matrix_columns(const PioSparseMatrix *matrix);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioSizeView pio_sparse_matrix_row_offsets(const PioSparseMatrix *matrix);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioSizeView pio_sparse_matrix_column_indices(const PioSparseMatrix *matrix);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioF64View pio_sparse_matrix_values(const PioSparseMatrix *matrix);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 * The input handle must remain live and immutable throughout this call.
 */
PioSparseMatrix *pio_sparse_matrix_retain(const PioSparseMatrix *matrix);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 * A non-null handle must be owned and unused by concurrent calls.
 */
void pio_sparse_matrix_release(PioSparseMatrix *matrix);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioF64View pio_vector_values(const PioVector *vector);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 * The input handle must remain live and immutable throughout this call.
 */
PioVector *pio_vector_retain(const PioVector *vector);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 * A non-null handle must be owned and unused by concurrent calls.
 */
void pio_vector_release(PioVector *vector);

/**
 * Return version information for this library and the PowerIO IR serializer/deserializer.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioString *pio_schema_report(PioError **error);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioStringView pio_string_view(const PioString *string);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 * The input handle must remain live and immutable throughout this call.
 */
PioString *pio_string_retain(const PioString *string);

/**
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 * A non-null handle must be owned and unused by concurrent calls.
 */
void pio_string_release(PioString *string);

/**
 * Read all source parameters and the explicit voltage reference. None is
 * indicated by has_reference_terminal=false. Terminal names use the existing
 * network voltage-source terminal accessor at the same source index.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_multiconductor_network_voltage_source_boundary_at(const PioMulticonductorNetwork *network,
                                                           size_t index,
                                                           PioVoltageSourceBoundaryView *output,
                                                           PioError **error);

/**
 * Read a complete prescribed PF source boundary. The source index and
 * terminal order match the instance's network; use its voltage-source
 * terminal accessor to read terminal names. Borrowed arrays and strings
 * remain valid while their calculation-instance owner is retained.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_mc_ac_pf_instance_source_boundary_at(const PioCalculationInstance *instance,
                                              size_t index,
                                              PioVoltageSourceBoundaryView *output,
                                              PioError **error);

/**
 * Return an owner-rooted AC optimal transmission switching instance view.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioCalculationInstance *pio_value_ac_ots_instance(const PioValueHandle *value, PioError **error);

/**
 * Return an owner-rooted AC optimal transmission switching solution view.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioCalculationSolution *pio_value_ac_ots_solution(const PioValueHandle *value, PioError **error);

/**
 * Construct an AC optimal transmission switching calculation module with
 * the default options from a balanced network or AC OPF module: every
 * initially in-service branch may switch, at zero cost, and the objective
 * gains the switching cost term. An AC OTS module comes back unchanged.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioModule *pio_module_to_ac_ots_instance(const PioModule *module, PioError **error);

/**
 * Construct an AC optimal transmission switching calculation module with
 * explicit options from a balanced network, AC OPF, or AC OTS module. An
 * AC OTS module keeps its base problem and objective and takes the new
 * options; the objective gains the switching cost term once. NULL options
 * give exactly what `pio_module_to_ac_ots_instance` gives: only the
 * initially in-service branches may switch, and an AC OTS module comes back
 * unchanged.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioModule *pio_module_to_ac_ots_instance_with_options(const PioModule *module,
                                                      const PioAcOtsOptions *options,
                                                      PioError **error);

/**
 * Combine an AC OPF instance with explicit switching options, keeping its
 * objective exactly, as a new module that carries the base module's
 * records. NULL options are the defaults: every branch may switch.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioModule *pio_ac_ots_instance_create(const PioCalculationInstance *base,
                                      const PioAcOtsOptions *options,
                                      PioError **error);

/**
 * Read an AC optimal transmission switching instance's stated options and
 * branch count.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_ac_ots_instance_options(const PioCalculationInstance *instance,
                                 PioAcOtsOptionsView *output,
                                 PioError **error);

/**
 * Read one physical branch of an AC optimal transmission switching
 * instance by zero based branch table position.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_ac_ots_instance_branch_at(const PioCalculationInstance *instance_handle,
                                   size_t index,
                                   PioAcOtsBranchView *output,
                                   PioError **error);

/**
 * Check a complete final branch status vector (one byte per branch in
 * table order, 0 open and 1 closed) against the fixed branches, the
 * budgets, and the islanding policy, and write its switching cost. This
 * does not certify AC feasibility.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_ac_ots_instance_validate_topology(const PioCalculationInstance *instance,
                                           const uint8_t *branch_closed,
                                           size_t branch_count,
                                           double *switching_cost,
                                           PioError **error);

/**
 * The AC OPF calculation module over a validated final topology: every
 * branch row with its final status, and the switching data the AC OPF
 * cannot carry reported as module diagnostics.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioModule *pio_ac_ots_instance_fix_topology(const PioCalculationInstance *instance,
                                            const uint8_t *branch_closed,
                                            size_t branch_count,
                                            PioError **error);

/**
 * Attach the AC OPF solution computed on the instance's fixed topology for
 * `branch_closed`, as a new AC OTS solution module that carries the
 * instance module's records. Construction checks the topology, the exact
 * fixed-problem correspondence, finite values, and zero flow on open
 * branches; it does not check residuals or optimality.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioModule *pio_ac_ots_solution_create(const PioCalculationInstance *instance,
                                      const uint8_t *branch_closed,
                                      size_t branch_count,
                                      const PioCalculationSolution *ac_solution,
                                      PioError **error);

/**
 * Read an AC optimal transmission switching solution's totals.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_ac_ots_solution_summary(const PioCalculationSolution *solution,
                                 PioAcOtsSolutionView *output,
                                 PioError **error);

/**
 * Read one final branch status by zero based branch table position.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
bool pio_ac_ots_solution_branch_closed_at(const PioCalculationSolution *solution,
                                          size_t index,
                                          bool *output,
                                          PioError **error);

/**
 * The balanced network module an AC optimal transmission switching
 * solution states: final branch statuses with the solved bus voltages,
 * generator dispatch, and branch flows applied, ready for `pio_emit`.
 *
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioModule *pio_ac_ots_solution_materialize(const PioCalculationSolution *solution,
                                           PioError **error);

/**
 * Acquire a folder or ZIP with explicit total byte and file limits.
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioCollection *pio_collection_open(const char *path,
                                   size_t path_len,
                                   uint64_t max_bytes,
                                   size_t max_files,
                                   PioError **error);

/**
 * Copy and verify a ZIP, bounding compressed input before copying.
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioCollection *pio_collection_from_zip(const char *name,
                                       size_t name_len,
                                       const uint8_t *data,
                                       size_t data_len,
                                       uint64_t max_bytes,
                                       size_t max_files,
                                       PioError **error);

/**
 * Copy named buffers once into a shared immutable inventory. Checks count and
 * cumulative bytes before copying payloads. No host fallback is possible.
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 * buffers addresses buffers_len views; NULL is valid only at zero length.
 */
PioCollection *pio_collection_from_files(const char *name,
                                         size_t name_len,
                                         const PioNamedBufferView *buffers,
                                         size_t buffers_len,
                                         uint64_t max_bytes,
                                         size_t max_files,
                                         PioError **error);

/**
 * Inspect metadata and suggested selections as JSON, without electrical parsing.
 * Release the returned owned string with pio_string_release.
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioString *pio_collection_inspect(const PioCollection *raw, PioError **error);

/**
 * Parse one JSON selection (at most 1 MiB) into an owned typed module. Optional
 * options have the same semantics as pio_parse_with_options, but cannot acquire
 * host files. If report is non-NULL, success also returns an owned JSON string
 * containing observed dependencies and the incomplete flag. Release it with
 * pio_string_release. False incomplete is not a completeness certificate.
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 * Non-NULL options and report must be valid for their declared types. Report
 * is cleared before work; its prior value must already have been released.
 */
PioModule *pio_collection_parse(const PioCollection *raw,
                                const char *selection,
                                size_t selection_len,
                                const PioParseOptions *options,
                                PioString **report,
                                PioError **error);

/**
 * Retain an independently releasable collection handle.
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
PioCollection *pio_collection_retain(const PioCollection *raw);

/**
 * Release one owned collection handle. Parsed modules retain their own source.
 * # Safety
 * Pointers and handles must satisfy the crate-level safety requirements.
 */
void pio_collection_release(PioCollection *raw);

#ifdef __cplusplus
}  // extern "C"
#endif  // __cplusplus

#endif  /* POWERIO_H */
