//! Typed, deterministic orchestration for multi-stage power-system studies.
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt,
};

pub type StudyStepId = String;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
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
    #[must_use]
    pub const fn input_kind(self) -> Option<ArtifactKind> {
        match self {
            Self::ImportNetwork => None,
            Self::NormalizeNetwork => Some(ArtifactKind::Network),
            Self::BuildAdmittance | Self::SolveOptimalPowerFlow => {
                Some(ArtifactKind::NormalizedNetwork)
            }
            Self::SolvePowerFlow => Some(ArtifactKind::AdmittanceMatrices),
            Self::RunContingencyAnalysis => Some(ArtifactKind::PowerFlowSolution),
            Self::AggregateContingencies => Some(ArtifactKind::ContingencyResults),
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

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct StudyPlan {
    steps: BTreeMap<StudyStepId, StudyStep>,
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

            let expected = step.operation.input_kind();
            if expected.is_none() && !step.dependencies.is_empty() {
                return Err(StudyError::UnexpectedDependencies(step.id.clone()));
            }
            if expected.is_some() && step.dependencies.is_empty() {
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
            return Err(StudyError::Cycle(cycle_members(
                &self.steps,
                &unresolved,
            )));
        }
        Ok(ordered)
    }

    fn validate_artifact_types(&self) -> Result<(), StudyError> {
        for step in self.steps.values() {
            if let Some(expected) = step.operation.input_kind() {
                for dependency in &step.dependencies {
                    let actual = self.steps[dependency].output_kind();
                    if actual != expected {
                        return Err(StudyError::ArtifactTypeMismatch {
                            step: step.id.clone(),
                            dependency: dependency.clone(),
                            expected,
                            actual,
                        });
                    }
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
    let mut state = BTreeMap::<StudyStepId, u8>::new();
    let mut path = Vec::<StudyStepId>::new();
    let mut cyclic = BTreeSet::<StudyStepId>::new();

    for start in candidates {
        if state.get(start).copied().unwrap_or(0) != 0 {
            continue;
        }

        state.insert(start.clone(), 1);
        path.push(start.clone());
        let mut frames = vec![(start.clone(), 0_usize)];

        while !frames.is_empty() {
            let frame_index = frames.len() - 1;
            let node = frames[frame_index].0.clone();
            let next_dependency = frames[frame_index].1;
            let dependencies = &steps[&node].dependencies;
            if next_dependency == dependencies.len() {
                state.insert(node, 2);
                frames.pop();
                path.pop();
                continue;
            }

            let dependency = dependencies[next_dependency].clone();
            frames[frame_index].1 += 1;
            if !candidates.contains(&dependency) {
                continue;
            }

            match state.get(&dependency).copied().unwrap_or(0) {
                0 => {
                    state.insert(dependency.clone(), 1);
                    path.push(dependency.clone());
                    frames.push((dependency, 0));
                }
                1 => {
                    if let Some(cycle_start) = path.iter().position(|id| id == &dependency) {
                        cyclic.extend(path[cycle_start..].iter().cloned());
                    }
                }
                _ => {}
            }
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

    fn execute(
        &mut self,
        step: &StudyStep,
        inputs: &[(&str, &Self::Artifact)],
    ) -> Result<Self::Artifact, Self::Error>;
}

/// Artifacts produced by a completed study execution.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct StudyResults<A> {
    artifacts: BTreeMap<StudyStepId, A>,
}
impl<A> StudyResults<A> {
    #[must_use]
    pub fn get(&self, step: &str) -> Option<&A> {
        self.artifacts.get(step)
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
    pub fn into_artifacts(self) -> BTreeMap<StudyStepId, A> {
        self.artifacts
    }
}

/// Failure returned by the backend while executing a particular study step.
#[derive(Debug)]
pub enum StudyExecutionError<E> {
    Backend {
        step: StudyStepId,
        source: E,
    },
    MissingArtifact {
        step: StudyStepId,
        dependency: StudyStepId,
    },
}
impl<E: fmt::Display> fmt::Display for StudyExecutionError<E> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Backend { step, source } => write!(f, "study step '{step}' failed: {source}"),
            Self::MissingArtifact { step, dependency } => write!(
                f,
                "study step '{step}' has no artifact from dependency '{dependency}'"
            ),
        }
    }
}
impl<E: std::error::Error + 'static> std::error::Error for StudyExecutionError<E> {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Backend { source, .. } => Some(source),
            Self::MissingArtifact { .. } => None,
        }
    }
}

impl CompiledStudy {
    /// Execute each stage once, passing the artifacts produced by its declared
    /// dependencies to the backend. Execution stops at the first backend
    /// error; no partial result is returned.
    pub fn execute<B: StudyBackend>(
        &self,
        backend: &mut B,
    ) -> Result<StudyResults<B::Artifact>, StudyExecutionError<B::Error>> {
        let mut artifacts = BTreeMap::new();
        for step in &self.steps {
            let mut inputs = Vec::with_capacity(step.dependencies.len());
            for id in &step.dependencies {
                let artifact =
                    artifacts
                        .get(id)
                        .ok_or_else(|| StudyExecutionError::MissingArtifact {
                            step: step.id.clone(),
                            dependency: id.clone(),
                        })?;
                inputs.push((id.as_str(), artifact));
            }
            let artifact =
                backend
                    .execute(step, &inputs)
                    .map_err(|source| StudyExecutionError::Backend {
                        step: step.id.clone(),
                        source,
                    })?;
            artifacts.insert(step.id.clone(), artifact);
        }
        Ok(StudyResults { artifacts })
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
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
        expected: ArtifactKind,
        actual: ArtifactKind,
    },
    Cycle(Vec<StudyStepId>),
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
                "step '{step}' expects {expected:?} from '{dependency}', found {actual:?}"
            ),
            Self::Cycle(ids) => write!(
                f,
                "study graph contains a cycle involving: {}",
                ids.join(", ")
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
        let result = p.compile().unwrap().execute(&mut EchoBackend).unwrap();
        assert_eq!(result.len(), 2);
        assert!(
            result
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
}
