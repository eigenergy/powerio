//! Typed, deterministic orchestration for multi-stage power-system studies.
use serde::{
    Deserialize, Deserializer, Serialize,
    de::{self, MapAccess, Visitor},
};
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt,
    sync::Arc,
};

pub type StudyStepId = String;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum ArtifactKind {
    Network,
    NormalizedNetwork,
    AdmittanceMatrices,
    PowerFlowSolution,
    OpfSolution,
    ContingencyResults,
    AggregatedResults,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum StudyOperation {
    ImportNetwork,
    NormalizeNetwork,
    BuildAdmittance,
    SolvePowerFlow,
    SolveOptimalPowerFlow,
    RunContingencyAnalysis,
    AggregateContingencies,
}

impl StudyOperation {
    /// Artifact kinds a backend may receive from this operation's dependencies.
    ///
    /// Power-flow backends may consume a normalized network and construct their
    /// own admittance matrix, or consume a matrix prepared by PowerIO.
    #[must_use]
    pub const fn input_kinds(self) -> &'static [ArtifactKind] {
        match self {
            Self::ImportNetwork => &[],
            Self::NormalizeNetwork => &[ArtifactKind::Network],
            Self::BuildAdmittance | Self::SolveOptimalPowerFlow => {
                &[ArtifactKind::NormalizedNetwork]
            }
            Self::SolvePowerFlow => &[
                ArtifactKind::NormalizedNetwork,
                ArtifactKind::AdmittanceMatrices,
            ],
            Self::RunContingencyAnalysis => &[ArtifactKind::PowerFlowSolution],
            Self::AggregateContingencies => &[ArtifactKind::ContingencyResults],
        }
    }
    #[must_use]
    pub const fn output_kind(self) -> ArtifactKind {
        match self {
            Self::ImportNetwork => ArtifactKind::Network,
            Self::NormalizeNetwork => ArtifactKind::NormalizedNetwork,
            Self::BuildAdmittance => ArtifactKind::AdmittanceMatrices,
            Self::SolvePowerFlow => ArtifactKind::PowerFlowSolution,
            Self::SolveOptimalPowerFlow => ArtifactKind::OpfSolution,
            Self::RunContingencyAnalysis => ArtifactKind::ContingencyResults,
            Self::AggregateContingencies => ArtifactKind::AggregatedResults,
        }
    }
    #[must_use]
    pub const fn accepts_multiple_inputs(self) -> bool {
        matches!(self, Self::AggregateContingencies)
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StudyStep {
    id: StudyStepId,
    operation: StudyOperation,
    dependencies: Vec<StudyStepId>,
}
impl StudyStep {
    #[must_use]
    pub fn id(&self) -> &str {
        &self.id
    }
    #[must_use]
    pub const fn operation(&self) -> StudyOperation {
        self.operation
    }
    #[must_use]
    pub fn dependencies(&self) -> &[StudyStepId] {
        &self.dependencies
    }
    #[must_use]
    pub const fn output_kind(&self) -> ArtifactKind {
        self.operation.output_kind()
    }
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize)]
pub struct StudyPlan {
    steps: BTreeMap<StudyStepId, StudyStep>,
}

// BTreeMap's default serde implementation accepts duplicate JSON object keys,
// silently replacing the first value. Read the object manually so duplicate
// step IDs are rejected before any graph validation can run.
struct UniqueSteps(BTreeMap<StudyStepId, StudyStep>);

impl<'de> Deserialize<'de> for UniqueSteps {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        struct StepsVisitor;

        impl<'de> Visitor<'de> for StepsVisitor {
            type Value = UniqueSteps;

            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("a map of unique study step IDs to study steps")
            }

            fn visit_map<A>(self, mut map: A) -> Result<Self::Value, A::Error>
            where
                A: MapAccess<'de>,
            {
                let mut steps = BTreeMap::new();
                while let Some(id) = map.next_key::<StudyStepId>()? {
                    if steps.contains_key(&id) {
                        return Err(de::Error::custom(format!(
                            "duplicate study step key '{id}'"
                        )));
                    }
                    let step = map.next_value::<StudyStep>()?;
                    steps.insert(id, step);
                }
                Ok(UniqueSteps(steps))
            }
        }

        deserializer.deserialize_map(StepsVisitor)
    }
}

impl<'de> Deserialize<'de> for StudyPlan {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        struct PlanVisitor;

        impl<'de> Visitor<'de> for PlanVisitor {
            type Value = StudyPlan;

            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("a study plan containing one steps map")
            }

