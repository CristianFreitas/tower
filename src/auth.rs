//! Sessão por cookie assinado (HMAC-SHA256) e comparação em tempo constante.

use hmac::{Hmac, Mac};
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;

type HmacSha256 = Hmac<Sha256>;

pub const COOKIE: &str = "tower_sessao";
pub const VALIDADE_S: i64 = 30 * 24 * 3600;

fn mac(segredo: &str, dado: &str) -> HmacSha256 {
    let mut m = HmacSha256::new_from_slice(segredo.as_bytes()).expect("hmac aceita qualquer tamanho");
    m.update(dado.as_bytes());
    m
}

/// Valor do cookie: `<validade unix>.<hmac hex>`.
pub fn assinar(segredo: &str, validade: i64) -> String {
    let v = validade.to_string();
    let tag = hex::encode(mac(segredo, &v).finalize().into_bytes());
    format!("{v}.{tag}")
}

/// Confere assinatura (tempo constante) e validade.
pub fn verificar(segredo: &str, valor: &str, agora: i64) -> bool {
    let Some((v, tag)) = valor.split_once('.') else {
        return false;
    };
    let Ok(validade) = v.parse::<i64>() else {
        return false;
    };
    let Ok(tag) = hex::decode(tag) else {
        return false;
    };
    if mac(segredo, v).verify_slice(&tag).is_err() {
        return false;
    }
    validade > agora
}

/// Igualdade em tempo constante (compara os SHA-256 para esconder o tamanho).
pub fn iguais(a: &str, b: &str) -> bool {
    let ha = Sha256::digest(a.as_bytes());
    let hb = Sha256::digest(b.as_bytes());
    ha.ct_eq(&hb).into()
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
        let c = assinar("segredo", 2000);
        assert!(verificar("segredo", &c, 1000));
    }

    #[test]
    fn adulterado() {
        let c = assinar("segredo", 2000);
        let (_, tag) = c.split_once('.').unwrap();
        assert!(!verificar("segredo", &format!("9999999999.{tag}"), 1000));
        assert!(!verificar("outro", &c, 1000));
        assert!(!verificar("segredo", "lixo", 1000));
        assert!(!verificar("segredo", "2000.zz", 1000));
    }

    #[test]
    fn vencido() {
        let c = assinar("segredo", 500);
        assert!(!verificar("segredo", &c, 1000));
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
