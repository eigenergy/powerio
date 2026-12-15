//! Read PowerWorld `.pwb` binary case files (read only).
//!
//! The format is undocumented. The decoder was verified against paired `.pwb`
//! and `.aux` exports of the ACTIVSg synthetic grids; the evidence is recorded
//! in `powerio-tx/src/format/powerworld/FORMAT.md`. It reads buses, loads,
//! generators, shunts, and branches. Substations, areas, contingencies, and
//! options remain undecoded.
//!
//! Each parsed record must use known flags, reference an existing bus, and
//! contain finite values within the validated ranges. An unsupported layout
//! returns an error rather than guessing a record shape.
//!
//! Supported header constants: 338, 368, 425, 483, 508, 537, 550, 551, 554,
//! and 577 (PowerWorld Simulator 24's own save layout). These constants gate
//! only the writer era; a recognized constant still has to pass the table
//! walk. Every generator record starts with the terminal bus and then the
//! regulated bus (`GenRegNum`); a machine reads on its terminal bus, and a
//! remote regulator also states the bus it regulates as its `regulated_bus`.
//! Constants 338/368/425 use the older generator record
//! (terminal bus, regulated bus, ID, bytes whose count varies, f32 block),
//! 550/551 use the 2021 era regulated record, 508 and 537 have been observed
//! with both generator families, and 483, 554, and 577 use the regulated
//! record with or without the 2021 era presence byte. The bus,
//! load, shunt, and branch heads are more general: their flag words are
//! Delphi field presence bitmasks, so one decoded head model admits the
//! observed 0x02, 0x06, 0x26, 0x66, 0x3002, and 0x3062 families as long as
//! the later table walk still validates.
//!
//! Known limits, documented rather than guessed:
//!
//! - Status bytes: the generator status is located when a table carries the
//!   validated status tail (a zero byte, then bit 0 of the status byte, then
//!   GenRMPCT as an f32) one past the f32 block on every record. Every 483
//!   era record carries it, and so do the 425 era records of writers that
//!   emit it, checked against the open machines the paired `.aux` or `.raw`
//!   export of the same case states. Whether the tail is there is a property
//!   of the writer, so the table is walked twice, once requiring it and once
//!   consuming none, rather than probed per record: a chance match on one
//!   record would move where the next record is looked for. A 425 era table
//!   that puts something else there keeps no located status, so its machines
//!   read as in service; that is a limit of the decoding, not a property of
//!   the data. `parse_pwb_with_warnings` reports the limit when it applies;
//!   `parse_pwb` discards the warning. No other device status is located,
//!   so every other device reads as in service.
//!   The load record's post ID byte, once treated as a status, is 0x00 in
//!   the 425 era files and 0x01 in the 2021 era ones with every load Closed
//!   in both, so it is no status byte; the 425 era generator, the shunt,
//!   and the branch status bytes are unlocated.
//! - Transformer phase shift is read from the f32 after the tap in the
//!   modern branch tail (tag 12); the short legacy tail (tag 5) has no
//!   located phase and reads `shift = 0`.
//! - Remote regulation: every generator reader places the machine on its
//!   terminal bus and requires the regulated bus to be a known bus, but the
//!   AVR enable flag is undecoded and retains its enabled default.
//! - The slack designation is not stored in the bus record; buses read as
//!   PQ/PV (from the generators) and no bus is marked `Ref`.
//! - The system MVA base is not decoded; per unit values are converted with
//!   the 100 MVA default.
//! - Branch ratings beyond the inline slots (two or three, by flag bit 1)
//!   are zero in every available case; the trailing rating block is
//!   validated as zero filled f32s and read as zero ratings.
//! - Bus voltage limits are read from the limit lists in the bus record
//!   tail (limit set A, the aux `BusVoltLimLow:1`/`BusVoltLimHigh:1`) only
//!   for flag words with bits 5, 6, 8, 12, and 13 clear under header
//!   constants 338 through 577 except 550 and 551, the layouts Simulator 24
//!   saves with lists in them. Any other record, and a record that stores no
//!   lists, reads with the 1.1/0.9 defaults the aux reader also falls back to
//!   when the per rating set fields are absent. The limit group a bus with
//!   `BusVoltLim` NO is monitored against is not decoded.
//! - Branch angle limits have no PowerWorld field at all; branches read
//!   with the +-360 degree placeholder every reader uses for absence.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::collections::hash_map::Entry;

use super::map::{BRANCH_DEVICE_TYPE, LINE_CIRCUIT, derive_bus_kinds};
use crate::network::{
    BalancedNetwork, BalancedNetworkTables, Branch, Bus, BusId, BusType, Extras, Generator,
    GeneratorEnergySource, Load, Shunt, SourceFormat,
};
use crate::{Error, Result};

const FMT: &str = "PowerWorld .pwb";

/// The system MVA base used to convert the file's per unit f32 storage into
/// physical units. The base itself is not decoded (see the module docs);
/// every available sibling case uses PowerWorld's 100 MVA default.
const MVA_BASE: f64 = 100.0;

/// How far ahead a bounded scan may look for the next record or table. Large
/// enough for every observed record tail, small enough that a derailed parse
/// fails fast instead of wandering.
const RESYNC_WINDOW: usize = 1024;

/// Cap on table-location probes across the whole chain search. A count word is
/// attacker-controlled, so a crafted file can pack the header window with
/// valid-looking table heads that never complete a chain and force the nested
/// bus × load × generator × shunt × branch search to run to exhaustion (a bit-4
/// tail on the last bus record stretches the load scan to `BLOB_WINDOW`, so the
/// blowup is multiplicative). A probe is one candidate `(count, glue)` attempt
/// or one scanned record head position, charged at every scan site. The
/// largest corpus file (Texas7k, 13.7 MB) spends 16M probes and a 64 KB
/// truncation fixture peaks at 42M; exceeding the cap means the bytes are not
/// a decodable layout, so the search stops and reports a read error instead
/// of spinning.
///
/// #338 measured the ceiling: a systematic truncation sweep of the vendored
/// ACTIVSg200.pwb (every 4 KiB, plus every 512 bytes over the first 64 KiB)
/// peaks at 43,259,735 probes at 122,880 bytes — `probe_budget_tests` re-runs
/// the sweep and guards the 2x headroom. A tighter budget would refuse real
/// truncated saves, so the fuzz throughput cost of a header-shaped input
/// spending its budget is inherent to the nested chain search; the
/// structural fix (a table index instead of the chain search) stays open on
/// #338.
const SEARCH_PROBE_BUDGET: u64 = 128_000_000;

/// The retention ceiling across every run cache of one parse, in weighted
/// units (one per retained record plus one per retained name byte). The
/// count words of a hostile file can select long overlapping record runs;
/// this bounds what all four search passes together may keep, and crossing
/// it fails the parse loudly rather than shortening a table.
const RETAINED_RUN_BUDGET: u64 = 16_000_000;

/// Shared probe counter for one `parse_pwb` call. `tick` charges one probe and
/// returns whether the budget still has room; `exhausted` reports afterward
/// whether the search stopped because it ran out.
pub(crate) struct SearchBudget {
    pub(crate) probes: Cell<u64>,
    retained: Cell<u64>,
}

impl SearchBudget {
    fn new() -> Self {
        Self {
            probes: Cell::new(0),
            retained: Cell::new(0),
        }
    }

    fn tick(&self) -> bool {
        let spent = self.probes.get().saturating_add(1);
        self.probes.set(spent);
        spent <= SEARCH_PROBE_BUDGET
    }

    fn exhausted(&self) -> bool {
        self.probes.get() > SEARCH_PROBE_BUDGET
    }

    /// Charge `weight` retained units; false once the retention ceiling is
    /// crossed, after which the parse boundary refuses the whole file.
    fn retain(&self, weight: u64) -> bool {
        let kept = self.retained.get().saturating_add(weight.max(1));
        self.retained.set(kept);
        kept <= RETAINED_RUN_BUDGET
    }

    fn retention_exhausted(&self) -> bool {
        self.retained.get() > RETAINED_RUN_BUDGET
    }
}

/// #338 measurement: after any parse, the probes that call spent are
/// readable from the thread. The scheduled measurement test uses this to
/// re-baseline `SEARCH_PROBE_BUDGET` against the vendored corpus and its
/// truncations; nothing in production reads it.
pub(crate) mod probe_report {
    use std::cell::Cell;

    thread_local! {
        pub(crate) static LAST_PROBES: Cell<u64> = const { Cell::new(0) };
    }

    /// Records the budget's final count when the parse returns on any path.
    pub(crate) struct Guard<'a>(pub(crate) &'a super::SearchBudget);

    impl Drop for Guard<'_> {
        fn drop(&mut self) {
            LAST_PROBES.with(|slot| slot.set(self.0.probes.get()));
        }
    }
}

/// The probe layer's error type. Probe rejections are pure control flow (the
/// table search discards them wholesale and the loud user visible errors are
/// built at the parse boundary), so they carry a static description and never
/// allocate; the texts document why each check exists.
type Probe<T> = std::result::Result<T, &'static str>;

/// Parse `.pwb` bytes into a [`BalancedNetwork`]. `name_hint` (the file stem) names
/// the network; the binary carries no case name in the decoded region.
///
/// # Errors
/// [`Error::FormatRead`] when the header is not the known magic, a record
/// does not match the validated layouts, or a table cannot be located.
pub fn parse_pwb(bytes: &[u8], name_hint: Option<&str>) -> Result<BalancedNetwork> {
    parse_pwb_collecting(
        bytes,
        name_hint,
        &mut crate::diagnostics::Diagnostics::new(),
    )
}

/// As [`parse_pwb`], reporting what the decoded layout cannot state.
///
/// The one that bites is generator service status. It is located only when the
/// accepted generator table carries the validated status tail; without it every
/// machine in the file reads as in service and nothing in the model says the
/// reader could not tell.
///
/// # Errors
///
/// As [`parse_pwb`].
pub fn parse_pwb_with_warnings(
    bytes: &[u8],
    name_hint: Option<&str>,
) -> Result<(BalancedNetwork, Vec<crate::diagnostics::Diagnostic>)> {
    let mut warnings = crate::diagnostics::Diagnostics::new();
    let network = parse_pwb_collecting(bytes, name_hint, &mut warnings)?;
    Ok((network, warnings.into_records()))
}

pub(crate) fn parse_pwb_collecting(
    bytes: &[u8],
    name_hint: Option<&str>,
    warnings: &mut crate::diagnostics::Diagnostics,
) -> Result<BalancedNetwork> {
    let (net, status) = parse_pwb_inner(bytes, name_hint)?;
    // A generator table whose records carry no status tail leaves the reader
    // no choice but to read every machine as running (see the module docs).
    if status == GenStatus::Unlocated && !net.generators().is_empty() {
        warnings.push(
            &crate::diagnostics::codes::READ_POWERWORLD_VALUE_DEFAULTED,
            format!(
                "{} generator(s) read as in service: this .pwb generator record carries no status \
             tail, so an open machine is indistinguishable from a closed one",
                net.generators().len()
            ),
        );
    }
    Ok(net)
}

fn parse_pwb_inner(bytes: &[u8], name_hint: Option<&str>) -> Result<(BalancedNetwork, GenStatus)> {
    let header_constant = expect_header(bytes)?;
    reject_unsupported_vintage(bytes)?;
    // The header constant pins the generator record layout wherever the
    // corpus is unambiguous: every 425 file carries the older shape and
    // every 550/551 file the 2021 era regulated shape, while 508 and 537 saves
    // exist with both (Hawaii40 against the Texas7k v21 resave, and the bit 2
    // clear bus record corpus against the 2021 era saves), so only they try
    // the two in sequence. 483, 554, and 577 saves carry one of the two
    // regulated shapes: Simulator 24 writes the one without a presence byte
    // for a case that states no further generator fields (every PowerIO aux
    // written case it saved as PWB20, PWB23, and PWB), and the presence byte
    // one for ACTIVSg200 and the 2021 era Texas7k export. The two cannot
    // match the same record start (the byte after the ID is 1 in one and 0
    // in the other). Beyond pricing, this keeps the layout a file cannot
    // carry from ever outbidding the right one in the chain search; a file
    // mixing eras fails loudly instead.
    let gen_variants = match header_constant {
        338 | 368 | 425 => GenVariants {
            plain: true,
            reg: false,
            simple_reg: false,
        },
        508 | 537 => GenVariants {
            plain: true,
            reg: true,
            simple_reg: false,
        },
        483 | 554 | 577 => GenVariants {
            plain: false,
            reg: true,
            simple_reg: true,
        },
        _ => GenVariants {
            plain: false,
            reg: true,
            simple_reg: false,
        },
    };
    // Simulator 23 and 24 share every decoded record head (the 577 bus record
    // tail is one byte longer, which the resync skips), so 577 keeps 554's
    // branch table rule.
    let branch_count_can_include_trailer = matches!(header_constant, 554 | 577);
    let narrow_glue = if header_constant == 425 {
        DeviceGlue::old_425()
    } else {
        DeviceGlue::wide()
    };
    let wide_glue = DeviceGlue::wide();
    // The narrow bus glue window prices the common files (see
    // bus_table_candidates); the wide retry exists so a small node level
    // resave (a bus table under 256 records with the v21 writer's 52 byte
    // glue) is a second slower search instead of a coverage cliff. The
    // retry only runs on files the narrow search already failed, enumerates
    // only the glue combinations the narrow pass could not reach, and
    // shares the bus run cache so nothing is walked twice.
    let bus_runs = RefCell::new(HashMap::new());
    let budget = SearchBudget::new();
    let _probe_guard = probe_report::Guard(&budget);
    let found = search_table_chain(
        bytes,
        name_hint,
        gen_variants,
        branch_count_can_include_trailer,
        &bus_runs,
        narrow_glue,
        false,
        &budget,
    )
    .or_else(|| {
        let retry = |wide_bus_glue, device_glue| {
            search_table_chain(
                bytes,
                name_hint,
                gen_variants,
                branch_count_can_include_trailer,
                &bus_runs,
                device_glue,
                wide_bus_glue,
                &budget,
            )
        };
        (wide_glue != narrow_glue)
            .then(|| retry(false, wide_glue))
            .flatten()
            .or_else(|| retry(true, narrow_glue))
            .or_else(|| {
                (wide_glue != narrow_glue)
                    .then(|| retry(true, wide_glue))
                    .flatten()
            })
    });
    found.map_or_else(
        || {
            if budget.exhausted() || budget.retention_exhausted() {
                return Err(Error::FormatRead {
                    format: FMT,
                    message: "table search exceeded its work budget; the bytes are not a \
                              decodable .pwb layout"
                        .into(),
                });
            }
            Err(Error::FormatRead {
                format: FMT,
                message: "no table chain matches the validated .pwb layouts \
                          (buses, loads, generators, shunts, branches in sequence)"
                    .into(),
            })
        },
        |(status, net)| net.map(|net| (net, status)),
    )
}

