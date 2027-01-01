#[cfg(feature = "mobile-ipc")]
mod mobile_sandbox;
#[cfg(feature = "mobile-ipc")]
pub mod mobile_ipc;
pub mod review;
pub mod ai;
pub mod auth;
pub mod catalog;
pub mod chapter;
pub mod contributions;
pub mod doc_io;
pub mod library;
pub mod routes;
pub mod store;
pub mod vector;

use crate::auth::AuthManager;
use crate::catalog::ExactSearchEngine;
use crate::routes::api_error_response;
use crate::store::{
    ApiError, BookSummary, ImageRegistry, TocCache, direct_folders, is_symlink,
    load_site_book_stored, local_summary, site_summary_from_stored,
};
use crate::vector::{Embedder, VectorEngine};
use axum::Router;
use axum::body::Body;
use axum::extract::{DefaultBodyLimit, Request, State};
use axum::http::{HeaderValue, Method, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::Response;
use axum::routing::{get, patch, post};
use http_body_util::{BodyExt, Limited};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, RwLock};

pub const DEFAULT_BODY_LIMIT: usize = 512 * 1024;
pub const AI_JSON_BODY_LIMIT: usize = 2 * 1024 * 1024;
pub const DEFAULT_CSP: &str = "default-src 'self'; frame-ancestors 'none'; object-src 'none'; base-uri 'none'; form-action 'self'";

pub struct AppConfig {
    pub app_root: PathBuf,
    pub web_dir: PathBuf,
    pub data_dir: PathBuf,
    pub books_dir: PathBuf,
    pub workspace: Option<PathBuf>,
    pub direct: bool,
    pub embedder: Option<Arc<dyn Embedder>>,
    pub vector_readonly: bool,
}

pub struct AppState {
    pub app_root: PathBuf,
    pub web_dir: PathBuf,
    pub data_dir: PathBuf,
    pub books_dir: PathBuf,
    pub workspace: Option<PathBuf>,
    pub direct: bool,
    pub shared_library_addr: Option<std::net::SocketAddr>,
    /// The actual listener transport, never derived from forwarding headers.
    pub shared_library_https: bool,
    pub auth: AuthManager,
    pub library: Option<library::Library>,
    pub toc_cache: TocCache,
    pub image_registry: ImageRegistry,
    pub vector_engine: Arc<VectorEngine>,
    pub exact_search: Arc<ExactSearchEngine>,
    pub ai_files: Arc<doc_io::GeneratedFileStore>,
    pub ai_rate_limiter: Arc<ai::AiRateLimiter>,
    #[cfg(feature = "mobile-ipc")]
    pub(crate) context_only: bool,
    pub ai_enabled: bool,
    pub ai_private_local_mode: bool,
    pub ai_inflight: Arc<tokio::sync::Semaphore>,
    pub write_lock: Mutex<()>,
}

impl AppState {
    pub fn from_config(cfg: AppConfig) -> Arc<Self> {
        let account_path = cfg.data_dir.join("account.json");
        let vector_engine = match cfg.embedder {
            Some(emb) => {
                VectorEngine::with_embedder_options(cfg.data_dir.clone(), emb, cfg.vector_readonly)
            }
            None => VectorEngine::from_env_with_options(cfg.data_dir.clone(), cfg.vector_readonly),
        };
        Arc::new(Self {
            app_root: cfg.app_root,
            web_dir: cfg.web_dir,
            data_dir: cfg.data_dir,
            books_dir: cfg.books_dir,
            workspace: cfg.workspace,
            direct: cfg.direct,
            shared_library_addr: None,
            shared_library_https: false,
            auth: AuthManager::new(account_path),
            library: None,
            toc_cache: RwLock::new(HashMap::new()),
            image_registry: RwLock::new(HashMap::new()),
            vector_engine,
            exact_search: Arc::new(ExactSearchEngine::new()),
            ai_files: Arc::new(doc_io::GeneratedFileStore::default()),
            ai_rate_limiter: Arc::new(ai::AiRateLimiter::default()),
            #[cfg(feature = "mobile-ipc")]
            context_only: false,
            ai_enabled: std::env::var("OBL_ENABLE_AI").is_ok_and(|v| v == "1"),
            ai_private_local_mode: false,
            ai_inflight: Arc::new(tokio::sync::Semaphore::new(4)),
            write_lock: Mutex::new(()),
        })
    }

