//! Limites de uso das assinaturas (janela de 5h e semanal) e uso recente.
//!
//! - **Claude**: `GET /api/oauth/usage` com o token OAuth que o próprio Claude
//!   Code salvou em `.credentials.json` (nunca é renovado/alterado aqui).
//! - **Codex**: a CLI grava `rate_limits` em cada evento `token_count` dos logs
//!   de sessão (`~/.codex/sessions/**/*.jsonl`); lemos o mais recente.
//!
//! O histórico (24h/7d/30d) vem dos logs locais de cada CLI, com cache por
//! arquivo (caminho + mtime + tamanho) para não reprocessar GBs a cada consulta.

use std::collections::{HashMap, HashSet};
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use asaf_protocol::{AgentKind, AgentLimits, AgentUsageHistory, LimitWindow, UsagePeriod};
use serde_json::Value;

use crate::{adapter_for, env_or_home};

const USAGE_URL: &str = "https://api.anthropic.com/api/oauth/usage";
const HTTP_TIMEOUT: Duration = Duration::from_secs(8);
const DAY: i64 = 86_400;
/// Períodos do histórico: (rótulo, horas).
const PERIODS: [(&str, u32); 3] = [("24h", 24), ("7d", 24 * 7), ("30d", 24 * 30)];

/// Agentes com limites de assinatura conhecidos.
pub const SUPPORTED: [AgentKind; 2] = [AgentKind::Claude, AgentKind::Codex];

pub fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// Limites atuais de `kind` (bloqueante: rede/disco).
pub fn fetch(kind: AgentKind) -> AgentLimits {
    let mut out = AgentLimits {
        agent: kind,
        plan: None,
        five_hour: None,
        weekly: None,
        updated_at: None,
        error: None,
    };
    let r = match kind {
        AgentKind::Claude => claude_limits(&mut out),
        AgentKind::Codex => codex_limits(&mut out),
        _ => Err("limites indisponíveis para este agente".into()),
    };
    if let Err(e) = r {
        out.error = Some(e);
    }
    out
}

// ---------------------------------------------------------------- Claude

fn claude_limits(out: &mut AgentLimits) -> Result<(), String> {
    let paths: Vec<PathBuf> = adapter_for(AgentKind::Claude)
        .credential_paths()
        .into_iter()
        .filter(|p| p.is_file())
        .collect();
    if paths.is_empty() {
        return Err("sem login no Claude Code".into());
    }
    let mut oauths = vec![];
    let mut last_err = String::new();
    for path in &paths {
        match std::fs::read_to_string(path)
            .map_err(|e| format!("credenciais ilegíveis: {e}"))
            .and_then(|t| {
                serde_json::from_str::<Value>(&t).map_err(|e| format!("credenciais inválidas: {e}"))
            }) {
            Ok(v) => oauths.push(v["claudeAiOauth"].clone()),
            Err(e) => last_err = e,
        }
    }
    let oauth = pick_claude_oauth(&oauths, now()).ok_or(last_err)?;
    out.plan = oauth["subscriptionType"].as_str().map(str::to_string);
    let token = oauth["accessToken"]
        .as_str()
        .filter(|t| !t.is_empty())
        .ok_or("login sem assinatura (token OAuth ausente)")?;
    if let Some(exp) = oauth["expiresAt"].as_i64() {
        if exp / 1000 <= now() {
            return Err("token expirado — use o Claude Code para renová-lo".into());
        }
    }
    let resp = ureq::get(USAGE_URL)
        .timeout(HTTP_TIMEOUT)
        .set("Authorization", &format!("Bearer {token}"))
        .set("anthropic-beta", "oauth-2025-04-20")
        .call()
        .map_err(|e| match e {
            ureq::Error::Status(401, _) => {
                "token recusado — use o Claude Code para renová-lo".into()
            }
            ureq::Error::Status(429, _) => {
                "limite de consultas atingido; tente em instantes".into()
            }
            ureq::Error::Status(c, _) => format!("API de uso respondeu {c}"),
            ureq::Error::Transport(t) => format!("sem conexão com a API de uso: {t}"),
        })?;
    let body = resp
        .into_string()
        .map_err(|e| format!("resposta ilegível: {e}"))?;
    let v: Value = serde_json::from_str(&body).map_err(|e| format!("resposta inválida: {e}"))?;
    parse_claude_usage(&v, out);
    out.updated_at = Some(now());
    Ok(())
}