/// Which generator record layouts the header constant admits (see
/// [`parse_pwb`]): the older shape (`plain`, [`read_gen`]), whose f32 block
/// sits after a run of bytes whose length varies, the 2021 era regulated
/// shape (`reg`, [`read_gen_reg_record`]), and the 483/554/577
/// shape whose regulated bus record omits the presence byte (`simple_reg`,
/// [`read_gen_reg_simple_record`]). A `plain` table is walked twice, once
/// requiring the status tail on every record ([`read_gen_record_tailed`]) and
/// once consuming none ([`read_gen_record_plain`]), so the tail is decided for
/// the table rather than per record.
#[derive(Clone, Copy)]
struct GenVariants {
    plain: bool,
    reg: bool,
    simple_reg: bool,
}

/// Whether the accepted generator table carried a located service status.
/// [`parse_pwb_collecting`] reports the gap when it did not.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum GenStatus {
    Decoded,
    Unlocated,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct DeviceGlue {
    load: usize,
    plain_gen: usize,
    reg_gen: usize,
    simple_reg_gen: usize,
}

impl DeviceGlue {
    fn old_425() -> Self {
        Self {
            load: 48,
            plain_gen: 48,
            reg_gen: 128,
            simple_reg_gen: 128,
        }
    }

    fn wide() -> Self {
        Self {
            load: 128,
            plain_gen: 128,
            reg_gen: 128,
            simple_reg_gen: 128,
        }
    }
}

/// One full depth first search for the table chain; `None` when no chain
/// matches. `wide_bus_glue` lifts the bus table's count gated glue window
/// (see [`bus_table_candidates`]) for the retry pass.
#[expect(clippy::too_many_lines, clippy::too_many_arguments)]
fn search_table_chain(
    bytes: &[u8],
    name_hint: Option<&str>,
    gen_variants: GenVariants,
    branch_count_can_include_trailer: bool,
    bus_runs: &RefCell<BusRuns>,
    device_glue: DeviceGlue,
    wide_bus_glue: bool,
    budget: &SearchBudget,
) -> Option<(GenStatus, Result<BalancedNetwork>)> {
    // A count word can be forged by record interiors and the case
    // description, so table location is a depth first search: a candidate at
    // any stage is kept only if every later table parses behind it. The
    // common dedicated shunt table path returns on the first checked chain;
    // the optional bus tail shunt paths keep the largest checked electrical
    // core. Wrong candidates die fast on their bounded windows; a file with
    // no valid chain fails loudly. The run caches make the backtracking
    // affordable: candidates pointing at the same first record share one walk
    // however many count words and search retries reach it.
    for (mut buses, bus_shunts, bus_end, last_bus_unk) in
        bus_table_candidates(bytes, bus_runs, wide_bus_glue, budget)
    {
        let Some(bus_ids) = BusIdSet::new(&buses) else {
            continue; // duplicate ids: not a real bus table
        };
        let mut best = None;
        let bus_names = bus_name_map(&buses);
        // The device and branch runs validate bus references, so their
        // caches are scoped to one bus table candidate.
        let load_runs = RefCell::new(HashMap::new());
        let gen_tailed_runs = RefCell::new(HashMap::new());
        let gen_plain_runs = RefCell::new(HashMap::new());
        let gen_reg_runs = RefCell::new(HashMap::new());
        let gen_reg_simple_runs = RefCell::new(HashMap::new());
        let shunt_runs = RefCell::new(HashMap::new());
        let branch_runs = RefCell::new(HashMap::new());
        // The load table's count word sits past the final bus record's
        // undecoded tail, which a bit 4 list can stretch beyond one window
        // (the 2030 build's lists run 1341 bytes); the seam scan honors it
        // exactly as the intra table stepping does.
        let load_scan_end = resync_end(bytes, bus_end, last_bus_unk & 0x10 != 0);
        for (load_start, (loads, l_end)) in device_table_candidates(
            bytes,
            bus_end..load_scan_end,
            &bus_ids,
            read_load_record,
            &load_runs,
            device_glue.load,
            12,
            budget,
        ) {
            // The last bus ends where this candidate's load count begins.
            // Backtracking may try another boundary, so reset both bounds
            // even when the new candidate contains no validated limits.
            if let Some(last) = buses.last_mut() {
                set_bus_voltage_limits(last, &bytes[..load_start], bus_end, last_bus_unk);
            }
            // The generator table reads through the record layouts the
            // header constant admits (see parse_pwb). A file's table uses
            // exactly one; each gets its own run cache and the structural
            // gauntlets keep the wrong one from parsing. The 508 era is
            // ambiguous in the corpus, so the regulated layout goes first:
            // on Texas7k v21, the older probe can accept a false table
            // before the true regulated table if it gets first refusal.
            // The newer layout's table glue runs to 86 bytes in the v21
            // resave; the older table glue reaches 100 bytes (to the
            // terminal bus that starts the first record) in the IEEE 24 bus
            // save.
            let gen_candidates = gen_variants
                .reg
                .then(|| {
                    device_table_candidates(
                        bytes,
                        l_end..l_end.saturating_add(RESYNC_WINDOW),
                        &bus_ids,
                        read_gen_reg_record,
                        &gen_reg_runs,
                        device_glue.reg_gen,
                        40,
                        budget,
                    )
                })
                .into_iter()
                .flatten()
                .map(|(_, c)| (c, GenStatus::Decoded))
                .chain(
                    gen_variants
                        .simple_reg
                        .then(|| {
                            device_table_candidates(
                                bytes,
                                l_end..l_end.saturating_add(RESYNC_WINDOW),
                                &bus_ids,
                                read_gen_reg_simple_record,
                                &gen_reg_simple_runs,
                                device_glue.simple_reg_gen,
                                40,
                                budget,
                            )
                        })
                        .into_iter()
                        .flatten()
                        .map(|(_, c)| (c, GenStatus::Decoded)),
                )
                .chain(
                    gen_variants
                        .plain
                        .then(|| {
                            device_table_candidates(
                                bytes,
                                l_end..l_end.saturating_add(RESYNC_WINDOW),
                                &bus_ids,
                                read_gen_record_tailed,
                                &gen_tailed_runs,
                                device_glue.plain_gen,
                                42,
                                budget,
                            )
                        })
                        .into_iter()
                        .flatten()
                        .map(|(_, c)| (c, GenStatus::Decoded)),
                )
                .chain(
                    gen_variants
                        .plain
                        .then(|| {
                            device_table_candidates(
                                bytes,
                                l_end..l_end.saturating_add(RESYNC_WINDOW),
                                &bus_ids,
                                read_gen_record_plain,
                                &gen_plain_runs,
                                device_glue.plain_gen,
                                36,
                                budget,
                            )
                        })
                        .into_iter()
                        .flatten()
                        .map(|(_, c)| (c, GenStatus::Unlocated)),
                );
            for ((generators, g_end), gen_status) in gen_candidates {
                if gen_table_continues(bytes, g_end, &bus_ids, gen_variants, budget) {
                    continue;
                }
                if !bus_shunts.is_empty()
                    && let Some(branches) = find_branch_table(
                        bytes,
                        g_end,
                        &bus_ids,
                        &bus_names,
                        &branch_runs,
                        branch_count_can_include_trailer,
                        budget,
                    )
                {
                    keep_best_chain(
                        &mut best,
                        chain_score(&loads, &bus_shunts, &branches, &generators),
                        gen_status,
                        checked_network(
                            name_hint,
                            buses.clone(),
                            loads.clone(),
                            bus_shunts.clone(),
                            branches,
                            generators.clone(),
                        ),
                    );
                }
                for (_, (shunts, s_end)) in device_table_candidates(
                    bytes,
                    g_end..g_end.saturating_add(RESYNC_WINDOW),
                    &bus_ids,
                    read_shunt_record,
                    &shunt_runs,
                    48,
                    28,
                    budget,
                ) {
                    let Some(branches) = find_branch_table(
                        bytes,
                        s_end,
                        &bus_ids,
                        &bus_names,
                        &branch_runs,
                        branch_count_can_include_trailer,
                        budget,
                    ) else {
                        continue;
                    };
                    let mut shunts = shunts;
                    extend_unique_shunts(&mut shunts, &bus_shunts);
                    let score = chain_score(&loads, &shunts, &branches, &generators);
                    let net = checked_network(
                        name_hint,
                        buses.clone(),
                        loads.clone(),
                        shunts,
                        branches,
                        generators.clone(),
                    );
                    keep_best_chain(&mut best, score, gen_status, net);
                }
                if let Some(branches) = find_branch_table(
                    bytes,
                    g_end,
                    &bus_ids,
                    &bus_names,
                    &branch_runs,
                    branch_count_can_include_trailer,
                    budget,
                ) {
                    keep_best_chain(
                        &mut best,
                        chain_score(&loads, &bus_shunts, &branches, &generators),
                        gen_status,
                        checked_network(
                            name_hint,
                            buses.clone(),
                            loads.clone(),
                            bus_shunts.clone(),
                            branches,
                            generators.clone(),
                        ),
                    );
                }
            }
        }
        if let Some((_, status, net)) = best {
            return Some((status, net));
        }
    }
    None
}

/// Keep the table chain with the largest decoded electrical core, together
/// with whether its generator table carried a located service status.
fn keep_best_chain(
    best: &mut Option<(usize, GenStatus, Result<BalancedNetwork>)>,
    score: usize,
    status: GenStatus,
    net: Result<BalancedNetwork>,
) {
    let candidate_ok = net.is_ok();
    let replace = match best.as_ref() {
        None => true,
        Some((best_score, best_status, best_net)) => match (best_net.is_ok(), candidate_ok) {
            (false, true) => true,
            (true, false) => false,
            // Both plain generator readers accept a table whose records all
            // carry the tail, so equal scores are decided by the status: the
            // located one states what the other cannot.
            _ if score == *best_score => {
                *best_status == GenStatus::Unlocated && status == GenStatus::Decoded
            }
            _ => score > *best_score,
        },
    };
    if replace {
        *best = Some((score, status, net));
    }
}

/// Score a candidate table chain by decoded element count.
fn chain_score(
    loads: &[Load],
    shunts: &[Shunt],
    branches: &[Branch],
    generators: &[Generator],
) -> usize {
    loads.len() + shunts.len() + branches.len() + generators.len()
}

/// Add bus tail shunts without duplicating the dedicated shunt table rows.
fn extend_unique_shunts(shunts: &mut Vec<Shunt>, extra: &[Shunt]) {
    for shunt in extra {
        if !shunts.iter().any(|existing| {
            existing.bus == shunt.bus
                && (existing.g - shunt.g).abs() <= 1e-9
                && (existing.b - shunt.b).abs() <= 1e-9
        }) {
            shunts.push(shunt.clone());
        }
    }
}

/// Check whether another generator record starts soon after a candidate table.
///
/// This rejects short prefixes when a wrong count word points into the real
/// generator table.
fn gen_table_continues(
    bytes: &[u8],
    after: usize,
    bus_ids: &BusIdSet,
    variants: GenVariants,
    budget: &SearchBudget,
) -> bool {
    (after..after.saturating_add(RESYNC_WINDOW).min(bytes.len()))
        .take_while(|_| budget.tick())
        .any(|p| {
            // The plain reader accepts a record whether or not a tail
            // follows it, since it consumes none, so it answers for both
            // plain writers.
            (variants.plain && read_gen_record_plain(bytes, p, bus_ids).is_ok())
                || (variants.reg && read_gen_reg_record(bytes, p, bus_ids).is_ok())
                || (variants.simple_reg && read_gen_reg_simple_record(bytes, p, bus_ids).is_ok())
        })
}

/// Assemble the decoded tables and run the common reference checks.
fn checked_network(
    name_hint: Option<&str>,
    mut buses: Vec<Bus>,
    mut loads: Vec<Load>,
    mut shunts: Vec<Shunt>,
    mut branches: Vec<Branch>,
    generators: Vec<Generator>,
) -> Result<BalancedNetwork> {
    derive_bus_kinds(&mut buses, &generators);
    // A device id equal to the aux allocator's positional default (padding
    // aside) restates what a rewrite re-derives; dropping it here is the same
    // rule the aux reader applies, so the two PowerWorld readers agree on one
    // case. Done over the final tables because a record probe does not know
    // its position.
    super::drop_positional_ids(&mut loads, &["LoadID"], |l| (l.bus, &mut l.extras));
    super::drop_positional_ids(&mut shunts, &["ShuntID"], |s| (s.bus, &mut s.extras));
    // Branch circuits use the aux reader's positional rule: the counter is per
    // unordered bus pair, so the second parallel branch's "2" is the default
    // the allocator re-derives from order.
    let mut parallel: HashMap<(BusId, BusId), usize> = HashMap::new();
    for br in &mut branches {
        let nth = parallel
            .entry(super::branch_pair(br.from, br.to))
            .or_insert(0);
        *nth += 1;
        super::drop_positional_id(&mut br.extras, &[LINE_CIRCUIT], *nth - 1);
    }
    let net = BalancedNetwork::from_tables(BalancedNetworkTables {
        name: name_hint.unwrap_or("case").to_string(),
        base_mva: MVA_BASE,
        base_frequency: crate::network::DEFAULT_BASE_FREQUENCY,
        geo: buses
            .iter()
            .any(|bus| bus.location.is_some())
            .then_some(crate::geo::GeoMeta {
                space: crate::geo::CoordinateSpace::Geographic { crs: None },
                kind: Some(crate::geo::CoordsKind::Source),
            }),
        case_metadata: crate::network::CaseMetadata::default(),
        ac_dc_equivalent: None,
        detailed_connectivity: None,
        generated_uids: std::sync::Arc::default(),
        buses: buses.into(),
        loads: loads.into(),
        shunts: shunts.into(),
        static_var_compensators: Vec::new().into(),
        branches: branches.into(),
        switches: Vec::new().into(),
        generators: generators.into(),
        storage: Vec::new().into(),
        hvdc: Vec::new().into(),
        transformers_3w: Vec::new().into(),
        areas: Vec::new().into(),
        solver: None,
        source_format: SourceFormat::PowerWorldBinary,
    });
    net.check_references(FMT).map(|()| net)
}

// ---- Cursor -----------------------------------------------------------------

/// Bounds checked cursor for little endian record probes.
struct Cur<'a> {
    b: &'a [u8],
    pos: usize,
}

