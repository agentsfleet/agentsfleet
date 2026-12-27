//! Plays a person's browser against the lane's Rauthy, for an app Rauthy has
//! never seen: its login page, its proof of work and its consent.

use af_crypto::digest::sha256;
use af_crypto::entropy::Entropy;
use axum::http::StatusCode;
use axum::http::header::{COOKIE, LOCATION, SET_COOKIE};
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde_json::{Value, json};

use super::client::{CreatedUser, Rauthy};

/// Where the app waits for its code. Nothing listens there: a test reads the
/// address Rauthy sends the browser to.
pub(super) const CALLBACK: &str = "http://127.0.0.1:9777/callback";

/// The login page's element that holds the token its form sends back.
const CSRF_ELEMENT: &str = "<template id=\"tpl_csrf_token\">";

/// Fresh text for a run, long enough to be a PKCE verifier.
pub(super) fn random_text() -> String {
    let mut bytes = [0_u8; 32];
    Entropy::new().fill(&mut bytes).expect("entropy");
    URL_SAFE_NO_PAD.encode(bytes)
}

/// One app's request for `scopes` on `resource`.
pub(super) struct AccessRequest<'a> {
    rauthy: &'a Rauthy,
    client_id: &'a str,
    resource: &'a str,
    scopes: &'a [&'a str],
    verifier: String,
}

/// Rauthy's login page, open in the person's browser.
struct LoginPage<'a> {
    request: &'a AccessRequest<'a>,
    cookies: String,
    csrf: String,
}

impl<'a> AccessRequest<'a> {
    pub(super) fn new(
        rauthy: &'a Rauthy,
        client_id: &'a str,
        resource: &'a str,
        scopes: &'a [&'a str],
    ) -> Self {
        Self {
            rauthy,
            client_id,
            resource,
            scopes,
            verifier: random_text(),
        }
    }

    fn challenge(&self) -> String {
        URL_SAFE_NO_PAD.encode(sha256(self.verifier.as_bytes()))
    }

    /// Rauthy's answer to the address the app opens in the browser.
    pub(super) async fn open(&self) -> reqwest::Response {
        let url = reqwest::Url::parse_with_params(
            &format!("{}/oidc/authorize", self.rauthy.base),
            [
                ("client_id", self.client_id),
                ("redirect_uri", CALLBACK),
                ("response_type", "code"),
                ("scope", &self.scopes.join(" ")),
                ("code_challenge", &self.challenge()),
                ("code_challenge_method", "S256"),
                ("resource", self.resource),
            ],
        )
        .expect("authorize URL");
        self.rauthy
            .client
            .get(url)
            .send()
            .await
            .expect("GET /oidc/authorize")
    }

    async fn login_page(&'a self) -> LoginPage<'a> {
        let page = self.open().await;
        assert_eq!(page.status(), StatusCode::OK, "Rauthy shows its login page");
        let cookies: Vec<_> = page
            .headers()
            .get_all(SET_COOKIE)
            .iter()
            .filter_map(|cookie| cookie.to_str().ok()?.split(';').next())
            .map(str::to_owned)
            .collect();
        let html = page.text().await.expect("login page");
        let (_, after) = html.split_once(CSRF_ELEMENT).expect("the form's token");
        let (csrf, _) = after.split_once("</template>").expect("a closed element");
        LoginPage {
            request: self,
            cookies: cookies.join("; "),
            csrf: csrf.trim().to_owned(),
        }
    }

    /// The consent Rauthy asks for when the person signs in without giving it.
    /// No code comes back with it.
    pub(super) async fn consent_asked(&self, person: &CreatedUser) -> String {
        self.login_page().await.consent_asked(person).await
    }

    /// The access token the app holds after the person signs in and allows it
    /// `accepted` of what it asked for.
    pub(super) async fn allowed_by(&self, person: &CreatedUser, accepted: &[&str]) -> String {
        let page = self.login_page().await;
        let content = page.consent_asked(person).await;
        let answer = page.submit(person, Some((&content, accepted))).await;
        self.redeem(&answer).await
    }

    /// The access token of an app that asked for nothing a person must allow.
    pub(super) async fn signed_in_by(&self, person: &CreatedUser) -> String {
        let answer = self.login_page().await.submit(person, None).await;
        self.redeem(&answer).await
    }

    /// Swaps the code Rauthy sent back for a token, as the app itself does.
    async fn redeem(&self, answer: &reqwest::Response) -> String {
        assert_eq!(answer.status(), StatusCode::ACCEPTED, "the person is in");
        let callback = redirect(answer).expect("the app's callback");
        let (_, code) = callback
            .query_pairs()
            .find(|(name, _)| name == "code")
            .expect("a code for the app");
        let (status, tokens) = self
            .rauthy
            .post_token(&[
                ("grant_type", "authorization_code"),
                ("code", &code),
                ("client_id", self.client_id),
                ("redirect_uri", CALLBACK),
                ("code_verifier", &self.verifier),
                ("resource", self.resource),
            ])
            .await;
        assert_eq!(status, StatusCode::OK, "the app redeems its code: {tokens}");
        tokens
            .get("access_token")
            .and_then(Value::as_str)
            .expect("access_token")
            .to_owned()
    }
}

impl LoginPage<'_> {
    async fn consent_asked(&self, person: &CreatedUser) -> String {
        let answer = self.submit(person, None).await;
        assert_eq!(answer.status(), StatusCode::BAD_REQUEST);
        assert!(redirect(&answer).is_none(), "nothing goes back to the app");
        let problem: Value = answer.json().await.expect("Rauthy's refusal");
        let text = |name: &str| problem.get(name).and_then(Value::as_str);
        assert_eq!(text("error"), Some("consent_required"));
        let content: Value =
            serde_json::from_str(text("message").expect("a message")).expect("consent content");
        content
            .get("content_hash")
            .and_then(Value::as_str)
            .expect("the hash of what the person reads")
            .to_owned()
    }

    /// Sends the form. `consent` names the content the person was shown and
    /// the scopes they accept.
    async fn submit(
        &self,
        person: &CreatedUser,
        consent: Option<(&str, &[&str])>,
    ) -> reqwest::Response {
        let request = self.request;
        let mut form = json!({
            "email": person.email,
            "password": person.password,
            "pow": self.proof_of_work().await,
            "client_id": request.client_id,
            "redirect_uri": CALLBACK,
            "scopes": request.scopes,
            "code_challenge": request.challenge(),
            "code_challenge_method": "S256",
            "resource": request.resource,
        });
        if let (Some(form), Some((content, accepted))) = (form.as_object_mut(), consent) {
            form.insert(
                "consent".to_owned(),
                json!({ "content_hash": content, "accepted_scopes": accepted }),
            );
        }
        request
            .rauthy
            .client
            .post(format!("{}/oidc/authorize", request.rauthy.base))
            .header(COOKIE, &self.cookies)
            .header("x-csrf-token", &self.csrf)
            .json(&form)
            .send()
            .await
            .expect("POST /oidc/authorize")
    }

    async fn proof_of_work(&self) -> String {
        let rauthy = self.request.rauthy;
        let puzzle = rauthy
            .client
            .post(format!("{}/pow", rauthy.base))
            .send()
            .await
            .expect("POST /pow")
            .text()
            .await
            .expect("a puzzle");
        spow::wasm::pow_work(&puzzle).expect("a solvable puzzle")
    }
}

/// Where Rauthy sends the browser next.
pub(super) fn redirect(answer: &reqwest::Response) -> Option<reqwest::Url> {
    let location = answer.headers().get(LOCATION)?.to_str().ok()?;
    reqwest::Url::parse(location).ok()
}
