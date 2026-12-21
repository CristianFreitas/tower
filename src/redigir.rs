//! Tira segredos óbvios do log antes de ele sair da máquina.

const MARCA: &str = "[REDIGIDO]";

/// Nomes cujo valor (`nome=valor`, `nome: valor`, `"nome": "valor"`) é escondido.
const CHAVES: &[&str] = &[
    "password", "passwd", "senha", "secret", "token", "api_key", "apikey", "api-key", "access_key", "private_key", "credential",
];

/// Prefixos de token de provedor e o mínimo de caracteres que devem vir depois.
const PREFIXOS: &[(&str, usize)] = &[
    ("ghp_", 16),
    ("gho_", 16),
    ("ghu_", 16),
    ("ghs_", 16),
    ("github_pat_", 16),
    ("sk-", 16),
    ("xoxb-", 10),
    ("xoxp-", 10),
    ("xoxa-", 10),
    ("AIza", 20),
];

fn caractere_de_token(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '~' | '+' | '/' | '=' | '-')
}

fn fim_do_valor(c: char) -> bool {
    c.is_whitespace() || matches!(c, '"' | '\'' | ',' | '&' | ';' | ')' | '}' | ']' | '<' | '>')
}

/// Troca os trechos `[ini, fim)` (bytes, em ordem qualquer e possivelmente sobrepostos) pela marca.
fn trocar(s: &str, mut trechos: Vec<(usize, usize)>) -> String {
    trechos.sort_unstable();
    let mut fora = String::with_capacity(s.len());
    let mut pos = 0;
    for (ini, fim) in trechos {
        if ini < pos {
            if fim > pos {
                pos = fim;
            }
            continue;
        }
        fora.push_str(&s[pos..ini]);
        fora.push_str(MARCA);
        pos = fim;
    }
    fora.push_str(&s[pos..]);
    fora
}

/// Fim (byte) do trecho de `s[de..]` formado só por caracteres que satisfazem `ok`.
fn ate(s: &str, de: usize, ok: impl Fn(char) -> bool) -> usize {
    de + s[de..].find(|c: char| !ok(c)).unwrap_or(s.len() - de)
}

fn ocorrencias<'a>(minusculo: &'a str, agulha: &'a str) -> impl Iterator<Item = usize> + 'a {
    minusculo.match_indices(agulha).map(|(i, _)| i)
}

/// `Bearer <token>` e `Authorization: <esquema> <credencial>`.
fn passo_bearer(s: &str) -> String {
    let m = s.to_ascii_lowercase();
    let mut t = Vec::new();
    for i in ocorrencias(&m, "bearer ") {
        let ini = i + "bearer ".len();
        let fim = ate(s, ini, caractere_de_token);
        if fim > ini && !s[ini..].starts_with(MARCA) {
            t.push((ini, fim));
        }
    }
    for i in ocorrencias(&m, "authorization") {
        let mut j = i + "authorization".len();
        j = ate(s, j, |c| c == '"' || c == '\'' || c == ' ');
        if !s[j..].starts_with([':', '=']) {
            continue;
        }
        j = ate(s, j + 1, |c| c == ' ' || c == '"' || c == '\'');
        let fim = ate(s, j, |c| c != '\n' && c != '\r' && c != '"' && c != '\'');
        if fim > j && !s[j..].starts_with(MARCA) && !s[j..fim].to_ascii_lowercase().starts_with("bearer ") {
            t.push((j, fim));
        }
    }
    trocar(s, t)
}

/// `chave=valor`, `chave: valor`, `"chave": "valor"` para as chaves sensíveis.
fn passo_chaves(s: &str) -> String {
    let m = s.to_ascii_lowercase();
    let mut t = Vec::new();
    for chave in CHAVES {
        for i in ocorrencias(&m, chave) {
            let mut j = ate(s, i + chave.len(), |c| c == '"' || c == '\'');
            j = ate(s, j, |c| c == ' ');
            if !s[j..].starts_with([':', '=']) {
                continue;
            }
            j = ate(s, j + 1, |c| c == ' ' || c == '"' || c == '\'');
            let fim = ate(s, j, |c| !fim_do_valor(c));
            if fim > j && !s[j..].starts_with(MARCA) {
                t.push((j, fim));
            }
        }
    }
    trocar(s, t)
}

/// Id de chave de acesso da AWS (`AKIA...`/`ASIA...`, 20 caracteres) e tokens com prefixo conhecido.
fn passo_tokens(s: &str) -> String {
    let mut t = Vec::new();
    for pref in ["AKIA", "ASIA"] {
        for (i, _) in s.match_indices(pref) {
            let fim = i + 20;
            if s.len() >= fim && s.as_bytes()[i + 4..fim].iter().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit()) {
                t.push((i, fim));
            }
        }
    }
    for (pref, minimo) in PREFIXOS {
        for (i, _) in s.match_indices(pref) {
            let ini = i + pref.len();
            let fim = ate(s, ini, |c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
            if fim - ini >= *minimo {
                t.push((i, fim));
            }
        }
    }
    trocar(s, t)
}

/// Credencial embutida em URL: `esquema://usuario:senha@host` vira `esquema://usuario:[REDIGIDO]@host`.
fn passo_url(s: &str) -> String {
    let mut t = Vec::new();
    for (i, _) in s.match_indices("://") {
        let ini = i + 3;
        let fim = ate(s, ini, |c| !c.is_whitespace() && !matches!(c, '/' | '"' | '\'' | '<' | '>' | '@'));
        if let Some(dp) = s[ini..fim].find(':').filter(|_| s[fim..].starts_with('@')) {
            t.push((ini + dp + 1, fim));
        }
    }
    trocar(s, t)
}

/// Senha em prosa (`password is X`, `senha é X`, `senha X`) e `mysql -pX`.
fn passo_prosa(s: &str) -> String {
    let m = s.to_ascii_lowercase();
    let mut t = Vec::new();
    for gatilho in ["password is ", "password was ", "senha é ", "senha e ", "senha "] {
        for i in ocorrencias(&m, gatilho) {
            let ini = i + gatilho.len();
            let fim = ate(s, ini, |c| !fim_do_valor(c));
            if fim > ini && !s[ini..].starts_with(MARCA) && !s[ini..].starts_with('[') {
                t.push((ini, fim));
            }
        }
    }
    if m.contains("mysql") {
        for i in ocorrencias(&m, " -p") {
            let ini = i + 3;
            let fim = ate(s, ini, |c| !fim_do_valor(c));
            if fim > ini && !s[ini..].starts_with(MARCA) {
                t.push((ini, fim));
            }
        }
    }
    trocar(s, t)
}

/// JWT solto (`eyJ<cabeçalho>.<carga>.<assinatura>`), em cookie, query string ou texto.
fn passo_jwt(s: &str) -> String {
    let mut t = Vec::new();
    for (i, _) in s.match_indices("eyJ") {
        let fim = ate(s, i, |c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'));
        let trecho = &s[i..fim];
        if trecho.len() >= 20 && trecho.matches('.').count() >= 2 {
            t.push((i, fim));
        }
    }
    trocar(s, t)
}

/// Devolve o texto sem tokens, senhas e chaves óbvias.
pub fn redigir(s: &str) -> String {
    passo_jwt(&passo_tokens(&passo_prosa(&passo_chaves(&passo_bearer(&passo_url(s))))))
}
