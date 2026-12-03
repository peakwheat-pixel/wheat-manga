use std::sync::{Arc, RwLock};

use crate::ai::registry::ModelPluginInfo;
use crate::db::DbManager;

#[derive(Clone)]
pub struct AppState {
    pub db: Arc<DbManager>,
    pub model_registry: Arc<RwLock<Vec<ModelPluginInfo>>>,
}