impl<'a> Cur<'a> {
    /// Take `n` bytes and advance the cursor.
    fn take(&mut self, n: usize) -> Probe<&'a [u8]> {
        let end = self.pos.checked_add(n).ok_or("truncated record")?;
        let s = self.b.get(self.pos..end).ok_or("truncated record")?;
        self.pos = end;
        Ok(s)
    }

    /// Read one byte.
    fn u8(&mut self) -> Probe<u8> {
        Ok(self.take(1)?[0])
    }
    /// Read a little endian u16.
    fn u16(&mut self) -> Probe<u16> {
        Ok(u16::from_le_bytes(self.take(2)?.try_into().unwrap()))
    }
    /// Read a little endian u32.
    fn u32(&mut self) -> Probe<u32> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }
    /// Read a little endian f32 and widen to f64.
    fn f32(&mut self) -> Probe<f64> {
        Ok(f64::from(f32::from_le_bytes(
            self.take(4)?.try_into().unwrap(),
        )))
    }
    /// Read a little endian f64.
    fn f64(&mut self) -> Probe<f64> {
        Ok(f64::from_le_bytes(self.take(8)?.try_into().unwrap()))
    }

    /// A u32 length prefixed string of printable ASCII, at most `max` bytes.
    /// Returns the raw slice; accepted records convert it once, so the
    /// rejected probe offsets (the overwhelming majority) never allocate.
    fn string(&mut self, max: usize) -> Probe<&'a [u8]> {
        let n = self.u32()? as usize;
        if n > max {
            return Err("string length exceeds the field maximum");
        }
        let s = self.take(n)?;
        if !printable(s) {
            return Err("string has non printable bytes");
        }
        Ok(s)
    }

    /// A Pascal ShortString (one length byte), printable, at most `max` bytes.
    fn short_string(&mut self, max: usize) -> Probe<&'a [u8]> {
        let n = self.u8()? as usize;
        if n > max {
            return Err("device ID length exceeds the field maximum");
        }
        let s = self.take(n)?;
        if !printable(s) {
            return Err("device ID has non printable bytes");
        }
        Ok(s)
    }

    /// A fixed capacity Delphi `string[2]`: one length byte plus a fixed two
    /// byte text area (a one character value leaves the second byte unused).
    /// Branch circuit IDs and generator IDs are stored this way; the fixed
    /// capacity was established by the v19 file's parallel circuit records.
    fn short_string_2(&mut self) -> Probe<&'a [u8]> {
        let n = self.u8()? as usize;
        if n == 0 || n > 2 {
            return Err("fixed capacity ID length not 1 or 2");
        }
        let text = self.take(2)?;
        if !printable(&text[..n]) {
            return Err("fixed capacity ID has non printable bytes");
        }
        Ok(&text[..n])
    }
}

/// How far a bit 4 record's tail blob may push the next record: the largest
/// observed blob is 406 KiB (an ACTIVSg500 branch record, see
/// `powerio-tx/src/format/powerworld/FORMAT.md`), so four MiB
/// is an order of magnitude of headroom
/// while bounding what a crafted file can make the scan walk per record.
const BLOB_WINDOW: usize = 4 << 20;

/// How far the scan for the next record may look past `after`: one bounded
/// window normally, the blob window when the preceding record's flag bit 4
/// inserted a count prefixed list (the 2019+ era branch blobs run to 406 KiB
/// and the 2030 build's bus lists past one window; the record head gauntlets
/// keep blob bytes from forging a record).
fn resync_end(b: &[u8], after: usize, prev_bit4: bool) -> usize {
    if prev_bit4 {
        after.saturating_add(BLOB_WINDOW).min(b.len())
    } else {
        after.saturating_add(RESYNC_WINDOW).min(b.len())
    }
}

/// True when a probed string is printable ASCII.
fn printable(s: &[u8]) -> bool {
    s.iter().all(|&c| (0x20..0x7f).contains(&c))
}

/// Borrow a bounded byte slice at an absolute offset.
fn slice_at(b: &[u8], at: usize, n: usize) -> Option<&[u8]> {
    at.checked_add(n).and_then(|end| b.get(at..end))
}

/// Add an absolute offset without wrapping.
fn checked_offset(at: usize, add: usize) -> Probe<usize> {
    at.checked_add(add).ok_or("truncated record")
}

/// Reject impossible count words before walking a table.
fn count_fits(b: &[u8], first: usize, count: usize, min_record_len: usize) -> bool {
    let Some(remaining) = b.len().checked_sub(first) else {
        return false;
    };
    count
        .checked_mul(min_record_len)
        .is_some_and(|min_bytes| min_bytes <= remaining)
}

/// Read a little endian u32 at an absolute offset.
fn u32_at(b: &[u8], at: usize) -> Probe<u32> {
    slice_at(b, at, 4)
        .and_then(|s| <[u8; 4]>::try_from(s).ok())
        .map(u32::from_le_bytes)
        .ok_or("truncated record")
}

/// Read a little endian f32 at an absolute offset and widen to f64.
fn f32_at(b: &[u8], at: usize) -> Probe<f64> {
    slice_at(b, at, 4)
        .and_then(|s| <[u8; 4]>::try_from(s).ok())
        .map(f32::from_le_bytes)
        .map(f64::from)
        .ok_or("truncated record")
}

/// Read a length prefixed printable ASCII string at an absolute offset.
fn string_at(b: &[u8], at: usize, max: usize) -> Probe<String> {
    let n = u32_at(b, at)? as usize;
    if n > max {
        return Err("string length exceeds the field maximum");
    }
    let s = slice_at(b, checked_offset(at, 4)?, n).ok_or("truncated record")?;
    if !printable(s) {
        return Err("string has non printable bytes");
    }
    Ok(String::from_utf8_lossy(s).into_owned())
}

/// Validate the file head and return the writer format constant (the u64 at
/// offset 0x08) for the layout keying in [`parse_pwb`].
fn expect_header(b: &[u8]) -> Result<u64> {
    const DECODED: [u64; 10] = [338, 368, 425, 483, 508, 537, 550, 551, 554, 577];
    let bad = || Error::FormatRead {
        format: FMT,
        message: "not a recognized PowerWorld binary case (header magic mismatch); \
                  only the validated .pwb layouts are read"
            .into(),
    };
    if b.len() < 0x40 {
        return Err(bad());
    }
    let word = |i: usize| u64::from_le_bytes(b[i * 8..i * 8 + 8].try_into().unwrap());
    let (a, v, c) = (word(0), word(1), word(2));
    if a != 15000 {
        return Err(bad());
    }
    // Every known PowerWorld binary starts with 15000. The next two words
    // identify the writer family: the decoded constants cover older 0x06 bus
    // records (338/368), the Simulator 19/20/current 425 family, the 2021
    // regulated generator family (483/550/551), the mixed 508 and 537 saves,
    // and the Simulator 23 and 24 saves (554, 577). Simulator 24 saves the
    // older layouts by release: PWB17 writes 338, PWB18 368, PWB19 425, PWB20
    // 483, PWB21 508, PWB22 537, PWB23 554, and its own PWB 577 (FORMAT.md).
    // Header admission is not trust: every table still has to pass the record
    // probes below.
    if c != 20 || !DECODED.contains(&v) {
        return Err(unsupported_vintage(format!(
            "header format words ({v}, {c}); the decoded eras are \
             338/368/425/483/508/537/550/551/554/577 with 20"
        )));
    }
    Ok(v)
}

/// Reject files whose leading 64 KiB carries no run of validated bus record
/// heads before the table search reaches a generic "no chain" error. The
/// decoded bus head families share enough structure that fewer than two
/// validated heads in this window means an unrecognized body layout, not a
/// sparse case.
fn reject_unsupported_vintage(b: &[u8]) -> Result<()> {
    let scan = b.len().min(0x10000).saturating_sub(8);
    let mut heads = 0usize;
    let mut at = 0x20;
    while at < scan {
        let Ok((_, after)) = read_bus_head(b, at) else {
            at += 1;
            continue;
        };
        heads += 1;
        if heads >= 2 {
            return Ok(());
        }
        at = after;
    }
    Err(unsupported_vintage(
        "no recognized bus record layout in the leading 64 KiB",
    ))
}

/// The single rejection path for recognized-but-undecoded writer vintages;
/// every message names the detected evidence and points at the docs.
fn unsupported_vintage(detail: impl std::fmt::Display) -> Error {
    Error::FormatRead {
        format: FMT,
        message: format!(
            "unsupported PowerWorld .pwb vintage: {detail}; only the validated \
             338/368/425/483/508/537/550/551/554/577 layouts are decoded \
             (see powerio-tx/src/format/powerworld/FORMAT.md)"
        ),
    }
}

// ---- Search machinery --------------------------------------------------------

/// Bus id membership for the record probes, the hottest check in the table
/// search (every probed byte offset starts with one or two lookups). A
/// bitmap over the id range replaces hashing; [`read_bus_head`] caps ids at
/// 99,999,999 and the corpus tops out around 790,000, but a forged
/// candidate can pair a tiny count with an id near the cap, so tables whose
/// id range dwarfs their count fall back to a sorted list instead of
/// allocating megabytes per forged candidate.
enum BusIdSet {
    Bitmap(Vec<u64>),
    Sparse(Vec<usize>),
}

impl BusIdSet {
    /// `None` when an id repeats: a table with duplicate bus numbers is a
    /// forged candidate, not a real bus table.
    fn new(buses: &[Bus]) -> Option<Self> {
        let max = buses.iter().map(|b| b.id.0).max().unwrap_or(0);
        let words = max / 64 + 1;
        if words > (buses.len() * 4).max(1024) {
            let mut ids: Vec<usize> = buses.iter().map(|b| b.id.0).collect();
            ids.sort_unstable();
            if ids.windows(2).any(|w| w[0] == w[1]) {
                return None;
            }
            return Some(Self::Sparse(ids));
        }
        let mut bits = vec![0u64; words];
        for bus in buses {
            let (w, bit) = (bus.id.0 / 64, 1u64 << (bus.id.0 % 64));
            if bits[w] & bit != 0 {
                return None;
            }
            bits[w] |= bit;
        }
        Some(Self::Bitmap(bits))
    }

    /// Check whether a decoded bus id exists.
    #[inline]
    fn contains(&self, id: usize) -> bool {
        match self {
            Self::Bitmap(words) => words
                .get(id / 64)
                .is_some_and(|w| w & (1 << (id % 64)) != 0),
            Self::Sparse(ids) => ids.binary_search(&id).is_ok(),
        }
    }
}

/// Build an uppercase bus name index for records that point by name.
fn bus_name_map(buses: &[Bus]) -> HashMap<String, BusId> {
    buses
        .iter()
        .filter_map(|bus| {
            bus.name
                .as_ref()
                .map(|name| (name.trim().to_ascii_uppercase(), bus.id))
        })
        .collect()
}

/// The record run from one first record offset: the walk from a given offset
/// is unique, so every count word candidate pointing at the same first
/// record shares it. A count that is a prefix of a longer run reuses the
/// boundaries already walked; a count past the point where extension failed
/// is rejected without rescanning.
struct Run<T> {
    items: Vec<T>,
    /// End offset just past `items[i]`.
    ends: Vec<usize>,
    /// Extension past `items.len()` already failed; never retried.
    dead: bool,
}

impl<T: Clone> Run<T> {
    /// Start a record run with its first validated record.
    fn start(item: T, end: usize) -> Self {
        Run {
            items: vec![item],
            ends: vec![end],
            dead: false,
        }
    }

    /// Extend to `count` records if the bytes allow, finding each next
    /// record with `next(after, prev)` (the record tails are undecoded and
    /// vary, so each step is a bounded scan). Returns the `count` record
    /// prefix and the offset just past it.
    fn prefix(
        &mut self,
        count: usize,
        budget: &SearchBudget,
        weight: impl Fn(&T) -> u64,
        mut next: impl FnMut(usize, &T) -> Option<(T, usize)>,
    ) -> Option<(Vec<T>, usize)> {
        if count == 0 {
            return None; // the candidate scans filter zero counts out
        }
        while !self.dead && self.items.len() < count {
            let after = *self.ends.last().unwrap();
            match next(after, self.items.last().unwrap()) {
                Some((item, end)) => {
                    // Retention is charged before the push; once the ceiling
                    // is crossed the run dies and the parse boundary turns
                    // the exhaustion into the coded refusal.
                    if !budget.retain(weight(&item)) {
                        self.dead = true;
                        break;
                    }
                    self.items.push(item);
                    self.ends.push(end);
                }
                None => self.dead = true,
            }
        }
        (self.items.len() >= count).then(|| (self.items[..count].to_vec(), self.ends[count - 1]))
    }
}

// ---- Bus table --------------------------------------------------------------

#[derive(Clone)]
struct BusHead {
    start: usize,
    bus: Bus,
    shunt: Option<Shunt>,
    /// The flags u32 between name and nominal kV: a Delphi field presence
    /// bitmask, not a per file constant. Bit 5 set marks the Simulator 20
    /// era record family (clear on the Simulator 19 era 0x06/0x07 family,
    /// whose tails are shorter), bit 4 set marks a count prefixed list in
    /// the record tail (2016/2017 era exports and the 2030 build), bit 0
    /// clear means one extra u16 sits before the nominal kV (observed on
    /// generator buses). The 2019+ era writers add bits 6 and 8, both per
    /// record (the v21 resave clears bit 6 on its slack bus record; the
    /// bit 6 tails carry a location string block), with their fields in
    /// the undecoded tail. Bit 2 is set on every file of the older corpus
    /// and clear on every record of a later one whose words add bits 12 and
    /// 13; its field is not in the decoded head.
    unk: u32,
}

/// Whether a bus record flag word is one this reader decodes: base bit `0x02`
/// plus any combination of the observed presence bits. Bit 5 changes the tail
/// family (`0x06` vs `0x26` era), while bits 2, 6, 8, 10, 12, and 13 were
/// admitted only after full table walks showed they leave the decoded head
/// layout unchanged. Bit 1 is the only bit every observed record sets.
fn known_bus_flags(unk: u32) -> bool {
    unk & !0x3575 == 0x02
}

/// The record family bits of a bus flag word. One bus table cannot mix tail
/// families, but individual records can toggle optional presence bits inside
/// a family. Bits 2 and 5 stay in the family key because the tails differ
/// across the `0x02`, `0x06`, and `0x26` eras; the other admitted bits are
/// per record fields or skipped tails.
fn bus_family(unk: u32) -> u32 {
    unk & !0x3551
}

/// The bus run cache: keyed by first record offset, each entry carrying the
/// walked `(bus, flag word)` records and the table's family bits.
type BusRuns = HashMap<usize, (Run<BusHead>, u32)>;

