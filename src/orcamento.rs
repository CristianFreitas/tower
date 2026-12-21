//! Orçamento por fluxo: teto mensal em US$ (custo de IA que o fluxo informa) e em minutos de execução.
//! O FinOps compara o gasto real do mês e a projeção com o teto; a tela mostra uma barra por fluxo e a soma por projeto.

use crate::agentes::finops::{inicio_mes, proximo_mes};
use crate::dados::{Org, Res};
use chrono::{DateTime, Utc};
use tokio_postgres::Client;

/// Teto aceito no formulário: barra erro de digitação (US$ 10 milhões, 10 milhões de minutos).
pub const MAX_USD: f64 = 10_000_000.0;
pub const MAX_MIN: i64 = 10_000_000;
/// Projeção a partir da qual o FinOps avisa.
pub const AVISO: f64 = 0.8;

fn e<E: std::error::Error>(err: E) -> String {
    crate::db::cadeia(&err)
}

/// Estado de uma dimensão (dinheiro ou tempo) frente ao teto.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Nivel {
    Sem,
    Ok,
    /// A projeção do mês chega a 80% do teto ou passa.
    Atencao,
    /// O gasto real já passou do teto.
    Estourou,
}

impl Nivel {
    pub fn gravidade(self) -> Option<&'static str> {
        match self {
            Nivel::Atencao => Some("media"),
            Nivel::Estourou => Some("alta"),
            _ => None,
        }
    }
}

/// `real` e `projecao` na mesma unidade do `teto`. Sem teto (ou teto zero) não há o que cobrar.
pub fn nivel(real: f64, projecao: f64, teto: Option<f64>) -> Nivel {
    let Some(t) = teto.filter(|t| *t > 0.0) else { return Nivel::Sem };
    if real > t {
        Nivel::Estourou
    } else if projecao >= AVISO * t {
        Nivel::Atencao
    } else {
        Nivel::Ok
    }
}

pub fn pior(a: Nivel, b: Nivel) -> Nivel {
    let peso = |n: Nivel| match n {
        Nivel::Sem => 0,
        Nivel::Ok => 1,
        Nivel::Atencao => 2,
        Nivel::Estourou => 3,
    };
    if peso(b) > peso(a) { b } else { a }
}

/// Valor em US$ do formulário: vazio remove o teto; aceita vírgula ou ponto; positivo, até `MAX_USD`, 2 casas.
pub fn ler_usd(t: &str) -> Result<Option<f64>, String> {
    let t = t.trim().replace(',', ".");
    if t.is_empty() {
        return Ok(None);
    }
    let v: f64 = t.parse().map_err(|_| "O orçamento em US$ precisa ser um número, como 25 ou 12,50.".to_string())?;
    if !v.is_finite() || v <= 0.0 {
        return Err("O orçamento em US$ precisa ser maior que zero (deixe vazio para tirar o teto).".into());
    }
    if v > MAX_USD {
        return Err("O orçamento em US$ passa do máximo aceito (10 milhões).".into());
    }
    let v = (v * 100.0).round() / 100.0;
    if v <= 0.0 {
        return Err("O orçamento em US$ precisa ser de pelo menos 0,01 (deixe vazio para tirar o teto).".into());
    }
    Ok(Some(v))
}

/// Minutos por mês do formulário: vazio remove o teto; inteiro positivo até `MAX_MIN`.
pub fn ler_min(t: &str) -> Result<Option<i32>, String> {
    let t = t.trim();
    if t.is_empty() {
        return Ok(None);
    }
    let v: i64 = t.parse().map_err(|_| "O orçamento em minutos precisa ser um número inteiro, como 600.".to_string())?;
    if v <= 0 {
        return Err("O orçamento em minutos precisa ser maior que zero (deixe vazio para tirar o teto).".into());
    }
    if v > MAX_MIN {
        return Err("O orçamento em minutos passa do máximo aceito (10 milhões).".into());
    }
    Ok(Some(v as i32))
}

