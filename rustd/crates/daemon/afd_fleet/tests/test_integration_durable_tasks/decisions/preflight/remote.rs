//! The exact remote reads a binding makes: the pull request, its branch and its
//! head commit, and nothing under the repository's workflows.
use serde_json::{Value, json};

pub(super) fn responses(protected: bool) -> Vec<Value> {
    let repo = json!({"id":101,"full_name":"example/linkwarden","default_branch":"main"});
    let mut replies = vec![
        get(
            "/repos/example/linkwarden/pulls/101",
            &json!({"number":101,"state":"open","merged":false,
            "head":{"ref":"repair","sha":"1".repeat(40),"repo":repo},
            "base":{"ref":"main","sha":"0".repeat(40),"repo":repo}}),
        ),
        get(
            "/repos/example/linkwarden/branches/repair",
            &json!({"protected":protected,"commit":{"sha":"1".repeat(40)}}),
        ),
    ];
    if protected {
        return replies;
    }
    replies.push(get(
        &format!("/repos/example/linkwarden/git/commits/{}", "1".repeat(40)),
        &json!({"sha":"1".repeat(40),"tree":{"sha":"2".repeat(40)}}),
    ));
    replies
}

fn get(path: &str, response: &Value) -> Value {
    json!({"fixture_request":{"method":"GET","path":path},"response":response})
}