/// Bus table candidates: each `(count, glue)` position after the header whose
/// record walk succeeds, in scan order, yielding the records, the offset
/// past the last decoded head, and the last record's flag word (the load
/// table seam needs its bit 4). The caller validates each candidate by
/// parsing the tables that must follow it.
fn bus_table_candidates<'a>(
    b: &'a [u8],
    runs: &'a RefCell<BusRuns>,
    wide_glue: bool,
    budget: &'a SearchBudget,
) -> impl Iterator<Item = (Vec<Bus>, Vec<Shunt>, usize, u32)> + 'a {
    let limit = b.len().saturating_sub(4).min(0x10000);
    (0x20..limit)
        .take_while(move |_| !budget.exhausted())
        .flat_map(move |at| {
            let count = u32::from_le_bytes(b[at..at + 4].try_into().unwrap()) as usize;
            // Table glue between the count and the first record varies by a few
            // bytes per table and vintage; scan a small window for the record.
            // The v21 resave's bus glue runs 52 bytes, past the 48 every other
            // export observes; the first search pass widens the window only for
            // large counts (every observed wide glue table is a node level
            // resave with thousands of buses, and forged count words are
            // overwhelmingly small values, so widening their window prices
            // every file). The retry pass covers exactly the complement (the
            // wide glues for small counts), so with the shared run cache the
            // two passes together cost one full sweep.
            let glues = if wide_glue {
                (count != 0 && count < 256).then_some(49..=96)
            } else {
                let max_glue = if count >= 256 { 96 } else { 48 };
                (count != 0 && count <= 2_000_000).then_some(0..=max_glue)
            };
            glues
                .into_iter()
                .flatten()
                .filter_map(move |glue| {
                    if !budget.tick() {
                        return None;
                    }
                    let first = at.checked_add(4)?.checked_add(glue)?;
                    count_fits(b, first, count, 32)
                        .then(|| bus_run(b, runs, first, count, budget))
                        .flatten()
                })
                .map(|(heads, end)| {
                    let last_unk = heads.last().map_or(0, |h| h.unk);
                    let shunts = heads.iter().filter_map(|head| head.shunt.clone()).collect();
                    (
                        heads.into_iter().map(|h| h.bus).collect(),
                        shunts,
                        end,
                        last_unk,
                    )
                })
        })
}

/// The bus record run from `first`, extended to `count` records if the bytes
/// allow. The run remembers the first record's family: one file's bus table
/// never mixes families, so the scan for each next record skips heads of the
/// other family (see [`bus_family`]). The items keep their flag words: the
/// scan window for the next record depends on the preceding record's bit 4,
/// as in the branch run.
fn bus_run(
    b: &[u8],
    runs: &RefCell<BusRuns>,
    first: usize,
    count: usize,
    budget: &SearchBudget,
) -> Option<(Vec<BusHead>, usize)> {
    let mut map = runs.borrow_mut();
    let (run, family) = match map.entry(first) {
        Entry::Occupied(e) => e.into_mut(),
        // A failed head parse is not cached: the table search probes far
        // more offsets than it accepts, and the probe itself is cheaper
        // than a map entry.
        Entry::Vacant(e) => {
            let (head, end) = read_bus_head(b, first).ok()?;
            let family = bus_family(head.unk);
            if !budget.retain(1 + head.bus.name.as_deref().map_or(0, str::len) as u64) {
                return None;
            }
            e.insert((Run::start(head, end), family))
        }
    };
    let family = *family;
    let (mut heads, end) = run.prefix(
        count,
        budget,
        |item| 1 + item.bus.name.as_deref().map_or(0, str::len) as u64,
        |after, prev| {
            // The record tail (undecoded; longer when flag bit 4 inserts a
            // count prefixed list) separates this record from the next; find
            // the next head by bounded scan (see resync_end).
            (after..resync_end(b, after, prev.unk & 0x10 != 0))
                .take_while(|_| budget.tick())
                .find_map(|p| {
                    read_bus_head(b, p)
                        .ok()
                        .filter(|(h, _)| bus_family(h.unk) == family)
                })
        },
    )?;
    // An unchecked bit 4 count can land on a later bus's valid marker.
    // Decode only after the walk has established each record boundary.
    // The load table candidate bounds the final bus separately.
    for i in 1..heads.len() {
        let record = &b[..heads[i].start];
        let head = &mut heads[i - 1];
        set_bus_voltage_limits(&mut head.bus, record, run.ends[i - 1], head.unk);
    }
    Some((heads, end))
}

/// Parse one bus record head at `at`; everything through the voltage angle.
/// Header 338 and some small header 425 saves omit the balancing authority
/// field between zone and label. Returns the parsed bus and leaves undecoded
/// tail bytes, including the bit 4 list, to the resync.
fn read_bus_head(b: &[u8], at: usize) -> Probe<(BusHead, usize)> {
    let mut c = Cur { b, pos: at };
    let num = c.u32()? as usize;
    if num == 0 || num > 99_999_999 {
        return Err("implausible bus number");
    }
    let name_len = c.u32()? as usize;
    if name_len == 0 {
        return Err("empty bus name");
    }
    if name_len > 64 {
        return Err("string length exceeds the field maximum");
    }
    let name = c.take(name_len)?;
    // The flag mask (a handful of admitted words out of 2^32) is far more
    // selective than the name text scan, so it gates first; the accept set
    // is unchanged, only the rejection order.
    let unk = c.u32()?;
    if !known_bus_flags(unk) {
        return Err("bus record flags not in the validated set");
    }
    if !printable(name) {
        return Err("string has non printable bytes");
    }
    if unk & 1 == 0 {
        let _extra = c.u16()?;
    }
    let kv = c.f32()?;
    if !kv.is_finite() || !(0.0..=10_000.0).contains(&kv) {
        return Err("implausible nominal kV");
    }
    let area = c.u32()? as usize;
    let zone = c.u32()? as usize;
    if area > 100_000_000 || zone > 100_000_000 {
        return Err("implausible area/zone/BA number");
    }
    let after_zone = c.pos;
    let mut with_ba = Cur { b, pos: after_zone };
    let with_ba_result = (|| -> Probe<(f64, f64)> {
        let ba = with_ba.u32()?;
        if ba > 100_000_000 {
            return Err("implausible area/zone/BA number");
        }
        read_bus_label_and_solution(&mut with_ba)
    })();
    let (vm, va_rad) = if let Ok(solution) = with_ba_result {
        c.pos = with_ba.pos;
        solution
    } else {
        let mut old = Cur { b, pos: after_zone };
        let solution = read_bus_label_and_solution(&mut old)?;
        c.pos = old.pos;
        solution
    };
    if !vm.is_finite() || !(0.0..=10.0).contains(&vm) || !va_rad.is_finite() || va_rad.abs() > 100.0
    {
        return Err("implausible voltage solution");
    }
    let bus = Bus {
        id: BusId(num),
        kind: BusType::Pq,
        vm,
        va: va_rad.to_degrees(),
        base_kv: kv,
        vmax: 1.1,
        vmin: 0.9,
        evhi: None,
        evlo: None,
        area,
        zone,
        name: super::bus_name(&String::from_utf8_lossy(name), BusId(num)),
        uid: None,
        location: bus_tail_location(b, c.pos, unk),
        extras: Extras::new(),
    };
    let shunt = bus_tail_shunt(b, c.pos, BusId(num));
    Ok((
        BusHead {
            start: at,
            bus,
            shunt,
            unk,
        },
        c.pos,
    ))
}

/// Decode latitude/longitude in the validated 425 and 537 bus-tail layouts.
/// Presence flags and the fixed display fields locate the pair; coordinate values
/// never determine a record boundary or select a candidate byte offset.
fn bus_tail_location(bytes: &[u8], after_head: usize, flags: u32) -> Option<crate::geo::Location> {
    let version = u64::from_le_bytes(bytes.get(8..16)?.try_into().ok()?);
    if !matches!(version, 425 | 537) || flags & 0x3000 != 0x3000 || flags & 0x414 != 0 {
        return None;
    }
    let mut c = Cur {
        b: bytes,
        pos: after_head,
    };
    match c.u8().ok()? {
        0 => {
            if !c.f32().ok()?.is_finite() || !c.f32().ok()?.is_finite() {
                return None;
            }
        }
        1 => {}
        _ => return None,
    }
    if !c.f32().ok()?.is_finite() || c.u32().ok()? > 5 || c.u8().ok()? != 5 {
        return None;
    }
    let scale = c.f32().ok()?;
    if !scale.is_finite() || scale <= 0.0 || c.u8().ok()? != 0 {
        return None;
    }
    if version == 537 && c.u8().ok()? != 0 {
        return None;
    }
    if c.u8().ok()? != 1 {
        return None;
    }
    let expected = if flags & 0x20 != 0 { 0x4300 } else { 0x4000 };
    if c.u16().ok()? != expected {
        return None;
    }
    let fields = 4
        + if flags & 0x20 != 0 { 12 } else { 0 }
        + if flags & 0x40 != 0 { 4 } else { 0 }
        + if flags & 0x100 != 0 { 4 } else { 0 };
    let tail = c.take(fields).ok()?;
    if tail[fields - 3..] != [0, 0, 0] {
        return None;
    }
    let lat = c.f64().ok()?;
    let lon = c.f64().ok()?;
    if !lat.is_finite()
        || !lon.is_finite()
        || !(-90.0..=90.0).contains(&lat)
        || !(-180.0..=180.0).contains(&lon)
    {
        return None;
    }
    Some(crate::geo::Location {
        x: lon,
        y: lat,
        kind: Some(crate::geo::CoordsKind::Source),
    })
}

/// The optional limits never decide whether a record is accepted. Use
/// the AUX defaults for absent or unvalidated limit lists.
fn set_bus_voltage_limits(bus: &mut Bus, bytes: &[u8], after_head: usize, flags: u32) {
    (bus.vmin, bus.vmax) = bus_tail_voltage_limits(bytes, after_head, flags).unwrap_or((0.9, 1.1));
}

/// The per bus voltage limits in a bus record tail, as `(vmin, vmax)`: the
/// first entry (limit set A, the aux `BusVoltLimLow:1`/`BusVoltLimHigh:1`)
/// of the stored low and high lists. `None` when the record stores no lists
/// or its tail is not one the evidence covers; the caller then keeps the
/// 0.9/1.1 defaults.
///
/// Validated (FORMAT.md) against PowerWorld Simulator 24's own field values
/// on every bus of its saves in each layout from header 338 to 577, and on
/// the June 2016 Texas2000 and RTS-GMLC exports, whose buses store no lists.
/// The tail runs: a bus shunt presence byte (0 inserts the shunt's G and B
/// as two f32), an f32, the byte 5, a positive f32, a zero byte (two from
/// header 483 on), the bytes 1 and 0, the bit 4 list (a zero byte, a u32
/// count, nine byte entries) when the flag word sets bit 4, the marker
/// bytes 0x40 and 0, then the `BusVoltLim` byte (1 YES, 0 NO), a u8 count
/// and that many f32 low limits, a u8 count and as many f32 high limits,
/// and five zero bytes. The lists hold one entry per limit set A to D, so
/// the count is 0 or 4. Simulator keeps them when `BusVoltLim` is NO and
/// then monitors with the limit group instead; set A is read either way,
/// as the aux reader reads `BusVoltLimLow:1` whatever `BusVoltLim` says.
///
/// Only flag words with bits 5, 6, 8, 12, and 13 clear are decoded: those
/// bits insert tail fields before the lists, and no save with lists in such
/// a record is available (the vendored 2018 ACTIVSg200 and the 2017 v19
/// exports set bit 5 and store no per bus limits).
fn bus_tail_voltage_limits(bytes: &[u8], after_head: usize, flags: u32) -> Option<(f64, f64)> {
    if flags & 0x3160 != 0 {
        return None;
    }
    let version = u64::from_le_bytes(bytes.get(8..16)?.try_into().ok()?);
    let second_zero = match version {
        338 | 368 | 425 => false,
        483 | 508 | 537 | 554 | 577 => true,
        _ => return None,
    };
    let mut c = Cur {
        b: bytes,
        pos: after_head,
    };
    match c.u8().ok()? {
        0 => {
            if !c.f32().ok()?.is_finite() || !c.f32().ok()?.is_finite() {
                return None;
            }
        }
        1 => {}
        _ => return None,
    }
    if !c.f32().ok()?.is_finite() || c.u8().ok()? != 5 {
        return None;
    }
    let scale = c.f32().ok()?;
    if !scale.is_finite() || scale <= 0.0 || c.u8().ok()? != 0 {
        return None;
    }
    if second_zero && c.u8().ok()? != 0 {
        return None;
    }
    if c.u8().ok()? != 1 || c.u8().ok()? != 0 {
        return None;
    }
    if flags & 0x10 != 0 {
        if c.u8().ok()? != 0 {
            return None;
        }
        let entries = c.u32().ok()? as usize;
        c.take(entries.checked_mul(9)?).ok()?;
    }
    if c.u8().ok()? != 0x40 || c.u8().ok()? != 0 || c.u8().ok()? > 1 {
        return None;
    }
    let count = c.u8().ok()?;
    if count != 0 && count != 4 {
        return None;
    }
    // One list: every entry checked, the first (limit set A) kept.
    let list = |c: &mut Cur<'_>| -> Option<Option<f64>> {
        let mut first = None;
        for _ in 0..count {
            let v = c.f32().ok()?;
            if !v.is_finite() || !(0.0..=10.0).contains(&v) {
                return None;
            }
            first.get_or_insert(v);
        }
        Some(first)
    };
    let low = list(&mut c)?;
    if c.u8().ok()? != count {
        return None;
    }
    let high = list(&mut c)?;
    if c.take(5).ok()?.iter().any(|&x| x != 0) {
        return None;
    }
    let limits = (low?, high?);
    (limits.0 <= limits.1).then_some(limits)
}

/// Decode the optional fixed shunt stored in some bus record tails.
fn bus_tail_shunt(b: &[u8], after_head: usize, bus: BusId) -> Option<Shunt> {
    let mut c = Cur { b, pos: after_head };
    // If the presence byte is one, the next f32 is an unrelated field.
    // Its value cannot be used to infer a shunt.
    if c.u8().ok()? != 0 {
        return None;
    }
    let g_pu = c.f32().ok()?;
    let b_pu = c.f32().ok()?;
    if !g_pu.is_finite()
        || !b_pu.is_finite()
        || g_pu.abs() > 1.0e6
        || b_pu.abs() > 1.0e6
        || (g_pu.abs() <= 1e-9 && b_pu.abs() <= 1e-9)
    {
        return None;
    }
    let mut extras = Extras::new();
    extras.insert(
        "ShuntID".into(),
        serde_json::Value::String("BusShunt".into()),
    );
    Some(Shunt {
        bus,
        g: g_pu * MVA_BASE,
        b: b_pu * MVA_BASE,
        in_service: true,
        section_count: None,
        control: None,
        uid: None,
        extras,
    })
}

/// Read the bus label plus solved voltage magnitude and angle.
fn read_bus_label_and_solution(c: &mut Cur<'_>) -> Probe<(f64, f64)> {
    let _label = c.string(64)?;
    let vm = c.f64()?;
    let va_rad = c.f64()?;
    Ok((vm, va_rad))
}

// ---- Device tables (loads, generators, shunts) -------------------------------

