//! In-memory provider API-key store shared by `ApiKeyVerifier` and `TenantKeys`
//! inside the `afd_api` router test harness.
#![expect(
    clippy::expect_used,
    reason = "test support: poisoned lock fails loudly"
)]

use std::sync::{Arc, Mutex};

use af_core::paging::Page;
use af_crypto::secret::SecretString;
use afd_api_tenant::services::TenantKeys;
use afd_auth::api_key::{ApiKeyVerifier, ApiKeyVerifyError, VerifiedApiKey};
use afd_auth::credential::Presented;
use afd_auth::principal::Subject;
use afd_tenant::apikey::{
    ApiKeySort, Deactivation, KeyId, KeyRow, Listing, MintRequest, Revealed, Revoked,
};
use afd_tenant::error as tenant_error;
use jiff::Timestamp;

#[derive(Debug, Clone)]
struct Entry {
    id: String,
    subject: Subject,
    name: String,
    secret: String,
    created_at: Timestamp,
    revoked_at: Option<Timestamp>,
}

#[derive(Debug, Default)]
struct State {
    entries: Vec<Entry>,
    next_seq: u64,
    crud_unavailable: bool,
    verify_unavailable: bool,
}

/// Shared in-memory provider API-key backend for router unit & integration suites.
#[derive(Debug, Clone, Default)]
pub(crate) struct InMemoryApiKeys {
    state: Arc<Mutex<State>>,
}

impl InMemoryApiKeys {
    /// Live in-memory backend (both verification and CRUD answer normally).
    pub(crate) fn new() -> Self {
        Self::default()
    }

    /// Outage-mode CRUD backend for `Fleet::new()` refusal-matrix tests:
    /// registered keys still verify, while CRUD operations return 503.
    pub(crate) fn unavailable_crud() -> Self {
        Self {
            state: Arc::new(Mutex::new(State {
                crud_unavailable: true,
                ..State::default()
            })),
        }
    }

    /// Registers a live `ak_...` key for `subject`, returning its opaque key id.
    pub(crate) fn register_live(&self, raw: &str, subject: &str) -> String {
        let who = Subject::new(subject).expect("fixture subject is not blank");
        let mut st = self.state.lock().expect("lock");
        st.next_seq += 1;
        let id = format!("ak_seed_{}", st.next_seq);
        let name = format!("seeded-{}", st.next_seq);
        st.entries.push(Entry {
            id: id.clone(),
            subject: who,
            name,
            secret: raw.to_owned(),
            created_at: Timestamp::constant(1_760_000_000, 0),
            revoked_at: None,
        });
        id
    }

    /// Marks any registered key matching `raw` as revoked.
    pub(crate) fn revoke_raw(&self, raw: &str) {
        let mut st = self.state.lock().expect("lock");
        if let Some(entry) = st.entries.iter_mut().find(|e| e.secret == raw) {
            entry.revoked_at = Some(Timestamp::constant(1_760_000_060, 0));
        }
    }

    /// Controls whether verification reports provider outage.
    pub(crate) fn set_verify_unavailable(&self, unavailable: bool) {
        self.state.lock().expect("lock").verify_unavailable = unavailable;
    }
}

impl ApiKeyVerifier for InMemoryApiKeys {
    fn verify_api_key(
        &self,
        presented: &Presented,
    ) -> impl Future<Output = Result<VerifiedApiKey, ApiKeyVerifyError>> + Send {
        let answer = {
            let st = self.state.lock().expect("lock");
            if st.verify_unavailable {
                Err(ApiKeyVerifyError::Unavailable)
            } else if let Some(entry) = st.entries.iter().find(|e| e.secret == presented.expose()) {
                if entry.revoked_at.is_some() {
                    Err(ApiKeyVerifyError::Revoked)
                } else {
                    Ok(VerifiedApiKey {
                        id: entry.id.clone().into_boxed_str(),
                        subject: entry.subject.clone(),
                        name: entry.name.clone().into_boxed_str(),
                    })
                }
            } else {
                Err(ApiKeyVerifyError::Invalid)
            }
        };
        std::future::ready(answer)
    }
}

