//! The few strings the shell shows on its own (tray menu and notifications). Everything
//! else is drawn by the UI, which is not running while the app sits in the tray.

use apex_core::model::Language;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lang {
    En,
    PtBr,
}

impl Lang {
    /// `Language::System` follows the locale variables. Without one, English.
    pub fn resolve(setting: Language) -> Self {
        Self::resolve_with(setting, |name| std::env::var(name).ok())
    }

    fn resolve_with(setting: Language, env: impl Fn(&str) -> Option<String>) -> Self {
        match setting {
            Language::En => Self::En,
            Language::PtBr => Self::PtBr,
            Language::System => ["LC_ALL", "LC_MESSAGES", "LANG"]
                .iter()
                .filter_map(|name| env(name))
                .find(|value| !value.is_empty())
                .map_or(Self::En, |value| {
                    if value.to_ascii_lowercase().starts_with("pt") {
                        Self::PtBr
                    } else {
                        Self::En
                    }
                }),
        }
    }

    pub fn labels(self) -> &'static Labels {
        match self {
            Self::En => &EN,
            Self::PtBr => &PT_BR,
        }
    }
}

pub struct Labels {
    pub open: &'static str,
    pub quit: &'static str,
    pub plan_ready: &'static str,
    /// `{n}` is the pull request number.
    pub pr_open: &'static str,
    pub needs_permission: &'static str,
    pub failed: &'static str,
    pub too_many_rounds: &'static str,
    pub tray_title: &'static str,
    pub tray_body: &'static str,
}

static EN: Labels = Labels {
    open: "Open Apex",
    quit: "Quit",
    plan_ready: "Plan ready to approve",
    pr_open: "PR {n} to review",
    needs_permission: "Waiting for your permission",
    failed: "Something went wrong",
    too_many_rounds: "Review sent it back too many times",
    tray_title: "Apex is still running",
    tray_body: "Agents are working. Open the tray icon, or start Apex again, to bring the window back.",
};

static PT_BR: Labels = Labels {
    open: "Abrir Apex",
    quit: "Sair",
    plan_ready: "Plano pronto para aprovar",
    pr_open: "PR {n} para revisar",
    needs_permission: "Esperando a sua permissão",
    failed: "Algo deu errado",
    too_many_rounds: "A revisão devolveu a tarefa vezes demais",
    tray_title: "O Apex continua em execução",
    tray_body: "Os agentes estão trabalhando. Use o ícone da bandeja, ou abra o Apex de novo, para voltar à janela.",
};

#[cfg(test)]
mod tests {
    use super::*;

    fn env<'a>(pairs: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<String> + 'a {
        |name| {
            pairs
                .iter()
                .find(|(k, _)| *k == name)
                .map(|(_, v)| (*v).to_owned())
        }
    }

    #[test]
    fn an_explicit_language_ignores_the_environment() {
        let e = env(&[("LANG", "pt_BR.UTF-8")]);
        assert_eq!(Lang::resolve_with(Language::En, &e), Lang::En);
        assert_eq!(Lang::resolve_with(Language::PtBr, env(&[])), Lang::PtBr);
    }

    #[test]
    fn system_follows_lc_all_then_lang() {
        let pt = env(&[("LANG", "pt_BR.UTF-8")]);
        assert_eq!(Lang::resolve_with(Language::System, pt), Lang::PtBr);
        let override_en = env(&[("LC_ALL", "en_US.UTF-8"), ("LANG", "pt_BR.UTF-8")]);
        assert_eq!(Lang::resolve_with(Language::System, override_en), Lang::En);
        let empty_first = env(&[("LC_ALL", ""), ("LANG", "pt_PT")]);
        assert_eq!(
            Lang::resolve_with(Language::System, empty_first),
            Lang::PtBr
        );
    }

    #[test]
    fn system_without_a_locale_is_english() {
        assert_eq!(Lang::resolve_with(Language::System, env(&[])), Lang::En);
        assert_eq!(
            Lang::resolve_with(Language::System, env(&[("LANG", "C")])),
            Lang::En
        );
    }

    #[test]
    fn labels_exist_in_both_languages() {
        for lang in [Lang::En, Lang::PtBr] {
            let l = lang.labels();
            assert!(l.pr_open.contains("{n}"));
            assert!(!l.open.is_empty() && !l.quit.is_empty() && !l.tray_body.is_empty());
        }
    }
}
