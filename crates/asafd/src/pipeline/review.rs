//! Veredito do review: formato explícito, sem inferência por palavras no texto.

use asaf_protocol::ReviewResult;

pub(super) fn parse_review(text: &str) -> Result<ReviewResult, String> {
    const OPEN: &str = "<asaf-result>";
    const CLOSE: &str = "</asaf-result>";
    if text.matches(OPEN).count() != 1 || text.matches(CLOSE).count() != 1 {
        return Err("review deve terminar com um único bloco <asaf-result>".into());
    }
    let (_, rest) = text.split_once(OPEN).ok_or("review sem veredito")?;
    let (json, trailing) = rest
        .split_once(CLOSE)
        .ok_or("review sem fechamento do veredito")?;
    if !trailing.trim().is_empty() {
        return Err("review contém texto após o veredito final".into());
    }
    let result: ReviewResult =
        serde_json::from_str(json).map_err(|e| format!("veredito de review inválido: {e}"))?;
    result.validate().map_err(str::to_string)?;
    Ok(result)
}