impl TenantKeys for InMemoryApiKeys {
    fn mint(
        &self,
        request: &MintRequest<'_>,
        now: Timestamp,
    ) -> impl Future<Output = afd_tenant::Result<Revealed>> + Send {
        let answer = {
            let mut st = self.state.lock().expect("lock");
            if st.crud_unavailable {
                Err(tenant_error::provider_unavailable())
            } else if st
                .entries
                .iter()
                .any(|e| e.subject == *request.subject && e.name == request.name.as_str())
            {
                Err(tenant_error::apikey_name_taken())
            } else {
                st.next_seq += 1;
                let seq = st.next_seq;
                let id = format!("ak_id_{seq:06}");
                let secret = format!("ak_live_{seq:06}_abcdef0123456789");
                let created_at = Timestamp::from_millisecond(
                    now.as_millisecond() + i64::try_from(seq).unwrap_or(0),
                )
                .unwrap_or(now);
                st.entries.push(Entry {
                    id: id.clone(),
                    subject: request.subject.clone(),
                    name: request.name.as_str().to_owned(),
                    secret: secret.clone(),
                    created_at,
                    revoked_at: None,
                });
                let key_id = id.as_str();
                let key_name = request.name.as_str();
                tracing::debug!(key_id, key_name, event = "apikey_minted");
                Ok(Revealed {
                    id,
                    name: request.name.as_str().to_owned(),
                    credential: SecretString::new(secret),
                    created_at,
                })
            }
        };
        std::future::ready(answer)
    }

    fn list(
        &self,
        subject: &Subject,
        page: &Page<ApiKeySort>,
    ) -> impl Future<Output = afd_tenant::Result<Listing>> + Send {
        let answer = {
            let st = self.state.lock().expect("lock");
            if st.crud_unavailable {
                Err(tenant_error::provider_unavailable())
            } else {
                let rows: Vec<KeyRow> = st
                    .entries
                    .iter()
                    .filter(|e| e.subject == *subject)
                    .map(|e| KeyRow {
                        id: e.id.clone(),
                        name: e.name.clone(),
                        display_suffix: None,
                        created_at: e.created_at,
                        revoked_at: e.revoked_at,
                    })
                    .collect();
                Listing::paginate(rows, page)
            }
        };
        std::future::ready(answer)
    }

    fn revoke(
        &self,
        subject: &Subject,
        key: KeyId<'_>,
        _intent: Deactivation,
    ) -> impl Future<Output = afd_tenant::Result<Revoked>> + Send {
        let answer = {
            let mut st = self.state.lock().expect("lock");
            if st.crud_unavailable {
                Err(tenant_error::provider_unavailable())
            } else if let Some(entry) = st
                .entries
                .iter_mut()
                .find(|e| e.id == key.as_str() && e.subject == *subject)
            {
                if entry.revoked_at.is_some() {
                    Err(tenant_error::apikey_already_revoked())
                } else {
                    let revoked_at = Timestamp::constant(1_760_000_060, 0);
                    entry.revoked_at = Some(revoked_at);
                    Ok(Revoked {
                        id: entry.id.clone(),
                        revoked_at,
                    })
                }
            } else {
                Err(tenant_error::apikey_not_found())
            }
        };
        std::future::ready(answer)
    }

    fn delete(
        &self,
        subject: &Subject,
        key: KeyId<'_>,
    ) -> impl Future<Output = afd_tenant::Result<()>> + Send {
        let answer = {
            let mut st = self.state.lock().expect("lock");
            if st.crud_unavailable {
                Err(tenant_error::provider_unavailable())
            } else if let Some(pos) = st
                .entries
                .iter()
                .position(|e| e.id == key.as_str() && e.subject == *subject)
            {
                if st.entries.get(pos).is_some_and(|e| e.revoked_at.is_none()) {
                    Err(tenant_error::apikey_must_revoke_first())
                } else {
                    st.entries.remove(pos);
                    Ok(())
                }
            } else {
                Err(tenant_error::apikey_not_found())
            }
        };
        std::future::ready(answer)
    }
}
