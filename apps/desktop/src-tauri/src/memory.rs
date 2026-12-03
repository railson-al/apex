//! Consumo de memória do app: processo da shell + descendentes (webview,
//! `asafd` quando iniciado por nós) + um `asafd` que já estava rodando.

use std::collections::HashSet;
use std::sync::Mutex;

use serde_json::{json, Value};
use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};

/// `System` criado na 1ª amostra (a criação pode falhar em plataformas sem suporte).
#[derive(Default)]
pub struct MemoryProbe(Mutex<Option<System>>);

/// Soma o RSS de `root` e de todos os descendentes, mais processos extras
/// selecionados por `extra` que não estejam na árvore.
pub fn tree_rss(
    procs: &[(Pid, Option<Pid>, u64, String)],
    root: Pid,
    extra: impl Fn(&str) -> bool,
) -> u64 {
    let mut seen: HashSet<Pid> = HashSet::from([root]);
    // expande descendentes até estabilizar (a lista não vem ordenada)
    loop {
        let before = seen.len();
        for (pid, parent, _, _) in procs {
            if parent.is_some_and(|p| seen.contains(&p)) {
                seen.insert(*pid);
            }
        }
        if seen.len() == before {
            break;
        }
    }
    procs
        .iter()
        .filter(|(pid, _, _, name)| seen.contains(pid) || extra(name))
        .map(|(_, _, rss, _)| rss)
        .sum()
}

impl MemoryProbe {
    pub fn sample(&self) -> Value {
        let mut guard = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if guard.is_none() {
            match System::new() {
                Ok(s) => *guard = Some(s),
                Err(e) => return json!({ "bytes": null, "error": e.to_string() }),
            }
        }
        let sys = guard.as_mut().expect("inicializado acima");
        sys.refresh_processes_specifics(
            ProcessesToUpdate::All,
            true,
            ProcessRefreshKind::nothing()
                .with_memory()
                .with_exe(UpdateKind::OnlyIfNotSet),
        );
        let procs: Vec<_> = sys
            .processes()
            .iter()
            .map(|(pid, p)| (*pid, p.parent(), p.memory(), p.name().to_string_lossy().into_owned()))
            .collect();
        let me = Pid::from_u32(std::process::id());
        let bytes = tree_rss(&procs, me, |n| n == "asafd" || n == "asafd.exe");
        json!({ "bytes": bytes })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sums_tree_and_extra_without_double_count() {
        let p = Pid::from_u32;
        let procs = vec![
            (p(1), None, 100, "init".into()),
            (p(10), Some(p(1)), 50, "asaf".into()),
            (p(12), Some(p(11)), 5, "neto".into()), // fora de ordem
            (p(11), Some(p(10)), 20, "WebKitWebProcess".into()),
            (p(13), Some(p(10)), 30, "asafd".into()),
            (p(20), Some(p(1)), 40, "asafd".into()), // daemon independente
            (p(30), Some(p(1)), 999, "outro".into()),
        ];
        assert_eq!(tree_rss(&procs, p(10), |n| n == "asafd"), 50 + 20 + 5 + 30 + 40);
    }
}
