//! Sessão por cookie assinado (HMAC-SHA256) e comparação em tempo constante.

use hmac::{Hmac, Mac};
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;

type HmacSha256 = Hmac<Sha256>;

pub const COOKIE: &str = "tower_sessao";
/// Validade da sessão (7 dias), no cookie e na tabela `sessoes`.
pub const VALIDADE_S: i64 = 7 * 24 * 3600;

fn mac(segredo: &str, dado: &str) -> HmacSha256 {
    let mut m = HmacSha256::new_from_slice(segredo.as_bytes()).expect("hmac aceita qualquer tamanho");
    m.update(dado.as_bytes());
    m
}

/// Valor do cookie: `<id da sessão>.<hmac hex do id>`. O id é opaco; a validade fica no banco.
pub fn assinar(segredo: &str, id: &str) -> String {
    let tag = hex::encode(mac(segredo, id).finalize().into_bytes());
    format!("{id}.{tag}")
}

/// Confere a assinatura (tempo constante) e devolve o id da sessão.
pub fn verificar<'a>(segredo: &str, valor: &'a str) -> Option<&'a str> {
    let (id, tag) = valor.split_once('.')?;
    if id.is_empty() || id.len() > 128 {
        return None;
    }
    let tag = hex::decode(tag).ok()?;
    mac(segredo, id).verify_slice(&tag).ok()?;
    Some(id)
}

/// Igualdade em tempo constante (compara os SHA-256 para esconder o tamanho).
pub fn iguais(a: &str, b: &str) -> bool {
    let ha = Sha256::digest(a.as_bytes());
    let hb = Sha256::digest(b.as_bytes());
    ha.ct_eq(&hb).into()
}

/// SHA-256 hexadecimal do token da API (só o hash fica no banco).
pub fn hash_token(token: &str) -> String {
    hex::encode(Sha256::digest(token.as_bytes()))
}

/// Hash argon2id da senha (salt aleatório, parâmetros padrão da crate).
pub fn hash_senha(senha: &str) -> String {
    use argon2::password_hash::{PasswordHasher, SaltString};
    use rand_core::OsRng;
    let sal = SaltString::generate(&mut OsRng);
    argon2::Argon2::default().hash_password(senha.as_bytes(), &sal).expect("argon2").to_string()
}

/// Confere a senha contra o hash argon2 (hash malformado conta como senha errada).
pub fn conferir_senha(hash: &str, senha: &str) -> bool {
    use argon2::password_hash::{PasswordHash, PasswordVerifier};
    PasswordHash::new(hash).is_ok_and(|h| argon2::Argon2::default().verify_password(senha.as_bytes(), &h).is_ok())
}

/// Hash de uma senha que ninguém conhece: gasta o mesmo tempo quando o e-mail não existe.
pub fn hash_falso() -> &'static str {
    static H: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    H.get_or_init(|| hash_senha("senha-que-ninguem-usa"))
}

/// Extrai o valor de um cookie do cabeçalho `Cookie`.
pub fn ler_cookie(cabecalho: &str, nome: &str) -> Option<String> {
    cabecalho.split(';').find_map(|p| {
        let (k, v) = p.trim().split_once('=')?;
        (k == nome).then(|| v.to_string())
    })
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn valido() {
        let c = assinar("segredo", "abc123");
        assert_eq!(verificar("segredo", &c), Some("abc123"));
    }

    #[test]
    fn adulterado() {
        let c = assinar("segredo", "abc123");
        let (_, tag) = c.split_once('.').unwrap();
        assert_eq!(verificar("segredo", &format!("outro.{tag}")), None);
        assert_eq!(verificar("outro", &c), None);
        assert_eq!(verificar("segredo", "lixo"), None);
        assert_eq!(verificar("segredo", "abc123.zz"), None);
        assert_eq!(verificar("segredo", ".00"), None);
    }

    #[test]
    fn igualdade() {
        assert!(iguais("a", "a"));
        assert!(!iguais("a", "ab"));
    }

    #[test]
    fn cookie() {
        assert_eq!(ler_cookie("x=1; tower_sessao=abc", COOKIE).as_deref(), Some("abc"));
        assert_eq!(ler_cookie("x=1", COOKIE), None);
    }
}