/// Escolhe as credenciais a usar: a primeira (pela prioridade de
/// `credential_paths`) com token válido; senão a primeira com token.
/// Assim um `~/.claude` vencido não esconde o `CLAUDE_CONFIG_DIR` atual e
/// vice-versa.
pub fn pick_claude_oauth(oauths: &[Value], now: i64) -> Option<&Value> {
    let has_token = |o: &&Value| o["accessToken"].as_str().is_some_and(|t| !t.is_empty());
    let valid = |o: &&Value| o["expiresAt"].as_i64().is_none_or(|e| e / 1000 > now);
    oauths
        .iter()
        .filter(has_token)
        .find(valid)
        .or_else(|| oauths.iter().find(has_token))
        .or_else(|| oauths.first())
}

/// Se a consulta atual falhou sem dados, reaproveita os últimos limites bons
/// (mantendo o erro para a UI avisar que estão desatualizados). Janelas cujo
/// reinício já passou voltam a 0% usado.
pub fn carry_over(prev: &AgentLimits, cur: &mut AgentLimits, now: i64) {
    if cur.error.is_none() || cur.five_hour.is_some() || cur.weekly.is_some() {
        return;
    }
    let roll = |w: &Option<LimitWindow>| {
        w.clone().map(|mut w| {
            if w.resets_at.is_some_and(|r| r <= now) {
                w.used_percent = 0.0;
                w.resets_at = None;
            }
            w
        })
    };
    cur.five_hour = roll(&prev.five_hour);
    cur.weekly = roll(&prev.weekly);
    cur.updated_at = prev.updated_at;
    if cur.plan.is_none() {
        cur.plan = prev.plan.clone();
    }
}

pub fn parse_claude_usage(v: &Value, out: &mut AgentLimits) {
    let win = |w: &Value, minutes: u32| -> Option<LimitWindow> {
        let used = w["utilization"].as_f64()?;
        Some(LimitWindow {
            used_percent: used.clamp(0.0, 100.0),
            window_minutes: minutes,
            resets_at: w["resets_at"].as_str().and_then(parse_iso),
        })
    };
    out.five_hour = win(&v["five_hour"], 300);
    out.weekly = win(&v["seven_day"], 7 * 24 * 60);
}

// ---------------------------------------------------------------- Codex

fn codex_home() -> Vec<PathBuf> {
    env_or_home("CODEX_HOME", "", ".codex")
}

fn claude_home() -> Vec<PathBuf> {
    env_or_home("CLAUDE_CONFIG_DIR", "", ".claude")
}

fn codex_limits(out: &mut AgentLimits) -> Result<(), String> {
    if !adapter_for(AgentKind::Codex)
        .credential_paths()
        .iter()
        .any(|p| p.is_file())
    {
        return Err("sem login no Codex".into());
    }
    let mut files = jsonl_files(&codex_home(), "sessions", 30);
    files.sort_by_key(|f| std::cmp::Reverse(f.1));
    // o evento mais recente com `rate_limits`, nos arquivos mais novos primeiro
    for (path, _, _) in files.iter().take(20) {
        if let Some((ts, rl)) = last_rate_limits(path) {
            apply_codex_rate_limits(&rl, ts, now(), out);
            return Ok(());
        }
    }
    Err("nenhuma sessão recente do Codex — use-o uma vez para ler os limites".into())
}

