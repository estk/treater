pub mod aggregate;
pub mod ast;
pub mod complete;
pub mod dedup;
pub mod dsl;
pub mod parse;
pub mod rex;
pub mod sort;
pub mod timechart;
pub mod top;

use crate::model::entry::Value;
use crate::model::store::VecStore;

/// Column definition for aggregate table output.
#[derive(Debug, Clone)]
pub struct ColumnDef {
    pub name: String,
    pub alignment: ColumnAlignment,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColumnAlignment {
    Left,
    Right,
}

/// A table of aggregated results (produced by stats, top, timechart, etc.).
#[derive(Debug, Clone)]
pub struct AggregateTable {
    pub columns: Vec<ColumnDef>,
    pub rows: Vec<Vec<Value>>,
}

impl AggregateTable {
    pub fn new(columns: Vec<ColumnDef>) -> Self {
        Self {
            columns,
            rows: Vec::new(),
        }
    }

    pub fn push_row(&mut self, row: Vec<Value>) {
        debug_assert_eq!(row.len(), self.columns.len());
        self.rows.push(row);
    }

    pub fn num_rows(&self) -> usize {
        self.rows.len()
    }

    pub fn num_cols(&self) -> usize {
        self.columns.len()
    }
}

/// The result of evaluating a query pipeline.
#[derive(Debug, Clone)]
pub enum QueryResult {
    /// Filtered/sorted/deduped entry IDs -- renders in the log view.
    Entries(Vec<usize>),
    /// Aggregation output -- renders in the table view.
    Aggregate(AggregateTable),
}

/// Input to a pipeline stage.
pub enum StageInput {
    EntryIds(Vec<usize>),
    Table(AggregateTable),
}

/// Output from a pipeline stage.
#[derive(Debug)]
pub enum StageOutput {
    EntryIds(Vec<usize>),
    Table(AggregateTable),
}

/// A single composable stage in a query pipeline.
pub trait PipelineStage: Send + Sync {
    fn apply(&self, input: StageInput, store: &VecStore) -> Result<StageOutput, String>;
    fn description(&self) -> String;
}

/// A sequence of pipeline stages that transform filtered entry IDs into a QueryResult.
pub struct QueryPipeline {
    stages: Vec<Box<dyn PipelineStage>>,
}

impl QueryPipeline {
    pub fn new() -> Self {
        Self { stages: Vec::new() }
    }

    pub fn push(&mut self, stage: Box<dyn PipelineStage>) {
        self.stages.push(stage);
    }

    pub fn is_empty(&self) -> bool {
        self.stages.is_empty()
    }

    /// Execute all stages in sequence, starting from the given entry IDs.
    pub fn execute(&self, entry_ids: Vec<usize>, store: &VecStore) -> Result<QueryResult, String> {
        let mut current = StageInput::EntryIds(entry_ids);

        for stage in &self.stages {
            current = match stage.apply(current, store)? {
                StageOutput::EntryIds(ids) => StageInput::EntryIds(ids),
                StageOutput::Table(table) => StageInput::Table(table),
            };
        }

        match current {
            StageInput::EntryIds(ids) => Ok(QueryResult::Entries(ids)),
            StageInput::Table(table) => Ok(QueryResult::Aggregate(table)),
        }
    }

    /// Collect descriptions from all stages.
    pub fn descriptions(&self) -> Vec<String> {
        self.stages.iter().map(|s| s.description()).collect()
    }
}

impl Default for QueryPipeline {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aggregate_table_basics() {
        let mut table = AggregateTable::new(vec![
            ColumnDef {
                name: "name".to_string(),
                alignment: ColumnAlignment::Left,
            },
            ColumnDef {
                name: "count".to_string(),
                alignment: ColumnAlignment::Right,
            },
        ]);

        assert_eq!(table.num_cols(), 2);
        assert_eq!(table.num_rows(), 0);

        table.push_row(vec![Value::String("foo".to_string()), Value::Integer(42)]);
        assert_eq!(table.num_rows(), 1);
    }

    #[test]
    fn empty_pipeline_passes_through() {
        let pipeline = QueryPipeline::new();
        assert!(pipeline.is_empty());

        let store = VecStore::new();
        let result = pipeline.execute(vec![0, 1, 2], &store).unwrap();
        match result {
            QueryResult::Entries(ids) => assert_eq!(ids, vec![0, 1, 2]),
            QueryResult::Aggregate(_) => panic!("expected Entries"),
        }
    }
}
