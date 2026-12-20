//! Especialista Security: governança. Tokens, cofre de credenciais, conexões não oficiais, acessos e chamadas negadas.
//! Roda uma vez por dia (ou a pedido), só lê e sugere. Nunca mostra segredo, hash nem IP completo.

use super::*;

pub const PASSOS: [PassoDef; 6] = [
    ("Revisar os tokens da organização", "tower.ler_tokens", "leitura"),
    ("Revisar as credenciais do cofre", "tower.ler_credenciais", "leitura"),
    ("Procurar conexões não oficiais", "tower.ler_credenciais", "leitura"),
    ("Revisar logins e membros", "tower.ler_acessos", "leitura"),
    ("Contar chamadas de ferramenta negadas nas últimas 24 h", "tower.ler_chamadas", "leitura"),
    ("Escrever o resumo", "analise.local", "leitura, sem IA"),
];

const TOKEN_SEM_USO_D: i64 = 30;
const CRED_VENCE_D: i64 = 14;
const CRED_MAX_AGENTES: usize = 2;
const LOGIN_MAX_24H: i64 = 5;
const MEMBRO_SEM_LOGIN_D: i64 = 60;

type LinhaToken = (i64, String, Vec<String>, DateTime<Utc>, Option<DateTime<Utc>>, Option<DateTime<Utc>>);
type LinhaCred = (i64, String, String, Vec<String>, Option<DateTime<Utc>>, bool, Option<DateTime<Utc>>);

/// Último octeto do IPv4 escondido; IPv6 fica só com os três primeiros grupos.
pub fn mascarar_ip(ip: &str) -> String {
    let ip = ip.trim();
    // `[ipv6]:porta` e `a.b.c.d:porta`: a porta sai antes de mascarar.
    let ip = if let Some(resto) = ip.strip_prefix('[') {
        resto.split(']').next().unwrap_or("")
    } else if ip.matches(':').count() == 1 && ip.contains('.') {
        ip.split(':').next().unwrap_or("")
    } else {
        ip
    };
    if ip.contains(':') {
        let g: Vec<&str> = ip.split(':').take(3).collect();
        return format!("{}:…", g.join(":"));
    }
    let o: Vec<&str> = ip.split('.').collect();
    if o.len() == 4 {
        format!("{}.{}.{}.xxx", o[0], o[1], o[2])
    } else {
        "ip oculto".into()
    }
}

/// `ab***@dominio`: o dono reconhece o membro sem o e-mail inteiro aparecer no achado.
pub fn mascarar_email(email: &str) -> String {
    match email.split_once('@') {
        Some((l, d)) => {
            // parte local curta (1 ou 2 caracteres) mostra só o primeiro
            let n = if l.chars().count() <= 2 { 1 } else { 2 };
            format!("{}***@{d}", l.chars().take(n).collect::<String>())
        }
        None => "***".into(),
    }
}

fn dias(de: DateTime<Utc>, ate: DateTime<Utc>) -> i64 {
    (ate - de).num_days().max(0)
}

pub(crate) async fn passo(cli: &Client, org: Org, exec: i64, ordem: i32, c: &Contexto) -> Result<Saida, Falha> {
    match ordem {
        1 => tokens(cli, org, c).await,
        2 => credenciais(cli, org, c).await,
        3 => nao_oficiais(cli, org, c).await,
        4 => acessos(cli, org, c).await,
        5 => negadas(cli, org, c).await,
        _ => passo_resumo(cli, org, exec, "Security", "Tudo lido sem tocar em segredo: tokens por nome e escopo, credenciais por nome e final, IP com o último octeto escondido.").await,
    }
}

