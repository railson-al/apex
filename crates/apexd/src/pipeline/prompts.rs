//! Textos (pt-BR) enviados aos agentes em cada etapa da pipeline. Funções puras:
//! recebem a demanda já montada e devolvem o prompt.

use apex_protocol::TaskPriority;

/// Dados da demanda usados nos prompts.
#[derive(Debug, Clone, PartialEq)]
pub struct Demand {
    pub project_name: String,
    pub number: i64,
    pub title: String,
    pub description: String,
    pub priority: TaskPriority,
    pub base_branch: String,
    /// Branch da task (vazio = ainda não criada).
    pub branch: String,
    /// Caminhos relativos à worktree, ex.: `.apex/attachments/<arquivo>`.
    pub attachments: Vec<String>,
}

/// Entradas extras da etapa de planejamento.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PlanInputs<'a> {
    /// Resultado da pesquisa (texto final do agente).
    pub research: &'a str,
    /// Plano anterior, quando há (replanejamento após feedback).
    pub previous_plan: Option<&'a str>,
    /// Feedback do usuário sobre o plano anterior.
    pub feedback: Option<&'a str>,
}

/// Rótulo da prioridade em português.
pub fn priority_label(p: TaskPriority) -> &'static str {
    match p {
        TaskPriority::Low => "baixa",
        TaskPriority::Medium => "média",
        TaskPriority::High => "alta",
        TaskPriority::Urgent => "urgente",
    }
}

/// Seções obrigatórias do plano, nesta ordem.
pub const PLAN_SECTIONS: [&str; 7] = [
    "Entendimento",
    "Solução proposta",
    "Etapas de implementação",
    "Arquivos impactados",
    "Riscos e dependências",
    "Critérios de aceite",
    "Validações e testes",
];

/// Bloco comum de contexto: projeto, branches, demanda e anexos.
fn demand_block(d: &Demand) -> String {
    let descricao = if d.description.trim().is_empty() {
        "(sem descrição)".to_string()
    } else {
        d.description.trim().to_string()
    };
    let anexos = if d.attachments.is_empty() {
        "Nenhum anexo.".to_string()
    } else {
        d.attachments
            .iter()
            .map(|a| format!("- `{a}`"))
            .collect::<Vec<_>>()
            .join("\n")
    };
    let branch = if d.branch.is_empty() {
        "(ainda não criada)".to_string()
    } else {
        format!("`{}`", d.branch)
    };
    format!(
        "## Projeto\n\
         {projeto}. Você está na worktree desta tarefa, na branch {branch}, criada a partir de `{base}`.\n\
         \n\
         ## Demanda #{n}: {titulo}\n\
         Prioridade: {prioridade}\n\
         \n\
         {descricao}\n\
         \n\
         ## Anexos (caminhos relativos à worktree)\n\
         {anexos}\n",
        projeto = d.project_name,
        base = d.base_branch,
        n = d.number,
        titulo = d.title.trim(),
        prioridade = priority_label(d.priority),
    )
}

/// Prompt da etapa de pesquisa: entender a demanda no código, sem alterar nada.
pub fn research_prompt(d: &Demand) -> String {
    format!(
        "Você é o agente de PESQUISA de uma pipeline de desenvolvimento. Sua tarefa é entender \
         a demanda abaixo no contexto do código do projeto. Não implemente nada agora.\n\
         \n\
         {contexto}\n\
         ## O que fazer\n\
         1. Analise o código relacionado à demanda: módulos, funções e arquivos que serão afetados.\n\
         2. Identifique padrões e utilitários já existentes que podem ser reaproveitados.\n\
         3. Liste dependências internas e externas e os pontos de integração.\n\
         4. Aponte riscos, casos de borda e dúvidas que precisam de decisão humana.\n\
         \n\
         ## Regras\n\
         - NÃO altere, crie, mova nem apague arquivos, e não faça commits. Esta etapa é somente leitura.\n\
         - Use apenas leitura e busca de código.\n\
         - Não proponha a implementação completa; isso é da etapa de planejamento.\n\
         \n\
         ## Resposta final\n\
         Responda em markdown, em português, com as seções: \"## Resumo\", \"## Código relacionado\", \
         \"## Padrões reaproveitáveis\", \"## Dependências\" e \"## Riscos e dúvidas\".\n",
        contexto = demand_block(d),
    )
}

