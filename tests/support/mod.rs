/// A PostgreSQL database the tests may copy, `PLUGINKIT_TEST_DATABASE_URL` or a local default.
pub fn test_database() -> String {
    std::env::var("PLUGINKIT_TEST_DATABASE_URL")
        .unwrap_or_else(|_| "postgres://postgres:password@127.0.0.1:5432/pluginkit_test".to_owned())
}
