//! Real Rauthy `0.38.5` admin and OIDC helper client for live-container tests.

use std::time::Duration;

use af_core::env::{EnvSource as _, ProcessEnv};
use afd_db::test_util::mint_id;
use axum::http::StatusCode;
use reqwest::Method;
use serde_json::{Value, json};

/// The RS256 fixture client declared in `docker-compose.yml`.
pub(super) const COMPOSE_RS256_CLIENT: &str = "user_live_sign_in_secrets_rauthy";

/// Maximum wait for the Rauthy container to accept its first request.
const READY_WITHIN: Duration = Duration::from_secs(30);

/// Specification for a per-test Rauthy OIDC client.
pub(super) struct ClientSpec<'a> {
    pub(super) id: String,
    pub(super) confidential: bool,
    pub(super) alg: &'a str,
    pub(super) flows: &'a [&'a str],
    pub(super) scopes: &'a [&'a str],
    pub(super) default_scopes: &'a [&'a str],
    pub(super) allowed_resources: &'a [&'a str],
    pub(super) lifetime_secs: u64,
}

/// A real Rauthy client created for one test, plus its secret when confidential.
pub(super) struct CreatedClient {
    pub(super) id: String,
    pub(super) secret: Option<String>,
}

/// A real verified Rauthy user created for one test.
pub(super) struct CreatedUser {
    pub(super) id: String,
    pub(super) email: String,
    pub(super) password: String,
}

/// Live client for the lane's Rauthy `0.38.5` container.
pub(super) struct Rauthy {
    pub(super) client: reqwest::Client,
    pub(super) base: String,
    pub(super) secret: String,
}

