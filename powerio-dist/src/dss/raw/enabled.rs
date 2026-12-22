//! Final state of circuit elements without a dedicated line or source replay.
//! Enable commands and properties share the same timeline. MakeLike resets
//! the target state even when the source's flattened props include enabled=no.

use std::borrow::Cow;

use super::{C, Executor, Loader, RawDss, RawObject};

pub(super) fn supported(class: &str) -> bool {
    matches!(
        class,
        "load"
            | "generator"
            | "pvsystem"
            | "storage"
            | "capacitor"
            | "reactor"
            | "transformer"
            | "autotrans"
            | "invcontrol"
            | "swtcontrol"
            | "regcontrol"
    )
}

impl crate::model::UntypedObject {
    pub(crate) fn is_disabled_dss_element(&self) -> bool {
        (supported(&self.class) || matches!(self.class.as_str(), "line" | "vsource"))
            && self
                .props
                .last()
                .is_some_and(|(k, v)| k.as_deref() == Some("enabled") && v == "no")
    }
}

impl RawDss {
    pub(in crate::dss) fn disabled(&self, index: usize) -> bool {
        if self.objects[index].class == "load" {
            self.load_sim.get(&index).is_some_and(|sim| !sim.enabled)
        } else {
            self.disabled_elements.contains(&index)
        }
    }

    fn set_enabled(&mut self, index: usize, enabled: bool) {
        if self.objects[index].class == "load" {
            self.load_sim.entry(index).or_default().enabled = enabled;
        } else if enabled {
            self.disabled_elements.remove(&index);
        } else {
            self.disabled_elements.insert(index);
        }
    }

    pub(super) fn circuit_property(&mut self, index: usize, value: &str) {
        let class = self.objects[index].class.as_str();
        // Load already records the state in its simulation binding.
        if class != "load"
            && supported(class)
            && let Some(first) = value.trim().as_bytes().first()
        {
            self.set_enabled(index, matches!(first.to_ascii_lowercase(), b'y' | b't'));
        }
    }

    /// Keep raw assignment history intact. A reader of an active element
    /// must not treat an earlier disabled property as its final state.
    pub(in crate::dss) fn active_elements<'a>(
        &'a self,
        class: &'a str,
    ) -> impl Iterator<Item = (usize, Cow<'a, RawObject>)> {
        self.objects
            .iter()
            .enumerate()
            .filter(move |(idx, o)| o.class == class && !self.disabled(*idx))
            .map(|(idx, o)| {
                let view = if o.get("enabled").is_some() {
                    // Enabled has already been consumed. Do not copy stale
                    // flags into extras or shift the remaining edit boundaries.
                    let mut props = Vec::with_capacity(o.props.len());
                    let mut edits = Vec::with_capacity(o.edits.len());
                    let mut start = 0;
                    for end in o.edit_bounds() {
                        props.extend(
                            o.props[start..end]
                                .iter()
                                .filter(|p| p.name.as_deref() != Some("enabled"))
                                .cloned(),
                        );
                        edits.push(props.len());
                        start = end;
                    }
                    Cow::Owned(RawObject {
                        class: o.class.clone(),
                        name: o.name.clone(),
                        props,
                        edits,
                    })
                } else {
                    Cow::Borrowed(o)
                };
                (idx, view)
            })
    }
}

impl<L: Loader> Executor<'_, L> {
    pub(super) fn set_circuit_state(
        &mut self,
        class: &str,
        name: &str,
        enabled: bool,
        ctx: &dyn Fn(String) -> String,
    ) {
        if name == "*" {
            // Wildcards affect existing elements only. Charge every object
            // visited, so repeated class scans consume the parse budget.
            let count = self.raw.objects.len();
            if self.raw.total_props.saturating_add(count) > self.limits.max_properties {
                self.raw.halt(format!(
                    "{class} state assignments exceeded the whole parse budget"
                ));
                return;
            }
            self.raw.total_props += count;
            for index in 0..count {
                if self.raw.objects[index].class == class {
                    self.raw.set_enabled(index, enabled);
                }
            }
        } else if let Some(&idx) = self
            .raw
            .index
            .get(&(class.to_owned(), name.to_ascii_lowercase()))
        {
            self.raw.set_enabled(idx, enabled);
        } else {
            self.raw.warn(
                &C::READ_DSS_REFERENCE_DROPPED,
                ctx(format!(
                    "enabled assignment names an unknown {class}.{name}"
                )),
            );
        }
    }
}
