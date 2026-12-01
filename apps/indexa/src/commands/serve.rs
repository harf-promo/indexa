use anyhow::Result;
use indexa_core::config::Config;
use std::sync::Arc;

use super::helpers::{build_embedder, build_llm, require_index_db};

pub(crate) async fn cmd_serve(
    port: u16,
    host: String,
    embed_model_flag: Option<String>,
    llm_model_flag: Option<String>,
    cfg: &Config,
    config_path: &std::path::Path,
) -> Result<()> {
    // Enable the web "Update now" button for CLI serve users.
    // The update replaces the binary on disk; the user must restart `indexa serve` manually
    // (unlike the desktop app which calls app.restart()). Gated on this var so the endpoint
    // stays disabled in headless/library contexts that embed indexa_web::serve directly.
    #[allow(unused_unsafe)]
    unsafe {
        std::env::set_var("INDEXA_WEB_ALLOW_UPDATE", "1");
    }

    let Some(db_path) = require_index_db()? else {
        return Ok(());
    };

    let store = indexa_core::store::Store::open(&db_path)?;

    // Keep the running embedder, freshness checks, and stored vector provenance on the same
    // model. Settings still read and write the original config file through `config_path`.
    let mut runtime_config = cfg.clone();
    if let Some(model) = embed_model_flag {
        runtime_config.embedding.model = model;
    }
    let embedder: Arc<dyn indexa_embed::Embedder + Send + Sync + 'static> =
        Arc::from(build_embedder(&runtime_config, None)?);
    let llm: Arc<dyn indexa_llm::Generator + Send + Sync + 'static> =
        Arc::from(build_llm(cfg, llm_model_flag.as_deref())?);

    // Save through the same file the settings were read from (`--config`), not the default.
    indexa_web::serve_with_config_path(
        port,
        &host,
        store,
        embedder,
        llm,
        runtime_config,
        config_path.to_path_buf(),
    )
    .await
}
