//! Worktree e branch da task (contrato, seção 4): feito ao sair de `todo`.

use std::path::{Path, PathBuf};

use asaf_protocol::Task;

use super::{fail, Daemon, Halt, StepResult};

/// Raiz onde as worktrees são criadas: `worktree_root` das settings, relativo ao repo se não absoluto.
pub(crate) fn worktree_root(repo: &Path, configured: &str) -> PathBuf {
    let root = PathBuf::from(configured);
    if root.is_absolute() {
        root
    } else {
        repo.join(root)
    }
}

/// Nome da branch da task: `asaf/task-<n>-<slug do título>`.
pub(crate) fn branch_name(number: i64, title: &str) -> String {
    format!("asaf/task-{number}-{}", slugify(title, 40))
}

/// Slug ASCII em minúsculas (acentos do português viram letras simples), com
/// hífens no lugar de qualquer outro caractere, no máximo `max` caracteres.
pub(crate) fn slugify(text: &str, max: usize) -> String {
    let mut out = String::new();
    let mut pending_dash = false;
    for c in text.chars().flat_map(|c| fold_accent(c).to_lowercase()) {
        if c.is_ascii_alphanumeric() {
            if pending_dash && !out.is_empty() {
                out.push('-');
            }
            pending_dash = false;
            out.push(c);
        } else {
            pending_dash = true;
        }
    }
    let mut out: String = out.chars().take(max).collect();
    while out.ends_with('-') {
        out.pop();
    }
    if out.is_empty() {
        "tarefa".into()
    } else {
        out
    }
}

fn fold_accent(c: char) -> char {
    match c {
        'á' | 'à' | 'â' | 'ã' | 'ä' | 'Á' | 'À' | 'Â' | 'Ã' | 'Ä' => 'a',
        'é' | 'è' | 'ê' | 'ë' | 'É' | 'È' | 'Ê' | 'Ë' => 'e',
        'í' | 'ì' | 'î' | 'ï' | 'Í' | 'Ì' | 'Î' | 'Ï' => 'i',
        'ó' | 'ò' | 'ô' | 'õ' | 'ö' | 'Ó' | 'Ò' | 'Ô' | 'Õ' | 'Ö' => 'o',
        'ú' | 'ù' | 'û' | 'ü' | 'Ú' | 'Ù' | 'Û' | 'Ü' => 'u',
        'ç' | 'Ç' => 'c',
        'ñ' | 'Ñ' => 'n',
        c => c,
    }
}

/// Base da task: `origin/<base>` se existir localmente, senão `<base>` local.
fn base_ref(repo: &Path, base: &str) -> Result<String, String> {
    let remote = format!("origin/{base}");
    if asaf_git::remote_branch_exists(repo, &remote) {
        Ok(remote)
    } else if asaf_git::branch_exists(repo, base) {
        Ok(base.to_string())
    } else {
        Err(format!("branch base não encontrada: {base}"))
    }
}

/// Caminho existente e canônico; `None` se não existir.
fn canon(p: &Path) -> Option<PathBuf> {
    p.canonicalize().ok()
}

impl Daemon {
    /// Prepara a worktree e a branch da task e grava-as na task. Idempotente:
    /// se a worktree já estiver registrada no repositório, só repõe os anexos.
    pub(crate) fn prepare_worktree(&self, task: &Task, token: u64) -> StepResult<()> {
        if !self.owns_now(&task.id, token) {
            return Err(Halt::Abandoned);
        }
        let store = self.store();
        let project = store.get_project(&task.project_id).map_err(fail)?;
        let settings = store.settings().map_err(fail)?;
        let repo = PathBuf::from(&project.path);

        // 1. busca best-effort da base (sem remote, não faz nada)
        if let Err(e) = asaf_git::fetch(&repo, "origin", &task.base_branch) {
            tracing::warn!(task = %task.id, "git fetch falhou, usando a base local: {e}");
        }
        // 2. valida a base
        let base = base_ref(&repo, &task.base_branch).map_err(Halt::Failed)?;
        // 3. branch (reaproveita a já gravada na task)
        let branch = match &task.branch {
            Some(b) => b.clone(),
            None => branch_name(task.number, &task.title),
        };
        asaf_git::validate_ref(&branch).map_err(fail)?;
        // 4. caminho: <raiz>/<nome do projeto>/task-<n>
        let path = match &task.worktree_path {
            Some(p) => PathBuf::from(p),
            None => worktree_root(&repo, &settings.worktree_root)
                .join(crate::handlers::sanitize_branch_dir(&project.name))
                .join(format!("task-{}", task.number)),
        };
        let registered = asaf_git::list_worktrees(&repo)
            .map_err(fail)?
            .iter()
            .any(|w| match (canon(Path::new(&w.path)), canon(&path)) {
                (Some(a), Some(b)) => a == b,
                _ => false,
            });
        if !registered {
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent).map_err(fail)?;
            }
            asaf_git::add_worktree(&repo, &path, &branch, true, Some(&base)).map_err(fail)?;
            let _ = store.add_task_event(
                &task.id,
                "worktree_created",
                &format!("branch {branch} em {}", path.display()),
            );
        }
        // 5. anexos em <worktree>/.asaf/attachments e .asaf/ fora do git
        let dir = path.join(".asaf").join("attachments");
        std::fs::create_dir_all(&dir).map_err(fail)?;
        for att in &task.attachments {
            let src = Path::new(&att.path);
            let Some(name) = src.file_name() else {
                return Err(Halt::Failed(format!("anexo inválido: {}", att.name)));
            };
            std::fs::copy(src, dir.join(name))
                .map_err(|e| Halt::Failed(format!("anexo {}: {e}", att.name)))?;
        }
        asaf_git::ensure_info_exclude(&repo, ".asaf/").map_err(fail)?;
        // 6. grava na task
        store
            .set_task_worktree(&task.id, &branch, &path.to_string_lossy())
            .map_err(fail)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slug_is_ascii_lowercase_and_bounded() {
        assert_eq!(
            slugify("Adicionar login com Google (OAuth)!", 40),
            "adicionar-login-com-google-oauth"
        );
        assert_eq!(
            slugify("Revisão de preço – média", 40),
            "revisao-de-preco-media"
        );
        assert_eq!(slugify("   ", 40), "tarefa");
        assert_eq!(slugify("abc def ghi", 5), "abc-d");
        // não termina em hífen mesmo quando o corte cai num separador
        assert_eq!(slugify("abc  def", 4), "abc");
    }

    #[test]
    fn branch_name_follows_contract() {
        assert_eq!(
            branch_name(12, "Tela de login"),
            "asaf/task-12-tela-de-login"
        );
        assert!(asaf_git::validate_ref(&branch_name(1, "x y z")).is_ok());
    }

    #[test]
    fn worktree_root_resolves_relative_and_absolute() {
        let repo = Path::new("/repo/app");
        assert_eq!(
            worktree_root(repo, "../.wt"),
            PathBuf::from("/repo/app/../.wt")
        );
        assert_eq!(worktree_root(repo, "/tmp/wt"), PathBuf::from("/tmp/wt"));
    }
}
