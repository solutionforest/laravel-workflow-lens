//! Workflow Lens: which code version finished a run. Registered by [`crate::WorkflowLens`].

use laravel::db::AnyConnection;

pub(crate) async fn migrate(connection: &AnyConnection) -> laravel::Result<()> {
    crate::history::add_version_column(connection).await
}
