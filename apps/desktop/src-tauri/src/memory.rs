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
        match self.measure(|n| n == "asafd" || n == "asafd.exe") {
            Ok(bytes) => json!({ "bytes": bytes }),
            Err(e) => json!({ "bytes": null, "error": e }),
        }
    }

    /// RSS da árvore deste processo + processos extras escolhidos por nome.
    pub fn measure(&self, extra: impl Fn(&str) -> bool) -> Result<u64, String> {
        let mut guard = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if guard.is_none() {
            match System::new() {
                Ok(s) => *guard = Some(s),
                Err(e) => return Err(e.to_string()),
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
            // no Linux cada thread aparece como "processo" com o RSS do processo
            // inteiro: contá-las multiplicaria a memória
            .filter(|(_, p)| p.thread_kind().is_none())
            .map(|(pid, p)| (*pid, p.parent(), p.memory(), p.name().to_string_lossy().into_owned()))
            .collect();
        let me = Pid::from_u32(std::process::id());
        Ok(tree_rss(&procs, me, extra))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Regressão: threads contadas como processos inflavam a RAM (17 GB).
    /// Este processo de teste tem várias threads; a amostra deve ficar perto
    /// do RSS real lido em /proc.
    #[cfg(target_os = "linux")]
    #[test]
    fn sample_does_not_count_threads() {
        let _threads: Vec<_> = (0..32)
            .map(|_| std::thread::spawn(|| std::thread::sleep(std::time::Duration::from_millis(500))))
            .collect();
        let status = std::fs::read_to_string("/proc/self/status").unwrap();
        let rss_kb: u64 = status
            .lines()
            .find_map(|l| l.strip_prefix("VmRSS:"))
            .and_then(|v| v.split_whitespace().next()?.parse().ok())
            .unwrap();
        // árvore deste processo: com o bug seria ≥33× o RSS (uma vez por thread);
        // a folga cobre processos filhos de outros testes rodando em paralelo
        let bytes = MemoryProbe::default().measure(|_| false).unwrap();
        let rss = rss_kb * 1024;
        assert!(bytes < rss * 10, "amostra {bytes} vs rss {rss}");
    }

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
