use std::sync::atomic::AtomicBool;
use std::sync::{Arc, RwLock};

use tokio::sync::Mutex;

use crate::ai::engine_hub::EngineHub;
use crate::ai::registry::ModelPluginInfo;
use crate::db::DbManager;
use crate::export::ExportManager;

#[derive(Clone)]
pub struct AppState {
    pub db: Arc<DbManager>,
    pub model_registry: Arc<RwLock<Vec<ModelPluginInfo>>>,
    pub engine_hub: Arc<EngineHub>,
    pub pipeline_cancel: Arc<AtomicBool>,
    pub pipeline_lock: Arc<Mutex<()>>,
    pub export_manager: Arc<ExportManager>,
}