/// One whole device record: parse at `at`, return the element and the offset
/// just past the decoded head (undecoded tail bytes are the resync scan's to
/// skip). One function per validated record layout. The bound is generic
/// rather than a `fn` pointer so each table's probe monomorphizes and the
/// early rejection checks inline into the resync scans, the hottest loops
/// in the search.
trait ReadRecord<T>: Fn(&[u8], usize, &BusIdSet) -> Probe<(T, usize)> + Copy {}
impl<T, F: Fn(&[u8], usize, &BusIdSet) -> Probe<(T, usize)> + Copy> ReadRecord<T> for F {}

/// The bus + ShortString ID prefix the load and shunt records share. `read`
/// parses the rest of the record head at the cursor and returns the element.
fn read_device_head<T>(
    b: &[u8],
    at: usize,
    bus_ids: &BusIdSet,
    read: impl Fn(&mut Cur, BusId, &[u8]) -> Probe<T>,
) -> Probe<(T, usize)> {
    let mut c = Cur { b, pos: at };
    let bus = c.u32()? as usize;
    if !bus_ids.contains(bus) {
        return Err("record references an unknown bus");
    }
    let id = c.short_string(8)?;
    if id.is_empty() {
        return Err("empty device ID");
    }
    let v = read(&mut c, BusId(bus), id)?;
    Ok((v, c.pos))
}

/// Probe one load record using the shared device head.
fn read_load_record(b: &[u8], at: usize, bus_ids: &BusIdSet) -> Probe<(Load, usize)> {
    read_device_head(b, at, bus_ids, read_load)
}

/// Probe one plain generator record whose writer emits the status tail: the
/// record must carry it, so a table accepted through this reader carries a
/// decoded status on every machine.
fn read_gen_record_tailed(b: &[u8], at: usize, bus_ids: &BusIdSet) -> Probe<(Generator, usize)> {
    read_gen(b, at, bus_ids, true)
}

/// Probe one plain generator record whose writer emits no status tail: the
/// record ends at the f32 block and its machine reads as in service.
fn read_gen_record_plain(b: &[u8], at: usize, bus_ids: &BusIdSet) -> Probe<(Generator, usize)> {
    read_gen(b, at, bus_ids, false)
}

/// Probe one switched shunt record using the shared device head.
fn read_shunt_record(b: &[u8], at: usize, bus_ids: &BusIdSet) -> Probe<(Shunt, usize)> {
    read_device_head(b, at, bus_ids, read_shunt)
}

/// Candidates for a count prefixed device table after `from`: every
/// `(count, glue)` whose full record walk succeeds, in scan order. Return
/// the count offset as the preceding table's exclusive boundary. The caller
/// keeps a candidate only if the tables that must follow it parse too.
#[expect(clippy::too_many_arguments)]
fn device_table_candidates<'a, T: Clone + 'a>(
    b: &'a [u8],
    scan: std::ops::Range<usize>,
    bus_ids: &'a BusIdSet,
    read: impl ReadRecord<T> + 'a,
    runs: &'a RefCell<HashMap<usize, Run<T>>>,
    max_glue: usize,
    min_record_len: usize,
    budget: &'a SearchBudget,
) -> impl Iterator<Item = (usize, (Vec<T>, usize))> + 'a {
    let limit = scan.end.min(b.len().saturating_sub(4));
    (scan.start..limit)
        .take_while(move |_| !budget.exhausted())
        .flat_map(move |at| {
            let count = u32::from_le_bytes(b[at..at + 4].try_into().unwrap()) as usize;
            let glues = (count != 0 && count <= 10_000_000).then_some(0..=max_glue);
            glues.into_iter().flatten().filter_map(move |glue| {
                if !budget.tick() {
                    return None;
                }
                let first = at.checked_add(4)?.checked_add(glue)?;
                count_fits(b, first, count, min_record_len)
                    .then(|| device_run(b, runs, first, count, bus_ids, read, budget))
                    .flatten()
                    .map(|run| (at, run))
            })
        })
}

/// The device record run from `first`, extended to `count` records if the
/// bytes allow (see [`Run`]).
fn device_run<T: Clone>(
    b: &[u8],
    runs: &RefCell<HashMap<usize, Run<T>>>,
    first: usize,
    count: usize,
    bus_ids: &BusIdSet,
    read: impl ReadRecord<T>,
    budget: &SearchBudget,
) -> Option<(Vec<T>, usize)> {
    let mut map = runs.borrow_mut();
    let run = match map.entry(first) {
        Entry::Occupied(e) => e.into_mut(),
        // A failed head parse is not cached, as in the sibling run lookups.
        Entry::Vacant(e) => {
            let (item, end) = read(b, first, bus_ids).ok()?;
            if !budget.retain(1) {
                return None;
            }
            e.insert(Run::start(item, end))
        }
    };
    run.prefix(
        count,
        budget,
        |_| 1,
        |after, _| {
            // The undecoded record tail separates this record from the next.
            (after..after.saturating_add(RESYNC_WINDOW).min(b.len()))
                .take_while(|_| budget.tick())
                .find_map(|p| read(b, p, bus_ids).ok())
        },
    )
}

/// Load record: one undecoded byte, then constant power P and Q in per unit
/// (f32). The byte is 0x00 in every 425 era record and 0x01 in every 483
/// era one while both auxes say every load is Closed, so it is not a status
/// byte; loads read as in service (see the module docs).
fn read_load(c: &mut Cur, bus: BusId, id: &[u8]) -> Probe<Load> {
    let record_start = c.pos - (4 + 1) - id.len(); // u32 bus + the ID length byte
    let flag = c.u8()?;
    if flag > 1 {
        return Err("load status byte not in the validated set");
    }
    let mut p = c.f32()? * MVA_BASE;
    let mut q = c.f32()? * MVA_BASE;
    let mut in_service = true;
    if flag == 0 && p.abs() < 1e-30 && q.abs() < 1e-30 {
        let early_p = f32_at(c.b, checked_offset(record_start, 25)?)? * MVA_BASE;
        let early_q = f32_at(c.b, checked_offset(record_start, 29)?)? * MVA_BASE;
        let late_p = f32_at(c.b, checked_offset(record_start, 33)?)? * MVA_BASE;
        let late_q = f32_at(c.b, checked_offset(record_start, 37)?)? * MVA_BASE;
        let early_is_marker = (early_p - MVA_BASE).abs() <= 1e-6 && early_q.abs() <= 1e-30;
        let (alt_p, alt_q, end) = if early_is_marker {
            (late_p, late_q, checked_offset(record_start, 41)?)
        } else {
            (early_p, early_q, checked_offset(record_start, 33)?)
        };
        if alt_p.abs() > 1e-30 || alt_q.abs() > 1e-30 {
            p = alt_p;
            q = alt_q;
            in_service = !early_is_marker;
        }
        c.pos = c.pos.max(end);
    }
    if !p.is_finite() || !q.is_finite() || p.abs() > 1.0e6 || q.abs() > 1.0e6 {
        return Err("implausible load power");
    }
    let mut extras = Extras::new();
    extras.insert(
        "LoadID".into(),
        serde_json::Value::String(String::from_utf8_lossy(id).trim().to_string()),
    );
    Ok(Load {
        bus,
        p,
        q,
        voltage_model: None,
        in_service,
        uid: None,
        extras,
    })
}

/// Older era generator record (headers 338, 368, and 425, and the 508 and
/// 537 tables the regulated record readers refuse): u32 terminal bus, u32
/// regulated bus, the ID as a fixed capacity ShortString[2] (so the payload
/// sits at constant offsets from the record start), undecoded bytes whose
/// count varies, then eight consecutive f32s: MW setpoint, MVAr setpoint,
/// MVAr max, MVAr min (per unit), voltage setpoint (p.u.), MVA base, MW max,
/// MW min (per unit). The f32 block starts at +13 or +14 in the 2016/2017
/// exports (the bytes before it vary per record) and +15 in the 2018 one;
/// the voltage setpoint and MVA base ranges anchor the choice, and a record
/// that puts implausible values at every offset is a loud error, not a
/// generator. The machine reads on the terminal bus, and the regulated bus,
/// which must be a known bus, is kept (see [`regulated_bus`]).
fn read_gen(
    b: &[u8],
    at: usize,
    bus_ids: &BusIdSet,
    require_tail: bool,
) -> Probe<(Generator, usize)> {
    let mut c = Cur { b, pos: at };
    let bus = c.u32()? as usize;
    if !bus_ids.contains(bus) {
        return Err("record references an unknown bus");
    }
    let reg = c.u32()? as usize;
    if !bus_ids.contains(reg) {
        return Err("regulated bus is not a known bus");
    }
    let _id = c.short_string_2()?;
    let mut chosen = None;
    // +16 extends the observed set by one more inserted byte (unobserved,
    // but the probe before the terminal bus re-key covered it).
    for anchor in [13usize, 14, 15, 16] {
        let mut probe = Cur {
            b,
            pos: checked_offset(at, anchor)?,
        };
        if let Ok(vals) = read_gen_f32_block(&mut probe) {
            chosen = Some((vals, probe.pos));
            break;
        }
    }
    let Some((v, end)) = chosen else {
        return Err("generator record does not match the validated layouts");
    };
    c.pos = end;
    // Some writers of this era follow the f32 block with the same status tail
    // the 2021 era regulated record carries. Whether the tail is there is a
    // property of the writer, so it is decided for the whole table by which
    // reader walks it, not per record: a table walked as tailed requires the
    // tail on every record and fails otherwise, and a table walked as plain
    // never consumes it. Probing per record would let bytes that happen to
    // match the tail consume six bytes on one record and not its neighbours,
    // and the next record's resync scan starts from the previous record's
    // end, so a chance match would move the accepted table itself.
    if !require_tail {
        return Ok((gen_from_block(bus, reg, &v, true), end));
    }
    read_gen_reg_tail(&mut c, bus, reg, &v)
}

/// The unlimited generator bound, in per unit: the +-1e10 MVA sentinel the
/// aux writer states for an infinite limit, which Simulator stores as f32
/// 1e8 per unit on the 100 MVA base. A limit slot may hold exactly this
/// magnitude past the plausibility bound; the four case2869pegase machines
/// with infinite MVAr limits are the evidence (FORMAT.md).
const GEN_LIMIT_SENTINEL_PU: f64 = 1.0e8;

/// The eight consecutive f32 per unit values both generator record eras
/// share: MW setpoint, MVAr setpoint, MVRMax, MVRMin, GenVoltSet, GenMVABase,
/// MWMax, MWMin. The voltage setpoint and MVA base ranges anchor the layout;
/// a block that fails them is not a generator record.
fn read_gen_f32_block(c: &mut Cur) -> Probe<[f64; 8]> {
    let mut v = [0.0f64; 8];
    // Each slot checks as it reads, and the two anchor ranges right after
    // their slots, so a forged offset stops within a few reads instead of
    // always paying all eight; same predicates, same accept set.
    for (i, slot) in v.iter_mut().enumerate() {
        let x = c.f32()?;
        // The four limit slots (MVRMax, MVRMin, MWMax, MWMin) may also hold
        // exactly the unlimited sentinel; any other magnitude past the bound
        // is still not a generator record.
        // Exact by construction: 1e8 is an f32 value, widened without loss.
        let sentinel =
            matches!(i, 2 | 3 | 6 | 7) && x.abs().to_bits() == GEN_LIMIT_SENTINEL_PU.to_bits();
        if !x.is_finite() || (x.abs() >= 1.0e6 && !sentinel) {
            return Err("generator record does not match the validated layouts");
        }
        if (i == 4 && !(0.5..=1.6).contains(&x)) || (i == 5 && !(0.1..=1.0e5).contains(&x)) {
            return Err("generator record does not match the validated layouts");
        }
        *slot = x;
    }
    Ok(v)
}

/// The model's regulated bus for a record's terminal bus and its stored
/// regulated bus (`GenRegNum`): every generator record stores both, equal
/// unless the machine regulates a remote bus, and the model states only the
/// remote case (`None` regulates the terminal bus itself).
fn regulated_bus(terminal: usize, regulated: usize) -> Option<BusId> {
    (regulated != terminal).then_some(BusId(regulated))
}

/// A [`Generator`] from the shared f32 block (see [`read_gen_f32_block`]) on
/// terminal bus `bus` regulating bus `reg`.
fn gen_from_block(bus: usize, reg: usize, v: &[f64; 8], in_service: bool) -> Generator {
    Generator {
        bus: BusId(bus),
        energy_source: GeneratorEnergySource::default(),
        pg: v[0] * MVA_BASE,
        qg: v[1] * MVA_BASE,
        qmax: v[2] * MVA_BASE,
        qmin: v[3] * MVA_BASE,
        vg: v[4],
        mbase: v[5],
        pmax: v[6] * MVA_BASE,
        pmin: v[7] * MVA_BASE,
        in_service,
        cost: None,
        caps: Default::default(),
        voltage_regulation_on: true,
        regulating_terminal: None,
        regulated_bus: regulated_bus(bus, reg),
        active_power_control: None,
        uid: None,
    }
}

/// 2021 era generator record (header constant 483, the Texas7k export),
/// validated against all 731 machines of the same day aux: u32 terminal
/// bus, u32 regulated bus (every era stores it; on plants regulating a
/// remote bus the two differ, which is what made the record model misread
/// until the record start was re-fit to the terminal bus), a
/// fixed capacity ShortString[2] ID, a constant 0x01 byte, one undecoded
/// byte, then a presence byte whose bit 0 inserts an f32 and bit 1 one
/// byte, then the same eight f32 block as the older eras. One past the
/// block sit a zero byte and the status byte: bit 0 is the in service bit,
/// validated against the aux's 637 Closed and 94 Open machines (the
/// corpus's first out of service devices). The f32 after it reads as
/// GenRMPCT in the aux (100.0 on every record) and anchors the layout.
fn read_gen_reg_record(b: &[u8], at: usize, bus_ids: &BusIdSet) -> Probe<(Generator, usize)> {
    let mut c = Cur { b, pos: at };
    let bus = c.u32()? as usize;
    if !bus_ids.contains(bus) {
        return Err("record references an unknown bus");
    }
    let reg = c.u32()? as usize;
    if !bus_ids.contains(reg) {
        return Err("regulated bus is not a known bus");
    }
    let _id = c.short_string_2()?;
    if c.u8()? != 1 {
        return Err("generator record lead byte not 1");
    }
    let _ = c.u8()?; // varies per record (7 through 37 observed); undecoded
    // Presence byte: bit 0 inserts an f32, bit 1 one byte (both in the
    // 2021 export), bit 5 another f32 (the 2030 build); the eight f32
    // block follows whatever the bits insert.
    let pres = c.u8()?;
    if pres & !0x23 != 0 {
        return Err("generator presence byte not in the validated set");
    }
    if pres & 0x22 == 0x22 {
        // Bits 1 and 5 never co-occur in the corpus, so the order of their
        // inserted fields is unestablished; guessing it risks reading a
        // misaligned f32, so the combination rejects until a file shows it.
        return Err("generator presence bits 1 and 5 together are unobserved");
    }
    for bit in [0x01, 0x20] {
        if pres & bit != 0 {
            let v = c.f32()?;
            if !v.is_finite() || v.abs() > 1.0e6 {
                return Err("implausible presence gated generator value");
            }
        }
    }
    if pres & 2 != 0 {
        let _ = c.u8()?;
    }
    let v = read_gen_f32_block(&mut c)?;
    read_gen_reg_tail(&mut c, bus, reg, &v)
}

