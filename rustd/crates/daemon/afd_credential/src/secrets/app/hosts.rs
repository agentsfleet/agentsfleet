//! Destination API hosts permitted to receive minted tokens per shipped connector.

pub(super) const GITHUB_API_HOSTS: &[&str] = &["api.github.com", "uploads.github.com"];
pub(super) const ZOHO_API_HOSTS: &[&str] = &[
    "desk.zoho.com",
    "desk.zoho.eu",
    "desk.zoho.in",
    "desk.zoho.com.au",
    "desk.zoho.com.cn",
    "desk.zoho.jp",
    "desk.zohocloud.ca",
    "www.zohoapis.com",
    "www.zohoapis.eu",
    "www.zohoapis.in",
    "www.zohoapis.com.au",
    "www.zohoapis.com.cn",
    "www.zohoapis.jp",
    "www.zohoapis.ca",
];
pub(super) const JIRA_API_HOSTS: &[&str] = &["api.atlassian.com"];
pub(super) const LINEAR_API_HOSTS: &[&str] = &["api.linear.app"];
