export const SECRETS_PAGE_TITLE = "Secrets";

export const DELETE_SECRET_DESCRIPTION = "Deleting breaks fleets that reference it. This cannot be undone.";
export const DELETE_SECRET_CONFIRM = "Delete";
export const DELETE_CONNECTION_CONFIRM = "Delete and disconnect";

/** What deleting a secret that holds a live connection does, in its own words. */
export function deleteConnectionDescription(connection: string): string {
  return `Deleting this secret disconnects ${connection}. Fleets lose access and events stop arriving until you reconnect ${connection} in Apps & tools. This cannot be undone.`;
}
