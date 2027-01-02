//! The external App API validates the real broker's signed, repository-scoped mint.
use super::Request;
use serde::Deserialize;
use serde_json::{Value, json};

pub(super) struct Exchange {
    installation: u32,
    key: jsonwebtoken::DecodingKey,
    write: bool,
    /// What the installation holds, by permission.
    installed: Value,
    reads: usize,
    mints: usize,
}

#[derive(Clone, Deserialize)]
struct Claims {
    iss: u64,
    iat: i64,
    exp: i64,
}

impl Exchange {
    pub(super) fn new(installation: u32, public_key: &str, write: bool) -> Self {
        Self {
            installation,
            key: jsonwebtoken::DecodingKey::from_rsa_pem(public_key.as_bytes())
                .expect("generated public key"),
            write,
            installed: json!({"contents":"write","pull_requests":"write",
                "workflows":"write","actions":"read","checks":"read",
                "statuses":"read","metadata":"read"}),
            reads: 0,
            mints: 0,
        }
    }

    /// Takes `permission` away from the installation.
    pub(super) fn withhold(&mut self, permission: &str) {
        let held = self.installed.as_object_mut().expect("a permission map");
        assert!(held.remove(permission).is_some(), "{permission} was held");
    }

    /// Gives `permission` to the installation, to write with.
    pub(super) fn grant(&mut self, permission: &str) {
        let held = self.installed.as_object_mut().expect("a permission map");
        held.insert(permission.to_owned(), json!("write"));
    }

    pub(super) fn respond(&mut self, request: &Request) -> Option<Value> {
        let root = format!("/app/installations/{}", self.installation);
        let token_path = format!("{root}/access_tokens");
        if request.path != root && request.path != token_path {
            return None;
        }
        self.signature(request);
        if request.path == root {
            assert_eq!(request.method, "GET");
            assert_eq!(request.body.len(), 0);
            self.reads += 1;
            return Some(json!({"permissions": self.installed}));
        }
        Some(self.mint(request))
    }

    /// The installation token a mint answers, after the request is checked against run mode.
    fn mint(&mut self, request: &Request) -> Value {
        assert_eq!(request.method, "POST");
        assert_eq!(
            self.reads,
            self.mints + 1,
            "installation proof precedes mint"
        );
        let body: Value = serde_json::from_slice(&request.body).expect("scoped token request");
        let read_only_permissions = json!({
            "actions": "read",
            "checks": "read",
            "contents": "read",
            "metadata": "read",
            "pull_requests": "read",
            "statuses": "read"
        });
        let granted_permissions = if body == json!({}) {
            assert!(
                self.write,
                "read-only fixture must never receive a full-scope mint"
            );
            self.installed.clone()
        } else {
            assert_eq!(body, json!({"permissions": read_only_permissions}));
            read_only_permissions
        };
        self.mints += 1;
        json!({"token":super::TOKEN,"permissions":granted_permissions})
    }

    fn signature(&self, request: &Request) {
        let jwt = request
            .authorization
            .strip_prefix("Bearer ")
            .expect("App JWT authorization");
        let validation = jsonwebtoken::Validation::new(jsonwebtoken::Algorithm::RS256);
        let claims = jsonwebtoken::decode::<Claims>(jwt, &self.key, &validation)
            .expect("real App signature and expiry")
            .claims;
        assert_eq!(claims.iss, 7);
        assert_eq!(claims.exp - claims.iat, 600);
    }

    pub(super) fn finish(&self) {
        assert!(self.mints > 0, "real broker reached the external App API");
        assert_eq!(
            self.reads, self.mints,
            "every installation read led to a scoped mint"
        );
    }
}