            fn visit_map<A>(self, mut map: A) -> Result<Self::Value, A::Error>
            where
                A: MapAccess<'de>,
            {
                let mut steps = None;
                while let Some(field) = map.next_key::<String>()? {
                    match field.as_str() {
                        "steps" => {
                            if steps.is_some() {
                                return Err(de::Error::custom("duplicate field 'steps'"));
                            }
                            steps = Some(map.next_value::<UniqueSteps>()?.0);
                        }
                        _ => return Err(de::Error::unknown_field(&field, &["steps"])),
                    }
                }
                Ok(StudyPlan {
                    steps: steps.ok_or_else(|| de::Error::missing_field("steps"))?,
                })
            }
        }

        deserializer.deserialize_struct("StudyPlan", &["steps"], PlanVisitor)
    }
}

impl StudyPlan {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    pub fn add_step(
        &mut self,
        id: impl Into<String>,
        operation: StudyOperation,
        dependencies: Vec<StudyStepId>,
    ) -> Result<(), StudyError> {
        let id = id.into();
        if id.trim().is_empty() {
            return Err(StudyError::EmptyStepId);
        }
        if self.steps.contains_key(&id) {
            return Err(StudyError::DuplicateStep(id));
        }
        let mut seen = BTreeSet::new();
        for dependency in &dependencies {
            if dependency == &id {
                return Err(StudyError::SelfDependency(id));
            }
            if !seen.insert(dependency.clone()) {
                return Err(StudyError::DuplicateDependency {
                    step: id,
                    dependency: dependency.clone(),
                });
            }
        }
        self.steps.insert(
            id.clone(),
            StudyStep {
                id,
                operation,
                dependencies,
            },
        );
        Ok(())
    }

    pub fn steps(&self) -> impl Iterator<Item = &StudyStep> {
        self.steps.values()
    }

    /// Validate the plan and compile a deterministic topological execution order.
    pub fn compile(&self) -> Result<CompiledStudy, StudyError> {
        self.validate_structure()?;
        let steps = self.topological_order()?;
        self.validate_artifact_types()?;
        self.validate_contingency_lineage()?;
        Ok(CompiledStudy { steps })
    }

    fn validate_structure(&self) -> Result<(), StudyError> {
        let mut declared_ids = BTreeSet::new();
        for (key, step) in &self.steps {
            if key != &step.id {
                return Err(StudyError::StepKeyMismatch {
                    key: key.clone(),
                    step: step.id.clone(),
                });
            }
            if step.id.trim().is_empty() {
                return Err(StudyError::EmptyStepId);
            }
            if !declared_ids.insert(step.id.clone()) {
                return Err(StudyError::DuplicateStep(step.id.clone()));
            }

            let mut seen_dependencies = BTreeSet::new();
            for dependency in &step.dependencies {
                if dependency == &step.id {
                    return Err(StudyError::SelfDependency(step.id.clone()));
                }
                if !seen_dependencies.insert(dependency.clone()) {
                    return Err(StudyError::DuplicateDependency {
                        step: step.id.clone(),
                        dependency: dependency.clone(),
                    });
                }
                if !self.steps.contains_key(dependency) {
                    return Err(StudyError::UnknownDependency {
                        step: step.id.clone(),
                        dependency: dependency.clone(),
                    });
                }
            }

            let expected = step.operation.input_kinds();
            if expected.is_empty() && !step.dependencies.is_empty() {
                return Err(StudyError::UnexpectedDependencies(step.id.clone()));
            }
            if !expected.is_empty() && step.dependencies.is_empty() {
                return Err(StudyError::MissingDependencies(step.id.clone()));
            }
            if !step.operation.accepts_multiple_inputs() && step.dependencies.len() > 1 {
                return Err(StudyError::TooManyDependencies(step.id.clone()));
            }
        }
        Ok(())
    }

    fn topological_order(&self) -> Result<Vec<StudyStep>, StudyError> {
        let mut indegree: BTreeMap<_, _> = self
            .steps
            .values()
            .map(|step| (step.id.clone(), step.dependencies.len()))
            .collect();
        let mut dependents = BTreeMap::<StudyStepId, Vec<StudyStepId>>::new();
        for step in self.steps.values() {
            for dependency in &step.dependencies {
                dependents
                    .entry(dependency.clone())
                    .or_default()
                    .push(step.id.clone());
            }
        }

        let mut ready: BTreeSet<_> = indegree
            .iter()
            .filter_map(|(id, degree)| (*degree == 0).then_some(id.clone()))
            .collect();
        let mut ordered = Vec::with_capacity(self.steps.len());
        while let Some(id) = ready.pop_first() {
            ordered.push(self.steps[&id].clone());
            if let Some(children) = dependents.get(&id) {
                for child in children {
                    if let Some(degree) = indegree.get_mut(child) {
                        *degree -= 1;
                        if *degree == 0 {
                            ready.insert(child.clone());
                        }
                    }
                }
            }
        }

        if ordered.len() != self.steps.len() {
            let unresolved: BTreeSet<_> = indegree
                .into_iter()
                .filter_map(|(id, degree)| (degree > 0).then_some(id))
                .collect();
            return Err(StudyError::Cycle(cycle_members(&self.steps, &unresolved)));
        }
        Ok(ordered)
    }

