//! Workflow Lens: the `workers` table. Registered by [`crate::WorkflowLens`].

use laravel::db::Connection;

pub(crate) async fn migrate(connection: &Connection) -> laravel::Result<()> {
    crate::workers::migrate(connection).await
}