async fn tokens(cli: &Client, org: Org, c: &Contexto) -> Result<Saida, Falha> {
    let rs = cli
        .query(
            "SELECT id, nome, escopos, criado_em, ultimo_uso, expira_em FROM tokens
             WHERE org_id = $1 AND revogado_em IS NULL AND (expira_em IS NULL OR expira_em > $2) ORDER BY id",
            &[&org.0, &c.agora],
        )
        .await
        .map_err(|x| banco(e(x)))?;
    let mut s = Saida::ok(String::new());
    let mut com_achado = 0;
    for r in &rs {
        let (id, nome, escopos, criado, uso, exp): LinhaToken =
            (r.get(0), r.get(1), r.get(2), r.get(3), r.get(4), r.get(5));
        let mut motivos = Vec::new();
        let ref_uso = uso.unwrap_or(criado);
        let parado = c.agora - ref_uso > Duration::days(TOKEN_SEM_USO_D);
        if parado {
            motivos.push(match uso {
                Some(u) => format!("sem uso há {} (último uso em {})", plural(dias(u, c.agora), "dia", "dias"), dia_hora(u)),
                None => format!("nunca usado, criado há {}", plural(dias(criado, c.agora), "dia", "dias")),
            });
        }
        if exp.is_none() {
            motivos.push("sem data de expiração".into());
        }
        let comandos_parado = parado && escopos.iter().any(|x| x == "comandos");
        if comandos_parado {
            motivos.push("tem o escopo comandos (pode rodar e pausar fluxos) e não é usado".into());
        }
        if motivos.is_empty() {
            continue;
        }
        com_achado += 1;
        s.achados.push(NovoAchado {
            gravidade: if comandos_parado { "media" } else { "baixa" },
            titulo: format!("Token \"{nome}\": {}", motivos[0]),
            detalhe: format!("Escopos: {}. {}. Revogue o que não é mais usado e dê validade aos que ficam.", escopos.join(", "), motivos.join("; ")),
            fluxo: None,
            chave: format!("token:{id}"),
        });
        if s.evidencias.len() < 5 {
            s.evidencias.push((format!("token {nome} · escopos {}", escopos.join(", ")), Some(format!("token:{id}"))));
        }
    }
    s.resultado = format!("{} ativos; {com_achado} {} revisão", plural(rs.len(), "token", "tokens"), if com_achado == 1 { "merece" } else { "merecem" });
    Ok(s)
}

async fn credenciais(cli: &Client, org: Org, c: &Contexto) -> Result<Saida, Falha> {
    let rs = cli
        .query(
            "SELECT id, nome, tipo, agentes, expira_em, ultimo_erro IS NOT NULL, ultimo_erro_em FROM credenciais WHERE org_id = $1 AND revogado_em IS NULL ORDER BY id",
            &[&org.0],
        )
        .await
        .map_err(|x| banco(e(x)))?;
    let mut s = Saida::ok(String::new());
    let mut n = 0;
    for r in &rs {
        let (id, nome, tipo, agentes, exp, falhando, erro_em): LinhaCred =
            (r.get(0), r.get(1), r.get(2), r.get(3), r.get(4), r.get(5), r.get(6));
        let mut motivos = Vec::new();
        let mut grav = "baixa";
        if let Some(x) = exp {
            if x <= c.agora {
                motivos.push(format!("vencida há {}", plural(dias(x, c.agora), "dia", "dias")));
                grav = "media";
            } else if x <= c.agora + Duration::days(CRED_VENCE_D) {
                motivos.push(format!("vence em {} ({})", plural(dias(c.agora, x), "dia", "dias"), dia_hora(x)));
                grav = "media";
            }
        }
        if falhando {
            motivos.push(format!("falhando no último uso{}", erro_em.map(|d| format!(" ({})", dia_hora(d))).unwrap_or_default()));
            grav = "media";
        }
        if agentes.len() > CRED_MAX_AGENTES {
            motivos.push(format!("liberada a {} agentes ({})", agentes.len(), agentes.join(", ")));
        }
        if motivos.is_empty() {
            continue;
        }
        n += 1;
        s.achados.push(NovoAchado {
            gravidade: grav,
            titulo: format!("Credencial \"{nome}\" ({tipo}): {}", motivos[0]),
            detalhe: format!("{}. Gire ou revogue em Conexões; libere só aos agentes que precisam.", motivos.join("; ")),
            fluxo: None,
            chave: format!("cred:{id}"),
        });
    }
    s.resultado = format!("{} no cofre; {n} {} revisão", plural(rs.len(), "credencial", "credenciais"), if n == 1 { "merece" } else { "merecem" });
    Ok(s)
}