/// Regulated generator record without the presence byte (headers 483, 554,
/// and 577): terminal bus, regulated bus, fixed capacity ID, two zero bytes,
/// then the shared f32 block and the same status/RMPCT tail as
/// [`read_gen_reg_record`]. Simulator 24 writes it for every case PowerIO's
/// aux writer produced, whichever of those layouts it saves. The terminal
/// bus comes first, so a machine regulating a remote bus reads on its own
/// bus with the remote bus as its regulated bus (three remote regulators in
/// the case14 fixtures pin this).
fn read_gen_reg_simple_record(
    b: &[u8],
    at: usize,
    bus_ids: &BusIdSet,
) -> Probe<(Generator, usize)> {
    let mut c = Cur { b, pos: at };
    let bus = c.u32()? as usize;
    if !bus_ids.contains(bus) {
        return Err("record references an unknown bus");
    }
    let reg = c.u32()? as usize;
    if !bus_ids.contains(reg) {
        return Err("regulated bus is not a known bus");
    }
    let _id = c.short_string_2()?;
    if c.u8()? != 0 || c.u8()? != 0 {
        return Err("generator record separator bytes not zero");
    }
    let v = read_gen_f32_block(&mut c)?;
    read_gen_reg_tail(&mut c, bus, reg, &v)
}

/// Read the status and RMPCT tail shared by regulated generator records.
fn read_gen_reg_tail(
    c: &mut Cur<'_>,
    bus: usize,
    reg: usize,
    v: &[f64; 8],
) -> Probe<(Generator, usize)> {
    if c.u8()? != 0 {
        return Err("generator record separator byte not zero");
    }
    let status = c.u8()?;
    if status & !0x01 != 0x08 {
        return Err("generator status byte not in the validated set");
    }
    let rmpct = c.f32()?;
    if !rmpct.is_finite() || !(0.0..=1000.0).contains(&rmpct) {
        return Err("implausible remote regulation percentage");
    }
    Ok((gen_from_block(bus, reg, v, status & 1 == 1), c.pos))
}

/// Shunt record: the ID as a fixed capacity `string[2]`, then the nominal MW
/// (`SSNMW`) as an f32 per unit at +7 and the nominal MVAr (`SSNMVR`) at +24
/// from the record start. The MVAr slot is validated on all 199 shunts of
/// the three sibling cases; the MW slot against Simulator 24's own values on
/// every shunt of its saves of case2869pegase (46 with nonzero MW) in each
/// layout from header 305 to 577, and on the 202 shunts of the vendored and
/// fetched exports, all of which store zero there and state zero MW.
fn read_shunt(c: &mut Cur, bus: BusId, id: &[u8]) -> Probe<Shunt> {
    // The MW slot follows the ID's fixed two byte text area, so a longer ID
    // (never observed) would not be this record.
    if id.len() > 2 {
        return Err("shunt ID longer than its two character field");
    }
    let record_start = c.pos - (4 + 1) - id.len(); // u32 bus + the ID length byte
    let g_mw = f32_at(c.b, checked_offset(record_start, 7)?)? * MVA_BASE;
    if !g_mw.is_finite() || g_mw.abs() > 1.0e6 {
        return Err("implausible shunt MW");
    }
    let mut probe = Cur {
        b: c.b,
        pos: checked_offset(record_start, 24)?,
    };
    let b_mvar = probe.f32()? * MVA_BASE;
    if !b_mvar.is_finite() || b_mvar.abs() > 1.0e6 {
        return Err("implausible shunt MVAr");
    }
    c.pos = probe.pos;
    let mut extras = Extras::new();
    extras.insert(
        "ShuntID".into(),
        serde_json::Value::String(String::from_utf8_lossy(id).trim().to_string()),
    );
    Ok(Shunt {
        bus,
        g: g_mw,
        b: b_mvar,
        in_service: true,
        section_count: None,
        control: None,
        uid: None,
        extras,
    })
}

// ---- Branch table ------------------------------------------------------------

/// Whether a branch record flag word is one this reader decodes: base bits
/// `0x4C` plus any combination of bits 0, 1, 4, 5, and 7, a Delphi field
/// presence bitmask like the bus record's. Bit 0 set omits
/// the circuit ID string and its status byte (the PowerWorld default " 1"
/// applies), bit 1 set means two inline rating slots instead of three
/// (the Simulator 19 era writer inlines three), bit 4 marks a count
/// prefixed list in the record tail. Bit 7 is set on every 425/508 era
/// record; the 2021 era Texas7k exports clear it on most lines while
/// setting it on every transformer and a few dozen lines, with the head
/// layout through the kind byte identical either way (its field lives in
/// the undecoded tail). Admitting the bit 7 clear words doubles the flag
/// vocabulary; the measured cost on the 425 era corpus is a few
/// microseconds (benchmarks/RESULTS.md), and a mask keyed to the generator
/// layout was tried and rejected anyway, since the strict mask turns real
/// bit 7 clear records invisible to the table end check and a forged
/// short table can win.
/// Observed words: 0xEC/0xFC (2016), 0xEE/0xEF (2018 and v19), 0xFE/0xFF
/// (v19), 0x6C and 0xEC/0xED (Texas7k), 0xCE on the Australian series
/// capacitor records, and the same families with bits 10 or 14 set in the
/// Kundur save. Other combinations of the same bits are admitted by the bit
/// logic and guarded by the structural anchors in [`read_branch_head`].
fn known_branch_flags(flags: u16) -> bool {
    flags & !0x44B3 == 0x004C
}

/// Locate and walk the branch table after `from`: the first `(count, glue)`
/// candidate whose walk succeeds and after which no further branch record
/// follows (a forged count word inside the glue can parse a prefix of the
/// real table; the true count lands where no further record follows).
fn find_branch_table(
    b: &[u8],
    from: usize,
    bus_ids: &BusIdSet,
    bus_names: &HashMap<String, BusId>,
    runs: &RefCell<HashMap<usize, Run<(Branch, u16)>>>,
    count_can_include_trailer: bool,
    budget: &SearchBudget,
) -> Option<Vec<Branch>> {
    // The gap between the shunt table end and the branch count word can
    // exceed one resync window; two cover every observed file.
    let limit = from
        .saturating_add(RESYNC_WINDOW * 2)
        .min(b.len().saturating_sub(4));
    for at in from..limit {
        let count = u32::from_le_bytes(b[at..at + 4].try_into().unwrap()) as usize;
        if count == 0 || count > 10_000_000 {
            continue;
        }
        // The branch table glue is longer than the device tables'; scan a
        // window after the count for the first record.
        let Some(first) = (at.saturating_add(4)..at.saturating_add(64).min(b.len()))
            .take_while(|_| budget.tick())
            .find(|&p| read_branch_head(b, p, bus_ids, bus_names).is_ok())
        else {
            continue;
        };
        let counts = [
            Some(count),
            (count_can_include_trailer && count > 1).then_some(count - 1),
        ];
        for effective_count in counts.into_iter().flatten() {
            if !count_fits(b, at.saturating_add(4), effective_count, 24) {
                continue;
            }
            if let Some((branches, after)) =
                branch_run(b, runs, first, effective_count, bus_ids, bus_names, budget)
            {
                // The end check must step exactly like the run: a bit 4 tail on
                // the last record can hold more than one window of blob, and a
                // forged short count ending on such a record would otherwise
                // read as "no further record" and win.
                let last_bit4 = branches.last().is_some_and(|(_, flags)| flags & 0x10 != 0);
                let continues = (after..resync_end(b, after, last_bit4))
                    .take_while(|_| budget.tick())
                    .any(|p| read_branch_head(b, p, bus_ids, bus_names).is_ok());
                // A scan cut short by the budget cannot vouch that the table
                // ends here; reject rather than accept a possibly forged count.
                if budget.exhausted() {
                    return None;
                }
                if !continues {
                    return Some(branches.into_iter().map(|(br, _)| br).collect());
                }
            }
        }
    }
    None
}

/// The branch record run from `first`, extended to `count` records if the
/// bytes allow (see [`Run`]). The items keep their flag words: the scan
/// window for the next record depends on the preceding record's bit 4.
fn branch_run(
    b: &[u8],
    runs: &RefCell<HashMap<usize, Run<(Branch, u16)>>>,
    first: usize,
    count: usize,
    bus_ids: &BusIdSet,
    bus_names: &HashMap<String, BusId>,
    budget: &SearchBudget,
) -> Option<(Vec<(Branch, u16)>, usize)> {
    let mut map = runs.borrow_mut();
    let run = match map.entry(first) {
        Entry::Occupied(e) => e.into_mut(),
        // A failed head parse is not cached, as in the sibling run lookups.
        Entry::Vacant(e) => {
            let (br, end, flags) = read_branch_head(b, first, bus_ids, bus_names).ok()?;
            if !budget.retain(1) {
                return None;
            }
            e.insert(Run::start((br, flags), end))
        }
    };
    run.prefix(
        count,
        budget,
        |_| 1,
        |after, prev| {
            // The undecoded record tail separates this record from the next;
            // find the next head by bounded scan (see resync_end).
            (after..resync_end(b, after, prev.1 & 0x10 != 0))
                .take_while(|_| budget.tick())
                .find_map(|p| {
                    read_branch_head(b, p, bus_ids, bus_names)
                        .ok()
                        .map(|(br, end, flags)| ((br, flags), end))
                })
        },
    )
}

/// Branch record, validated field by field against the aux siblings of all
/// three cases (6,491 records). After the impedances: two or three inline
/// per unit rating slots (by flag bit 1), a constant u32 tag, eleven f32
/// slots (zero in every available case), one zero byte, then the kind byte
/// that separates lines from transformers (which carry their tap next). The
/// tag and the zero byte are structural anchors: an unobserved variant
/// shifts them and dies loudly instead of misreading.
#[allow(clippy::many_single_char_names)] // r, x, b are the domain names
fn read_branch_head(
    b: &[u8],
    at: usize,
    bus_ids: &BusIdSet,
    bus_names: &HashMap<String, BusId>,
) -> Probe<(Branch, usize, u16)> {
    read_step_up_transformer_head(b, at, bus_ids, bus_names)
        .or_else(|_| read_standard_branch_head(b, at, bus_ids))
}

#[allow(clippy::many_single_char_names)] // r, x, b are the domain names
fn read_standard_branch_head(
    b: &[u8],
    at: usize,
    bus_ids: &BusIdSet,
) -> Probe<(Branch, usize, u16)> {
    let mut c = Cur { b, pos: at };
    let from = branch_endpoint(&mut c)?;
    let to = branch_endpoint(&mut c)?;
    if !bus_ids.contains(from) || !bus_ids.contains(to) || from == to {
        return Err("branch references unknown buses");
    }
    let flags = c.u16()?;
    if !known_branch_flags(flags) {
        return Err("branch record flags not in the validated set");
    }
    let circuit = if flags & 1 == 0 {
        Some(c.short_string_2()?)
    } else {
        // Omitted circuit: PowerWorld's default, observed as " 1" in the
        // sibling aux.
        None
    };
    let r = c.f32()?;
    let x = c.f32()?;
    let b_chg = c.f32()?;
    for v in [r, x, b_chg] {
        if !v.is_finite() || v.abs() > 1.0e4 {
            return Err("implausible branch impedance");
        }
    }
    let _g = c.f32()?;
    let inline = if flags & 2 == 0 { 3 } else { 2 };
    let mut rates = [0.0f64; 3];
    for slot in rates.iter_mut().take(inline) {
        let v = c.f32()?;
        if !v.is_finite() || !(0.0..=1.0e6).contains(&v) {
            return Err("implausible branch rating");
        }
        *slot = v * MVA_BASE;
    }
    let tail_start = c.pos;
    let tag = c.u32()?;
    let (device, tap, shift) = match tag {
        12 => read_modern_branch_tail(&mut c)?,
        5 => read_legacy_branch_tail(&mut c, tail_start)?,
        _ => return Err("branch tail tag not in the validated set"),
    };
    let mut extras = Extras::new();
    // The padded default (" 1") restates what the aux writer's allocator hands
    // the first branch of a pair; keeping it made the two PowerWorld readers
    // disagree, and the pwb → aux leg reported the disagreement as a loss.
    // Only a circuit beyond the default is data (the aux reader's rule).
    if let Some(s) = circuit {
        // Trimmed: the 2-byte field pads for display, and the aux tokenizer
        // hands the same id back unpadded, so keeping the padding made the
        // pwb → aux leg diff on whitespace.
        let circuit = String::from_utf8_lossy(s).trim().to_string();
        if circuit != "1" {
            extras.insert(LINE_CIRCUIT.into(), serde_json::Value::String(circuit));
        }
    }
    // Line and Transformer restate what the tap already encodes (a pwb
    // transformer always reads a nonzero tap), and the aux writer re-derives
    // them; only an exotic device type would say more. Matches the aux
    // reader's retention rule so both PowerWorld readers agree.
    if !matches!(device, "Line" | "Transformer") {
        extras.insert(
            BRANCH_DEVICE_TYPE.into(),
            serde_json::Value::String(device.into()),
        );
    }
    let br = Branch {
        name: None,
        from: BusId(from),
        to: BusId(to),
        r,
        x,
        b: b_chg,
        charging: None,
        rate_a: crate::thermal_limit::from_zero_unlimited(rates[0])
            .map_err(|_| "invalid branch rating")?,
        rate_b: crate::thermal_limit::from_zero_unlimited(rates[1])
            .map_err(|_| "invalid branch rating")?,
        rate_c: crate::thermal_limit::from_zero_unlimited(rates[2])
            .map_err(|_| "invalid branch rating")?,
        rating_sets: Vec::new(),
        current_ratings: None,
        tap,
        shift,
        // The branch status byte is unlocated (the byte once assumed to be
        // it was the circuit ID's unused capacity byte); every available
        // record is Closed. See the module docs.
        in_service: true,
        angmin: -360.0,
        angmax: 360.0,
        control: None,
        solution: None,
        uid: None,
        route: None,
        extras,
    };
    Ok((br, c.pos, flags))
}

