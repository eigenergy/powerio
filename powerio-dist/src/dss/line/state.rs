use std::f64::consts::TAU;

use crate::dss::geometry::{EarthModel, cache::Context, definition::Definition, direct::Binding};
use crate::dss::{line_history::Snapshot, linecode, raw::RawDss, raw::RawProp};
use linecode::LineMatrices;

#[derive(Clone, Debug)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "independent native enable, switch, invalidation and explicit-property flags"
)]
pub(in crate::dss) struct State {
    pub n: usize,
    pub frequency: f64,
    pub bus: [String; 2],
    pub enabled: bool,
    pub closed: [Vec<bool>; 2],
    pub is_switch: bool,
    pub normamps: f64,
    pub emergamps: f64,
    pub length: f64,
    pub units: usize,
    sequence: SequenceState,
    matrices: LineMatrices,
    units_convert: f64,
    code_units: Option<usize>,
    // The LineCode prefix last fetched. Native Line keeps no live reference;
    // this only names the definition its fetched fields came from.
    code: Option<Snapshot>,
    // A LineCode fetch enables sharing; MakeLike, base-frequency and rho
    // edits disable it until another fetch. They may change fields without
    // invalidating `cached`, so matching fields alone do not prove that the
    // effective primitive still follows the fetched code.
    can_share: bool,
    rg: f64,
    xg: f64,
    rho: f64,
    kxg: f64,
    dirty: bool,
    cached: Option<(f64, LineMatrices)>,
    pub(in crate::dss) geometry: Option<usize>,
    pub(in crate::dss) spacing: Option<Binding>,
    ratings_specified: bool,
    // True only when emergamps comes from an explicit rating or a rated
    // LineCode/geometry conductor, never from the Line constructor default.
    pub(in crate::dss) emergamps_available: bool,
    geometry_frequency: Option<f64>,
    // Native Zinv survives MakeLike and LineCode assignment while geometry
    // remains bound; those operations copy Z/Yc without copying Zinv.
    geometry_impedance: Option<LineMatrices>,
    pub earth_model: EarthModel,
    rho_specified: bool,
}

#[derive(Clone, Debug)]
struct SequenceState {
    values: [f64; 6],
    model: bool,
    changed: bool,
    cap_specified: bool,
}

impl State {
    pub fn new(frequency: f64, name: &str) -> Self {
        let code = linecode::State::new(frequency);
        let mut state = Self {
            n: 3,
            frequency,
            bus: [format!("{name}_1"), format!("{name}_2")],
            enabled: true,
            closed: [vec![true; 3], vec![true; 3]],
            is_switch: false,
            normamps: 400.0,
            emergamps: 600.0,
            length: 1.0,
            units: 0,
            sequence: SequenceState {
                values: code.seq,
                model: true,
                changed: false,
                cap_specified: false,
            },
            matrices: LineMatrices {
                r: code.r,
                x: code.x,
                b: code.b,
            },
            units_convert: 1.0,
            code_units: None,
            code: None,
            can_share: false,
            rg: code.rg,
            xg: code.xg,
            rho: code.rho,
            kxg: 0.0,
            dirty: true,
            cached: None,
            geometry: None,
            spacing: None,
            ratings_specified: false,
            emergamps_available: false,
            geometry_frequency: None,
            geometry_impedance: None,
            earth_model: EarthModel::Deri,
            rho_specified: false,
        };
        state.update_kxg();
        state.recalc();
        state
    }

    fn resize_terminals(&mut self, n: usize) {
        if self.n != n {
            self.closed = [vec![true; n], vec![true; n]];
        }
        self.n = n;
    }

    pub fn set_closed(
        &mut self,
        terminal: usize,
        conductor: usize,
        closed: bool,
    ) -> Result<(), String> {
        let end = self
            .closed
            .get_mut(terminal.wrapping_sub(1))
            .ok_or("invalid Line terminal")?;
        if conductor > self.n {
            return Err("Line terminal command conductor exceeds its current count".into());
        }
        if conductor == 0 {
            end.fill(closed);
        } else {
            end[conductor - 1] = closed;
        }
        self.dirty = true;
        Ok(())
    }

