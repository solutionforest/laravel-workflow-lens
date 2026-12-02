use laravel::db::AnyConnection;

pub async fn migrate(connection: &AnyConnection) -> laravel::Result<()> {
    workflow_lens::metrics::migrate(connection).await
}
