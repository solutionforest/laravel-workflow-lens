//! Workflow Lens: the `metrics` tables. Registered by [`crate::WorkflowLens`].

use laravel::db::Connection;

pub(crate) async fn migrate(connection: &Connection) -> laravel::Result<()> {
    crate::metrics::migrate(connection).await
}