    fn earth_return(&self) -> linecode::EarthReturn {
        linecode::EarthReturn {
            rg: self.rg,
            xg: self.xg,
            kxg: self.kxg,
        }
    }

    fn update_kxg(&mut self) {
        self.kxg = linecode::calc_earth_return_kxg(self.xg, self.rho, self.frequency);
    }

    fn recalc(&mut self) {
        if self.n == 1 {
            self.sequence.values[2] = self.sequence.values[0];
            self.sequence.values[3] = self.sequence.values[1];
            self.sequence.values[5] = self.sequence.values[4];
        }
        let sequence = |positive: f64, zero: f64| {
            // OpenDSS Line.RecalcElementData divides by three
            // (`Zs := (Ztemp + Cmplx(R0, X0)) / 3`); only LineCode
            // multiplies by its rounded `OneThird`.
            crate::sequence::calc_phase_from_sequence(
                self.n,
                positive,
                zero,
                crate::sequence::SequenceThird::Divide,
            )
        };
        self.matrices = LineMatrices {
            r: sequence(self.sequence.values[0], self.sequence.values[2]),
            x: sequence(self.sequence.values[1], self.sequence.values[3]),
            b: sequence(
                TAU * self.frequency * self.sequence.values[4],
                TAU * self.frequency * self.sequence.values[5],
            ),
        };
        self.sequence.changed = false;
    }

    pub fn fetch_code(&mut self, point: Snapshot, code: &linecode::State) {
        self.kill_geometry();
        self.kill_spacing();
        self.code = Some(point);
        self.can_share = true;
        self.frequency = code.frequency;
        self.rg = code.rg;
        self.xg = code.xg;
        self.rho = code.rho;
        self.update_kxg();
        self.code_units = Some(code.units);
        self.units_convert = conversion(code.units, self.units);
        self.normamps = code.normamps;
        self.emergamps = code.emergamps;
        self.emergamps_available = code.emergamps_available;
        self.resize_terminals(code.n);
        self.sequence.model = code.sequence;
        if code.sequence {
            self.sequence.values = code.seq;
            self.recalc();
        } else {
            self.matrices = LineMatrices {
                r: code.r.clone(),
                x: code.x.clone(),
                b: code.b.clone(),
            };
        }
        self.dirty = true;
    }

    /// A Line that has fetched `code` and nothing else: the reference
    /// [`Self::fetched_meters`] compares a resolved Line against.
    pub fn fetched(point: Snapshot, code: &linecode::State) -> Self {
        let mut state = Self::new(code.frequency, "");
        state.fetch_code(point, code);
        state
    }

    /// The LineCode prefix this Line last fetched.
    pub fn code(&self) -> Option<Snapshot> {
        self.code
    }

    /// Meters per declared length unit when this Line's primitive still
    /// follows from exactly the fields `reference` fetched from the same
    /// LineCode, so their per-meter matrices coincide. `None` when a later
    /// setter, copy, geometry or spacing changed one of those fields, or
    /// when neither the LineCode nor the Line declares a length unit.
    pub fn fetched_meters(&self, reference: &Self) -> Option<f64> {
        fn same(a: &[Vec<f64>], b: &[Vec<f64>]) -> bool {
            a.len() == b.len()
                && a.iter().zip(b).all(|(a, b)| {
                    a.len() == b.len() && a.iter().zip(b).all(|(a, b)| a.to_bits() == b.to_bits())
                })
        }
        let scalars = |s: &Self| [s.frequency, s.rg, s.xg, s.kxg].map(f64::to_bits);
        if self.code.is_none()
            || !self.can_share
            || self.code != reference.code
            || self.code_units != reference.code_units
            || self.geometry.is_some()
            || self.spacing.is_some()
            || self.sequence.changed
            || self.n != reference.n
            || scalars(self) != scalars(reference)
            || !same(&self.matrices.r, &reference.matrices.r)
            || !same(&self.matrices.x, &reference.matrices.x)
            || !same(&self.matrices.b, &reference.matrices.b)
        {
            return None;
        }
        // While a fetched unit is kept, units_convert is conversion(code,
        // line), so length / units_convert / physical_length() reduces to
        // one over the meters in the LineCode's unit, else the Line's.
        let units = match self.code_units? {
            0 => self.units,
            code => code,
        };
        (units != 0).then(|| conversion(units, 4))
    }

