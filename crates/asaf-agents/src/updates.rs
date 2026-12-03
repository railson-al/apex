//! Verificação de atualização das CLIs dos agentes.
//!
//! As CLIs podem vir de vários canais (instalador nativo, npm, Homebrew,
//! WinGet...). A forma de instalação é deduzida do caminho real do executável
//! e decide (a) de onde vem a "última versão" e (b) qual comando atualiza sem
//! criar uma segunda cópia. Fontes conferidas em 2026-12-03:
//! - Homebrew: cask `claude-code`, cask `codex`, fórmula `gemini-cli`, fórmula `opencode`
//! - WinGet: `Anthropic.ClaudeCode`, `OpenAI.Codex` (não há Gemini/OpenCode)
//! - GitHub: `openai/codex` (tags `rust-vX`), `google-gemini/gemini-cli`
//! - OpenCode 1 = npm `opencode-ai`; OpenCode 2 = npm `@opencode/cli`
//!   (o `releases/latest` do GitHub aponta para a linha 1, por isso não é usado)

use std::path::Path;
use std::time::Duration;

use asaf_protocol::{AgentKind, AgentUpdate, InstallMethod};

/// Deduz a forma de instalação pelo caminho real (links resolvidos) do executável.
pub fn detect_method(kind: AgentKind, resolved: &str) -> InstallMethod {
    let p = resolved.replace('\\', "/").to_lowercase();
    let has = |s: &str| p.contains(s);
    use InstallMethod as I;
    match kind {
        AgentKind::Claude if has("/.local/share/claude/versions/") || has("/claude/versions/") => return I::Native,
        AgentKind::Codex if has("/.codex/packages/standalone/") => return I::Standalone,
        AgentKind::Opencode if has("/.opencode/bin/") => return I::Script,
        _ => {}
    }
    if has("/nix/store/") {
        I::Nix
    } else if has("/mise/installs/") {
        I::Mise
    } else if has("/caskroom/") || has("/cellar/") || has("/homebrew/") || has("/linuxbrew/") {
        I::Homebrew
    } else if has("/winget/packages/") || has("/winget/links/") {
        I::Winget
    } else if has("/scoop/") {
        I::Scoop
    } else if has("/chocolatey/") {
        I::Chocolatey
    } else if has("/.bun/") {
        I::Bun
    } else if has("/pnpm/") || has("/.pnpm/") {
        I::Pnpm
    } else if has("/.yarn/") || has("/yarn/global/") {
        I::Yarn
    } else if has("/node_modules/") {
        I::Npm
    } else {
        I::Unknown
    }
}

/// Pacote npm do agente (OpenCode muda de pacote na versão 2).
pub fn npm_package(kind: AgentKind, installed: Option<&str>) -> &'static str {
    match kind {
        AgentKind::Claude => "@anthropic-ai/claude-code",
        AgentKind::Codex => "@openai/codex",
        AgentKind::Gemini => "@google/gemini-cli",
        AgentKind::Opencode if major(installed) >= 2 => "@opencode/cli",
        AgentKind::Opencode => "opencode-ai",
    }
}

fn major(v: Option<&str>) -> u64 {
    v.and_then(|v| v.split('.').next()?.parse().ok()).unwrap_or(0)
}

