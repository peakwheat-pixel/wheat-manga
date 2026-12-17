pub mod backup;
pub(crate) mod builtin_templates;
pub mod folder_chapters;
pub mod backup_restore;
pub mod models;
pub mod models_pipeline;
pub mod models_workbench;
pub mod paths;
pub mod pool;
pub mod repo_books;
pub mod repo_books_meta;
pub(crate) mod repo_archive_order;
pub mod repo_chapters;
pub mod repo_export_queries;
pub mod repo_glossary;
pub mod repo_issues;
pub mod repo_page_status;
pub mod repo_pipeline_commits;
pub mod repo_reading;
pub(crate) mod repo_reading_order;
pub mod repo_relocate;
mod repo_relocate_match;
pub mod repo_relocate_prefix;
pub mod repo_regions;
pub mod repo_settings;
pub mod repo_tags;
pub mod repo_workbench;
pub mod repo_workbench_sync;
pub mod schema;
mod schema_migrate;
pub mod typeset_defaults;
mod source_guard;
mod restore_validation;
pub(crate) mod restore_swap;

pub use pool::DbManager;

#[cfg(test)]
mod backup_limit_tests;
#[cfg(test)]
mod restore_schema_tests;
#[cfg(test)]
mod safety_tests;
#[cfg(test)]
mod source_guard_tests;