    /// Collects all local workspace books and site books (including unpublished drafts) for indexing.
    /// Query-time filtering strictly enforces per-request visibility and admin permissions.
    pub fn all_indexable_books(&self) -> Vec<(PathBuf, BookSummary)> {
        let mut items = Vec::new();
        let local_root = if self.direct {
            Some(self.books_dir.as_path())
        } else {
            self.workspace.as_deref()
        };
        if let Some(root_dir) = local_root {
            for folder in direct_folders(root_dir, &self.app_root) {
                if let Ok(Some(sum)) = local_summary(&folder, None, self.direct) {
                    items.push((folder, sum));
                }
            }
        }
        if self.direct {
            return items;
        }
        if let Ok(entries) = std::fs::read_dir(&self.books_dir) {
            let mut dirs: Vec<PathBuf> = entries
                .filter_map(|e| e.ok())
                .map(|e| e.path())
                .filter(|p| {
                    p.is_dir()
                        && !is_symlink(p)
                        && p.file_name()
                            .and_then(|s| s.to_str())
                            .map(|n| !n.starts_with('.'))
                            .unwrap_or(false)
                })
                .collect();
            dirs.sort();
            for dir in dirs {
                if let Ok(stored) = load_site_book_stored(&dir) {
                    let sum = site_summary_from_stored(&dir, &stored);
                    items.push((dir, sum));
                }
            }
        }
        items
    }
}

fn origin_matches_host(origin: &str, host: &str) -> bool {
    let Some((_, rest)) = origin.split_once("://") else {
        return false;
    };
    let origin_authority = rest.split('/').next().unwrap_or("");
    origin_authority.eq_ignore_ascii_case(host.trim())
}

async fn security_guard(State(state): State<Arc<AppState>>, req: Request, next: Next) -> Response {
    let mut req = req;
    if let Some(addr) = state.shared_library_addr {
        // Only origin-form requests, not absolute-form proxy request targets.
        let allowed = req.uri().scheme().is_none() && req.uri().authority().is_none()
            && req.extensions().get::<axum::extract::ConnectInfo<std::net::SocketAddr>>()
                .is_some_and(|peer| routes::is_shared_library_request(addr, peer.0, req.headers(), state.shared_library_https));
        if !allowed {
            return with_security_headers(api_error_response(ApiError::not_found("未找到资源")));
        }
        if (req.method() != Method::GET && req.method() != Method::HEAD)
            || req.uri().path().starts_with("/api/ai/")
            || req.uri().path().starts_with("/api/review/")
            || req.uri().path() == "/api/public-sources/manage" {
            return with_security_headers(api_error_response(ApiError::forbidden("局域网共享书库只读")));
        }
    }
    if req.uri().path().starts_with("/api/ai/") && !state.ai_enabled {
        return with_security_headers(api_error_response(ApiError::forbidden("AI 伴读未在此部署启用")));
    }
    if req.method() != Method::GET && req.method() != Method::HEAD {
        let x_obl = req
            .headers()
            .get("x-obl")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("");
        if x_obl != "1" {
            return with_security_headers(api_error_response(ApiError::forbidden("缺少安全请求头")));
        }

        if let Some(sfs) = req.headers().get("sec-fetch-site").and_then(|v| v.to_str().ok()) {
            if sfs.eq_ignore_ascii_case("cross-site") {
                return with_security_headers(api_error_response(ApiError::forbidden("拒绝跨站请求")));
            }
        }

        if let Some(origin) = req.headers().get(header::ORIGIN).and_then(|v| v.to_str().ok()) {
            let host = req
                .headers()
                .get(header::HOST)
                .and_then(|v| v.to_str().ok())
                .unwrap_or("");
            if host.is_empty() || !origin_matches_host(origin, host) {
                return with_security_headers(api_error_response(ApiError::forbidden(
                    "请求来源校验未通过",
                )));
            }
        }

        let path = req.uri().path();
        let limit = if path == "/api/review/intake_submit" {
            16 * 1024 * 1024
        } else if path == "/api/ai/extract-file" || path == "/api/ai/extract" {
            doc_io::MAX_AI_EXTRACT_BYTES
        } else if path.starts_with("/api/ai/") {
            AI_JSON_BODY_LIMIT
        } else {
            DEFAULT_BODY_LIMIT
        };

        if let Some(cl) = req
            .headers()
            .get(header::CONTENT_LENGTH)
            .and_then(|v| v.to_str().ok())
            .and_then(|s| s.parse::<usize>().ok())
        {
            if cl > limit {
                return with_security_headers(api_error_response(ApiError::too_large(
                    "请求体超过大小限制",
                )));
            }
        }

        // Enforce true streaming byte limit to prevent Transfer-Encoding: chunked bypass.
        let (parts, body) = req.into_parts();
        let collected = match Limited::new(body, limit).collect().await {
            Ok(c) => c.to_bytes(),
            Err(_) => {
                return with_security_headers(api_error_response(ApiError::too_large(
                    "请求体超过大小限制",
                )));
            }
        };
        req = Request::from_parts(parts, Body::from(collected));
    }

    let resp = next.run(req).await;
    with_security_headers(resp)
}