    /// Series impedance and shunt susceptance per meter at `frequency`:
    /// [`Self::primitive`]'s arithmetic without a length, then one division
    /// by `meters`, so every Line sharing these fields gets the same values.
    pub fn per_meter(&self, frequency: f64, meters: f64) -> Result<LineMatrices, String> {
        if !frequency.is_finite() || frequency <= 0.51 {
            return Err("Line AC frequency must exceed 0.51 Hz".into());
        }
        let ratio = frequency / self.frequency;
        let mut matrix = self.matrices.clone();
        if !self
            .earth_return()
            .correct(&mut matrix, ratio, linecode::LineScale::PerMeter(meters))
        {
            return Err("Line per-meter matrices became nonfinite".into());
        }
        Ok(matrix)
    }

    pub fn make_like(&mut self, source: &Self) {
        // Native Line.MakeLike copies selected fields. Buses, units, earth
        // parameters, linecode binding, switch flag and pending recalculation
        // belong to the destination; the cached primitive is not copied.
        if self.n != source.n {
            self.dirty = true;
        }
        self.resize_terminals(source.n);
        self.frequency = source.frequency;
        self.enabled = true;
        self.normamps = source.normamps;
        self.emergamps = source.emergamps;
        self.emergamps_available = source.emergamps_available;
        self.sequence.values = source.sequence.values;
        self.matrices = source.matrices.clone();
        self.length = source.length;
        self.sequence.model = source.sequence.model;
        self.sequence.cap_specified = source.sequence.cap_specified;
        self.can_share = false;
    }

    fn reset_units(&mut self) {
        self.units_convert = 1.0;
        self.units = 0;
        self.code_units = None;
    }

    fn apply_rating(&mut self, key: &str, value: f64) -> Result<(), String> {
        if key == "normamps" {
            self.normamps = value;
        } else if key == "emergamps" {
            self.emergamps = value;
            self.emergamps_available = true;
        } else {
            return Err(format!("unqualified Line rating property {key}"));
        }
        self.ratings_specified = true;
        Ok(())
    }

    pub fn apply(&mut self, prop: &RawProp, raw: &RawDss) -> Result<(), String> {
        let key = prop.name.as_deref().ok_or("unnamed Line property")?;
        let number = || -> Result<f64, String> {
            let value = prop
                .value
                .to_f64(Some(&raw.vars))
                .map_err(|e| e.to_string())?;
            if value.is_finite() {
                Ok(value)
            } else {
                Err(format!("nonfinite Line {key}"))
            }
        };
        match key {
            "bus1" => self.bus[0].clone_from(&prop.value.text),
            "bus2" => self.bus[1].clone_from(&prop.value.text),
            "basefreq" => {
                let v = number()?;
                if v <= 0.0 {
                    return Err("Line basefreq must be positive".into());
                }
                self.frequency = v;
            }
            "length" => {
                self.length = number()?;
                if self.length <= 0.0 {
                    return Err("Line length must be positive".into());
                }
                self.dirty = true;
            }
            "phases" => self.set_phases(number()?)?,
            "units" => {
                let units = linecode::units(&prop.value.text);
                self.units_convert = self
                    .code_units
                    .map_or(self.units_convert * conversion(self.units, units), |code| {
                        conversion(code, units)
                    });
                self.units = units;
                self.dirty = true;
            }
            "r1" | "x1" | "r0" | "x0" | "c1" | "c0" | "b1" | "b0" => {
                self.set_sequence(key, number()?);
            }
            "rmatrix" | "xmatrix" | "cmatrix" => {
                if prop.value.text.is_empty() {
                    return Ok(());
                }
                let rows = prop
                    .value
                    .to_rows(Some(&raw.vars))
                    .map_err(|e| e.to_string())?;
                let mut matrix = linecode::symmetric_matrix(&rows, self.n)?;
                if key == "cmatrix" {
                    for value in matrix.iter_mut().flatten() {
                        *value *= TAU * self.frequency * 1e-9;
                    }
                    self.matrices.b = matrix;
                    self.sequence.cap_specified = true;
                } else if key == "rmatrix" {
                    self.matrices.r = matrix;
                } else {
                    self.matrices.x = matrix;
                }
                self.sequence.model = false;
                self.kill_geometry();
                self.kill_spacing();
                self.reset_units();
                self.dirty = true;
            }
            "rg" => {
                self.rg = number()?;
                self.dirty = true;
            }
            "xg" => {
                self.xg = number()?;
                self.update_kxg();
                self.dirty = true;
            }
            "rho" => {
                self.rho = number()?;
                self.rho_specified = true;
                self.update_kxg();
            }
            "earthmodel" => self.earth_model = EarthModel::parse(&prop.value.text)?,
            "enabled" => self.enabled = yes(&prop.value.text),
            "switch" => self.set_switch(yes(&prop.value.text)),
            "normamps" | "emergamps" => self.apply_rating(key, number()?)?,
            "seasons" | "ratings" => self.ratings_specified = true,
            // These fields do not alter an ordinary matrix/sequence primitive.
            "faultrate" | "pctperm" | "repair" | "linetype" => {}
            _ => return Err(format!("unqualified Line property {key}")),
        }
        self.can_share &= !matches!(key, "basefreq" | "rho");
        Ok(())
    }

