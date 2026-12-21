//! Modo demonstração: a organização `demo` (semeada por `semear`, só com `TOWER_DEMO=1`) é aberta a todo usuário logado, só para leitura.
//! Aqui ficam o slug e os textos que a tela mostra; a regra de acesso está em `dados::sessao_info` (papel leitor virtual)
//! e na guarda do painel (nenhuma escrita), e a verificação agendada pula organizações demo.

use maud::{Markup, html};

pub const SLUG: &str = "demo";

/// Regras do v2, em texto na tela.
pub const REGRAS: [&str; 4] = [
    "Todos os nomes, números e pessoas são inventados. Nenhum cliente real aparece.",
    "Nunca mistura com os seus fluxos: você olha como leitor e não vira membro desta organização.",
    "Nenhuma escrita: botões de ação, pausa, token e convite ficam bloqueados, mesmo para dono de outra organização.",
    "Sem envio: nenhuma mensagem, e-mail ou alerta sai daqui, e os agentes não rodam; as análises mostradas já estavam semeadas.",
];

/// Faixa no topo de toda tela da demonstração.
pub fn faixa() -> Markup {
    html! {
        div class="faixa-demo" role="status" {
            b { "Modo demonstração." }
            " Dados fictícios, cenário simulado, só leitura. Para voltar aos seus dados, troque de organização no menu da conta."
        }
    }
}

/// Bloco com as regras, para a tela de Operação da demonstração.
pub fn regras() -> Markup {
    html! {
        section class="painel" aria-labelledby="h-regras-demo" {
            h2 id="h-regras-demo" { "Regras do modo demonstração" }
            ul class="regras-demo" { @for r in REGRAS { li { (r) } } }
        }
    }
}

const SEMENTE: &str = include_str!("demo_semente.sql");

/// Semeia (ou refaz, se a última execução tiver mais de 2 dias) a organização `demo`. Idempotente.
pub async fn semear(cli: &tokio_postgres::Client) -> Result<(), String> {
    cli.batch_execute(SEMENTE).await.map_err(|e| format!("semente da demo falhou: {}", crate::db::cadeia(&e)))?;
    cli.execute("UPDATE organizacoes SET demo_semeada_em = now() WHERE slug = 'demo' AND demo AND demo_semeada_em IS NULL", &[])
        .await
        .map_err(|e| crate::db::cadeia(&e))?;
    Ok(())
}