async fn nao_oficiais(cli: &Client, org: Org, _c: &Contexto) -> Result<Saida, Falha> {
    let rs = cli
        .query("SELECT id, nome, agentes FROM credenciais WHERE org_id = $1 AND revogado_em IS NULL AND tipo = 'whatsapp_web' ORDER BY id", &[&org.0])
        .await
        .map_err(|x| banco(e(x)))?;
    let mut s = Saida::ok(if rs.is_empty() { "nenhuma conexão não oficial registrada".into() } else { if rs.len() == 1 { "1 conexão não oficial registrada".to_string() } else { format!("{} conexões não oficiais registradas", rs.len()) } });
    for r in &rs {
        let (id, nome, agentes): (i64, String, Vec<String>) = (r.get(0), r.get(1), r.get(2));
        s.achados.push(NovoAchado {
            gravidade: "media",
            titulo: format!("Conexão não oficial \"{nome}\" (WhatsApp Web)"),
            detalhe: format!(
                "O WhatsApp Web não é uma API oficial: o WhatsApp pode bloquear o número e a sessão guarda acesso à conta inteira. Cuidados: use um número dedicado, limite o volume de envio, libere só a quem precisa ({}), revogue quando não usar e prefira a API oficial (Cloud API).",
                if agentes.is_empty() { "nenhum agente liberado hoje".to_string() } else { agentes.join(", ") }
            ),
            fluxo: None,
            chave: format!("nao_oficial:{id}"),
        });
    }
    Ok(s)
}

