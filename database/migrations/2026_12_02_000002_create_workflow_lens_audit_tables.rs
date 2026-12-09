//! Workflow Lens: the `audit` tables. Registered by [`crate::WorkflowLens`].

use laravel::db::Connection;

pub(crate) async fn migrate(connection: &Connection) -> laravel::Result<()> {
    crate::audit::migrate(connection).await
}
