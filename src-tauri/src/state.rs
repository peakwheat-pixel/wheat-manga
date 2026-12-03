use std::sync::Arc;

use crate::db::DbManager;

#[derive(Clone)]
pub struct AppState {
    pub db: Arc<DbManager>,
}