/// Comando de atualização e se é o comando da própria CLI.
/// `None` = não há comando seguro para sugerir (ex.: nix, origem desconhecida).
pub fn update_command(kind: AgentKind, method: InstallMethod, installed: Option<&str>) -> Option<(String, bool)> {
    use InstallMethod as I;
    let own = |c: &str| Some((c.to_string(), true));
    let ext = |c: String| Some((c, false));
    let pkg = npm_package(kind, installed);
    match (kind, method) {
        // `claude update` já delega ao gerenciador de pacotes quando preciso
        (AgentKind::Claude, I::Homebrew) => ext("brew upgrade --cask claude-code".into()),
        (AgentKind::Claude, I::Winget) => ext("winget upgrade Anthropic.ClaudeCode".into()),
        (AgentKind::Claude, I::Nix | I::Mise) => None,
        (AgentKind::Claude, _) => own("claude update"),

        // `opencode upgrade` nem sempre detecta a instalação sozinho
        // ("Could not detect the installation method"): passa a que detectamos.
        (AgentKind::Opencode, m) => {
            let method = match m {
                I::Script => "curl",
                I::Npm => "npm",
                I::Pnpm => "pnpm",
                I::Bun => "bun",
                I::Yarn => "yarn",
                I::Homebrew => "brew",
                I::Winget => "winget",
                _ => return None,
            };
            Some((format!("opencode upgrade --method {method}"), true))
        }

        (AgentKind::Codex, I::Standalone) => own("codex update"),
        (AgentKind::Codex, I::Homebrew) => ext("brew upgrade --cask codex".into()),
        (AgentKind::Codex, I::Winget) => ext("winget upgrade OpenAI.Codex".into()),

        (AgentKind::Gemini, I::Homebrew) => ext("brew upgrade gemini-cli".into()),

        (_, I::Npm) => ext(format!("npm install -g {pkg}@latest")),
        (_, I::Bun) => ext(format!("bun add -g {pkg}@latest")),
        (_, I::Pnpm) => ext(format!("pnpm add -g {pkg}@latest")),
        (_, I::Yarn) => ext(format!("yarn global add {pkg}@latest")),
        _ => None,
    }
}

/// O app pode rodar o comando sozinho? Só o da própria CLI e os gerenciadores
/// que não pedem confirmação/senha (WinGet, Scoop, Chocolatey ficam de fora).
pub fn can_run(method: InstallMethod, self_update: bool) -> bool {
    use InstallMethod as I;
    self_update || matches!(method, I::Npm | I::Bun | I::Pnpm | I::Yarn | I::Homebrew)
}

/// Comando de atualização pronto para executar.
#[derive(Debug, Clone, PartialEq)]
pub struct UpdatePlan {
    pub argv: Vec<String>,
    /// HOME a usar: instaladores por script gravam em `$HOME/...`; forçamos o
    /// HOME dono da instalação detectada para não criar uma cópia em outro lugar.
    pub home: Option<std::path::PathBuf>,
}

/// Diretório "home" dono de uma instalação por script/nativa/standalone
/// (pai de `.opencode`, `.codex` ou `.local`).
pub fn install_home(method: InstallMethod, resolved: &Path) -> Option<std::path::PathBuf> {
    let marker = match method {
        InstallMethod::Script => ".opencode",
        InstallMethod::Standalone => ".codex",
        InstallMethod::Native => ".local",
        _ => return None,
    };
    resolved
        .ancestors()
        .find(|a| a.file_name().is_some_and(|n| n == marker))
        .and_then(Path::parent)
        .map(Path::to_path_buf)
}

/// Monta o comando no servidor (nunca a partir de texto do cliente).
/// O comando próprio roda pelo mesmo executável detectado, para atualizar
/// exatamente essa instalação.
pub fn plan_update(kind: AgentKind, binary: &Path, version_output: Option<&str>) -> Result<UpdatePlan, String> {
    let installed = version_output.and_then(parse_version);
    let resolved = std::fs::canonicalize(binary).unwrap_or_else(|_| binary.to_path_buf());
    let method = detect_method(kind, &resolved.to_string_lossy());
    let (cmd, own) = update_command(kind, method, installed.as_deref())
        .ok_or("sem comando de atualização seguro para esta instalação")?;
    if !can_run(method, own) {
        return Err(format!("execute manualmente: {cmd}"));
    }
    let mut argv: Vec<String> = cmd.split_whitespace().map(str::to_string).collect();
    argv[0] = if own {
        binary.to_string_lossy().into_owned()
    } else {
        asaf_platform::find_executable(&argv[0])
            .ok_or_else(|| format!("{} não encontrado no PATH", argv[0]))?
            .to_string_lossy()
            .into_owned()
    };
    Ok(UpdatePlan { argv, home: install_home(method, &resolved) })
}

