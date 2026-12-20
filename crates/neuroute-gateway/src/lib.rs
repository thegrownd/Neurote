pub mod handlers;
pub mod middleware;

use std::sync::Arc;

use axum::routing::get;
use axum::Router;
use neuroute_core::health::ReadinessChecker;
use tower_http::limit::RequestBodyLimitLayer;

/// Shared application state injected into the Axum gateway router.
#[derive(Debug, Clone)]
pub struct GatewayState {
    pub service_version: String,
    pub readiness: Arc<dyn ReadinessChecker>,
}

/// Constructs the NEUROUTE HTTP gateway [`Router`] with baseline endpoints and middleware.
pub fn build_router(state: GatewayState, request_body_limit_bytes: usize) -> Router {
    Router::new()
        .route("/health", get(handlers::health))
        .route("/ready", get(handlers::ready))
        .fallback(handlers::not_found)
        .with_state(state)
        .layer(RequestBodyLimitLayer::new(request_body_limit_bytes))
        .layer(axum::middleware::from_fn(
            middleware::request_id_and_trace_middleware,
        ))
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;
    use async_trait::async_trait;
    use axum::body::Body;
    use http::{Request, StatusCode};
    use http_body_util::BodyExt;
    use neuroute_core::health::{DependencyCheck, ReadinessReport};
    use serde_json::Value;
    use tower::ServiceExt;

    #[derive(Debug)]
    struct MockReadiness {
        db_up: bool,
    }

    #[async_trait]
    impl ReadinessChecker for MockReadiness {
        async fn check_readiness(&self) -> ReadinessReport {
            if self.db_up {
                ReadinessReport::from_database(DependencyCheck::up(4))
            } else {
                ReadinessReport::from_database(DependencyCheck::down("database_unavailable"))
            }
        }
    }

    fn test_router(db_up: bool) -> Router {
        build_router(
            GatewayState {
                service_version: "0.1.0".to_owned(),
                readiness: Arc::new(MockReadiness { db_up }),
            },
            1024 * 1024,
        )
    }

    async fn json_body(response: axum::response::Response) -> Value {
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        serde_json::from_slice(&bytes).unwrap()
    }

    #[tokio::test]
    async fn health_liveness_returns_200_even_when_db_is_down() {
        let app = test_router(false);
        let resp = app
            .oneshot(
                Request::builder()
                    .uri("/health")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(resp.status(), StatusCode::OK);
        assert!(resp.headers().contains_key("x-request-id"));

        let body = json_body(resp).await;
        assert_eq!(body["status"], "ok");
        assert_eq!(body["service"], "neuroute");
        assert_eq!(body["version"], "0.1.0");
    }

    #[tokio::test]
    async fn ready_returns_200_when_database_is_up() {
        let app = test_router(true);
        let resp = app
            .oneshot(
                Request::builder()
                    .uri("/ready")
                    .header("x-request-id", "req_custom_123")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(resp.status(), StatusCode::OK);
        assert_eq!(
            resp.headers().get("x-request-id").unwrap(),
            "req_custom_123"
        );

        let body = json_body(resp).await;
        assert_eq!(body["status"], "ready");
        assert_eq!(body["request_id"], "req_custom_123");
        assert_eq!(body["checks"]["database"]["status"], "up");
        assert_eq!(body["checks"]["database"]["latency_ms"], 4);
    }

    #[tokio::test]
    async fn ready_returns_503_when_database_is_down() {
        let app = test_router(false);
        let resp = app
            .oneshot(
                Request::builder()
                    .uri("/ready")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(resp.status(), StatusCode::SERVICE_UNAVAILABLE);
        let req_id = resp
            .headers()
            .get("x-request-id")
            .unwrap()
            .to_str()
            .unwrap()
            .to_owned();
        assert!(req_id.starts_with("req_"));

        let body = json_body(resp).await;
        assert_eq!(body["status"], "not_ready");
        assert_eq!(body["request_id"], req_id);
        assert_eq!(body["checks"]["database"]["status"], "down");
        assert_eq!(body["checks"]["database"]["error"], "database_unavailable");
    }

    #[tokio::test]
    async fn invalid_incoming_request_id_is_replaced_safely() {
        let app = test_router(true);
        let resp = app
            .oneshot(
                Request::builder()
                    .uri("/health")
                    .header("x-request-id", "unsafe value with spaces")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        let header = resp
            .headers()
            .get("x-request-id")
            .unwrap()
            .to_str()
            .unwrap();
        assert!(header.starts_with("req_"));
        assert_ne!(header, "unsafe value with spaces");
    }

    #[tokio::test]
    async fn unknown_route_returns_standard_error_envelope() {
        let app = test_router(true);
        let resp = app
            .oneshot(
                Request::builder()
                    .uri("/non-existent")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(resp.status(), StatusCode::NOT_FOUND);
        let header_id = resp
            .headers()
            .get("x-request-id")
            .unwrap()
            .to_str()
            .unwrap()
            .to_owned();

        let body = json_body(resp).await;
        assert_eq!(body["error"]["code"], "INVALID_REQUEST");
        assert_eq!(body["error"]["request_id"], header_id);
        assert_eq!(body["error"]["details"], Value::Null);
    }
}
