//! `docs.starter_kit`: the kit card and its yes. Only the setup flow submits
//! it; a model is never offered it. It always asks first, and its files are
//! one change that Undo removes.

use std::path::PathBuf;

use async_trait::async_trait;
use serde_json::Value;

use crate::tool::{ActionPlan, Outcome, Tool, ToolError};

pub const STARTER_KIT: &str = "docs.starter_kit";

pub struct StarterKit {
    #[allow(dead_code)]
    home: PathBuf,
}

impl StarterKit {
    pub fn new(home: PathBuf) -> Self {
        StarterKit { home }
    }
}

#[async_trait]
impl Tool for StarterKit {
    fn name(&self) -> &'static str {
        STARTER_KIT
    }
    fn action(&self) -> &'static str {
        STARTER_KIT
    }
    fn schema(&self) -> Value {
        serde_json::json!({"type": "object"})
    }
    async fn plan(&self, _args: &Value) -> Result<ActionPlan, ToolError> {
        todo!("slice 1")
    }
    async fn apply(&self, _plan: &ActionPlan, _args: &Value) -> Result<Outcome, ToolError> {
        todo!("slice 1")
    }
}