fn last_rate_limits(path: &Path) -> Option<(i64, Value)> {
    let f = std::fs::File::open(path).ok()?;
    let mut last = None;
    for line in BufReader::new(f).lines().map_while(Result::ok) {
        if !line.contains("\"rate_limits\"") {
            continue;
        }
        let Ok(v) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        let rl = &v["payload"]["rate_limits"];
        if rl.is_object() {
            let ts = v["timestamp"].as_str().and_then(parse_iso).unwrap_or(0);
            last = Some((ts, rl.clone()));
        }
    }
    last
}

pub fn apply_codex_rate_limits(rl: &Value, ts: i64, now: i64, out: &mut AgentLimits) {
    out.plan = rl["plan_type"].as_str().map(str::to_string);
    out.updated_at = Some(ts);
    for key in ["primary", "secondary"] {
        let w = &rl[key];
        let Some(used) = w["used_percent"].as_f64() else {
            continue;
        };
        let minutes = w["window_minutes"].as_u64().unwrap_or(0) as u32;
        let mut resets = w["resets_at"]
            .as_i64()
            .or_else(|| w["resets_in_seconds"].as_i64().map(|s| ts + s));
        let mut used = used.clamp(0.0, 100.0);
        // a janela já virou desde o último evento: nada consumido nela ainda
        if resets.is_some_and(|r| r <= now) {
            used = 0.0;
            resets = None;
        }
        let lw = LimitWindow {
            used_percent: used,
            window_minutes: minutes,
            resets_at: resets,
        };
        if minutes > 0 && minutes <= 24 * 60 {
            out.five_hour = Some(lw);
        } else {
            out.weekly = Some(lw);
        }
    }
}

// ---------------------------------------------------------------- histórico

/// Resumo de um arquivo de log: sessão + (id da mensagem, hora, tokens).
#[derive(Clone, Default)]
struct FileSummary {
    session: Option<String>,
    entries: Vec<(Option<String>, i64, u64)>,
}

type Cache = HashMap<PathBuf, (SystemTime, u64, FileSummary)>;
static CACHE: Mutex<Option<Cache>> = Mutex::new(None);

/// Uso recente de `kind` a partir dos logs locais (bloqueante).
pub fn history(kind: AgentKind) -> AgentUsageHistory {
    let (roots, sub, parse): (Vec<PathBuf>, &str, fn(&Path) -> FileSummary) = match kind {
        AgentKind::Claude => (claude_home(), "projects", summarize_claude),
        AgentKind::Codex => (codex_home(), "sessions", summarize_codex),
        _ => {
            return AgentUsageHistory {
                agent: kind,
                periods: vec![],
                error: Some("histórico indisponível para este agente".into()),
            }
        }
    };
    let files = jsonl_files(&roots, sub, 30);
    let mut guard = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    let cache = guard.get_or_insert_with(HashMap::new);
    let mut summaries = Vec::with_capacity(files.len());
    for (path, mtime, len) in files {
        let hit = cache
            .get(&path)
            .filter(|(m, l, _)| *m == mtime && *l == len)
            .map(|(_, _, s)| s.clone());
        let s = hit.unwrap_or_else(|| {
            let s = parse(&path);
            cache.insert(path.clone(), (mtime, len, s.clone()));
            s
        });
        summaries.push(s);
    }
    drop(guard);
    AgentUsageHistory {
        agent: kind,
        periods: aggregate(&summaries, now()),
        error: None,
    }
}

fn aggregate(files: &[FileSummary], now: i64) -> Vec<UsagePeriod> {
    PERIODS
        .iter()
        .map(|(label, hours)| {
            let since = now - *hours as i64 * 3600;
            let mut seen = HashSet::new();
            let mut sessions = HashSet::new();
            let mut tokens = 0u64;
            for f in files {
                let mut active = false;
                for (id, ts, t) in &f.entries {
                    if *ts < since {
                        continue;
                    }
                    // retomadas de sessão podem repetir mensagens em outro arquivo
                    if let Some(id) = id {
                        if !seen.insert(id.as_str()) {
                            continue;
                        }
                    }
                    tokens += t;
                    active = true;
                }
                if active {
                    if let Some(s) = &f.session {
                        sessions.insert(s.as_str());
                    }
                }
            }
            UsagePeriod {
                label: label.to_string(),
                hours: *hours,
                tokens,
                sessions: sessions.len() as u32,
            }
        })
        .collect()
}

