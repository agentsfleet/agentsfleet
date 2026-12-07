//! The workspace owner's model choices, as a current member lists them.

use afd_credential::catalogue::{self, ModelsQuery, Page, WorkspaceModel};

use super::Creations;
use crate::{Access, Result, person, replay};

/// What a model walk's continuation is bound to, beside its person and query.
const RESOURCE: &str = "workspace-owner-models-reference-asc";

impl Creations {
    /// Lists configured priced choices from the workspace owner, including for
    /// joined members.
    ///
    /// # Errors
    /// Preserves store and validation failures, and refuses a continuation
    /// bound to another walk.
    pub async fn models(
        &self,
        access: Access<'_>,
        request: ModelsQuery,
    ) -> Result<Page<WorkspaceModel>> {
        let ceiling = self.list_page;
        let request = garde::Unvalidated::new(request).validate_with(&ceiling)?;
        let limit = request.limit.unwrap_or_else(|| ceiling.default_rows());
        let mut connection = self.database.acquire().await?;
        let person = person::unlocked(&mut connection, access).await?;
        let binding = replay::digest(&(
            RESOURCE,
            access.workspace,
            &person.owner,
            &person.id,
            request.purpose,
            limit,
        ))?;
        let page = catalogue::page_with_runtime_rate(
            &mut connection,
            &person.owner,
            &binding,
            &request,
            limit,
            self.run_nanos_per_sec,
        )
        .await?;
        Ok(page)
    }
}