impl Rauthy {
    pub(super) fn from_lane() -> Self {
        let read = |name: &str| {
            ProcessEnv
                .get(name)
                .expect("TEST_RAUTHY_URL and TEST_RAUTHY_SECRET, set by make test-integration")
        };
        #[expect(
            clippy::disallowed_methods,
            reason = "Rauthy test client sets User-Agent (required on password grant) and 30s timeout for parallel Argon2id hashing"
        )]
        let client = reqwest::Client::builder()
            .no_proxy()
            .user_agent("agentsfleet-integration-test/1.0")
            .timeout(Duration::from_secs(30))
            .build()
            .expect("Rauthy HTTP client");
        Self {
            client,
            base: read("TEST_RAUTHY_URL"),
            secret: read("TEST_RAUTHY_SECRET"),
        }
    }

    fn authed(&self, method: Method, path: &str) -> reqwest::RequestBuilder {
        self.client
            .request(method, format!("{}{path}", self.base))
            .header("authorization", format!("API-Key lane${}", self.secret))
    }

    pub(super) async fn discovery(&self) -> Value {
        let url = format!("{}/.well-known/openid-configuration", self.base);
        let answered = async {
            loop {
                if let Ok(response) = self.client.get(&url).send().await
                    && response.status().is_success()
                {
                    break response;
                }
                tokio::time::sleep(Duration::from_millis(200)).await;
            }
        };
        tokio::time::timeout(READY_WITHIN, answered)
            .await
            .expect("Rauthy starts")
            .json()
            .await
            .expect("Rauthy discovery document")
    }

    pub(super) async fn allow(&self, client_id: &str, resource: &str) {
        let path = format!("/clients/{client_id}");
        let mut client: Value = self
            .authed(Method::GET, &path)
            .send()
            .await
            .expect("Rauthy answers")
            .json()
            .await
            .expect("Rauthy client JSON");
        if let Some(settings) = client.as_object_mut() {
            settings.insert("allowed_resources".to_owned(), json!([resource]));
        }
        let saved = self
            .authed(Method::PUT, &path)
            .json(&client)
            .send()
            .await
            .expect("Rauthy saves client");
        assert_eq!(saved.status(), StatusCode::OK, "client update succeeds");
    }

    pub(super) async fn create_client(&self, spec: &ClientSpec<'_>) -> CreatedClient {
        let create = self
            .authed(Method::POST, "/clients")
            .json(&json!({
                "id": spec.id,
                "name": spec.id,
                "confidential": spec.confidential,
                "redirect_uris": ["http://127.0.0.1/cb"],
            }))
            .send()
            .await
            .expect("POST /clients");
        assert_eq!(create.status(), StatusCode::OK, "create Rauthy client");

        let path = format!("/clients/{}", spec.id);
        let mut body: Value = create.json().await.expect("client JSON");
        if let Some(obj) = body.as_object_mut() {
            obj.insert("enabled".to_owned(), json!(true));
            obj.insert("confidential".to_owned(), json!(spec.confidential));
            obj.insert("flows_enabled".to_owned(), json!(spec.flows));
            obj.insert("access_token_alg".to_owned(), json!(spec.alg));
            obj.insert("id_token_alg".to_owned(), json!(spec.alg));
            obj.insert("scopes".to_owned(), json!(spec.scopes));
            obj.insert("default_scopes".to_owned(), json!(spec.default_scopes));
            obj.insert(
                "allowed_resources".to_owned(),
                json!(spec.allowed_resources),
            );
            obj.insert(
                "access_token_lifetime".to_owned(),
                json!(spec.lifetime_secs),
            );
            obj.insert("force_mfa".to_owned(), json!(false));
        }
        let updated = self
            .authed(Method::PUT, &path)
            .json(&body)
            .send()
            .await
            .expect("PUT client");
        assert_eq!(updated.status(), StatusCode::OK, "update Rauthy client");

        let secret = if spec.confidential {
            let resp: Value = self
                .authed(Method::POST, &format!("{path}/secret"))
                .send()
                .await
                .expect("POST client secret")
                .json()
                .await
                .expect("secret JSON");
            Some(
                resp.get("secret")
                    .and_then(Value::as_str)
                    .expect("client secret")
                    .to_owned(),
            )
        } else {
            None
        };
        CreatedClient {
            id: spec.id.clone(),
            secret,
        }
    }

    pub(super) async fn delete_client(&self, id: &str) {
        let resp = self
            .authed(Method::DELETE, &format!("/clients/{id}"))
            .send()
            .await
            .expect("DELETE client");
        assert!(
            resp.status().is_success(),
            "delete client {}",
            resp.status()
        );
    }

    pub(super) async fn create_verified_user(&self, prefix: &str) -> CreatedUser {
        let suffix = mint_id().as_str().replace('-', "");
        let email = format!("{prefix}_{suffix}@selfhost.test");
        let password = format!("RauthyPass!{suffix}");
        let created: Value = self
            .authed(Method::POST, "/users")
            .json(&json!({
                "email": email,
                "given_name": "Ada",
                "family_name": "Selfhost",
                "roles": ["user"],
                "language": "en",
            }))
            .send()
            .await
            .expect("POST /users")
            .json()
            .await
            .expect("created user JSON");
        let id = created
            .get("id")
            .and_then(Value::as_str)
            .expect("user id")
            .to_owned();
        let saved = self
            .authed(Method::PUT, &format!("/users/{id}"))
            .json(&json!({
                "email": email, "given_name": "Ada", "family_name": "Selfhost",
                "roles": ["user"], "enabled": true, "email_verified": true, "password": password,
            }))
            .send()
            .await
            .expect("PUT user");
        assert_eq!(saved.status(), StatusCode::OK, "verify and set password");
        CreatedUser {
            id,
            email,
            password,
        }
    }

    pub(super) async fn disable_user(&self, user: &CreatedUser) {
        let saved = self
            .authed(Method::PUT, &format!("/users/{}", user.id))
            .json(&json!({
                "email": user.email, "given_name": "Ada", "family_name": "Selfhost",
                "roles": ["user"], "enabled": false, "email_verified": true,
            }))
            .send()
            .await
            .expect("PUT user disable");
        assert_eq!(saved.status(), StatusCode::OK, "disable user");
    }

    pub(super) async fn delete_user(&self, id: &str) {
        drop(
            self.authed(Method::DELETE, &format!("/users/{id}"))
                .send()
                .await,
        );
    }

    pub(super) async fn client_credentials_token(
        &self,
        client_id: &str,
        secret: &str,
        scope: Option<&str>,
        resource: Option<&str>,
    ) -> (StatusCode, Value) {
        let mut form = vec![
            ("grant_type", "client_credentials"),
            ("client_id", client_id),
            ("client_secret", secret),
        ];
        if let Some(scope) = scope {
            form.push(("scope", scope));
        }
        if let Some(resource) = resource {
            form.push(("resource", resource));
        }
        self.post_token(&form).await
    }

    pub(super) async fn password_tokens(
        &self,
        client_id: &str,
        user: &CreatedUser,
        scope: &str,
    ) -> (StatusCode, Value) {
        self.post_token(&[
            ("grant_type", "password"),
            ("client_id", client_id),
            ("username", user.email.as_str()),
            ("password", user.password.as_str()),
            ("scope", scope),
        ])
        .await
    }

    pub(super) async fn refresh_tokens(
        &self,
        client_id: &str,
        refresh_token: &str,
    ) -> (StatusCode, Value) {
        self.post_token(&[
            ("grant_type", "refresh_token"),
            ("client_id", client_id),
            ("refresh_token", refresh_token),
        ])
        .await
    }

    async fn post_token(&self, form: &[(&str, &str)]) -> (StatusCode, Value) {
        let resp = self
            .client
            .post(format!("{}/oidc/token", self.base))
            .form(form)
            .send()
            .await
            .expect("POST /oidc/token");
        let status = resp.status();
        let body: Value = resp.json().await.unwrap_or_else(|_| json!({}));
        (status, body)
    }

    pub(super) async fn revoke_token(&self, client_id: &str, token: &str) -> StatusCode {
        self.client
            .post(format!("{}/oidc/token/revoke", self.base))
            .form(&[
                ("client_id", client_id),
                ("token", token),
                ("token_type_hint", "refresh_token"),
            ])
            .send()
            .await
            .expect("POST /oidc/token/revoke")
            .status()
    }

    pub(super) async fn rotate_jwk(&self) {
        let resp = self
            .authed(Method::POST, "/oidc/rotate_jwk")
            .send()
            .await
            .expect("POST /oidc/rotate_jwk");
        assert_eq!(resp.status(), StatusCode::OK, "rotate_jwk succeeds");
    }
}