    /// Only the native switch primitive has negligible open-end coupling.
    /// Compare the resolved matrices after property order, units, inherited
    /// line codes and the last solve have all taken effect.
    pub fn is_open_default_switch(&self, actual: &LineMatrices, frequency: f64) -> bool {
        let [left, right] = &self.closed;
        if !self.is_switch
            || !((left.iter().all(|c| !c) && right.iter().all(|c| *c))
                || (right.iter().all(|c| !c) && left.iter().all(|c| *c)))
        {
            return false;
        }
        let mut native = Self::new(frequency, "");
        native.resize_terminals(self.n);
        native.set_switch(true);
        native.primitive(frequency).is_ok_and(|default| {
            actual.r == default.r && actual.x == default.x && actual.b == default.b
        })
    }

    fn set_switch(&mut self, enabled: bool) {
        self.is_switch = enabled;
        if enabled {
            // A switch changes the impedance, not the rating: an unstated
            // emergency rating stays unstated (#762).
            self.sequence.values = [1.0, 1.0, 1.0, 1.0, 1.1e-9, 1e-9];
            self.length = 0.001;
            self.reset_units();
            self.kill_geometry();
            self.kill_spacing();
            self.sequence.changed = true;
            self.dirty = true;
        }
    }

    fn set_phases(&mut self, n: f64) -> Result<(), String> {
        if !(1.0..=32.0).contains(&n) || n.fract() != 0.0 {
            return Err("invalid Line conductor count".into());
        }
        let n = n as usize;
        if n != self.n {
            if !self.sequence.model {
                return Err("illegal matrix-mode Line phase change (native error 18101)".into());
            }
            self.resize_terminals(n);
            self.recalc();
        }
        self.dirty = true;
        Ok(())
    }

    fn set_sequence(&mut self, key: &str, value: f64) {
        self.kill_geometry();
        self.kill_spacing();
        let (index, scale) = match key {
            "r1" => (0, 1.0),
            "x1" => (1, 1.0),
            "r0" => (2, 1.0),
            "x0" => (3, 1.0),
            "c1" => (4, 1e-9),
            "c0" => (5, 1e-9),
            "b1" => (4, 1e-6 / (TAU * self.frequency)),
            _ => (5, 1e-6 / (TAU * self.frequency)),
        };
        self.sequence.values[index] = value * scale;
        if matches!(key, "c1" | "c0" | "b1" | "b0") {
            self.sequence.cap_specified = true;
        }
        self.reset_units();
        self.sequence.model = true;
        self.sequence.changed = true;
        // The pinned Line side effects do not invalidate YPrim for B aliases.
        if !matches!(key, "b1" | "b0") {
            self.dirty = true;
        }
    }

    fn kill_geometry(&mut self) {
        if self.geometry.take().is_some() {
            self.geometry_frequency = None;
        }
    }