fn summarize_claude(path: &Path) -> FileSummary {
    let mut s = FileSummary::default();
    // subagentes contam tokens, mas não são sessões próprias
    let sub = path.components().any(|c| c.as_os_str() == "subagents");
    let Ok(f) = std::fs::File::open(path) else {
        return s;
    };
    let mut seen = HashSet::new();
    for line in BufReader::new(f).lines().map_while(Result::ok) {
        if !line.contains("\"usage\"") {
            continue;
        }
        let Ok(v) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        if v["type"] != "assistant" {
            continue;
        }
        let u = &v["message"]["usage"];
        let tokens = [
            "input_tokens",
            "output_tokens",
            "cache_creation_input_tokens",
            "cache_read_input_tokens",
        ]
        .iter()
        .map(|k| u[k].as_u64().unwrap_or(0))
        .sum::<u64>();
        let Some(ts) = v["timestamp"].as_str().and_then(parse_iso) else {
            continue;
        };
        let id = match (v["message"]["id"].as_str(), v["requestId"].as_str()) {
            (Some(m), r) => Some(format!("{m}:{}", r.unwrap_or(""))),
            _ => None,
        };
        // o stream grava a mesma mensagem várias vezes (uma por bloco)
        if let Some(id) = &id {
            if !seen.insert(id.clone()) {
                continue;
            }
        }
        if s.session.is_none() && !sub {
            s.session = v["sessionId"].as_str().map(str::to_string);
        }
        s.entries.push((id, ts, tokens));
    }
    s
}

fn summarize_codex(path: &Path) -> FileSummary {
    let mut s = FileSummary {
        session: Some(path.to_string_lossy().into_owned()),
        ..Default::default()
    };
    let Ok(f) = std::fs::File::open(path) else {
        return s;
    };
    let mut prev = 0u64;
    for line in BufReader::new(f).lines().map_while(Result::ok) {
        if !line.contains("\"token_count\"") {
            continue;
        }
        let Ok(v) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        let Some(total) = v["payload"]["info"]["total_token_usage"]["total_tokens"].as_u64() else {
            continue;
        };
        // eventos repetem o total acumulado: conta só o incremento
        if total > prev {
            if let Some(ts) = v["timestamp"].as_str().and_then(parse_iso) {
                s.entries.push((None, ts, total - prev));
            }
            prev = total;
        }
    }
    s
}

/// `*.jsonl` sob `<root>/<sub>` modificados nos últimos `days` dias.
fn jsonl_files(roots: &[PathBuf], sub: &str, days: i64) -> Vec<(PathBuf, SystemTime, u64)> {
    let cutoff = UNIX_EPOCH + Duration::from_secs((now() - days * DAY).max(0) as u64);
    let mut out = vec![];
    let mut seen = HashSet::new();
    for root in roots {
        let dir = root.join(sub);
        let key = dir.canonicalize().unwrap_or_else(|_| dir.clone());
        if !seen.insert(key) {
            continue;
        }
        walk(&dir, 0, &mut |p| {
            if p.extension().is_some_and(|e| e == "jsonl") {
                if let Ok(m) = p.metadata() {
                    let mtime = m.modified().unwrap_or(UNIX_EPOCH);
                    if mtime >= cutoff {
                        out.push((p.to_path_buf(), mtime, m.len()));
                    }
                }
            }
        });
    }
    out
}

fn walk(dir: &Path, depth: usize, f: &mut dyn FnMut(&Path)) {
    if depth > 6 {
        return;
    }
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for e in rd.flatten() {
        let p = e.path();
        match e.file_type() {
            Ok(t) if t.is_dir() => walk(&p, depth + 1, f),
            Ok(t) if t.is_file() => f(&p),
            _ => {}
        }
    }
}

