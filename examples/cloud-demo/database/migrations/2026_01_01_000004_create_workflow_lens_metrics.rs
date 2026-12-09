use laravel::db::Connection;

pub async fn migrate(connection: &Connection) -> laravel::Result<()> {
    laravel_workflow_lens::metrics::migrate(connection).await
}