    fn kill_spacing(&mut self) {
        if self.spacing.take().is_some() {
            self.geometry_frequency = None;
        }
    }

    pub fn fetch_spacing(&mut self, object: usize, context: &Context<'_>) -> Result<(), String> {
        let spacing = context.spacing(object)?;
        if spacing.phases == 0 || spacing.phases > spacing.x.len() {
            return Err("invalid direct LineSpacing phase count".into());
        }
        // Reassignment allocates new conductor slots but retains FZFrequency
        // and the previous cable choice unless a geometry was bound.
        let cable = self.spacing.as_ref().is_some_and(|b| b.cable);
        self.kill_geometry();
        self.code_units = None;
        self.spacing = Some(Binding {
            object,
            conductors: vec![None; spacing.x.len()],
            cable,
        });
        self.resize_terminals(spacing.phases);
        self.sequence.model = false;
        self.sequence.changed = false;
        self.ratings_specified = false;
        self.emergamps_available = false;
        self.dirty = true;
        Ok(())
    }

    pub fn bind_conductors(
        &mut self,
        cable: bool,
        objects: &[usize],
        context: &Context<'_>,
    ) -> Result<(), String> {
        let binding = self
            .spacing
            .as_mut()
            .ok_or("LineSpacing must precede conductor assignment")?;
        let spacing = context.spacing(binding.object)?;
        if spacing.x.len() != binding.conductors.len() {
            return Err("live LineSpacing size differs from its assigned conductor slots".into());
        }
        let start = if !cable && binding.cable {
            spacing.phases
        } else {
            0
        };
        let count = binding.conductors.len().saturating_sub(start);
        if objects.is_empty() || objects.len() > count || (!cable && objects.len() != count) {
            return Err("direct spacing conductor array has wrong length".into());
        }
        for (i, object) in objects.iter().enumerate() {
            binding.conductors[start + i] = Some(*object);
            if !cable {
                let state = context.conductor(*object)?;
                self.normamps = state.normamps;
                self.emergamps = state.emergamps;
                self.emergamps_available = state.emergamps > 0.0;
            }
        }
        if cable {
            binding.cable = true;
        }
        self.ratings_specified = false;
        self.dirty = true;
        Ok(())
    }

    pub fn fetch_geometry(
        &mut self,
        object: usize,
        definition: &Definition,
        context: &mut Context<'_>,
    ) -> Result<(), String> {
        let n = if definition.reduce {
            definition.phases
        } else {
            definition.conductors.len()
        };
        if n == 0 || n > 32 {
            return Err("invalid geometry Line conductor count".into());
        }
        self.kill_spacing();
        self.geometry = Some(object);
        self.geometry_frequency = None;
        self.code_units = None;
        self.resize_terminals(n);
        self.normamps = definition.normamps;
        self.emergamps = definition.emergamps;
        self.emergamps_available = definition.emergamps_available;
        self.sequence.model = false;
        self.sequence.changed = false;
        self.dirty = true;
        if self.rho_specified {
            context.set_rho(object, self.rho)?;
        }
        Ok(())
    }

    pub fn update_geometry_rho(&mut self, context: &mut Context<'_>) -> Result<(), String> {
        if let Some(object) = self.geometry {
            context.set_rho(object, self.rho)?;
            self.dirty = true;
        }
        Ok(())
    }

