//! Workflow Lens: the `history` tables. Registered by [`crate::WorkflowLens`].

use laravel::db::Connection;

pub(crate) async fn migrate(connection: &Connection) -> laravel::Result<()> {
    crate::history::migrate(connection).await
}