/// Prompt da etapa de planejamento: plano proporcional à complexidade, sem alterar nada.
/// Com `previous_plan`/`feedback`, pede a revisão do plano anterior.
pub fn planning_prompt(d: &Demand, p: &PlanInputs<'_>) -> String {
    let mut out = format!(
        "Você é o agente de PLANEJAMENTO de uma pipeline de desenvolvimento. Com base na demanda \
         e no resultado da pesquisa abaixo, produza um PLANO de implementação. Não implemente nada agora.\n\
         \n\
         {contexto}\n\
         ## Resultado da pesquisa\n\
         {pesquisa}\n",
        contexto = demand_block(d),
        pesquisa = p.research.trim(),
    );
    if let Some(anterior) = p.previous_plan.map(str::trim).filter(|s| !s.is_empty()) {
        out.push_str(&format!("\n## Plano anterior\n{anterior}\n"));
    }
    if let Some(fb) = p.feedback.map(str::trim).filter(|s| !s.is_empty()) {
        out.push_str(&format!(
            "\n## Feedback do usuário sobre o plano anterior\n{fb}\n\n\
             Revise o plano considerando o feedback; mantenha o que não foi questionado.\n"
        ));
    }
    out.push_str(&format!(
        "\n## O que fazer\n\
         Produza um plano proporcional à complexidade da demanda: conciso em mudanças pequenas, \
         detalhado em mudanças grandes. Use estas seções, nesta ordem:\n{secoes}\n\
         \n\
         ## Regras\n\
         - NÃO altere, crie, mova nem apague arquivos, e não faça commits. Esta etapa é somente leitura.\n\
         - Responda em markdown, em português, apenas com o plano.\n",
        secoes = PLAN_SECTIONS
            .iter()
            .map(|s| format!("## {s}"))
            .collect::<Vec<_>>()
            .join("\n"),
    ));
    out
}

/// Implementa na worktree a partir do plano aprovado; uma correção recebe o
/// veredito anterior completo, sem perder os achados da revisão.
pub fn implementation_prompt(
    d: &Demand,
    research: &str,
    plan: &str,
    review: Option<&str>,
) -> String {
    let mut out = format!(
        "Você é o agente de IMPLEMENTAÇÃO de uma pipeline de desenvolvimento.\n\n\
         {context}\n## Resultado da pesquisa\n{research}\n\n## Plano aprovado\n{plan}\n\n\
         ## O que fazer\n\
         Implemente o plano na worktree atual, reaproveitando os padrões do projeto.\n\
         Consulte os anexos em `.apex/attachments/` quando existirem.\n\
         Execute as validações e testes pertinentes; corrija falhas causadas pela alteração.\n\
         Preserve alterações já feitas nesta worktree e limite as mudanças à demanda.\n\n\
         ## Regras\n\
         - Altere arquivos apenas dentro desta worktree.\n\
         - NÃO faça commit, push, merge, nem crie pull request.\n\
         - Não altere branches nem remova a worktree ou o histórico de Git.\n\n\
         ## Resposta final\n\
         Responda em markdown, com resumo, arquivos alterados, testes executados e seus\n\
         resultados, limitações e riscos. Não afirme que um teste passou sem executá-lo.\n",
        context = demand_block(d),
        research = research.trim(),
        plan = plan.trim(),
    );
    if let Some(review) = review {
        out.push_str(&format!("\n## Feedback do review anterior\n{review}\n\nCorrija os achados antes de pedir nova revisão.\n"));
    }
    out
}

