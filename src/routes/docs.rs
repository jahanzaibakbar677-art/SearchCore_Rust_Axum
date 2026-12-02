use axum::http::header;
use axum::response::{Html, IntoResponse, Response};

const OPENAPI_YAML: &str = include_str!("../../openapi.yaml");

/// Serves the hand-maintained OpenAPI 3.0 spec as-is.
pub async fn openapi_spec() -> impl IntoResponse {
    ([(header::CONTENT_TYPE, "application/yaml")], OPENAPI_YAML)
}

/// A minimal Swagger UI page that loads the spec above from the CDN build of
/// swagger-ui, so the interactive docs need no extra static assets bundled
/// into the binary.
pub async fn swagger_ui() -> Response {
    Html(
        r#"<!DOCTYPE html>
<html>
<head>
  <title>SearchCore API Docs</title>
  <link rel="stylesheet" href="https://unpkg.com/swagger-ui-dist@5/swagger-ui.css" />
</head>
<body>
  <div id="swagger-ui"></div>
  <script src="https://unpkg.com/swagger-ui-dist@5/swagger-ui-bundle.js"></script>
  <script>
    window.onload = () => {
      window.ui = SwaggerUIBundle({
        url: '/openapi.yaml',
        dom_id: '#swagger-ui',
      });
    };
  </script>
</body>
</html>"#,
    )
    .into_response()
}