    fn validate_artifact_types(&self) -> Result<(), StudyError> {
        for step in self.steps.values() {
            let expected = step.operation.input_kinds();
            if !expected.is_empty() {
                for dependency in &step.dependencies {
                    let actual = self.steps[dependency].output_kind();
                    if !expected.contains(&actual) {
                        return Err(StudyError::ArtifactTypeMismatch {
                            step: step.id.clone(),
                            dependency: dependency.clone(),
                            expected: expected.to_vec(),
                            actual,
                        });
                    }
                }
            }
        }
        Ok(())
    }

    /// Require every outage in one aggregate to branch from the same
    /// power-flow stage. This structural anchor does not prove that the
    /// backend used identical sources, operating points, or solver settings.
    fn validate_contingency_lineage(&self) -> Result<(), StudyError> {
        for aggregate in self
            .steps
            .values()
            .filter(|step| step.operation == StudyOperation::AggregateContingencies)
        {
            let mut base_case: Option<StudyStepId> = None;
            for contingency_id in &aggregate.dependencies {
                let contingency = &self.steps[contingency_id];
                let Some(actual_base_case) = contingency.dependencies.first() else {
                    return Err(StudyError::MissingDependencies(contingency_id.clone()));
                };
                match &base_case {
                    Some(expected) if expected != actual_base_case => {
                        return Err(StudyError::ContingencyBaseCaseMismatch {
                            step: aggregate.id.clone(),
                            expected_base_case: expected.clone(),
                            actual_base_case: actual_base_case.clone(),
                        });
                    }
                    None => base_case = Some(actual_base_case.clone()),
                    _ => {}
                }
            }
        }
        Ok(())
    }
}

/// Return only nodes that participate in a cycle, excluding nodes merely
/// blocked downstream of one. The iterative DFS avoids recursion on large
/// user-supplied study graphs.
fn cycle_members(
    steps: &BTreeMap<StudyStepId, StudyStep>,
    candidates: &BTreeSet<StudyStepId>,
) -> Vec<StudyStepId> {
    // Iterative Kosaraju SCC decomposition. Kahn's algorithm leaves cycle
    // members and blocked descendants in the candidate set; SCCs distinguish
    // them without recursion on a user-supplied graph.
    let mut visited = BTreeSet::<StudyStepId>::new();
    let mut finish_order = Vec::<StudyStepId>::with_capacity(candidates.len());

    for start in candidates {
        if !visited.insert(start.clone()) {
            continue;
        }
        let mut frames = vec![(start.clone(), 0_usize)];
        while let Some((node, next_index)) = frames.last().cloned() {
            let dependencies: Vec<_> = steps[&node]
                .dependencies
                .iter()
                .filter(|dependency| candidates.contains(*dependency))
                .cloned()
                .collect();
            if next_index < dependencies.len() {
                if let Some(frame) = frames.last_mut() {
                    frame.1 += 1;
                }
                let dependency = dependencies[next_index].clone();
                if visited.insert(dependency.clone()) {
                    frames.push((dependency, 0));
                }
            } else {
                finish_order.push(node);
                frames.pop();
            }
        }
    }

    let mut reverse = BTreeMap::<StudyStepId, BTreeSet<StudyStepId>>::new();
    for id in candidates {
        for dependency in &steps[id].dependencies {
            if candidates.contains(dependency) {
                reverse
                    .entry(dependency.clone())
                    .or_default()
                    .insert(id.clone());
            }
        }
    }

    visited.clear();
    let mut cyclic = BTreeSet::<StudyStepId>::new();
    for start in finish_order.into_iter().rev() {
        if !visited.insert(start.clone()) {
            continue;
        }
        let mut component = Vec::<StudyStepId>::new();
        let mut stack = vec![start];
        while let Some(node) = stack.pop() {
            component.push(node.clone());
            if let Some(predecessors) = reverse.get(&node) {
                for predecessor in predecessors.iter().rev() {
                    if visited.insert(predecessor.clone()) {
                        stack.push(predecessor.clone());
                    }
                }
            }
        }

        let self_loop = component.len() == 1
            && steps[&component[0]]
                .dependencies
                .iter()
                .any(|dependency| dependency == &component[0]);
        if component.len() > 1 || self_loop {
            cyclic.extend(component);
        }
    }

    cyclic.into_iter().collect()
}