/// Review independente: verifica o código real e devolve um contrato explícito.
pub fn review_prompt(d: &Demand, plan: &str, implementation: &str) -> String {
    format!(
        "Você é o agente de REVIEW de uma pipeline de desenvolvimento.\n\n\
         {context}\n## Plano aprovado\n{plan}\n\n\
         ## Resumo da implementação\n{implementation}\n\n\
         ## O que fazer\n\
         Inspecione o código real na worktree e compare as mudanças com a branch base\n\
         (incluindo commits locais e alterações staged, unstaged e arquivos novos não rastreados).\n\
         Verifique critérios de aceite, correção, regressões, segurança e cobertura de testes.\n\
         Não confie apenas no resumo da implementação. Leia os testes e evidências disponíveis.\n\n\
         ## Regras\n\
         - Esta etapa é SOMENTE LEITURA: NÃO altere, crie, mova nem apague arquivos.\n\
         - Não execute comandos que modifiquem a worktree, nem testes que gerem arquivos.\n\
         - NÃO faça commit, push, merge, nem crie pull request.\n\
         - Achados devem incluir arquivo/local, impacto e correção esperada.\n\n\
         ## Resposta final\n\
         Escreva sua revisão em markdown e termine com exatamente um bloco\n\
         <apex-result> contendo JSON válido com os campos `verdict`, `summary`, `findings`.\n\
         `verdict` deve ser `approved` ou `changes_requested`; `summary` é um resumo\n\
         não vazio e `findings` é uma lista de strings não vazias (pode ser vazia se aprovado).\n\
         Para reprovar, inclua ao menos um achado. Não escreva nada após o bloco final.\n\
         Exemplo de formato: <apex-result>{{\"verdict\":\"changes_requested\",\"summary\":\"Corrigir validação\",\"findings\":[\"src/input.rs: tratar entrada vazia para evitar panic\"]}}</apex-result>\n",
        context = demand_block(d), plan = plan.trim(), implementation = implementation.trim(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn demand() -> Demand {
        Demand {
            project_name: "app".into(),
            number: 7,
            title: "  Login com Google  ".into(),
            description: "Permitir entrar com a conta Google.".into(),
            priority: TaskPriority::High,
            base_branch: "main".into(),
            branch: "apex/task-7-login-com-google".into(),
            attachments: vec![".apex/attachments/abc-print.png".into()],
        }
    }

    #[test]
    fn research_prompt_has_demand_paths_and_read_only_rule() {
        let p = research_prompt(&demand());
        assert!(p.contains("## Demanda #7: Login com Google"));
        assert!(p.contains("Prioridade: alta"));
        assert!(p.contains("`main`"));
        assert!(p.contains("apex/task-7-login-com-google"));
        assert!(p.contains("`.apex/attachments/abc-print.png`"));
        assert!(p.contains("NÃO altere, crie, mova nem apague arquivos"));
        assert!(p.contains("## Riscos e dúvidas"));
        assert!(!p.contains("## Resultado da pesquisa"));
    }

    #[test]
    fn empty_description_attachments_and_branch_have_placeholders() {
        let mut d = demand();
        d.description = "  ".into();
        d.attachments.clear();
        d.branch.clear();
        let p = research_prompt(&d);
        assert!(p.contains("(sem descrição)"));
        assert!(p.contains("Nenhum anexo."));
        assert!(p.contains("(ainda não criada)"));
    }

    #[test]
    fn planning_prompt_first_run_has_research_only() {
        let p = planning_prompt(
            &demand(),
            &PlanInputs {
                research: "  Achado da pesquisa.  ",
                previous_plan: None,
                feedback: None,
            },
        );
        assert!(p.contains("## Resultado da pesquisa\nAchado da pesquisa."));
        assert!(!p.contains("## Plano anterior"));
        assert!(!p.contains("## Feedback do usuário"));
        assert!(p.contains("NÃO altere, crie, mova nem apague arquivos"));
        for s in PLAN_SECTIONS {
            assert!(p.contains(&format!("## {s}")), "seção {s} ausente");
        }
    }

    #[test]
    fn planning_prompt_with_previous_plan_and_feedback() {
        let p = planning_prompt(
            &demand(),
            &PlanInputs {
                research: "pesquisa",
                previous_plan: Some("PLANO V1"),
                feedback: Some("Use o SDK oficial."),
            },
        );
        assert!(p.contains("## Plano anterior\nPLANO V1"));
        assert!(p.contains("## Feedback do usuário sobre o plano anterior\nUse o SDK oficial."));
        assert!(p.contains("Revise o plano"));
    }

    #[test]
    fn blank_feedback_is_ignored() {
        let p = planning_prompt(
            &demand(),
            &PlanInputs {
                research: "pesquisa",
                previous_plan: Some("   "),
                feedback: Some(" \n "),
            },
        );
        assert!(!p.contains("## Plano anterior"));
        assert!(!p.contains("## Feedback do usuário"));
    }

    #[test]
    fn priority_labels_are_portuguese() {
        assert_eq!(priority_label(TaskPriority::Low), "baixa");
        assert_eq!(priority_label(TaskPriority::Medium), "média");
        assert_eq!(priority_label(TaskPriority::High), "alta");
        assert_eq!(priority_label(TaskPriority::Urgent), "urgente");
    }
}