/// Read a signed branch endpoint. Some saves store a negative endpoint for
/// orientation metadata; the network bus id is the positive magnitude.
fn branch_endpoint(c: &mut Cur<'_>) -> Probe<usize> {
    let raw = i32::from_le_bytes(c.take(4)?.try_into().unwrap());
    raw.checked_abs()
        .and_then(|id| (id > 0).then_some(id as usize))
        .ok_or("invalid branch endpoint")
}

/// Probe the fixed-layout generator step-up transformer records found in the
/// Australian cases. They do not use the normal branch head, so this reader
/// keeps them behind a separate probe with several anchors: known high side
/// bus, 100 MVA nominal marker, plausible device X/MBASE fields, "STEP UP" in
/// the name, and a low side bus named `GEN <unit>`.
fn read_step_up_transformer_head(
    b: &[u8],
    at: usize,
    bus_ids: &BusIdSet,
    bus_names: &HashMap<String, BusId>,
) -> Probe<(Branch, usize, u16)> {
    if at < 8 {
        return Err("step up transformer anchor before record");
    }
    let from = u32_at(b, at)? as usize;
    if !bus_ids.contains(from) {
        return Err("step up transformer high side bus is unknown");
    }
    let nominal = f32_at(b, at - 8)?;
    if !nominal.is_finite() || (nominal - 100.0).abs() > 1e-3 {
        return Err("step up transformer nominal anchor missing");
    }
    let x_device = f32_at(b, checked_offset(at, 17)?)?;
    let mbase = f32_at(b, checked_offset(at, 197)?)?;
    if !x_device.is_finite()
        || !(0.0..=100.0).contains(&x_device)
        || !mbase.is_finite()
        || !(0.1..=1.0e5).contains(&mbase)
    {
        return Err("step up transformer impedance anchor missing");
    }
    let name_at = checked_offset(at, 356)?;
    let name = string_at(b, name_at, 64)?;
    let Some(gen_name) = name.split_whitespace().next() else {
        return Err("step up transformer name is empty");
    };
    if !name.to_ascii_uppercase().contains("STEP UP") {
        return Err("step up transformer name anchor missing");
    }
    let to = bus_names
        .get(&format!("GEN {}", gen_name.to_ascii_uppercase()))
        .copied()
        .ok_or("step up transformer low side bus is unknown")?;
    if to.0 == from {
        return Err("step up transformer has identical endpoints");
    }
    // The step-up record carries no circuit of its own; the old hardcoded
    // " 1" restated the aux allocator's default.
    let extras = Extras::new();
    let br = Branch {
        name: None,
        from: BusId(from),
        to,
        r: 0.0,
        x: x_device * mbase / MVA_BASE,
        b: 0.0,
        charging: None,
        rate_a: f64::INFINITY,
        rate_b: f64::INFINITY,
        rate_c: f64::INFINITY,
        rating_sets: Vec::new(),
        current_ratings: None,
        tap: 1.0,
        shift: 0.0,
        in_service: true,
        angmin: -360.0,
        angmax: 360.0,
        control: None,
        solution: None,
        uid: None,
        route: None,
        extras,
    };
    Ok((
        br,
        checked_offset(checked_offset(name_at, 4)?, name.len())?,
        0,
    ))
}

/// Read the modern branch tail after the common electrical head. The tail is
/// a rating block, separator byte, and kind marker; kind 1 is a line, kind 0
/// is a transformer followed by the tap and the phase shift (`LinePhase`,
/// degrees), both f32. Returns the device kind, tap, and shift.
///
/// The phase slot is validated against Simulator 24's own values on every
/// transformer of its saves of case2869pegase (505, 12 of them phase
/// shifting) in each layout from header 305 to 577, and on the 1504
/// transformers of the vendored and fetched exports, which store zero there
/// and state zero phase.
fn read_modern_branch_tail(c: &mut Cur<'_>) -> Probe<(&'static str, f64, f64)> {
    for _ in 0..11 {
        let v = c.f32()?;
        if !v.is_finite() || v.abs() > 1.0e6 {
            return Err("implausible branch rating block value");
        }
    }
    if c.u8()? != 0 {
        return Err("branch record separator byte not zero");
    }
    match c.u8()? {
        0x01 => Ok(("Line", 0.0, 0.0)),
        0x00 => {
            let tap = c.f32()?;
            if !tap.is_finite() || !(0.2..=5.0).contains(&tap) {
                return Err("implausible transformer tap");
            }
            let shift = c.f32()?;
            if !shift.is_finite() || shift.abs() > 360.0 {
                return Err("implausible transformer phase shift");
            }
            Ok(("Transformer", tap, shift))
        }
        _ => Err("branch kind marker not in the validated set"),
    }
}