fn with_security_headers(mut resp: Response) -> Response {
    let headers = resp.headers_mut();
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    headers.insert("x-openbook-backend", HeaderValue::from_static("rust"));
    headers.insert("x-openbook-version", HeaderValue::from_static(env!("CARGO_PKG_VERSION")));
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    headers.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    if !headers.contains_key(header::CONTENT_SECURITY_POLICY) {
        headers.insert(
            header::CONTENT_SECURITY_POLICY,
            HeaderValue::from_static(DEFAULT_CSP),
        );
    }
    resp
}

pub fn build_router(state: Arc<AppState>) -> Router {
    Router::new()
        .route("/", get(routes::get_home))
        .route("/public-read", get(routes::get_public_reader))
        .route("/api/public-sources", get(routes::get_public_sources))
        .route("/api/public-sources/manage",
            get(library::manage_public_sources).put(library::set_public_source_status))
        .route("/api/public-library/{*path}", get(library::public_file))
        .route("/offline-worker.js", get(routes::get_offline_worker))
        .route("/web/{*path}", get(routes::get_web_asset))
        .route("/api/review/{action}", post(review::handle))
        .route("/api/login", post(routes::post_login))
        .route("/api/logout", post(routes::post_logout))
        .route("/api/books", get(routes::get_books))
        .route("/api/libraries", get(library::list).post(library::add_source))
        .route("/api/libraries/catalogs", axum::routing::delete(library::clear_catalogs))
        .route("/api/libraries/copies/{book}", axum::routing::delete(library::remove_copy))
        .route("/api/libraries/{source}", axum::routing::delete(library::remove_source))
        .route("/api/libraries/{source}/catalog",
            get(library::catalog).post(library::refresh).delete(library::clear_catalog))
        .route("/api/libraries/{source}/books/{book}/cover", get(library::cover))
        .route("/api/libraries/{source}/books/{book}", post(library::download))
        .route("/api/book/{key}", get(routes::get_book).put(routes::put_visibility))
        .route(
            "/api/book/{key}/chapter/{cid}",
            get(routes::get_chapter).patch(routes::patch_chapter_edit),
        )
        .route(
            "/api/book/{key}/chapter/{cid}/contributions",
            patch(routes::patch_contributions_apply),
        )
        .route(
            "/api/book/{key}/chapter/{cid}/contributions/undo",
            patch(routes::patch_contributions_undo),
        )
        .route("/api/book/{key}/cover", get(routes::get_cover))
        .route("/api/book/{key}/image/{name}", get(routes::get_image))
        .route("/api/offline/book/{key}", get(routes::get_offline_book))
        .route("/api/search", get(routes::get_search))
        .route("/api/search/status", get(routes::get_search_status))
        .route("/api/ai/test", post(routes::post_ai_test))
        .route("/api/ai/extract-file", post(routes::post_ai_extract_file))
        .route("/api/ai/extract", post(routes::post_ai_extract_file))
        .route("/api/ai/chat", post(routes::post_ai_chat))
        .route("/api/ai/deep-research", post(routes::post_ai_deep_research))
        .route("/api/ai/export", post(routes::post_ai_export))
        .route("/api/ai/download/{token}", get(routes::get_ai_download))
        .layer(middleware::from_fn_with_state(state.clone(), security_guard))
        .layer(DefaultBodyLimit::disable())
        .with_state(state)
        .fallback(|| async {
            with_security_headers(api_error_response(ApiError::new(
                StatusCode::NOT_FOUND,
                "接口或资源不存在",
            )))
        })
}
