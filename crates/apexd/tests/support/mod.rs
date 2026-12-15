use std::path::Path;
use std::process::Command;

pub fn git(repo: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .args(args)
        .current_dir(repo)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap().trim().into()
}

#[cfg(unix)]
pub fn publication_fixture(repo: &Path, data: &Path) -> apex_git::github::Github {
    use std::os::unix::fs::PermissionsExt;
    git(repo, &["config", "user.name", "Apex Test"]);
    git(repo, &["config", "user.email", "test@example.test"]);
    let remote = data.join("remote.git");
    git(repo, &["init", "--bare", remote.to_str().unwrap()]);
    git(repo, &["remote", "add", "origin", remote.to_str().unwrap()]);
    git(repo, &["push", "origin", "main"]);
    let program = data.join("gh-fixture");
    let quote = |p: &Path| format!("'{}'", p.display().to_string().replace('\'', "'\"'\"'"));
    let script = format!(
        r#"#!/bin/sh
data={data}
printf '%s\000' "$@" >> "$data/gh-calls"
case "$1 $2" in
 'pr list')
   if [ -f "$data/pr.json" ]; then printf '['; cat "$data/pr.json"; printf ']'; else printf '[]'; fi;;
 'pr create')
   cat > "$data/pr-body"
   if [ -f "$data/fail-create" ]; then echo 'create falhou' >&2; exit 1; fi
   head=$(git symbolic-ref --short HEAD)
   sha=$(git rev-parse HEAD)
   printf '{{"number":42,"url":"https://github.com/test/repo/pull/42","title":"Task PR","state":"OPEN","headRefName":"%s","headRefOid":"%s","baseRefName":"main","author":{{"login":"test"}},"isDraft":false,"body":"Task","mergeable":"MERGEABLE","reviewDecision":"REVIEW_REQUIRED","statusCheckRollup":[],"reviews":[]}}' "$head" "$sha" > "$data/pr.json"
   printf 'https://github.com/test/repo/pull/42\n';;
 'pr view') cat "$data/pr.json";;
 'pr diff') printf 'diff --git a/feature.txt b/feature.txt\n+implementado\n';;
 *) echo 'comando inesperado' >&2; exit 3;;
esac
"#,
        data = quote(data)
    );
    std::fs::write(&program, script).unwrap();
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
    apex_git::github::Github::new(program)
}