/// ISO-8601 (`2026-12-04T19:01:06.288Z`, `...+00:00`) → Unix em segundos.
pub fn parse_iso(s: &str) -> Option<i64> {
    let b = s.as_bytes();
    if b.len() < 19 || b[4] != b'-' || b[7] != b'-' || b[13] != b':' || b[16] != b':' {
        return None;
    }
    let n = |r: std::ops::Range<usize>| s.get(r)?.parse::<i64>().ok();
    let (y, mo, d) = (n(0..4)?, n(5..7)?, n(8..10)?);
    let (h, mi, se) = (n(11..13)?, n(14..16)?, n(17..19)?);
    // pula a fração de segundo e lê o fuso
    let mut i = 19;
    if b.get(i) == Some(&b'.') {
        i += 1;
        while b.get(i).is_some_and(u8::is_ascii_digit) {
            i += 1;
        }
    }
    let offset = match b.get(i) {
        None | Some(b'Z') | Some(b'z') => 0,
        Some(sign @ (b'+' | b'-')) => {
            let oh = n(i + 1..i + 3)?;
            let om = n(i + 4..i + 6).unwrap_or(0);
            let o = oh * 3600 + om * 60;
            if *sign == b'+' {
                o
            } else {
                -o
            }
        }
        _ => return None,
    };
    Some(days_from_civil(y, mo, d) * DAY + h * 3600 + mi * 60 + se - offset)
}