    pub fn primitive_with_geometry(
        &mut self,
        frequency: f64,
        context: &mut Context<'_>,
    ) -> Result<LineMatrices, String> {
        if self.geometry.is_none() && self.spacing.is_none() {
            return self.primitive(frequency);
        }
        if let Some((f, matrix)) = &self.cached
            && !self.dirty
            && f.to_bits() == frequency.to_bits()
        {
            return Ok(matrix.clone());
        }
        if !frequency.is_finite() || frequency <= 0.51 {
            return Err("Line AC frequency must exceed 0.51 Hz".into());
        }
        if self
            .geometry_frequency
            .is_none_or(|f| f.to_bits() != frequency.to_bits())
        {
            let mut matrix = if let Some(object) = self.geometry {
                context.active_earth = Ok(self.earth_model);
                context.calculate(object, frequency)?
            } else {
                let (matrix, normamps, emergamps) = self.spacing.as_ref().unwrap().calculate(
                    context,
                    frequency,
                    self.earth_model,
                    self.rho_specified.then_some(self.rho),
                )?;
                if !self.ratings_specified {
                    self.normamps = normamps;
                    self.emergamps = emergamps;
                    self.emergamps_available = emergamps > 0.0;
                }
                matrix
            };
            Context::scale(&mut matrix, self.length, self.units);
            self.geometry_impedance = Some(matrix.clone());
            self.matrices = matrix;
            self.geometry_frequency = Some(frequency);
        }
        let mut effective = self.matrices.clone();
        if let Some(impedance) = &self.geometry_impedance {
            effective.r.clone_from(&impedance.r);
            effective.x.clone_from(&impedance.x);
        }
        if [&effective.r, &effective.x, &effective.b]
            .iter()
            .any(|m| m.len() != self.n || m.iter().any(|row| row.len() != self.n))
        {
            return Err("geometry calculation dimension differs from the Line terminals".into());
        }
        let impedance: Vec<Vec<_>> = self
            .matrices
            .r
            .iter()
            .zip(&effective.x)
            .map(|(r, x)| {
                r.iter()
                    .zip(x)
                    .map(|(&r, &x)| num_complex::Complex64::new(r, x))
                    .collect()
            })
            .collect();
        crate::dss::primitive::validate(&impedance, "Line", 183)?;
        self.cached = Some((frequency, effective.clone()));
        self.dirty = false;
        Ok(effective.clone())
    }

    pub fn physical_length(&self) -> Option<f64> {
        let units = if self.units == 0 {
            self.code_units?
        } else {
            self.units
        };
        if units == 0 {
            None
        } else {
            Some(self.length * conversion(units, 4))
        }
    }

    pub fn solve(&mut self, frequency: f64) -> Result<(), String> {
        if self.enabled {
            self.primitive(frequency)?;
        }
        Ok(())
    }

    pub fn primitive(&mut self, frequency: f64) -> Result<LineMatrices, String> {
        if let Some((cached_frequency, matrix)) = &self.cached
            && !self.dirty
            && cached_frequency.to_bits() == frequency.to_bits()
        {
            return Ok(matrix.clone());
        }
        if self.geometry.is_some() || self.spacing.is_some() {
            return Err("geometry Line requires a resolved shared calculation context".into());
        }
        if !frequency.is_finite() || frequency <= 0.51 {
            return Err("Line AC frequency must exceed 0.51 Hz".into());
        }
        if self.sequence.changed {
            if !self.sequence.cap_specified {
                self.sequence.values[4] /= conversion(2, self.units);
                self.sequence.values[5] /= conversion(2, self.units);
                self.sequence.cap_specified = true;
            }
            self.recalc();
        }
        let ratio = frequency / self.frequency;
        let length = self.length / self.units_convert;
        let mut matrix = self.matrices.clone();
        if !self
            .earth_return()
            .correct(&mut matrix, ratio, linecode::LineScale::Length(length))
        {
            return Err("Line primitive became nonfinite".into());
        }
        let impedance: Vec<Vec<_>> = matrix
            .r
            .iter()
            .zip(&matrix.x)
            .map(|(r, x)| {
                r.iter()
                    .zip(x)
                    .map(|(&r, &x)| num_complex::Complex64::new(r, x))
                    .collect()
            })
            .collect();
        crate::dss::primitive::validate(&impedance, "Line", 183)?;
        self.cached = Some((frequency, matrix.clone()));
        self.dirty = false;
        Ok(matrix)
    }
}

fn conversion(from: usize, to: usize) -> f64 {
    const METERS: [f64; 9] = [
        1.0, 1609.344, 304.8, 1000.0, 1.0, 0.3048, 0.0254, 0.01, 0.001,
    ];
    if from == 0 || to == 0 {
        1.0
    } else {
        METERS[from] / METERS[to]
    }
}

fn yes(text: &str) -> bool {
    text.starts_with(['y', 'Y', 't', 'T'])
}
