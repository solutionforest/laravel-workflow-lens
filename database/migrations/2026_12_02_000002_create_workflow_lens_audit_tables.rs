//! Workflow Lens: the `audit` tables. Registered by [`crate::WorkflowLens`].

use laravel::db::AnyConnection;

pub(crate) async fn migrate(connection: &AnyConnection) -> laravel::Result<()> {
    crate::audit::migrate(connection).await
}
