//! Tower: painel de rotinas (Vercel + Postgres). Lógica reaproveitada pela função e pelo binário dev.

pub mod agenda;
pub mod agentes;
pub mod alertas;
pub mod auth;
pub mod canario;
pub mod orcamento;
pub mod conciliacao;
pub mod cofre;
pub mod config;
pub mod dados;
pub mod demo;
pub mod db;
pub mod estilo;
pub mod ferramentas;
pub mod mcp;
pub mod redigir;
pub mod svg;
pub mod tempo;
pub mod web;

pub use web::{Estado, router};