/// A validated, deterministic execution order produced by [`StudyPlan::compile`].
///
/// Deserialization is intentionally not implemented: callers must compile a
/// [`StudyPlan`] so execution cannot bypass graph validation.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct CompiledStudy {
    steps: Vec<StudyStep>,
}
impl CompiledStudy {
    #[must_use]
    pub fn steps(&self) -> &[StudyStep] {
        &self.steps
    }
    #[must_use]
    pub fn len(&self) -> usize {
        self.steps.len()
    }
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.steps.is_empty()
    }
}

/// Backend interface for executing a compiled study. A backend owns the
/// numerical implementations; the orchestration layer supplies validated
/// steps and their dependency artifacts in deterministic order.
pub trait StudyBackend {
    type Artifact;
    type Error;

    /// Report the actual artifact kind produced by this backend.
    fn output_kind(&self, artifact: &Self::Artifact) -> ArtifactKind;

    fn execute(
        &mut self,
        step: &StudyStep,
        inputs: &[(&str, &Self::Artifact)],
    ) -> Result<Self::Artifact, Self::Error>;
}

/// Artifacts retained for downstream consumers after execution.
/// Intermediate artifacts are released after their final declared use.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct StudyResults<A> {
    artifacts: BTreeMap<StudyStepId, Arc<A>>,
}
impl<A> StudyResults<A> {
    #[must_use]
    pub fn get(&self, step: &str) -> Option<&A> {
        self.artifacts.get(step).map(Arc::as_ref)
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.artifacts.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.artifacts.is_empty()
    }

    #[must_use]
    pub fn into_artifacts(self) -> BTreeMap<StudyStepId, Arc<A>> {
        self.artifacts
    }
}

/// Per-step outcome of best-effort execution. Independent branches continue
/// after a failure, and completed contingency results remain usable.
#[derive(Debug)]
pub struct StudyExecutionReport<A, E> {
    results: StudyResults<A>,
    failures: BTreeMap<StudyStepId, StudyExecutionError<E>>,
}
impl<A, E> StudyExecutionReport<A, E> {
    #[must_use]
    pub fn results(&self) -> &StudyResults<A> {
        &self.results
    }

    #[must_use]
    pub fn failures(&self) -> &BTreeMap<StudyStepId, StudyExecutionError<E>> {
        &self.failures
    }

    #[must_use]
    pub fn is_success(&self) -> bool {
        self.failures.is_empty()
    }
}

/// A failure associated with one stage. Descendants of failed stages are
/// recorded as dependency failures.
#[derive(Debug)]
#[non_exhaustive]
pub enum StudyExecutionError<E> {
    Backend {
        step: StudyStepId,
        source: E,
    },
    OutputKindMismatch {
        step: StudyStepId,
        expected: ArtifactKind,
        actual: ArtifactKind,
    },
    DependencyFailed {
        step: StudyStepId,
        dependencies: Vec<StudyStepId>,
    },
}
impl<E: fmt::Display> fmt::Display for StudyExecutionError<E> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Backend { step, source } => write!(f, "study step '{step}' failed: {source}"),
            Self::OutputKindMismatch {
                step,
                expected,
                actual,
            } => write!(
                f,
                "study step '{step}' declared {expected:?} but backend produced {actual:?}"
            ),
            Self::DependencyFailed { step, dependencies } => write!(
                f,
                "study step '{step}' was skipped because dependencies failed: {}",
                dependencies.join(", ")
            ),
        }
    }
}
impl<E: std::error::Error + 'static> std::error::Error for StudyExecutionError<E> {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Backend { source, .. } => Some(source),
            Self::OutputKindMismatch { .. } | Self::DependencyFailed { .. } => None,
        }
    }
}