/// Read the older short branch tail. These saves do not carry the modern kind
/// marker, so transformer detection uses the validated zero marker block plus
/// a plausible non-unit tap at the observed tail offset. The phase shift is
/// not located in this tail and reads as zero.
fn read_legacy_branch_tail(c: &mut Cur<'_>, tail_start: usize) -> Probe<(&'static str, f64, f64)> {
    for _ in 0..4 {
        if c.u32()? != 0 {
            return Err("legacy branch tail marker is not zero filled");
        }
    }
    let tap = tail_start
        .checked_add(22)
        .and_then(|at| slice_at(c.b, at, 4))
        .and_then(|s| <[u8; 4]>::try_from(s).ok())
        .map_or(0.0, |raw| f64::from(f32::from_le_bytes(raw)));
    if tap.is_finite() && (0.2..=5.0).contains(&tap) && (tap - 1.0).abs() > 1e-6 {
        Ok(("Transformer", tap, 0.0))
    } else {
        Ok(("Line", 0.0, 0.0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One older era generator record as Simulator writes it: the terminal
    /// bus, the regulated bus, a two character ID, two zero bytes, then the
    /// eight f32 block at +13. `tail` appends the validated status tail,
    /// whose status byte the caller chooses.
    fn gen_record(terminal: u32, regulated: u32, tail: Option<u8>) -> Vec<u8> {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&terminal.to_le_bytes());
        bytes.extend_from_slice(&regulated.to_le_bytes());
        bytes.push(2);
        bytes.extend_from_slice(b"G1");
        bytes.extend_from_slice(&[0, 0]);
        for value in [10.0f32, 0.0, 50.0, -50.0, 1.0, 100.0, 80.0, 0.0] {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        if let Some(status) = tail {
            bytes.push(0);
            bytes.push(status);
            bytes.extend_from_slice(&50.0f32.to_le_bytes());
        }
        bytes.extend_from_slice(&[0xff; 8]);
        bytes
    }

    /// The tail is the writer's property, so it is decided for the whole
    /// table by which reader walks it. The plain reader ends every record at
    /// the f32 block whatever follows, which keeps the next record's resync
    /// scan starting from the same place; the tailed reader refuses a record
    /// without the tail, so a table it accepts carries the status on every
    /// machine.
    #[test]
    fn the_generator_status_tail_is_a_table_decision_not_a_per_record_probe() {
        let ids = BusIdSet::Bitmap(vec![0b10]);
        let block_end = 13 + 32;

        let plain = gen_record(1, 1, None);
        let tailed = gen_record(1, 1, Some(0x09));

        for bytes in [&plain, &tailed] {
            let (machine, end) = read_gen_record_plain(bytes, 0, &ids).unwrap();
            assert_eq!(end, block_end, "the plain reader consumes no tail");
            assert!(machine.in_service, "an unlocated status reads as closed");
        }

        assert!(
            read_gen_record_tailed(&plain, 0, &ids).is_err(),
            "the tailed reader refuses a record that carries no tail"
        );
        let (machine, end) = read_gen_record_tailed(&tailed, 0, &ids).unwrap();
        assert_eq!(end, block_end + 6, "the tailed reader consumes the tail");
        assert!(machine.in_service, "status bit 0 set is a closed machine");

        let open = gen_record(1, 1, Some(0x08));
        let (machine, _) = read_gen_record_tailed(&open, 0, &ids).unwrap();
        assert!(!machine.in_service, "status bit 0 clear is an open machine");
    }

    /// The 2021 era regulated record with the presence byte: the
    /// [`gen_record`] head, the constant 0x01 lead byte, one undecoded byte,
    /// and a presence byte with no bit set, then the f32 block and the
    /// status tail.
    fn gen_presence_record(terminal: u32, regulated: u32) -> Vec<u8> {
        let mut bytes = gen_record(terminal, regulated, Some(0x09));
        // Replace the two zero bytes after the ID with lead, undecoded, and
        // presence bytes.
        bytes.splice(11..13, [1, 7, 0]);
        bytes
    }

    /// Every generator record era starts with the terminal bus and then the
    /// regulated bus, so every record reader puts a machine regulating a
    /// remote bus on its own bus and states the remote bus as its regulated
    /// bus; a machine regulating its own bus states none. The regulated bus
    /// must be a known bus like the terminal one.
    #[test]
    fn a_remote_regulator_reads_on_its_terminal_bus_with_its_regulated_bus() {
        let ids = BusIdSet::Bitmap(vec![0b110]);
        let readers: [(&str, MakeRecord, ReadGen); 5] = [
            (
                "plain",
                |t, r| gen_record(t, r, None),
                read_gen_record_plain,
            ),
            (
                "plain over a tail",
                |t, r| gen_record(t, r, Some(0x09)),
                read_gen_record_plain,
            ),
            (
                "tailed",
                |t, r| gen_record(t, r, Some(0x09)),
                read_gen_record_tailed,
            ),
            (
                "regulated without presence byte",
                |t, r| gen_record(t, r, Some(0x09)),
                read_gen_reg_simple_record,
            ),
            (
                "regulated with presence byte",
                gen_presence_record,
                read_gen_reg_record,
            ),
        ];
        for (name, record, read) in readers {
            for (terminal, regulated, expect) in [
                (1, 2, Some(BusId(2))),
                (2, 1, Some(BusId(1))),
                (1, 1, None),
                (2, 2, None),
            ] {
                let (machine, _) = read(&record(terminal, regulated), 0, &ids)
                    .unwrap_or_else(|e| panic!("{name}, {terminal} regulating {regulated}: {e}"));
                assert_eq!(
                    (machine.bus, machine.regulated_bus),
                    (BusId(terminal as usize), expect),
                    "{name}, {terminal} regulating {regulated}"
                );
            }
            for (terminal, regulated) in [(1, 3), (3, 1)] {
                assert!(
                    read(&record(terminal, regulated), 0, &ids).is_err(),
                    "{name}, {terminal} regulating {regulated}: bus 3 is not in the table"
                );
            }
        }
        let (_, end) = read_gen_record_plain(&gen_record(1, 2, None), 0, &ids).unwrap();
        assert_eq!(end, 13 + 32, "the plain record ends at the f32 block");
    }

    /// A generator record builder from (terminal bus, regulated bus).
    type MakeRecord = fn(u32, u32) -> Vec<u8>;
    type ReadGen = fn(&[u8], usize, &BusIdSet) -> Probe<(Generator, usize)>;

    /// A limit slot may hold exactly the unlimited sentinel (the infinite
    /// MVAr limits of case2869pegase, as Simulator 24 saves them); any other
    /// magnitude past the plausibility bound, and the sentinel in a setpoint
    /// slot, still refuse the record.
    #[test]
    fn generator_limit_slots_admit_only_the_exact_unlimited_sentinel() {
        let base = [10.0f32, 0.0, 50.0, -50.0, 1.0, 100.0, 80.0, 0.0];
        let read = |values: [f32; 8]| {
            let bytes: Vec<u8> = values.iter().flat_map(|v| v.to_le_bytes()).collect();
            read_gen_f32_block(&mut Cur { b: &bytes, pos: 0 })
        };
        for slot in [2, 3, 6, 7] {
            for sentinel in [1.0e8f32, -1.0e8] {
                let mut values = base;
                values[slot] = sentinel;
                assert_eq!(
                    read(values).unwrap()[slot],
                    f64::from(sentinel),
                    "slot {slot}"
                );
            }
            let mut values = base;
            values[slot] = 1.0e7;
            assert!(read(values).is_err(), "slot {slot} past the bound");
        }
        for slot in [0, 1] {
            let mut values = base;
            values[slot] = 1.0e8;
            assert!(read(values).is_err(), "setpoint slot {slot}");
        }
    }

    #[test]
    fn the_retention_ceiling_kills_runs_and_reports_exhaustion() {
        // Charge the whole retention ceiling, then ask a run to extend: the
        // run dies without retaining the record and the parse boundary's
        // exhaustion check reads true, which turns into the coded refusal.
        let budget = SearchBudget::new();
        // One large charge spends the ceiling in a single step.
        assert!(!budget.retain(RETAINED_RUN_BUDGET + 1));
        assert!(budget.retention_exhausted());

        let mut run = Run::start((), 4);
        let extended = run.prefix(3, &budget, |()| 1, |after, ()| Some(((), after + 1)));
        assert!(extended.is_none(), "the exhausted budget must stop the run");
        assert!(run.dead);
        assert_eq!(run.items.len(), 1, "nothing was retained past the ceiling");
    }

    fn empty_network(name: &str) -> BalancedNetwork {
        BalancedNetwork::from_tables(BalancedNetworkTables {
            name: name.to_string(),
            base_mva: MVA_BASE,
            base_frequency: crate::network::DEFAULT_BASE_FREQUENCY,
            geo: None,
            case_metadata: crate::network::CaseMetadata::default(),
            ac_dc_equivalent: None,
            detailed_connectivity: None,
            generated_uids: std::sync::Arc::default(),
            buses: Vec::new().into(),
            loads: Vec::new().into(),
            shunts: Vec::new().into(),
            static_var_compensators: Vec::new().into(),
            branches: Vec::new().into(),
            switches: Vec::new().into(),
            generators: Vec::new().into(),
            storage: Vec::new().into(),
            hvdc: Vec::new().into(),
            transformers_3w: Vec::new().into(),
            areas: Vec::new().into(),
            solver: None,
            source_format: SourceFormat::PowerWorldBinary,
        })
    }

    #[test]
    fn best_chain_prefers_valid_chain_over_higher_scoring_error() {
        let mut best = None;
        keep_best_chain(
            &mut best,
            100,
            GenStatus::Unlocated,
            Err(unsupported_vintage("bad candidate")),
        );
        keep_best_chain(
            &mut best,
            1,
            GenStatus::Unlocated,
            Ok(empty_network("valid")),
        );

        let (_, _, net) = best.unwrap();
        assert!(net.is_ok());
    }

    #[test]
    fn alternate_load_record_reads_late_p_and_q() {
        let mut bytes = vec![0u8; 41];
        bytes[6] = 0;
        bytes[25..29].copy_from_slice(&1.0f32.to_le_bytes());
        bytes[29..33].copy_from_slice(&0.0f32.to_le_bytes());
        bytes[33..37].copy_from_slice(&0.5f32.to_le_bytes());
        bytes[37..41].copy_from_slice(&0.25f32.to_le_bytes());

        let mut c = Cur { b: &bytes, pos: 6 };
        let load = read_load(&mut c, BusId(1), b"1").unwrap();

        assert!((load.p - 50.0).abs() < 1e-9);
        assert!((load.q - 25.0).abs() < 1e-9);
        assert_eq!(c.pos, 41);
    }

    /// One shunt record as Simulator 24 writes it: bus, a one character
    /// `string[2]` ID with its unused capacity byte, the nominal MW at +7,
    /// then zeros up to the nominal MVAr at +24.
    fn shunt_record(id: &[u8], g_pu: f32, b_pu: f32) -> Vec<u8> {
        let mut bytes = 9u32.to_le_bytes().to_vec();
        bytes.push(u8::try_from(id.len()).unwrap());
        bytes.extend_from_slice(id);
        bytes.resize(7, b'1');
        bytes.extend_from_slice(&g_pu.to_le_bytes());
        bytes.resize(24, 0);
        bytes.extend_from_slice(&b_pu.to_le_bytes());
        bytes.extend_from_slice(&[0xff; 8]);
        bytes
    }

    #[test]
    fn shunt_record_reads_nominal_mw_and_mvar() {
        let ids = BusIdSet::Bitmap(vec![1 << 9]);
        for id in [&b"1"[..], b"12"] {
            let (shunt, end) = read_shunt_record(&shunt_record(id, 0.125, 0.19), 0, &ids).unwrap();
            assert_eq!(shunt.g, 12.5, "f32 0.125 is exact");
            assert!((shunt.b - 19.0).abs() < 1e-5);
            assert_eq!(end, 28);
        }
        assert!(read_shunt_record(&shunt_record(b"1", f32::NAN, 0.19), 0, &ids).is_err());
        assert!(read_shunt_record(&shunt_record(b"1", 1.0e5, 0.19), 0, &ids).is_err());
        // A longer ID would overlap the MW slot: not this record.
        let mut long = 9u32.to_le_bytes().to_vec();
        long.push(3);
        long.extend_from_slice(b"123");
        long.resize(24, 0);
        long.extend_from_slice(&0.19f32.to_le_bytes());
        long.extend_from_slice(&[0xff; 8]);
        assert_eq!(
            read_shunt_record(&long, 0, &ids).err(),
            Some("shunt ID longer than its two character field")
        );
    }

    /// The modern branch tail from the rating block on: eleven f32 slots,
    /// the zero separator, the kind byte, then for a transformer the tap and
    /// the phase shift in degrees.
    fn branch_tail(kind: u8, tap: f32, shift: f32) -> Vec<u8> {
        let mut bytes = vec![0; 44];
        bytes.extend_from_slice(&[0, kind]);
        if kind == 0 {
            bytes.extend_from_slice(&tap.to_le_bytes());
            bytes.extend_from_slice(&shift.to_le_bytes());
        }
        bytes
    }

    #[test]
    fn transformer_tail_reads_the_phase_shift_after_the_tap() {
        let bytes = branch_tail(0, 0.932, -3.5);
        let mut c = Cur { b: &bytes, pos: 0 };
        let (kind, tap, shift) = read_modern_branch_tail(&mut c).unwrap();
        assert_eq!(kind, "Transformer");
        assert_eq!(tap, f64::from(0.932f32));
        assert_eq!(shift, -3.5);
        assert_eq!(c.pos, bytes.len());

        let bytes = branch_tail(1, 0.0, 0.0);
        let mut c = Cur { b: &bytes, pos: 0 };
        assert_eq!(read_modern_branch_tail(&mut c).unwrap(), ("Line", 0.0, 0.0));
        assert_eq!(c.pos, bytes.len());

        for shift in [f32::NAN, f32::INFINITY, 361.0, -361.0] {
            let bytes = branch_tail(0, 1.0, shift);
            let mut c = Cur { b: &bytes, pos: 0 };
            assert!(read_modern_branch_tail(&mut c).is_err(), "shift {shift}");
        }
        // A transformer whose record stops after the tap is truncated.
        let bytes = branch_tail(0, 1.0, 0.0);
        let mut c = Cur {
            b: &bytes[..bytes.len() - 4],
            pos: 0,
        };
        assert!(read_modern_branch_tail(&mut c).is_err());
    }
}

#[cfg(test)]
mod bus_voltage_limit_tests {
    use super::*;

    const LOWS: [f32; 4] = [0.91, 0.92, 0.93, 0.94];
    const HIGHS: [f32; 4] = [1.01, 1.02, 1.03, 1.04];

    /// A bus record tail as Simulator 24 writes it in the bit 5 clear family,
    /// after a 32 byte stand-in head whose header word is `version`.
    fn tail(version: u64, flags: u32, bus_shunt: bool, lists: bool) -> Vec<u8> {
        let mut b = vec![0; 32];
        b[8..16].copy_from_slice(&version.to_le_bytes());
        if bus_shunt {
            b.push(0);
            b.extend(0.025f32.to_le_bytes());
            b.extend(0.1f32.to_le_bytes());
        } else {
            b.push(1);
        }
        b.extend(0f32.to_le_bytes());
        b.push(5);
        b.extend(1f32.to_le_bytes());
        b.push(0);
        if version >= 483 {
            b.push(0);
        }
        b.extend([1, 0]);
        if flags & 0x10 != 0 {
            b.push(0);
            b.extend(2u32.to_le_bytes());
            b.extend([3, 0xfa, 0, 0, 0, 2, 0, 0, 0]);
            b.extend([3, 0x4a, 8, 0, 0, 11, 0, 0, 0]);
        }
        b.extend([0x40, 0, u8::from(lists)]);
        if lists {
            for list in [LOWS, HIGHS] {
                b.push(4);
                for v in list {
                    b.extend(v.to_le_bytes());
                }
            }
        } else {
            b.extend([0, 0]);
        }
        b.extend([0; 5]);
        b.extend([0x10, 0x2c]);
        b
    }

    /// The offset of the `BusVoltLim` byte in a [`tail`] record: before the
    /// two counts and the lists, the five zero bytes, and two trailing bytes.
    fn flag_at(b: &[u8], lists: bool) -> usize {
        b.len() - 7 - 1 - if lists { 2 + 32 } else { 2 }
    }

    #[test]
    fn limit_lists_give_set_a_in_every_validated_layout() {
        for version in [338, 368, 425, 483, 508, 537, 554, 577] {
            for flags in [0x06, 0x07, 0x16, 0x17] {
                for bus_shunt in [false, true] {
                    let b = tail(version, flags, bus_shunt, true);
                    assert_eq!(
                        bus_tail_voltage_limits(&b, 32, flags),
                        Some((f64::from(LOWS[0]), f64::from(HIGHS[0]))),
                        "{version} {flags:#x} {bus_shunt}"
                    );
                    // BusVoltLim NO keeps the lists, and set A is read anyway.
                    let mut no = b.clone();
                    no[flag_at(&b, true)] = 0;
                    assert!(bus_tail_voltage_limits(&no, 32, flags).is_some());
                    for length in 32..b.len() - 2 {
                        assert!(bus_tail_voltage_limits(&b[..length], 32, flags).is_none());
                    }
                    let empty = tail(version, flags, bus_shunt, false);
                    assert!(bus_tail_voltage_limits(&empty, 32, flags).is_none());
                }
            }
        }
    }

    #[test]
    fn unvalidated_families_and_layouts_keep_the_defaults() {
        // Bits 5, 6, 8, 12, and 13 insert tail fields before the lists.
        for flags in [0x26, 0x27, 0x66, 0x106, 0x3002, 0x3163] {
            assert!(bus_tail_voltage_limits(&tail(577, flags, false, true), 32, flags).is_none());
        }
        // Header constants without a save carrying lists.
        for version in [305, 550, 551] {
            assert!(bus_tail_voltage_limits(&tail(version, 6, false, true), 32, 6).is_none());
        }
        // A 425 tail read as a 483+ one (and the reverse) misses its anchors.
        let mut b = tail(425, 6, false, true);
        b[8..16].copy_from_slice(&577u64.to_le_bytes());
        assert!(bus_tail_voltage_limits(&b, 32, 6).is_none());
        let mut b = tail(577, 6, false, true);
        b[8..16].copy_from_slice(&425u64.to_le_bytes());
        assert!(bus_tail_voltage_limits(&b, 32, 6).is_none());
    }

    #[test]
    fn absent_bus_shunt_never_uses_the_next_field_as_conductance() {
        let mut b = tail(577, 6, false, true);
        b[33..37].copy_from_slice(&0.75f32.to_le_bytes());
        assert!(bus_tail_shunt(&b, 32, BusId(1)).is_none());
        assert!(bus_tail_voltage_limits(&b, 32, 6).is_some());

        let mut present = tail(577, 6, true, true);
        assert!(bus_tail_shunt(&present, 32, BusId(1)).is_some());
        present[33..37].copy_from_slice(&f32::NAN.to_le_bytes());
        assert!(bus_tail_shunt(&present, 32, BusId(1)).is_none());
    }

    #[test]
    fn malformed_limit_lists_keep_the_defaults() {
        let good = tail(577, 6, false, true);
        let flag = flag_at(&good, true);
        let corrupt = |at: usize, value: u8| {
            let mut b = good.clone();
            b[at] = value;
            bus_tail_voltage_limits(&b, 32, 6)
        };
        assert!(corrupt(flag, 2).is_none(), "BusVoltLim byte");
        assert!(corrupt(flag + 1, 3).is_none(), "low count");
        assert!(corrupt(flag + 18, 3).is_none(), "high count");
        assert!(corrupt(flag + 35, 1).is_none(), "trailing zero bytes");
        assert!(corrupt(flag - 2, 0x43).is_none(), "marker");
        let mut b = good.clone();
        b[flag + 2..flag + 6].copy_from_slice(&f32::NAN.to_le_bytes());
        assert!(bus_tail_voltage_limits(&b, 32, 6).is_none());
        let mut b = good.clone();
        b[flag + 19..flag + 23].copy_from_slice(&11f32.to_le_bytes());
        assert!(bus_tail_voltage_limits(&b, 32, 6).is_none());
    }
}

#[cfg(test)]
mod probe_budget_tests {
    use super::*;

    fn activsg200() -> Vec<u8> {
        std::fs::read(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../tests/data/powerworld/ACTIVSg200.pwb"
        ))
        .unwrap()
    }

    fn probes_for(bytes: &[u8]) -> u64 {
        let _ = parse_pwb(bytes, None);
        probe_report::LAST_PROBES.with(std::cell::Cell::get)
    }

    /// #338: the recorded worst truncation offset stays under half the
    /// budget. One point, fast enough for every run; the full sweep below is
    /// the measurement harness.
    #[test]
    fn recorded_worst_truncation_keeps_its_headroom() {
        let full = activsg200();
        let cut = 122_880.min(full.len());
        let probes = probes_for(&full[..cut]);
        assert!(
            probes <= SEARCH_PROBE_BUDGET / 2,
            "recorded worst offset now spends {probes}"
        );
    }

    /// #338 measurement harness: the worst probe spend across the vendored
    /// file and a systematic truncation sweep, printed with its offset.
    /// `cargo test -p powerio-tx --release --lib truncation_probe -- --ignored --nocapture`
    #[test]
    #[ignore = "minutes-long sweep; run for a re-baseline measurement"]
    fn truncation_probe_spend_stays_within_headroom() {
        let full = activsg200();
        let mut worst = (probes_for(&full), full.len());
        // Every 4 KiB, plus a fine sweep over the first 64 KiB where the
        // recorded historical worst case lives.
        let coarse = (0..full.len()).step_by(4096);
        let fine = (0..full.len().min(65536)).step_by(512);
        for cut in coarse.chain(fine) {
            let probes = probes_for(&full[..cut]);
            if probes > worst.0 {
                worst = (probes, cut);
            }
        }
        println!(
            "worst probe spend: {} at {} bytes (budget {SEARCH_PROBE_BUDGET})",
            worst.0, worst.1
        );
        // Measured 2026-08: 43,259,735 probes at 122,880 bytes. The budget
        // holds about 3x that; this guards the 2x line so a search change
        // that erodes the headroom is caught with the number in hand.
        assert!(
            worst.0 <= SEARCH_PROBE_BUDGET / 2,
            "worst truncation spend {} at {} bytes leaves under 2x headroom",
            worst.0,
            worst.1
        );
    }
}

#[cfg(test)]
mod bus_location_tests {
    use super::*;
    fn record(version: u64, flags: u32, shunt: bool, lat: f64, lon: f64) -> Vec<u8> {
        let mut b = vec![0; 32];
        b[8..16].copy_from_slice(&version.to_le_bytes());
        b.push(u8::from(!shunt));
        if shunt {
            b.extend([0; 8]);
        }
        b.extend(0f32.to_le_bytes());
        b.extend(3u32.to_le_bytes());
        b.push(5);
        b.extend(1f32.to_le_bytes());
        b.push(0);
        if version == 537 {
            b.push(0);
        }
        b.push(1);
        b.extend(
            if flags & 0x20 != 0 {
                0x4300u16
            } else {
                0x4000u16
            }
            .to_le_bytes(),
        );
        b.extend(vec![
            0;
            4 + if flags & 0x20 != 0 { 12 } else { 0 }
                + if flags & 0x40 != 0 { 4 } else { 0 }
                + if flags & 0x100 != 0 { 4 } else { 0 }
        ]);
        b.extend(lat.to_le_bytes());
        b.extend(lon.to_le_bytes());
        b
    }
    #[test]
    fn coordinates_follow_flags_and_optional_shunts() {
        for version in [425, 537] {
            for flags in [0x3002, 0x3022, 0x3062, 0x3163] {
                for shunt in [false, true] {
                    let b = record(version, flags, shunt, -33.5, 151.2);
                    let point = bus_tail_location(&b, 32, flags).unwrap();
                    assert_eq!((point.x, point.y), (151.2, -33.5));
                    for length in 32..b.len() {
                        assert!(bus_tail_location(&b[..length], 32, flags).is_none());
                    }
                }
            }
        }
    }
    #[test]
    fn invalid_or_unrecognized_location_records_remain_unavailable() {
        for (lat, lon) in [
            (91.0, 0.0),
            (0.0, 181.0),
            (f64::NAN, 0.0),
            (0.0, f64::INFINITY),
        ] {
            assert!(bus_tail_location(&record(425, 0x3163, false, lat, lon), 32, 0x3163).is_none());
        }
        let mut b = record(425, 0x3163, false, 0.0, 0.0);
        assert!(bus_tail_location(&b, 32, 0x163).is_none());
        assert_eq!(
            bus_tail_location(&b, 32, 0x3163).unwrap().x.to_bits(),
            0.0_f64.to_bits()
        );
        b[8..16].copy_from_slice(&554u64.to_le_bytes());
        assert!(bus_tail_location(&b, 32, 0x3163).is_none());
    }
}