/// Grava os dois tetos do fluxo. `false` se o fluxo não existe nesta organização.
pub async fn salvar(cli: &Client, org: Org, slug: &str, usd: Option<f64>, min: Option<i32>) -> Res<bool> {
    let n = cli
        .execute("UPDATE fluxos SET orcamento_usd_mes = $3::float8::numeric(12,2), orcamento_min_mes = $4 WHERE org_id = $1 AND slug = $2", &[&org.0, &slug, &usd, &min])
        .await
        .map_err(e)?;
    Ok(n > 0)
}

/// Gasto e projeção do mês de um fluxo (só os fluxos com algum teto entram nas telas e no FinOps).
#[derive(Clone, Debug)]
pub struct Uso {
    pub slug: String,
    pub nome: String,
    pub projeto: String,
    pub orc_usd: Option<f64>,
    pub orc_min: Option<i32>,
    pub usd: f64,
    pub usd_proj: f64,
    pub min: f64,
    pub min_proj: f64,
}

impl Uso {
    pub fn nivel_usd(&self) -> Nivel {
        nivel(self.usd, self.usd_proj, self.orc_usd)
    }
    pub fn nivel_min(&self) -> Nivel {
        nivel(self.min, self.min_proj, self.orc_min.map(f64::from))
    }
    pub fn nivel(&self) -> Nivel {
        pior(self.nivel_usd(), self.nivel_min())
    }
}

/// Fator que leva o gasto até agora à projeção do mês inteiro.
pub fn fator_projecao(agora: DateTime<Utc>) -> f64 {
    let ini = inicio_mes(agora);
    let corrido = (agora - ini).num_seconds().max(1) as f64;
    (proximo_mes(ini) - ini).num_seconds() as f64 / corrido
}

/// Fluxos da organização com teto definido, com o gasto real do mês até `agora` e a projeção linear.
pub async fn uso_do_mes(cli: &Client, org: Org, agora: DateTime<Utc>) -> Res<Vec<Uso>> {
    let ini = inicio_mes(agora);
    let k = fator_projecao(agora);
    let rs = cli
        .query(
            "SELECT f.slug, f.nome, COALESCE(NULLIF(f.projeto, ''), f.slug), f.orcamento_usd_mes::float8, f.orcamento_min_mes,
                    COALESCE(sum(x.custo_usd), 0)::float8,
                    COALESCE(sum(extract(epoch FROM x.fim - x.inicio)) FILTER (WHERE x.fim IS NOT NULL AND x.status IN ('sucesso','falha')), 0)::float8 / 60.0
             FROM fluxos f
             LEFT JOIN execucoes x ON x.org_id = f.org_id AND x.fluxo = f.slug AND x.inicio >= $2 AND x.inicio <= $3
             WHERE f.org_id = $1 AND (f.orcamento_usd_mes IS NOT NULL OR f.orcamento_min_mes IS NOT NULL)
             GROUP BY f.slug, f.nome, f.projeto, f.orcamento_usd_mes, f.orcamento_min_mes
             ORDER BY 3, f.slug",
            &[&org.0, &ini, &agora],
        )
        .await
        .map_err(e)?;
    Ok(rs
        .iter()
        .map(|r| {
            let (usd, min): (f64, f64) = (r.get(5), r.get(6));
            Uso { slug: r.get(0), nome: r.get(1), projeto: r.get(2), orc_usd: r.get(3), orc_min: r.get(4), usd, usd_proj: usd * k, min, min_proj: min * k }
        })
        .collect())
}

/// Soma por projeto ("por cliente"): tetos, gasto e projeção só dos fluxos que têm teto naquela dimensão.
#[derive(Clone, Debug, Default)]
pub struct PorProjeto {
    pub projeto: String,
    pub fluxos: usize,
    pub orc_usd: f64,
    pub usd: f64,
    pub usd_proj: f64,
    pub orc_min: f64,
    pub min: f64,
    pub min_proj: f64,
}

