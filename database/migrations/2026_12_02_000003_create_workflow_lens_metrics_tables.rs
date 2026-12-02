//! Workflow Lens: the `metrics` tables. Registered by [`crate::WorkflowLens`].

use laravel::db::AnyConnection;

pub(crate) async fn migrate(connection: &AnyConnection) -> laravel::Result<()> {
    crate::metrics::migrate(connection).await
}
