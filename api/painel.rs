use tower::ServiceBuilder;
use tower_panel::{Estado, config::Config, router};
use vercel_runtime::Error;
use vercel_runtime::axum::VercelLayer;

#[tokio::main]
async fn main() -> Result<(), Error> {
    let app = ServiceBuilder::new()
        .layer(VercelLayer::new())
        .service(router(Estado::novo(Config::from_env())));
    vercel_runtime::run(app).await
}
