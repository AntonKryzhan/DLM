use super::{async_core::Graph, *};
use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Target {
    Function(usize),
    Record(usize),
    FnPtr,
    Trusted,
    Lock,
    Parallel,
    Blocking,
    Spawn,
    SpawnFuture,
    Intrinsic,
}

impl Target {
    // These operands denote declarations, even when a local has the same name.
    pub fn callback(self) -> Option<usize> {
        match self {
            Self::FnPtr | Self::Trusted | Self::Blocking => Some(0),
            Self::Spawn | Self::Lock => Some(1),
            Self::Parallel => Some(4),
            _ => None,
        }
    }
}

// IDs index the original declarations, including their contracts and source identity.
pub(super) struct Symbols(BTreeMap<String, Target>);

impl Symbols {
    pub fn new(unit: &Unit) -> Self {
        let functions = unit
            .functions
            .iter()
            .enumerate()
            .map(|(i, f)| (f.name.clone(), Target::Function(i)));
        let records = unit
            .records
            .iter()
            .enumerate()
            .map(|(i, r)| (r.name.clone(), Target::Record(i)));
        Self(functions.chain(records).collect())
    }

    pub fn declares(&self, name: &str) -> bool {
        self.0.contains_key(name)
    }

    pub fn resolve(&self, name: &str, args: &[Expr]) -> Target {
        if let Some(target) = self.0.get(name) {
            return *target;
        }
        match name {
            "fn_ptr" => Target::FnPtr,
            "call_trusted" => Target::Trusted,
            "mutex_with" | "rw_read" | "rw_write" => Target::Lock,
            "parallel_for" | "parallel_for_dag" | "parallel_map" | "parallel_map_into" | "parallel_scatter_into" => Target::Parallel,
            "spawn_blocking" => Target::Blocking,
            "spawn" if matches!(args.get(1).and_then(|a| a.ty.as_ref()), Some(Ty::Future(_))) => {
                Target::SpawnFuture
            }
            "spawn" => Target::Spawn,
            _ => Target::Intrinsic,
        }
    }

    pub fn function_id(&self, name: &str) -> Option<usize> {
        match self.0.get(name) {
            Some(Target::Function(id)) => Some(*id),
            _ => None,
        }
    }

    pub fn record_id(&self, name: &str) -> Option<usize> {
        match self.0.get(name) {
            Some(Target::Record(id)) => Some(*id),
            _ => None,
        }
    }
}

pub(super) struct ExecutionPlan {
    pub symbols: Symbols,
    pub ordinary: Option<bridge::Bridge>,
    graphs: Result<Vec<Option<Arc<Graph>>>, Diagnostic>,
}

impl ExecutionPlan {
    pub fn new(m: &Mir) -> Self {
        let symbols = Symbols::new(&m.unit);
        match bridge::lower(&m.unit) {
            Ok(ordinary) => Self::prepare(m, symbols, ordinary),
            Err(errors) => Self {
                symbols,
                ordinary: None,
                graphs: Err(errors.into_iter().next().unwrap_or_else(|| error(1, "invalid ordinary bridge"))),
            },
        }
    }

    pub fn prepare(m: &Mir, symbols: Symbols, ordinary: Option<bridge::Bridge>) -> Self {
        let graphs = m
            .unit
            .functions
            .iter()
            .enumerate()
            .map(|(id, f)| {
                if f.body.is_none() && !f.async_ {
                    return Ok(None);
                }
                async_core::lower(id, &m.unit, &symbols).map(|g| Some(Arc::new(g)))
            })
            .collect();
        Self { symbols, ordinary, graphs }
    }

    pub fn verify(&self) -> Result<(), Diagnostic> {
        self.graphs.as_ref().map(|_| ()).map_err(Clone::clone)
    }

    pub fn graph(&self, name: &str) -> Option<&Arc<Graph>> {
        self.graph_by_id(self.symbols.function_id(name)?)
    }

    pub fn graph_by_id(&self, id: usize) -> Option<&Arc<Graph>> {
        self.graphs.as_ref().ok()?.get(id)?.as_ref()
    }

    pub fn function<'a>(&self, m: &'a Mir, name: &str) -> Option<&'a Function> {
        self.symbols
            .function_id(name)
            .map(|id| &m.unit.functions[id])
    }

    pub fn record<'a>(&self, m: &'a Mir, name: &str) -> Option<&'a Record> {
        self.symbols.record_id(name).map(|id| &m.unit.records[id])
    }
}