async fn acessos(cli: &Client, org: Org, c: &Contexto) -> Result<Saida, Falha> {
    let mut s = Saida::ok(String::new());
    // Falhas de login atribuídas a membros desta organização, por IP (mascarado), nas últimas 24 h.
    let ips = cli
        .query(
            "SELECT ip, count(*) FROM login_tentativas WHERE em >= $2 AND em <= $3 AND usuario_id IN (SELECT usuario_id FROM membros WHERE org_id = $1)
             GROUP BY ip ORDER BY 2 DESC, 1",
            &[&org.0, &(c.agora - Duration::hours(24)), &c.agora],
        )
        .await
        .map_err(|x| banco(e(x)))?;
    // Agrupa pelo IP mascarado ANTES de gerar o achado: IPs do mesmo /24 somam as falhas.
    let mut por_ip: std::collections::BTreeMap<String, i64> = std::collections::BTreeMap::new();
    for r in &ips {
        let (ip, n): (String, i64) = (r.get(0), r.get(1));
        *por_ip.entry(mascarar_ip(&ip)).or_default() += n;
    }
    let mut por_ip: Vec<(String, i64)> = por_ip.into_iter().filter(|(_, n)| *n > LOGIN_MAX_24H).collect();
    por_ip.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    for (m, n) in &por_ip {
        let n = *n;
        s.achados.push(NovoAchado {
            gravidade: if n >= 10 { "alta" } else { "media" },
            titulo: format!("{} vindos de {m} em 24 h", plural(n, "login falho", "logins falhos")),
            detalhe: format!("O mesmo endereço errou a senha de membros desta organização {} nas últimas 24 h (o painel bloqueia com 10 em 15 minutos). Se não for alguém da equipe, é tentativa de adivinhar senha.", plural(n, "vez", "vezes")),
            fluxo: None,
            chave: format!("login:{m}"),
        });
    }
    // Organização que depende de uma única pessoa dona.
    let (donos, membros): (i64, i64) = {
        let r = cli.query_one("SELECT count(*) FILTER (WHERE papel = 'dono'), count(*) FROM membros WHERE org_id = $1", &[&org.0]).await.map_err(|x| banco(e(x)))?;
        (r.get(0), r.get(1))
    };
    if donos == 1 {
        s.achados.push(NovoAchado {
            gravidade: "baixa",
            titulo: "A organização tem um único dono".into(),
            detalhe: format!("Só uma pessoa gere tokens, conexões e membros ({} no total). Se ela perder o acesso, ninguém recupera. Promova um segundo dono.", plural(membros, "membro", "membros")),
            fluxo: None,
            chave: "um_dono".into(),
        });
    }
    // Membros sem login há muito tempo.
    let rs = cli
        .query(
            "SELECT u.id, u.email, COALESCE(u.ultimo_login, u.criado_em) FROM membros m JOIN usuarios u ON u.id = m.usuario_id
             WHERE m.org_id = $1 AND COALESCE(u.ultimo_login, u.criado_em) < $2 ORDER BY 3, 1",
            &[&org.0, &(c.agora - Duration::days(MEMBRO_SEM_LOGIN_D))],
        )
        .await
        .map_err(|x| banco(e(x)))?;
    for r in &rs {
        let (uid, email, ultimo): (i64, String, DateTime<Utc>) = (r.get(0), r.get(1), r.get(2));
        let m = mascarar_email(&email);
        s.achados.push(NovoAchado {
            gravidade: "baixa",
            titulo: format!("Membro {m} sem login há {}", plural(dias(ultimo, c.agora), "dia", "dias")),
            detalhe: format!("O último login foi em {}. Conta parada é porta aberta: remova o membro se saiu da equipe.", dia_hora(ultimo)),
            fluxo: None,
            chave: format!("inativo:{uid}"),
        });
    }
    s.resultado = format!("{} com mais de {LOGIN_MAX_24H} falhas em 24 h; {} em {}; {} sem login há {MEMBRO_SEM_LOGIN_D} dias", plural(por_ip.len(), "IP", "IPs"), plural(donos, "dono", "donos"), plural(membros, "membro", "membros"), plural(rs.len(), "membro", "membros"));
    Ok(s)
}

async fn negadas(cli: &Client, org: Org, c: &Contexto) -> Result<Saida, Falha> {
    let rs = cli
        .query(
            "SELECT agente, count(*), array_agg(DISTINCT ferramenta ORDER BY ferramenta) FROM chamadas_ferramenta
             WHERE org_id = $1 AND NOT ok AND em >= $2 AND em <= $3 GROUP BY agente ORDER BY 2 DESC, 1",
            &[&org.0, &(c.agora - Duration::hours(24)), &c.agora],
        )
        .await
        .map_err(|x| banco(e(x)))?;
    let total: i64 = rs.iter().map(|r| r.get::<_, i64>(1)).sum();
    let mut s = Saida::ok(format!("{} em 24 h, de {}", plural(total, "chamada negada", "chamadas negadas"), plural(rs.len(), "agente", "agentes")));
    for r in &rs {
        let (agente, n, ferramentas): (String, i64, Vec<String>) = (r.get(0), r.get(1), r.get(2));
        s.achados.push(NovoAchado {
            gravidade: if n >= 10 { "alta" } else { "media" },
            titulo: format!("{agente}: {} em 24 h", plural(n, "chamada de ferramenta negada", "chamadas de ferramenta negadas")),
            detalhe: format!("Ferramentas: {}. Chamada negada é o agente tentando algo que a credencial, o escopo ou a liberação não permite. Veja a trilha em Conexões.", ferramentas.join(", ")),
            fluxo: None,
            chave: format!("negadas:{agente}"),
        });
    }
    Ok(s)
}