impl PorProjeto {
    pub fn nivel(&self) -> Nivel {
        pior(nivel(self.usd, self.usd_proj, (self.orc_usd > 0.0).then_some(self.orc_usd)), nivel(self.min, self.min_proj, (self.orc_min > 0.0).then_some(self.orc_min)))
    }
}

pub fn por_projeto(usos: &[Uso]) -> Vec<PorProjeto> {
    let mut v: Vec<PorProjeto> = Vec::new();
    for u in usos {
        let i = match v.iter().position(|p| p.projeto == u.projeto) {
            Some(i) => i,
            None => {
                v.push(PorProjeto { projeto: u.projeto.clone(), ..Default::default() });
                v.len() - 1
            }
        };
        let p = &mut v[i];
        p.fluxos += 1;
        if let Some(o) = u.orc_usd {
            p.orc_usd += o;
            p.usd += u.usd;
            p.usd_proj += u.usd_proj;
        }
        if let Some(o) = u.orc_min {
            p.orc_min += f64::from(o);
            p.min += u.min;
            p.min_proj += u.min_proj;
        }
    }
    v
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn niveis_80_por_cento_e_estouro() {
        assert_eq!(nivel(1.0, 50.0, None), Nivel::Sem);
        assert_eq!(nivel(1.0, 50.0, Some(0.0)), Nivel::Sem);
        assert_eq!(nivel(10.0, 79.9, Some(100.0)), Nivel::Ok);
        assert_eq!(nivel(10.0, 80.0, Some(100.0)), Nivel::Atencao);
        assert_eq!(nivel(10.0, 300.0, Some(100.0)), Nivel::Atencao);
        assert_eq!(nivel(100.0, 100.0, Some(100.0)), Nivel::Atencao);
        assert_eq!(nivel(100.01, 100.01, Some(100.0)), Nivel::Estourou);
        assert_eq!(Nivel::Estourou.gravidade(), Some("alta"));
        assert_eq!(Nivel::Atencao.gravidade(), Some("media"));
        assert_eq!(Nivel::Ok.gravidade(), None);
        assert_eq!(Nivel::Sem.gravidade(), None);
    }

    #[test]
    fn le_valores_do_formulario() {
        assert_eq!(ler_usd(""), Ok(None));
        assert_eq!(ler_usd(" 12,5 "), Ok(Some(12.5)));
        assert_eq!(ler_usd("12.345"), Ok(Some(12.35)));
        assert!(ler_usd("0").is_err());
        assert!(ler_usd("-3").is_err());
        assert!(ler_usd("abc").is_err());
        assert!(ler_usd("NaN").is_err());
        assert!(ler_usd("inf").is_err());
        assert!(ler_usd("99999999").is_err());
        assert_eq!(ler_min("600"), Ok(Some(600)));
        assert_eq!(ler_min(" "), Ok(None));
        assert!(ler_min("0").is_err());
        assert!(ler_min("1,5").is_err());
        assert!(ler_min("99999999999").is_err());
    }

    #[test]
    fn soma_por_projeto_so_onde_ha_teto() {
        let u = |slug: &str, proj: &str, ou: Option<f64>, om: Option<i32>, usd: f64, min: f64| Uso { slug: slug.into(), nome: slug.into(), projeto: proj.into(), orc_usd: ou, orc_min: om, usd, usd_proj: usd * 2.0, min, min_proj: min * 2.0 };
        let v = por_projeto(&[u("a", "p1", Some(10.0), None, 3.0, 99.0), u("b", "p1", Some(20.0), Some(60), 4.0, 10.0), u("c", "p2", None, Some(100), 0.0, 5.0)]);
        assert_eq!(v.len(), 2);
        assert_eq!((v[0].fluxos, v[0].orc_usd, v[0].usd, v[0].orc_min, v[0].min), (2, 30.0, 7.0, 60.0, 10.0));
        assert_eq!((v[1].orc_usd, v[1].orc_min, v[1].min), (0.0, 100.0, 5.0));
        assert_eq!(v[0].nivel(), Nivel::Ok);
    }
}
