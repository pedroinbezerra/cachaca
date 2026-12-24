//! As interfaces que o larp-gpu usa, implementadas direto em Vulkan (larp-vk).
//! `criador` cria os objetos (metade A); `lista` e `tela` gravam, enviam e
//! mostram (metade B).
#![cfg(windows)]
pub mod comum;
pub mod criador;
pub mod gerador;
pub mod lista;
pub mod tela;

pub use larp_vk::shader::VERSAO as VERSAO_DA_CONVERSAO;
