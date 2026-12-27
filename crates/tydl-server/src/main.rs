//! TYDL server entrypoint: healthcheck mode, startup recovery, GPU probe, Axum router,
//! hardened security headers, static file serving, and graceful shutdown.

mod api;
mod capabilities;
mod config;
mod db;
mod error;
mod ffmpeg;
mod invidious;
mod jobs;
mod retention;
mod scheduler;
mod security;
mod state;
mod ytdlp;
mod zip_pkg;

use std::net::SocketAddr;
use std::time::Duration;

use axum::http::header::{
    CONTENT_SECURITY_POLICY, REFERRER_POLICY, STRICT_TRANSPORT_SECURITY, X_CONTENT_TYPE_OPTIONS,
    X_FRAME_OPTIONS,
};
use axum::http::{HeaderName, HeaderValue};
use axum::routing::{get, post};
use axum::Router;
use tokio_util::sync::CancellationToken;
use tower_http::limit::RequestBodyLimitLayer;
use tower_http::services::{ServeDir, ServeFile};
use tower_http::set_header::SetResponseHeaderLayer;
use tracing_subscriber::EnvFilter;

use crate::capabilities::probe_capabilities;
use crate::config::AppConfig;
use crate::db::Database;
use crate::retention::run_cleanup_worker;
use crate::state::AppState;

#[tokio::main]
async fn main() {
    if std::env::args().any(|a| a == "--healthcheck") {
        let code = run_healthcheck().await;
        std::process::exit(code);
    }

    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| EnvFilter::new("tydl_server=info,tower_http=warn")),
        )
        .init();

    if let Err(err) = run().await {
        tracing::error!(error = %err, "TYDL server exited with error");
        std::process::exit(1);
    }
}

async fn run_healthcheck() -> i32 {
    let client = match reqwest::Client::builder()
        .timeout(Duration::from_secs(4))
        .build()
    {
        Ok(c) => c,
        Err(_) => return 1,
    };
    match client.get("http://127.0.0.1:8080/api/health").send().await {
        Ok(resp) if resp.status().is_success() => 0,
        _ => 1,
    }
}

async fn run() -> Result<(), String> {
    let config = AppConfig::from_env()?;

    tokio::fs::create_dir_all(&config.data_dir)
        .await
        .map_err(|e| format!("Failed to create data directory: {e}"))?;
    tokio::fs::create_dir_all(config.jobs_dir())
        .await
        .map_err(|e| format!("Failed to create jobs directory: {e}"))?;
    tokio::fs::create_dir_all(config.cache_dir())
        .await
        .map_err(|e| format!("Failed to create cache directory: {e}"))?;

    let db = Database::open(&config.db_path())?;
    match db.fail_interrupted_jobs(config.retention_minutes) {
        Ok(interrupted) if interrupted > 0 => {
            tracing::info!(count = interrupted, "marked interrupted jobs from previous run");
        }
        Ok(_) => {}
        Err(e) => tracing::warn!(error = %e, "failed marking interrupted jobs on startup"),
    }

    let caps = probe_capabilities(&config).await;
    let bind_addr = config.bind_addr;
    let static_dir = config.static_dir.clone();
    tracing::info!(
        max_parallel_downloads = config.max_parallel_downloads,
        max_parallel_gpu_encodings = config.max_parallel_gpu_encodings,
        max_parallel_cpu_encodings = config.max_parallel_cpu_encodings,
        max_concurrent_jobs = config.max_concurrent_jobs,
        nvenc_available = caps.nvenc_available,
        "initialized processing concurrency scheduler"
    );
    let state = AppState::new(config, db, caps);

    let shutdown = CancellationToken::new();
    let cleanup_state = state.clone();
    let cleanup_shutdown = shutdown.clone();
    let cleanup_handle = tokio::spawn(async move {
        run_cleanup_worker(cleanup_state, cleanup_shutdown).await;
    });

    let index_file = static_dir.join("index.html");
    let static_service = ServeDir::new(&static_dir).fallback(ServeFile::new(index_file));

    let api_router = Router::new()
        .route("/health", get(api::health))
        .route("/jobs", post(api::create_job))
        .route("/jobs/{id}", get(api::get_job))
        .route("/jobs/{id}/events", get(api::job_events))
        .route("/jobs/{id}/download", get(api::download_output))
        .route("/jobs/{id}/direct", get(api::direct_redirect))
        .route("/jobs/{id}/fallback", post(api::fallback_to_server))
        .route("/jobs/{id}/cancel", post(api::cancel_job))
        .route("/jobs/{id}/heartbeat", post(api::heartbeat));

    let csp = "default-src 'self'; script-src 'self' 'wasm-unsafe-eval'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; font-src 'self'; connect-src 'self'; object-src 'none'; base-uri 'self'; form-action 'self'; frame-ancestors 'none'; upgrade-insecure-requests";

    let app = Router::new()
        .nest("/api", api_router)
        .fallback_service(static_service)
        .layer(RequestBodyLimitLayer::new(128 * 1024))
        .layer(SetResponseHeaderLayer::overriding(
            X_CONTENT_TYPE_OPTIONS,
            HeaderValue::from_static("nosniff"),
        ))
        .layer(SetResponseHeaderLayer::overriding(
            X_FRAME_OPTIONS,
            HeaderValue::from_static("DENY"),
        ))
        .layer(SetResponseHeaderLayer::overriding(
            REFERRER_POLICY,
            HeaderValue::from_static("no-referrer"),
        ))
        .layer(SetResponseHeaderLayer::overriding(
            STRICT_TRANSPORT_SECURITY,
            HeaderValue::from_static("max-age=31536000; includeSubDomains"),
        ))
        .layer(SetResponseHeaderLayer::overriding(
            HeaderName::from_static("permissions-policy"),
            HeaderValue::from_static("camera=(), microphone=(), geolocation=(), payment=()"),
        ))
        .layer(SetResponseHeaderLayer::overriding(
            HeaderName::from_static("cross-origin-opener-policy"),
            HeaderValue::from_static("same-origin"),
        ))
        .layer(SetResponseHeaderLayer::overriding(
            HeaderName::from_static("cross-origin-resource-policy"),
            HeaderValue::from_static("same-origin"),
        ))
        .layer(SetResponseHeaderLayer::overriding(
            CONTENT_SECURITY_POLICY,
            HeaderValue::from_static(csp),
        ))
        .with_state(state.clone());

    let listener = tokio::net::TcpListener::bind(bind_addr)
        .await
        .map_err(|e| format!("Failed to bind {bind_addr}: {e}"))?;

    tracing::info!(addr = %bind_addr, "TYDL server listening");

    axum::serve(
        listener,
        app.into_make_service_with_connect_info::<SocketAddr>(),
    )
    .with_graceful_shutdown(shutdown_signal(shutdown.clone(), state))
    .await
    .map_err(|e| format!("Server error: {e}"))?;

    shutdown.cancel();
    if let Err(e) = cleanup_handle.await {
        tracing::warn!(error = %e, "retention worker join error");
    }
    Ok(())
}

async fn shutdown_signal(token: CancellationToken, state: AppState) {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };

    #[cfg(unix)]
    let terminate = async {
        if let Ok(mut sig) =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        {
            sig.recv().await;
        }
    };

    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        _ = ctrl_c => {},
        _ = terminate => {},
    }
    tracing::info!("shutdown signal received; cancelling active jobs");
    state.cancel_all_jobs();
    token.cancel();
}