/// Remove sequências de controle de terminal (cores, cursor) e mantém só o
/// último estado de cada linha redesenhada com `\r` (spinners).
pub fn clean_output(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut it = s.chars().peekable();
    while let Some(c) = it.next() {
        match c {
            '\u{1b}' => match it.next() {
                // CSI: ESC [ ... byte final
                Some('[') => {
                    let fin = it.by_ref().find(|d| ('@'..='~').contains(d));
                    // cursor para a esquerda/coluna: a linha vai ser redesenhada
                    if matches!(fin, Some('D' | 'G')) {
                        let start = out.rfind('\n').map_or(0, |i| i + 1);
                        out.replace_range(start.., "");
                    }
                }
                // OSC: ESC ] ... BEL ou ESC \
                Some(']') => {
                    while let Some(d) = it.next() {
                        if d == '\u{7}' || (d == '\u{1b}' && it.next_if_eq(&'\\').is_some()) {
                            break;
                        }
                    }
                }
                _ => {}
            },
            '\r' if it.peek() != Some(&'\n') => {
                // volta ao início da linha: descarta o que já foi desenhado nela
                let start = out.rfind('\n').map_or(0, |i| i + 1);
                out.replace_range(start.., "");
            }
            c if c.is_control() && c != '\n' && c != '\t' => {}
            c => out.push(c),
        }
    }
    out.lines()
        .map(str::trim_end)
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

/// Tempo máximo de uma atualização.
pub const UPDATE_TIMEOUT: Duration = Duration::from_secs(10 * 60);
const OUTPUT_TAIL: usize = 4000;

/// Mantém só o final da saída (o que importa num erro), em fronteira de caractere.
pub fn tail(s: &str, max: usize) -> String {
    if s.len() <= max {
        return s.to_string();
    }
    let mut start = s.len() - max;
    while !s.is_char_boundary(start) {
        start += 1;
    }
    format!("…{}", &s[start..])
}

/// Executa a atualização sem terminal (stdin fechado: prompts falham em vez
/// de travar). Retorna sucesso e o final da saída combinada.
pub async fn run_update(plan: &UpdatePlan, timeout: Duration) -> (bool, String) {
    let argv = &plan.argv;
    let mut cmd = tokio::process::Command::new(&argv[0]);
    cmd.args(&argv[1..])
        .stdin(std::process::Stdio::null())
        .env("NO_COLOR", "1")
        .kill_on_drop(true);
    if let Some(h) = &plan.home {
        cmd.env("HOME", h);
    }
    let fut = cmd.output();
    match tokio::time::timeout(timeout, fut).await {
        Err(_) => (false, format!("tempo esgotado após {} min", timeout.as_secs() / 60)),
        Ok(Err(e)) => (false, format!("falha ao executar {}: {e}", argv[0])),
        Ok(Ok(out)) => {
            let text = format!(
                "{}{}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            );
            (out.status.success(), tail(&clean_output(&text), OUTPUT_TAIL))
        }
    }
}

/// Onde procurar a última versão, conforme o canal de instalação.
#[derive(Debug, Clone, PartialEq)]
pub enum Source {
    Npm(&'static str),
    BrewCask(&'static str),
    BrewFormula(&'static str),
    GithubLatest(&'static str),
}

pub fn version_source(kind: AgentKind, method: InstallMethod, installed: Option<&str>) -> Source {
    use InstallMethod as I;
    match (kind, method) {
        (AgentKind::Claude, I::Homebrew) => Source::BrewCask("claude-code"),
        (AgentKind::Codex, I::Homebrew) => Source::BrewCask("codex"),
        (AgentKind::Gemini, I::Homebrew) => Source::BrewFormula("gemini-cli"),
        (AgentKind::Opencode, I::Homebrew) => Source::BrewFormula("opencode"),
        (AgentKind::Codex, I::Npm | I::Bun | I::Pnpm | I::Yarn) => Source::Npm("@openai/codex"),
        (AgentKind::Codex, _) => Source::GithubLatest("openai/codex"),
        (AgentKind::Gemini, I::Npm | I::Bun | I::Pnpm | I::Yarn) => Source::Npm("@google/gemini-cli"),
        (AgentKind::Gemini, _) => Source::GithubLatest("google-gemini/gemini-cli"),
        // Claude nativo/WinGet acompanham as versões publicadas no npm;
        // OpenCode: o instalador oficial também usa o npm como referência.
        _ => Source::Npm(npm_package(kind, installed)),
    }
}

/// Extrai o primeiro `x.y.z` de uma saída de `--version` ou tag
/// (ex.: "2.0.14 (Claude Code)", "codex-cli 0.46.0", "rust-v0.173.0").
pub fn parse_version(s: &str) -> Option<String> {
    s.split(|c: char| !(c.is_ascii_digit() || c == '.'))
        .map(|t| t.trim_matches('.'))
        .find(|t| t.split('.').count() >= 2 && t.split('.').all(|p| !p.is_empty()))
        .map(str::to_string)
}

fn parts(v: &str) -> Vec<u64> {
    v.split('.').map(|p| p.parse().unwrap_or(0)).collect()
}

/// `true` se `latest` for estritamente maior que `installed`.
pub fn is_newer(latest: &str, installed: &str) -> bool {
    let (a, b) = (parts(latest), parts(installed));
    for i in 0..a.len().max(b.len()) {
        let (x, y) = (a.get(i).copied().unwrap_or(0), b.get(i).copied().unwrap_or(0));
        if x != y {
            return x > y;
        }
    }
    false
}

fn get_json(url: &str) -> Result<serde_json::Value, String> {
    let body = ureq::get(url)
        .set("User-Agent", "asaf-desktop")
        .timeout(Duration::from_secs(6))
        .call()
        .map_err(|e| e.to_string())?
        .into_string()
        .map_err(|e| e.to_string())?;
    serde_json::from_str(&body).map_err(|e| e.to_string())
}

/// Lê a versão de uma resposta já obtida (separado para testes).
pub fn version_from(source: &Source, v: &serde_json::Value) -> Option<String> {
    let raw = match source {
        Source::Npm(_) => v["version"].as_str(),
        Source::BrewCask(_) => v["version"].as_str(),
        Source::BrewFormula(_) => v["versions"]["stable"].as_str(),
        Source::GithubLatest(_) => v["tag_name"].as_str(),
    }?;
    parse_version(raw)
}

/// Última versão na fonte indicada (bloqueante).
pub fn latest_version(source: &Source) -> Result<String, String> {
    let url = match source {
        Source::Npm(p) => format!("https://registry.npmjs.org/{}/latest", p.replace('/', "%2f")),
        Source::BrewCask(t) => format!("https://formulae.brew.sh/api/cask/{t}.json"),
        Source::BrewFormula(t) => format!("https://formulae.brew.sh/api/formula/{t}.json"),
        Source::GithubLatest(r) => format!("https://api.github.com/repos/{r}/releases/latest"),
    };
    version_from(source, &get_json(&url)?).ok_or_else(|| "resposta sem versão".into())
}

/// Monta o relatório de atualização de um agente. Bloqueante (rede):
/// chame a partir de `spawn_blocking`.
pub fn check(kind: AgentKind, binary: Option<&Path>, version_output: Option<&str>) -> AgentUpdate {
    let installed = version_output.and_then(parse_version);
    let Some(bin) = binary.filter(|_| installed.is_some()) else {
        return AgentUpdate {
            agent: kind,
            installed_version: installed,
            install_method: None,
            latest_version: None,
            update_available: false,
            update_command: None,
            self_update: false,
            can_run: false,
            error: None,
        };
    };
    let resolved = std::fs::canonicalize(bin).unwrap_or_else(|_| bin.to_path_buf());
    let method = detect_method(kind, &resolved.to_string_lossy());
    let iv = installed.as_deref();
    let cmd = update_command(kind, method, iv);
    let (latest, error) = match latest_version(&version_source(kind, method, iv)) {
        Ok(v) => (Some(v), None),
        Err(e) => (None, Some(e)),
    };
    AgentUpdate {
        agent: kind,
        update_available: matches!((&latest, iv), (Some(l), Some(i)) if is_newer(l, i)),
        installed_version: installed,
        install_method: Some(method),
        latest_version: latest,
        self_update: cmd.as_ref().is_some_and(|c| c.1),
        can_run: cmd.as_ref().is_some_and(|c| can_run(method, c.1)),
        update_command: cmd.map(|c| c.0),
        error,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use AgentKind::*;
    use InstallMethod as I;

    #[test]
    fn detects_install_method_from_resolved_path() {
        let cases = [
            (Claude, "/home/u/.local/share/claude/versions/2.1.334", I::Native),
            (Codex, "/home/u/.codex/packages/standalone/releases/0.173.0-x86_64-unknown-linux-musl/bin/codex", I::Standalone),
            (Opencode, "/home/u/.opencode/bin/opencode", I::Script),
            (Claude, "/home/u/.nvm/versions/node/v22.1.0/lib/node_modules/@anthropic-ai/claude-code/cli.js", I::Npm),
            (Codex, "/home/u/.volta/tools/image/packages/@openai/codex/lib/node_modules/@openai/codex/bin/codex.js", I::Npm),
            (Gemini, "/home/u/.bun/install/global/node_modules/@google/gemini-cli/dist/index.js", I::Bun),
            (Gemini, "/home/u/.local/share/pnpm/global/5/node_modules/@google/gemini-cli/x.js", I::Pnpm),
            (Claude, "/opt/homebrew/Caskroom/claude-code/2.1.332/claude", I::Homebrew),
            (Gemini, "/home/linuxbrew/.linuxbrew/Cellar/gemini-cli/0.72.0/bin/gemini", I::Homebrew),
            (Codex, r"C:\Users\u\AppData\Local\Microsoft\WinGet\Packages\OpenAI.Codex_x\codex.exe", I::Winget),
            (Opencode, r"C:\Users\u\scoop\apps\opencode\current\opencode.exe", I::Scoop),
            (Opencode, "/nix/store/abc-opencode-2.4.4/bin/opencode", I::Nix),
            (Codex, "/home/u/.local/share/mise/installs/codex/0.1/bin/codex", I::Mise),
            (Claude, "/usr/bin/claude", I::Unknown),
            // caminho "nativo" de outra CLI não engana a detecção
            (Codex, "/home/u/.opencode/bin/codex", I::Unknown),
        ];
        for (k, path, want) in cases {
            assert_eq!(detect_method(k, path), want, "{k:?} {path}");
        }
    }

    #[test]
    fn prefers_each_cli_own_update_command() {
        assert_eq!(update_command(Claude, I::Native, None), Some(("claude update".into(), true)));
        assert_eq!(update_command(Claude, I::Npm, None), Some(("claude update".into(), true)));
        assert_eq!(update_command(Codex, I::Standalone, None), Some(("codex update".into(), true)));
        assert_eq!(update_command(Opencode, I::Script, Some("2.2.5")), Some(("opencode upgrade --method curl".into(), true)));
        assert_eq!(update_command(Opencode, I::Homebrew, None), Some(("opencode upgrade --method brew".into(), true)));
        assert_eq!(update_command(Opencode, I::Unknown, None), None);
        assert_eq!(update_command(Claude, I::Homebrew, None), Some(("brew upgrade --cask claude-code".into(), false)));
        assert_eq!(update_command(Codex, I::Winget, None), Some(("winget upgrade OpenAI.Codex".into(), false)));
        assert_eq!(update_command(Gemini, I::Npm, None), Some(("npm install -g @google/gemini-cli@latest".into(), false)));
        assert_eq!(update_command(Gemini, I::Bun, None), Some(("bun add -g @google/gemini-cli@latest".into(), false)));
        assert_eq!(update_command(Gemini, I::Unknown, None), None);
        assert_eq!(update_command(Opencode, I::Nix, None), None);
    }

    #[test]
    fn only_runs_safe_commands() {
        assert!(can_run(I::Native, true));
        assert!(can_run(I::Npm, false) && can_run(I::Homebrew, false));
        assert!(!can_run(I::Winget, false) && !can_run(I::Scoop, false));
    }

    #[test]
    fn install_home_is_owner_of_install_dir() {
        let h = |m, p: &str| install_home(m, Path::new(p)).map(|p| p.to_string_lossy().into_owned());
        assert_eq!(h(I::Script, "/home/u/.opencode/bin/opencode").as_deref(), Some("/home/u"));
        assert_eq!(h(I::Standalone, "/home/u/.codex/packages/standalone/releases/x/bin/codex").as_deref(), Some("/home/u"));
        assert_eq!(h(I::Native, "/home/u/.local/share/claude/versions/2.1.0").as_deref(), Some("/home/u"));
        assert_eq!(h(I::Npm, "/home/u/.nvm/x/node_modules/a"), None);
    }

    #[test]
    fn cleans_terminal_output() {
        let raw = "\u{1b}[?25l│\n◒  Upgrading\u{1b}[999D\u{1b}[J◐  Upgrading.\r◇  Upgrade complete\n\u{1b}[32mDone\u{1b}[0m\r\n";
        assert_eq!(clean_output(raw), "│\n◇  Upgrade complete\nDone");
        // spinner redesenhado com "cursor à esquerda" (ESC[999D) em vez de \r
        let spin = "│\n◒  Upgrading\u{1b}[999D\u{1b}[J◐  Upgrading.\u{1b}[999D\u{1b}[J◇  Upgrade complete\n└  Done";
        assert_eq!(clean_output(spin), "│\n◇  Upgrade complete\n└  Done");
    }

    #[test]
    fn tail_keeps_end_on_char_boundary() {
        assert_eq!(tail("abc", 10), "abc");
        assert_eq!(tail("ááááá", 3), "…á");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn run_update_reports_status_output_and_timeout() {
        let sh = |c: &str| UpdatePlan { argv: vec!["/bin/sh".to_string(), "-c".into(), c.into()], home: None };
        assert_eq!(run_update(&sh("echo ok; echo aviso >&2"), UPDATE_TIMEOUT).await, (true, "ok\naviso".into()));
        let (ok, out) = run_update(&sh("echo falhou; exit 3"), UPDATE_TIMEOUT).await;
        assert!(!ok && out == "falhou");
        // sem terminal: leitura do stdin recebe EOF em vez de travar
        assert!(!run_update(&sh("read x"), Duration::from_secs(5)).await.0);
        let (ok, out) = run_update(&sh("sleep 5"), Duration::from_millis(100)).await;
        assert!(!ok && out.contains("tempo esgotado"));
    }

    #[cfg(unix)]
    #[test]
    fn plans_own_command_with_detected_binary() {
        let dir = tempfile::tempdir().unwrap();
        let versions = dir.path().join(".local/share/claude/versions");
        std::fs::create_dir_all(&versions).unwrap();
        let real = versions.join("2.1.0");
        std::fs::write(&real, "").unwrap();
        let link = dir.path().join("claude");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        let plan = plan_update(Claude, &link, Some("2.1.0 (Claude Code)")).unwrap();
        assert_eq!(plan.argv, vec![link.to_string_lossy().into_owned(), "update".into()]);
        // HOME = dono da instalação resolvida (não o HOME do daemon)
        assert_eq!(plan.home.as_deref(), Some(dir.path().canonicalize().unwrap().as_path()));
        // origem desconhecida: recusa
        let other = dir.path().join("gemini");
        std::fs::write(&other, "").unwrap();
        assert!(plan_update(Gemini, &other, Some("0.1.0")).is_err());
    }

    #[test]
    fn picks_version_source_by_channel() {
        assert_eq!(version_source(Claude, I::Native, None), Source::Npm("@anthropic-ai/claude-code"));
        assert_eq!(version_source(Claude, I::Homebrew, None), Source::BrewCask("claude-code"));
        assert_eq!(version_source(Codex, I::Standalone, None), Source::GithubLatest("openai/codex"));
        assert_eq!(version_source(Codex, I::Npm, None), Source::Npm("@openai/codex"));
        assert_eq!(version_source(Gemini, I::Homebrew, None), Source::BrewFormula("gemini-cli"));
        assert_eq!(version_source(Opencode, I::Script, Some("2.2.5")), Source::Npm("@opencode/cli"));
        assert_eq!(version_source(Opencode, I::Script, Some("1.19.0")), Source::Npm("opencode-ai"));
    }

    #[test]
    fn reads_version_from_each_source() {
        assert_eq!(version_from(&Source::Npm("x"), &serde_json::json!({"version": "2.1.335"})).as_deref(), Some("2.1.335"));
        assert_eq!(version_from(&Source::BrewCask("x"), &serde_json::json!({"version": "0.173.0"})).as_deref(), Some("0.173.0"));
        assert_eq!(version_from(&Source::BrewFormula("x"), &serde_json::json!({"versions": {"stable": "0.72.0"}})).as_deref(), Some("0.72.0"));
        assert_eq!(version_from(&Source::GithubLatest("x"), &serde_json::json!({"tag_name": "rust-v0.173.0"})).as_deref(), Some("0.173.0"));
        assert_eq!(version_from(&Source::Npm("x"), &serde_json::json!({})), None);
    }

    #[test]
    fn parses_cli_version_output() {
        assert_eq!(parse_version("2.0.14 (Claude Code)").as_deref(), Some("2.0.14"));
        assert_eq!(parse_version("codex-cli 0.46.0").as_deref(), Some("0.46.0"));
        assert_eq!(parse_version("v0.9.1\n").as_deref(), Some("0.9.1"));
        assert_eq!(parse_version("opencode"), None);
    }

    #[test]
    fn compares_versions_numerically() {
        assert!(is_newer("0.10.0", "0.9.9"));
        assert!(is_newer("2.0.15", "2.0.14"));
        assert!(!is_newer("2.0.14", "2.0.14"));
        assert!(!is_newer("1.0.0", "1.0"));
        assert!(!is_newer("0.9.0", "0.10.0"));
    }

    #[test]
    fn not_installed_skips_network() {
        let u = check(Codex, None, None);
        assert!(!u.update_available && u.latest_version.is_none() && u.error.is_none() && u.update_command.is_none());
    }
}

/// Verificação real contra as CLIs instaladas e a rede:
/// `cargo test -p asaf-agents live_check -- --ignored --nocapture`
#[cfg(test)]
mod live {
    #[tokio::test]
    #[ignore = "usa rede e as CLIs instaladas"]
    async fn live_check() {
        for k in asaf_protocol::AgentKind::ALL {
            let st = crate::status::detect(k, Default::default()).await;
            let bin = st.binary_path.map(std::path::PathBuf::from);
            let u = super::check(k, bin.as_deref(), st.version.as_deref());
            println!("{u:?}");
        }
    }
}

/// Atualização real de uma CLI pelo mesmo caminho do daemon:
/// `ASAF_LIVE_AGENT=opencode cargo test -p asaf-agents live_update -- --ignored --nocapture`
#[cfg(test)]
mod live_update {
    #[tokio::test]
    #[ignore = "atualiza de verdade a CLI escolhida"]
    async fn live_update() {
        let name = std::env::var("ASAF_LIVE_AGENT").expect("defina ASAF_LIVE_AGENT");
        let k = asaf_protocol::AgentKind::parse(&name).expect("agente inválido");
        let st = crate::status::detect(k, Default::default()).await;
        let bin = std::path::PathBuf::from(st.binary_path.expect("não instalada"));
        let plan = super::plan_update(k, &bin, st.version.as_deref()).expect("plano");
        println!("antes: {:?}\nplano: {plan:?}", st.version);
        let (ok, out) = super::run_update(&plan, super::UPDATE_TIMEOUT).await;
        println!("ok: {ok}\nsaída:\n{out}");
        let after = crate::status::detect(k, Default::default()).await;
        let u = super::check(k, Some(&bin), after.version.as_deref());
        println!("depois: {:?}\n{u:?}", after.version);
    }
}