/// Dias desde 1970-01-01 (algoritmo de Howard Hinnant).
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn empty(kind: AgentKind) -> AgentLimits {
        AgentLimits {
            agent: kind,
            plan: None,
            five_hour: None,
            weekly: None,
            updated_at: None,
            error: None,
        }
    }

    /// Inverso de `days_from_civil` (Hinnant).
    fn civil_from_days(z: i64) -> (i64, i64, i64) {
        let z = z + 719_468;
        let era = z.div_euclid(146_097);
        let doe = z - era * 146_097;
        let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
        let mp = (5 * doy + 2) / 153;
        let d = doy - (153 * mp + 2) / 5 + 1;
        let m = if mp < 10 { mp + 3 } else { mp - 9 };
        (yoe + era * 400 + i64::from(m <= 2), m, d)
    }

    #[test]
    fn iso_parsing() {
        assert_eq!(parse_iso("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(parse_iso("2026-12-04T19:01:06.288Z"), Some(1_796_410_866));
        assert_eq!(
            parse_iso("2026-12-05T02:40:00.334036+00:00"),
            Some(1_796_438_400)
        );
        assert_eq!(parse_iso("2026-12-05T05:40:00+03:00"), Some(1_796_438_400));
        assert_eq!(parse_iso("lixo"), None);
    }

    #[test]
    fn claude_usage_response() {
        let mut out = empty(AgentKind::Claude);
        parse_claude_usage(
            &json!({
                "five_hour": {"utilization": 62.0, "resets_at": "2026-12-05T02:40:00.334036+00:00"},
                "seven_day": {"utilization": 43.0, "resets_at": null},
                "seven_day_opus": null
            }),
            &mut out,
        );
        let f = out.five_hour.unwrap();
        assert_eq!(
            (f.used_percent, f.window_minutes, f.resets_at),
            (62.0, 300, Some(1_796_438_400))
        );
        let w = out.weekly.unwrap();
        assert_eq!(
            (w.used_percent, w.window_minutes, w.resets_at),
            (43.0, 10080, None)
        );
    }

    #[test]
    fn picks_valid_claude_credentials() {
        let now = 1_000_000;
        let expired = json!({"accessToken": "a", "expiresAt": (now - 10) * 1000});
        let valid = json!({"accessToken": "b", "expiresAt": (now + 10) * 1000});
        let empty = json!({});
        let all = [empty.clone(), expired.clone(), valid.clone()];
        assert_eq!(pick_claude_oauth(&all, now), Some(&valid));
        let only_expired = [empty.clone(), expired.clone()];
        assert_eq!(pick_claude_oauth(&only_expired, now), Some(&expired));
        assert_eq!(pick_claude_oauth(std::slice::from_ref(&empty), now), Some(&empty));
        assert_eq!(pick_claude_oauth(&[], now), None);
    }

    #[test]
    fn carry_over_keeps_last_good_limits() {
        let now = 1_000_000;
        let w = |used: f64, resets: i64| LimitWindow {
            used_percent: used,
            window_minutes: 300,
            resets_at: Some(resets),
        };
        let prev = AgentLimits {
            agent: AgentKind::Claude,
            plan: Some("pro".into()),
            five_hour: Some(w(40.0, now - 5)),
            weekly: Some(w(30.0, now + 500)),
            updated_at: Some(now - 600),
            error: None,
        };
        let mut cur = AgentLimits {
            plan: None,
            five_hour: None,
            weekly: None,
            updated_at: None,
            error: Some("token expirado".into()),
            ..prev.clone()
        };
        carry_over(&prev, &mut cur, now);
        let five = cur.five_hour.clone().unwrap();
        assert_eq!((five.used_percent, five.resets_at), (0.0, None));
        assert_eq!(cur.weekly, prev.weekly);
        assert_eq!(cur.updated_at, Some(now - 600));
        assert_eq!(cur.plan.as_deref(), Some("pro"));
        assert!(cur.error.is_some());

        // consulta bem-sucedida não é tocada
        let mut ok = prev.clone();
        ok.five_hour = Some(w(1.0, now + 9));
        let before = ok.clone();
        carry_over(&prev, &mut ok, now);
        assert_eq!(ok, before);
    }

    #[test]
    fn codex_rate_limits_and_stale_windows() {
        let rl = json!({
            "primary": {"used_percent": 2.0, "window_minutes": 300, "resets_at": 1_000},
            "secondary": {"used_percent": 3.0, "window_minutes": 10080, "resets_at": 9_000},
            "plan_type": "plus"
        });
        let mut out = empty(AgentKind::Codex);
        apply_codex_rate_limits(&rl, 500, 2_000, &mut out);
        assert_eq!(out.plan.as_deref(), Some("plus"));
        // a janela de 5h já reiniciou desde o evento
        let f = out.five_hour.unwrap();
        assert_eq!((f.used_percent, f.resets_at), (0.0, None));
        let w = out.weekly.unwrap();
        assert_eq!((w.used_percent, w.resets_at), (3.0, Some(9_000)));
    }

    #[test]
    fn summaries_dedupe_and_aggregate() {
        let dir = tempfile::tempdir().unwrap();
        let now = now();
        let iso = |ago: i64| {
            let t = now - ago;
            let (y, m, d) = civil_from_days(t.div_euclid(DAY));
            let secs = t.rem_euclid(DAY);
            format!(
                "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z",
                secs / 3600,
                secs % 3600 / 60,
                secs % 60
            )
        };
        let line = |id: &str, ago: i64, tok: u64| {
            json!({"type":"assistant","sessionId":"s1","requestId":"r","timestamp":iso(ago),
                   "message":{"id":id,"usage":{"input_tokens":tok,"output_tokens":0}}})
            .to_string()
        };
        let p = dir.path().join("a.jsonl");
        let body = [
            line("m1", 3600, 10),
            line("m1", 3600, 10),
            line("m2", 3 * DAY, 100),
            line("m3", 20 * DAY, 1000),
        ]
        .join("\n");
        std::fs::write(&p, body).unwrap();
        let s = summarize_claude(&p);
        assert_eq!(s.entries.len(), 3);
        let periods = aggregate(&[s.clone(), s], now);
        let got: Vec<_> = periods
            .iter()
            .map(|p| (p.label.as_str(), p.tokens, p.sessions))
            .collect();
        assert_eq!(got, [("24h", 10, 1), ("7d", 110, 1), ("30d", 1110, 1)]);
    }
}
