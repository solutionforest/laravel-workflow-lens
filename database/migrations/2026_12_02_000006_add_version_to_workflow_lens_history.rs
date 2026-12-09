//! Workflow Lens: which code version finished a run. Registered by [`crate::WorkflowLens`].

use laravel::db::Connection;

pub(crate) async fn migrate(connection: &Connection) -> laravel::Result<()> {
    crate::history::add_version_column(connection).await
}
