//! Workflow Lens: the `history` tables. Registered by [`crate::WorkflowLens`].

use laravel::db::AnyConnection;

pub(crate) async fn migrate(connection: &AnyConnection) -> laravel::Result<()> {
    crate::history::migrate(connection).await
}