impl CompiledStudy {
    /// Execute in deterministic order. Successful contingency results and
    /// terminal outputs are retained; transient artifacts are dropped after
    /// their final consumer. A failed branch does not cancel independent work.
    pub fn execute<B: StudyBackend>(
        &self,
        backend: &mut B,
    ) -> StudyExecutionReport<B::Artifact, B::Error> {
        let mut remaining_uses = BTreeMap::<StudyStepId, usize>::new();
        for step in &self.steps {
            for dependency in &step.dependencies {
                *remaining_uses.entry(dependency.clone()).or_default() += 1;
            }
        }

        let mut available = BTreeMap::<StudyStepId, Arc<B::Artifact>>::new();
        let mut retained = BTreeMap::<StudyStepId, Arc<B::Artifact>>::new();
        let mut failures = BTreeMap::new();

        for step in &self.steps {
            let mut inputs = Vec::with_capacity(step.dependencies.len());
            let mut failed_dependencies = Vec::new();
            for id in &step.dependencies {
                match available.get(id) {
                    Some(artifact) => inputs.push((id.as_str(), artifact.as_ref())),
                    None => failed_dependencies.push(id.clone()),
                }
            }

            if !failed_dependencies.is_empty() {
                failures.insert(
                    step.id.clone(),
                    StudyExecutionError::DependencyFailed {
                        step: step.id.clone(),
                        dependencies: failed_dependencies,
                    },
                );
            } else {
                match backend.execute(step, &inputs) {
                    Ok(artifact) => {
                        let actual = backend.output_kind(&artifact);
                        let expected = step.output_kind();
                        if actual != expected {
                            failures.insert(
                                step.id.clone(),
                                StudyExecutionError::OutputKindMismatch {
                                    step: step.id.clone(),
                                    expected,
                                    actual,
                                },
                            );
                        } else {
                            let artifact = Arc::new(artifact);
                            available.insert(step.id.clone(), Arc::clone(&artifact));
                            let terminal = remaining_uses.get(&step.id).copied().unwrap_or(0) == 0;
                            if terminal || step.operation == StudyOperation::RunContingencyAnalysis
                            {
                                retained.insert(step.id.clone(), artifact);
                            }
                        }
                    }
                    Err(source) => {
                        failures.insert(
                            step.id.clone(),
                            StudyExecutionError::Backend {
                                step: step.id.clone(),
                                source,
                            },
                        );
                    }
                }
            }

            for dependency in &step.dependencies {
                let release = if let Some(remaining) = remaining_uses.get_mut(dependency) {
                    *remaining -= 1;
                    *remaining == 0
                } else {
                    false
                };
                if release {
                    available.remove(dependency);
                }
            }
        }

        StudyExecutionReport {
            results: StudyResults {
                artifacts: retained,
            },
            failures,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum StudyError {
    EmptyStepId,
    DuplicateStep(StudyStepId),
    StepKeyMismatch {
        key: StudyStepId,
        step: StudyStepId,
    },
    SelfDependency(StudyStepId),
    DuplicateDependency {
        step: StudyStepId,
        dependency: StudyStepId,
    },
    UnknownDependency {
        step: StudyStepId,
        dependency: StudyStepId,
    },
    UnexpectedDependencies(StudyStepId),
    MissingDependencies(StudyStepId),
    TooManyDependencies(StudyStepId),
    ArtifactTypeMismatch {
        step: StudyStepId,
        dependency: StudyStepId,
        expected: Vec<ArtifactKind>,
        actual: ArtifactKind,
    },
    Cycle(Vec<StudyStepId>),
    ContingencyBaseCaseMismatch {
        step: StudyStepId,
        expected_base_case: StudyStepId,
        actual_base_case: StudyStepId,
    },
}
impl fmt::Display for StudyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptyStepId => write!(f, "study step ID must not be empty"),
            Self::DuplicateStep(id) => write!(f, "study step '{id}' is already declared"),
            Self::StepKeyMismatch { key, step } => write!(
                f,
                "study plan key '{key}' does not match contained step ID '{step}'"
            ),
            Self::SelfDependency(id) => write!(f, "study step '{id}' depends on itself"),
            Self::DuplicateDependency { step, dependency } => {
                write!(f, "step '{step}' repeats dependency '{dependency}'")
            }
            Self::UnknownDependency { step, dependency } => write!(
                f,
                "step '{step}' references unknown dependency '{dependency}'"
            ),
            Self::UnexpectedDependencies(id) => {
                write!(f, "source step '{id}' must not declare dependencies")
            }
            Self::MissingDependencies(id) => write!(f, "step '{id}' requires an input dependency"),
            Self::TooManyDependencies(id) => {
                write!(f, "step '{id}' accepts exactly one dependency")
            }
            Self::ArtifactTypeMismatch {
                step,
                dependency,
                expected,
                actual,
            } => write!(
                f,
                "step '{step}' expects one of {expected:?} from '{dependency}', found {actual:?}"
            ),
            Self::Cycle(ids) => write!(
                f,
                "study graph contains a cycle involving: {}",
                ids.join(", ")
            ),
            Self::ContingencyBaseCaseMismatch {
                step,
                expected_base_case,
                actual_base_case,
            } => write!(
                f,
                "aggregate step '{step}' combines contingencies from different base cases: '{expected_base_case}' and '{actual_base_case}'"
            ),
        }
    }
}
impl std::error::Error for StudyError {}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn compiles_out_of_order_steps_deterministically() {
        let mut p = StudyPlan::new();
        p.add_step(
            "solve",
            StudyOperation::SolvePowerFlow,
            vec!["matrix".into()],
        )
        .unwrap();
        p.add_step(
            "matrix",
            StudyOperation::BuildAdmittance,
            vec!["normalize".into()],
        )
        .unwrap();
        p.add_step(
            "normalize",
            StudyOperation::NormalizeNetwork,
            vec!["import".into()],
        )
        .unwrap();
        p.add_step("import", StudyOperation::ImportNetwork, vec![])
            .unwrap();
        let compiled = p.compile().unwrap();
        let ids: Vec<_> = compiled.steps().iter().map(StudyStep::id).collect();
        assert_eq!(ids, ["import", "normalize", "matrix", "solve"]);
    }
    #[test]
    fn rejects_wrong_artifact_types_and_unknown_dependencies() {
        let mut p = StudyPlan::new();
        p.add_step("import", StudyOperation::ImportNetwork, vec![])
            .unwrap();
        p.add_step(
            "opf",
            StudyOperation::SolveOptimalPowerFlow,
            vec!["import".into()],
        )
        .unwrap();
        assert!(matches!(
            p.compile(),
            Err(StudyError::ArtifactTypeMismatch { .. })
        ));
        let mut q = StudyPlan::new();
        q.add_step(
            "normalize",
            StudyOperation::NormalizeNetwork,
            vec!["missing".into()],
        )
        .unwrap();
        assert!(matches!(
            q.compile(),
            Err(StudyError::UnknownDependency { .. })
        ));
    }
    #[test]
    fn power_flow_accepts_a_normalized_network_or_precomputed_admittance() {
        let mut backend_builds_admittance = StudyPlan::new();
        backend_builds_admittance
            .add_step("import", StudyOperation::ImportNetwork, vec![])
            .unwrap();
        backend_builds_admittance
            .add_step(
                "normalize",
                StudyOperation::NormalizeNetwork,
                vec!["import".into()],
            )
            .unwrap();
        backend_builds_admittance
            .add_step(
                "power-flow",
                StudyOperation::SolvePowerFlow,
                vec!["normalize".into()],
            )
            .unwrap();
        assert!(backend_builds_admittance.compile().is_ok());

        let mut powerio_builds_admittance = StudyPlan::new();
        powerio_builds_admittance
            .add_step("import", StudyOperation::ImportNetwork, vec![])
            .unwrap();
        powerio_builds_admittance
            .add_step(
                "normalize",
                StudyOperation::NormalizeNetwork,
                vec!["import".into()],
            )
            .unwrap();
        powerio_builds_admittance
            .add_step(
                "admittance",
                StudyOperation::BuildAdmittance,
                vec!["normalize".into()],
            )
            .unwrap();
        powerio_builds_admittance
            .add_step(
                "power-flow",
                StudyOperation::SolvePowerFlow,
                vec!["admittance".into()],
            )
            .unwrap();
        assert!(powerio_builds_admittance.compile().is_ok());
    }

    #[test]
    fn aggregates_multiple_contingencies() {
        let mut p = StudyPlan::new();
        p.add_step("net", StudyOperation::ImportNetwork, vec![])
            .unwrap();
        p.add_step("norm", StudyOperation::NormalizeNetwork, vec!["net".into()])
            .unwrap();
        p.add_step("mat", StudyOperation::BuildAdmittance, vec!["norm".into()])
            .unwrap();
        p.add_step("pf", StudyOperation::SolvePowerFlow, vec!["mat".into()])
            .unwrap();
        p.add_step(
            "n1a",
            StudyOperation::RunContingencyAnalysis,
            vec!["pf".into()],
        )
        .unwrap();
        p.add_step(
            "n1b",
            StudyOperation::RunContingencyAnalysis,
            vec!["pf".into()],
        )
        .unwrap();
        p.add_step(
            "summary",
            StudyOperation::AggregateContingencies,
            vec!["n1a".into(), "n1b".into()],
        )
        .unwrap();
        assert_eq!(p.compile().unwrap().len(), 7);
    }
    struct EchoBackend;
    impl StudyBackend for EchoBackend {
        type Artifact = String;
        type Error = std::convert::Infallible;
        fn output_kind(&self, artifact: &Self::Artifact) -> ArtifactKind {
            match artifact.split(':').nth(1) {
                Some("ImportNetwork") => ArtifactKind::Network,
                Some("NormalizeNetwork") => ArtifactKind::NormalizedNetwork,
                Some("BuildAdmittance") => ArtifactKind::AdmittanceMatrices,
                Some("SolvePowerFlow") => ArtifactKind::PowerFlowSolution,
                Some("SolveOptimalPowerFlow") => ArtifactKind::OpfSolution,
                Some("RunContingencyAnalysis") => ArtifactKind::ContingencyResults,
                Some("AggregateContingencies") => ArtifactKind::AggregatedResults,
                _ => ArtifactKind::Network,
            }
        }
        fn execute(
            &mut self,
            step: &StudyStep,
            inputs: &[(&str, &String)],
        ) -> Result<String, Self::Error> {
            Ok(format!(
                "{}:{:?}:{}",
                step.id(),
                step.operation(),
                inputs
                    .iter()
                    .map(|(id, value)| format!("{id}={value}"))
                    .collect::<Vec<_>>()
                    .join(",")
            ))
        }
    }
    #[test]
    fn executes_compiled_study_and_routes_dependency_artifacts() {
        let mut p = StudyPlan::new();
        p.add_step("source", StudyOperation::ImportNetwork, vec![])
            .unwrap();
        p.add_step(
            "normalized",
            StudyOperation::NormalizeNetwork,
            vec!["source".into()],
        )
        .unwrap();
        let report = p.compile().unwrap().execute(&mut EchoBackend);
        assert!(report.is_success());
        assert_eq!(report.results().len(), 1);
        assert!(
            report
                .results()
                .get("normalized")
                .unwrap()
                .contains("source=source:ImportNetwork:")
        );
    }

    #[test]
    fn rejects_inconsistent_deserialized_step_keys() {
        let serialized = r#"{
            "steps": {
                "map-key": {
                    "id": "different-id",
                    "operation": "import_network",
                    "dependencies": []
                }
            }
        }"#;
        let plan: StudyPlan = serde_json::from_str(serialized).unwrap();
        assert!(matches!(
            plan.compile(),
            Err(StudyError::StepKeyMismatch { .. })
        ));
    }

    #[test]
    fn rejects_duplicate_dependencies_after_deserialization() {
        let serialized = r#"{
            "steps": {
                "source": {
                    "id": "source",
                    "operation": "import_network",
                    "dependencies": []
                },
                "normalize": {
                    "id": "normalize",
                    "operation": "normalize_network",
                    "dependencies": ["source", "source"]
                }
            }
        }"#;
        let plan: StudyPlan = serde_json::from_str(serialized).unwrap();
        assert!(matches!(
            plan.compile(),
            Err(StudyError::DuplicateDependency { .. })
        ));
    }

    #[test]
    fn rejects_cycles() {
        let mut p = StudyPlan::new();
        p.add_step(
            "a",
            StudyOperation::AggregateContingencies,
            vec!["b".into()],
        )
        .unwrap();
        p.add_step(
            "b",
            StudyOperation::AggregateContingencies,
            vec!["a".into()],
        )
        .unwrap();
        p.add_step(
            "downstream",
            StudyOperation::AggregateContingencies,
            vec!["b".into()],
        )
        .unwrap();
        assert!(matches!(
            p.compile(),
            Err(StudyError::Cycle(ids))
                if ids.iter().map(String::as_str).collect::<Vec<_>>() == ["a", "b"]
        ));
    }

    #[test]
    fn rejects_duplicate_step_keys_before_graph_validation() {
        let serialized = r#"{
            "steps": {
                "x": {
                    "id": "x",
                    "operation": "normalize_network",
                    "dependencies": ["missing"]
                },
                "x": {
                    "id": "x",
                    "operation": "import_network",
                    "dependencies": []
                }
            }
        }"#;
        let error = serde_json::from_str::<StudyPlan>(serialized).unwrap_err();
        assert!(error.to_string().contains("duplicate study step key 'x'"));
    }

    #[test]
    fn rejects_unknown_source_field_instead_of_silently_dropping_it() {
        let serialized = r#"{
            "steps": {
                "source": {
                    "id": "source",
                    "operation": "import_network",
                    "dependencies": [],
                    "source": "case9.m"
                }
            }
        }"#;
        let error = serde_json::from_str::<StudyPlan>(serialized).unwrap_err();
        assert!(error.to_string().contains("unknown field `source`"));
    }

    #[test]
    fn reports_all_members_of_a_strongly_connected_component_only() {
        let mut plan = StudyPlan::new();
        plan.add_step(
            "a",
            StudyOperation::AggregateContingencies,
            vec!["b".into(), "c".into()],
        )
        .unwrap();
        plan.add_step(
            "b",
            StudyOperation::AggregateContingencies,
            vec!["a".into()],
        )
        .unwrap();
        plan.add_step(
            "c",
            StudyOperation::AggregateContingencies,
            vec!["b".into()],
        )
        .unwrap();
        plan.add_step(
            "d",
            StudyOperation::AggregateContingencies,
            vec!["c".into()],
        )
        .unwrap();

        assert!(matches!(
            plan.compile(),
            Err(StudyError::Cycle(ids))
                if ids == ["a".to_string(), "b".to_string(), "c".to_string()]
        ));
    }

    #[test]
    fn refuses_to_aggregate_contingencies_from_independent_base_cases() {
        let mut plan = StudyPlan::new();
        for suffix in ["one", "two"] {
            let import = format!("import-{suffix}");
            let normalize = format!("normalize-{suffix}");
            let matrix = format!("matrix-{suffix}");
            let power_flow = format!("power-flow-{suffix}");
            let outage = format!("outage-{suffix}");
            plan.add_step(import.clone(), StudyOperation::ImportNetwork, vec![])
                .unwrap();
            plan.add_step(
                normalize.clone(),
                StudyOperation::NormalizeNetwork,
                vec![import],
            )
            .unwrap();
            plan.add_step(
                matrix.clone(),
                StudyOperation::BuildAdmittance,
                vec![normalize],
            )
            .unwrap();
            plan.add_step(
                power_flow.clone(),
                StudyOperation::SolvePowerFlow,
                vec![matrix],
            )
            .unwrap();
            plan.add_step(
                outage.clone(),
                StudyOperation::RunContingencyAnalysis,
                vec![power_flow],
            )
            .unwrap();
        }
        plan.add_step(
            "aggregate",
            StudyOperation::AggregateContingencies,
            vec!["outage-one".into(), "outage-two".into()],
        )
        .unwrap();
        assert!(matches!(
            plan.compile(),
            Err(StudyError::ContingencyBaseCaseMismatch { .. })
        ));
    }

    #[test]
    fn rejects_backend_output_kind_mismatch() {
        struct WrongKindBackend;
        impl StudyBackend for WrongKindBackend {
            type Artifact = ArtifactKind;
            type Error = std::convert::Infallible;

            fn output_kind(&self, artifact: &Self::Artifact) -> ArtifactKind {
                *artifact
            }

            fn execute(
                &mut self,
                _step: &StudyStep,
                _inputs: &[(&str, &Self::Artifact)],
            ) -> Result<Self::Artifact, Self::Error> {
                Ok(ArtifactKind::Network)
            }
        }

        let mut plan = StudyPlan::new();
        plan.add_step("import", StudyOperation::ImportNetwork, vec![])
            .unwrap();
        plan.add_step(
            "normalize",
            StudyOperation::NormalizeNetwork,
            vec!["import".into()],
        )
        .unwrap();
        let report = plan.compile().unwrap().execute(&mut WrongKindBackend);
        assert!(matches!(
            report.failures().get("normalize"),
            Some(StudyExecutionError::OutputKindMismatch {
                expected: ArtifactKind::NormalizedNetwork,
                actual: ArtifactKind::Network,
                ..
            })
        ));
    }

    #[test]
    fn preserves_successful_contingency_when_a_sibling_fails() {
        struct OneOutageFails;
        impl StudyBackend for OneOutageFails {
            type Artifact = ArtifactKind;
            type Error = &'static str;

            fn output_kind(&self, artifact: &Self::Artifact) -> ArtifactKind {
                *artifact
            }

            fn execute(
                &mut self,
                step: &StudyStep,
                inputs: &[(&str, &Self::Artifact)],
            ) -> Result<Self::Artifact, Self::Error> {
                if step.id() == "outage-a" {
                    return Err("outage did not converge");
                }
                let _ = inputs;
                Ok(step.output_kind())
            }
        }

        let mut plan = StudyPlan::new();
        plan.add_step("net", StudyOperation::ImportNetwork, vec![])
            .unwrap();
        plan.add_step("norm", StudyOperation::NormalizeNetwork, vec!["net".into()])
            .unwrap();
        plan.add_step("mat", StudyOperation::BuildAdmittance, vec!["norm".into()])
            .unwrap();
        plan.add_step("pf", StudyOperation::SolvePowerFlow, vec!["mat".into()])
            .unwrap();
        plan.add_step(
            "outage-a",
            StudyOperation::RunContingencyAnalysis,
            vec!["pf".into()],
        )
        .unwrap();
        plan.add_step(
            "outage-b",
            StudyOperation::RunContingencyAnalysis,
            vec!["pf".into()],
        )
        .unwrap();
        plan.add_step(
            "summary",
            StudyOperation::AggregateContingencies,
            vec!["outage-a".into(), "outage-b".into()],
        )
        .unwrap();

        let report = plan.compile().unwrap().execute(&mut OneOutageFails);
        assert!(report.results().get("outage-b").is_some());
        assert!(report.results().get("summary").is_none());
        assert!(matches!(
            report.failures().get("outage-a"),
            Some(StudyExecutionError::Backend { .. })
        ));
        assert!(matches!(
            report.failures().get("summary"),
            Some(StudyExecutionError::DependencyFailed { dependencies, .. })
                if dependencies == &["outage-a".to_string()]
        ));
    }
}
