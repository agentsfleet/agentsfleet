// Shared dialog title gap, search field focus ring, and 44px result row styles
// reused by global Search (`WorkspaceSearch`) and the GitHub repository picker
// (`RepositoryDirectoryDialog`) so both dialogs stay visually identical.

export const SWITCHER_DIALOG_CLASS = [
  "ph-no-capture ph-no-record max-summary:p-xl",
  "max-summary:[&_[data-dialog-close]]:top-xl max-summary:[&_[data-dialog-close]]:right-lg",
  "max-summary:[&_[data-dialog-close]]:size-11 pointer-coarse:[&_[data-dialog-close]]:size-11",
].join(" ");

/** 20px gap below the dialog title above the search field (`docs/human_app.html` `--s5`). */
export const SWITCHER_DIALOG_TITLE_CLASS = "mb-5";

/** Compact 12px gap below the dialog title when no search field sits below it (`--s3`). */
export const SWITCHER_LIST_TITLE_CLASS = "mb-lg";

/** Shared 44px result row with common focus outline across global Search and the repo picker. */
export const SWITCHER_ROW_CLASS = [
  "flex min-h-11 items-center gap-lg rounded-sm px-lg text-label font-normal",
  "hover:bg-muted focus-visible:bg-muted focus-within:bg-muted",
  "focus-visible:outline-2 focus-visible:outline-offset-0 focus-visible:outline-foreground",
].join(" ");
