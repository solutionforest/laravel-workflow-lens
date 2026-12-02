use laravel::db::AnyConnection;

pub async fn migrate(connection: &AnyConnection) -> laravel::Result<()> {
    laravel_workflow_lens::metrics::migrate(connection).await
}
